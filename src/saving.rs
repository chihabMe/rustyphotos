//! Writing changed photos. An existing file is only ever replaced after its old
//! version has been moved to the bin.

use std::io;
use std::path::{Path, PathBuf};

use image::ImageEncoder;

use crate::meta;
use crate::pixels::{Pixels, resized};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
}

impl Format {
    pub fn ending(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::Webp => "webp",
        }
    }

    /// The same kind of file as before where that is possible.
    pub fn of(path: &Path) -> Format {
        let e = path.extension().unwrap_or_default().to_string_lossy();
        match e.to_lowercase().as_str() {
            "png" | "bmp" | "gif" | "ico" | "svg" => Format::Png,
            "webp" => Format::Webp,
            _ => Format::Jpeg,
        }
    }
}

pub fn encode(p: &Pixels, f: Format, exif: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let clear = p.data.chunks_exact(4).any(|c| c[3] != 255);
    let rgb = || -> Vec<u8> {
        p.data
            .chunks_exact(4)
            .flat_map(|c| {
                // JPEG knows no transparency. White is what people expect there.
                let a = u32::from(c[3]);
                [c[0], c[1], c[2]].map(|v| ((u32::from(v) * a + 255 * (255 - a) + 127) / 255) as u8)
            })
            .collect()
    };
    let (data, kind) = if clear && f != Format::Jpeg {
        (None, image::ExtendedColorType::Rgba8)
    } else {
        (Some(rgb()), image::ExtendedColorType::Rgb8)
    };
    let data = data.as_deref().unwrap_or(&p.data);
    let write = |mut e: Box<dyn Writer + '_>| e.write(data, p.w, p.h, kind, exif);
    match f {
        Format::Jpeg => write(Box::new(Some(
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95),
        ))),
        Format::Png => write(Box::new(Some(image::codecs::png::PngEncoder::new(
            &mut out,
        )))),
        Format::Webp => write(Box::new(Some(
            image::codecs::webp::WebPEncoder::new_lossless(&mut out),
        ))),
    }
    .map_err(|e| e.to_string())?;
    Ok(out)
}

/// `ImageEncoder` consumes itself, so it needs a small wrapper to be chosen at run time.
trait Writer {
    fn write(
        &mut self,
        data: &[u8],
        w: u32,
        h: u32,
        kind: image::ExtendedColorType,
        exif: Option<Vec<u8>>,
    ) -> image::ImageResult<()>;
}

impl<E: ImageEncoder> Writer for Option<E> {
    fn write(
        &mut self,
        data: &[u8],
        w: u32,
        h: u32,
        kind: image::ExtendedColorType,
        exif: Option<Vec<u8>>,
    ) -> image::ImageResult<()> {
        let mut e = self.take().expect("written once");
        if let Some(x) = exif {
            // Not every format can hold them.
            let _ = e.set_exif_metadata(x);
        }
        e.write_image(data, w, h, kind)
    }
}

/// The camera's notes for a changed photo: upright, with its new size, and without the
/// small preview of how it looked before.
pub fn notes(path: &Path, w: u32, h: u32) -> Option<Vec<u8>> {
    let tags = meta::tags(path)?;
    let mut b = tags.buf().to_vec();
    correct(&mut b, w, h)?;
    // A JPEG has room for 64 KB of notes.
    (b.len() < 65_000).then_some(b)
}

fn correct(b: &mut [u8], w: u32, h: u32) -> Option<()> {
    let little = b.get(..2)? == b"II";
    let two = |b: &[u8], at: usize| -> Option<u16> {
        let v = b.get(at..at + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        })
    };
    let four = |b: &[u8], at: usize| -> Option<u32> {
        let v = b.get(at..at + 4)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        })
    };
    let put = |b: &mut [u8], at: usize, kind: u16, v: u32| {
        // Short numbers sit in the first half of the field.
        let bytes = match (kind, little) {
            (3, true) => [&(v as u16).to_le_bytes()[..], &[0, 0]].concat(),
            (3, false) => [&(v as u16).to_be_bytes()[..], &[0, 0]].concat(),
            (_, true) => v.to_le_bytes().to_vec(),
            (_, false) => v.to_be_bytes().to_vec(),
        };
        b[at..at + 4].copy_from_slice(&bytes);
    };
    let mut list = Some(four(b, 4)? as usize);
    let mut first = true;
    while let Some(at) = list.take() {
        let n = two(b, at)? as usize;
        let end = at + 2 + n * 12;
        four(b, end)?;
        for i in 0..n {
            let e = at + 2 + i * 12;
            let (tag, kind) = (two(b, e)?, two(b, e + 2)?);
            match tag {
                0x0112 => put(b, e + 8, kind, 1),
                0x0100 | 0xa002 => put(b, e + 8, kind, w),
                0x0101 | 0xa003 => put(b, e + 8, kind, h),
                0x8769 if first => list = Some(four(b, e + 8)? as usize),
                _ => {}
            }
        }
        if first {
            b[end..end + 4].fill(0);
        }
        first = false;
    }
    Some(())
}

/// "Photo.jpg" becomes "Photo (edited).jpg", or "Photo (edited 2).jpg" if that is taken.
pub fn free_name(path: &Path, what: &str, ending: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    // Editing an edited photo should not make the name longer and longer.
    let stem = match stem.rfind(&format!(" ({what}")) {
        Some(i) if stem.ends_with(')') => &stem[..i],
        _ => &stem,
    };
    let dir = path.parent().unwrap_or(Path::new(""));
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{stem} ({what}).{ending}")),
            n => dir.join(format!("{stem} ({what} {n}).{ending}")),
        })
        .find(|p| !p.exists())
        .unwrap()
}

/// Writes the file with the date of `like`, so that it keeps its place among the photos.
pub fn write(to: &Path, bytes: &[u8], like: &Path) -> io::Result<()> {
    let time = std::fs::metadata(like).and_then(|m| m.modified());
    crate::store::write_whole(to, bytes)?;
    if let Ok(t) = time {
        let _ = std::fs::File::options()
            .write(true)
            .open(to)
            .and_then(|f| f.set_modified(t));
    }
    Ok(())
}

/// Save next to the original with `what` in the name, or in its place. Returns where.
pub fn save(p: &Pixels, original: &Path, what: &str, replace: bool) -> Result<PathBuf, String> {
    let clear = p.data.chunks_exact(4).any(|c| c[3] != 255);
    let f = match Format::of(original) {
        Format::Jpeg if clear => Format::Png,
        f => f,
    };
    let bytes = encode(p, f, notes(original, p.w, p.h))?;
    let same = original
        .extension()
        .is_some_and(|e| Format::of(original) == f && !e.is_empty())
        && image::ImageFormat::from_path(original).is_ok_and(|i| {
            matches!(
                (i, f),
                (image::ImageFormat::Jpeg, Format::Jpeg)
                    | (image::ImageFormat::Png, Format::Png)
                    | (image::ImageFormat::WebP, Format::Webp)
            )
        });
    if !replace {
        let to = free_name(original, what, f.ending());
        write(&to, &bytes, original).map_err(|e| e.to_string())?;
        return Ok(to);
    }
    let to = if same {
        original.to_owned()
    } else {
        let to = original.with_extension(f.ending());
        // Another photo may have this name already.
        if to.exists() {
            free_name(original, what, f.ending())
        } else {
            to
        }
    };
    // First everything is written, then the old version goes to the bin, then names change.
    let new = original.with_extension(format!("new.{}", f.ending()));
    write(&new, &bytes, original).map_err(|e| e.to_string())?;
    if let Err(e) = trash::delete(original) {
        let _ = std::fs::remove_file(&new);
        return Err(format!(
            "the old version could not be moved to the bin: {e}"
        ));
    }
    std::fs::rename(&new, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

/// A smaller or larger copy. `long` is the length of its longer side.
pub fn resize(path: &Path, orientation: u8, long: u32) -> Result<PathBuf, String> {
    let p = crate::decode::load(path, orientation, u32::MAX, u32::MAX)?;
    let s = f64::from(long) / f64::from(p.w.max(p.h));
    let side = |v: u32| ((f64::from(v) * s).round() as u32).max(1);
    let p = resized(&p, side(p.w), side(p.h)).ok_or("the photo is empty")?;
    let f = Format::of(path);
    let bytes = encode(&p, f, notes(path, p.w, p.h))?;
    let to = free_name(path, &long.to_string(), f.ending());
    write(&to, &bytes, path).map_err(|e| e.to_string())?;
    Ok(to)
}

/// Give a file another name. The ending stays.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim().trim_end_matches('.');
    if name.is_empty() {
        return Err("a name needs at least one letter".into());
    }
    if let Some(c) = name
        .chars()
        .find(|c| r#"/\:*?"<>|"#.contains(*c) || c.is_control())
    {
        return Err(format!("a name cannot contain {c}"));
    }
    let mut new = std::ffi::OsString::from(name);
    if let Some(e) = path.extension() {
        new.push(".");
        new.push(e);
    }
    let to = path.with_file_name(new);
    if to == path {
        return Ok(to);
    }
    // Only a change of capital letters is the same file on Windows.
    let same = to.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
    if to.exists() && !same {
        return Err("there is already a file with this name".into());
    }
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let dir = std::env::temp_dir().join(format!("rp-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.jpg");
        std::fs::write(&a, "a").unwrap();
        let b = free_name(&a, "edited", "jpg");
        assert_eq!(b, dir.join("a (edited).jpg"));
        std::fs::write(&b, "b").unwrap();
        assert_eq!(free_name(&b, "edited", "jpg"), dir.join("a (edited 2).jpg"));
        assert!(rename(&a, "a/b").is_err() && rename(&a, " ").is_err());
        assert!(rename(&a, "a (edited)").is_err());
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
        assert_eq!(rename(&a, "Été 2024").unwrap(), dir.join("Été 2024.jpg"));
        assert!(!a.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn transparency_is_kept_or_turned_white() {
        let p = Pixels {
            w: 2,
            h: 1,
            data: vec![10, 20, 30, 0, 10, 20, 30, 255],
        };
        for f in [Format::Png, Format::Webp] {
            let b = encode(&p, f, None).unwrap();
            let i = image::load_from_memory(&b).unwrap().into_rgba8();
            assert_eq!((i.get_pixel(0, 0)[3], i.get_pixel(1, 0)[3]), (0, 255));
        }
        let b = encode(&p, Format::Jpeg, None).unwrap();
        assert!(
            image::load_from_memory(&b)
                .unwrap()
                .into_rgb8()
                .get_pixel(0, 0)[0]
                > 150
        );
    }
}
