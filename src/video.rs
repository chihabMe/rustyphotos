//! Videos appear in the gallery and open in the computer's own video player.
//! RustyPhotos reads their date and size, and asks the system for a still picture.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::decode::Pixels;

pub const EXTENSIONS: &[&str] = &[
    "mp4", "mov", "m4v", "3gp", "mkv", "webm", "avi", "wmv", "mts", "m2ts", "mpg", "mpeg",
];

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

#[derive(Debug, Default, PartialEq)]
pub struct Info {
    /// Upright size in pixels.
    pub size: Option<(u32, u32)>,
    /// When it was recorded, in seconds since 1970, UTC.
    pub taken: Option<i64>,
}

/// Seconds between 1904, where MP4 dates start, and 1970.
const MP4_EPOCH: i64 = 2_082_844_800;

/// Date and size from an MP4 or MOV file. Everything else gives an empty answer.
pub fn info(path: &Path) -> Info {
    File::open(path)
        .ok()
        .and_then(|f| parse(f).ok())
        .unwrap_or_default()
}

fn parse(mut f: impl Read + Seek) -> std::io::Result<Info> {
    let end = f.seek(SeekFrom::End(0))?;
    let mut at = 0;
    // The table of contents may be at the start or behind all the video data.
    while at + 8 <= end {
        f.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        f.read_exact(&mut head[..8])?;
        let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().unwrap()));
        let mut skip = 8;
        if size == 1 {
            f.read_exact(&mut head[8..])?;
            size = u64::from_be_bytes(head[8..].try_into().unwrap());
            skip = 16;
        } else if size == 0 {
            size = end - at;
        }
        if size < skip {
            break;
        }
        if &head[4..8] == b"moov" {
            // Longer than any real one, so a broken file cannot use up the memory.
            let mut moov = Vec::new();
            f.take((size - skip).min(64 << 20)).read_to_end(&mut moov)?;
            return Ok(read_moov(&moov));
        }
        at = at.saturating_add(size);
    }
    Ok(Info::default())
}

/// Calls `each` with the name and contents of every box.
fn boxes<'a>(mut b: &'a [u8], mut each: impl FnMut(&[u8], &'a [u8])) {
    while b.len() >= 8 {
        let size = u32::from_be_bytes(b[..4].try_into().unwrap()) as usize;
        let size = if size == 0 { b.len() } else { size };
        if size < 8 || size > b.len() {
            return;
        }
        each(&b[4..8], &b[8..size]);
        b = &b[size..];
    }
}

fn read_moov(moov: &[u8]) -> Info {
    let mut out = Info::default();
    boxes(moov, |name, b| match name {
        b"mvhd" => {
            let secs = match b.first() {
                Some(1) => b
                    .get(4..12)
                    .map(|v| u64::from_be_bytes(v.try_into().unwrap()) as i64),
                _ => b
                    .get(4..8)
                    .map(|v| i64::from(u32::from_be_bytes(v.try_into().unwrap()))),
            };
            // Many programs write zero when they do not know the date.
            out.taken = secs.map(|s| s.wrapping_sub(MP4_EPOCH)).filter(|s| *s > 0);
        }
        b"trak" => boxes(b, |name, b| {
            if name != b"tkhd" {
                return;
            }
            let matrix = if b.first() == Some(&1) { 52 } else { 40 };
            let word = |at: usize| {
                b.get(at..at + 4)
                    .map(|v| i32::from_be_bytes(v.try_into().unwrap()))
            };
            let (Some(turn), Some(w), Some(h)) =
                (word(matrix + 4), word(matrix + 36), word(matrix + 40))
            else {
                return;
            };
            let (w, h) = ((w >> 16) as u32, (h >> 16) as u32);
            // Sound tracks have no size.
            if (1..=16384).contains(&w) && (1..=16384).contains(&h) && out.size.is_none() {
                out.size = Some(if turn != 0 { (h, w) } else { (w, h) });
            }
        }),
        _ => {}
    });
    out
}

/// A still picture, at most `w` x `h`. None when the system cannot make one.
#[cfg(not(windows))]
pub fn still(path: &Path, w: u32, h: u32) -> Option<Pixels> {
    use std::process::{Command, Stdio};
    let run = |second: &str| {
        let out = Command::new("ffmpeg")
            .args([
                "-v", "error", "-nostdin", "-threads", "1", "-ss", second, "-i",
            ])
            .arg(path)
            .args(["-frames:v", "1", "-an", "-vf"])
            .arg(format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease"
            ))
            .args(["-f", "image2pipe", "-c:v", "png", "-"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        crate::decode::from_bytes(&out.stdout, w, h)
    };
    // The very first picture is often black. Short videos have nothing at one second.
    run("1").or_else(|| run("0"))
}

/// Windows already knows how to make these for its own file manager.
#[cfg(windows)]
pub fn still(path: &Path, w: u32, h: u32) -> Option<Pixels> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    use windows::core::PCWSTR;

    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: plain system calls with buffers that outlive them. Every handle is released.
    unsafe {
        // Harmless when this thread has done it before.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        let bitmap = item
            .GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)
            .ok()?;
        let mut info = BITMAP::default();
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        );
        let (bw, bh) = (info.bmWidth, info.bmHeight.abs());
        let mut data = vec![0; (bw.max(0) * bh * 4) as usize];
        let mut head = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bw,
                biHeight: -bh, // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            bh as u32,
            Some(data.as_mut_ptr().cast()),
            &mut head,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());
        if rows != bh || data.is_empty() {
            return None;
        }
        for p in data.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        crate::decode::fit_within(
            Pixels {
                w: bw as u32,
                h: bh as u32,
                data,
            },
            w,
            h,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(name: &[u8], body: &[u8]) -> Vec<u8> {
        let mut v = (body.len() as u32 + 8).to_be_bytes().to_vec();
        v.extend(name);
        v.extend(body);
        v
    }

    fn movie(turned: bool) -> Vec<u8> {
        let mut mvhd = vec![0; 100];
        mvhd[4..8].copy_from_slice(&((1_700_000_000 + MP4_EPOCH) as u32).to_be_bytes());
        let mut tkhd = vec![0; 84];
        if turned {
            tkhd[44..48].copy_from_slice(&0x10000_i32.to_be_bytes());
        }
        tkhd[76..80].copy_from_slice(&(1920_u32 << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(1080_u32 << 16).to_be_bytes());
        let sound = boxed(b"trak", &boxed(b"tkhd", &[0; 84]));
        let picture = boxed(b"trak", &boxed(b"tkhd", &tkhd));
        let moov = [boxed(b"mvhd", &mvhd), sound, picture].concat();
        // Contents after the video data, the way phones write it.
        [
            boxed(b"ftyp", b"isom"),
            boxed(b"mdat", &[7; 500]),
            boxed(b"moov", &moov),
        ]
        .concat()
    }

    #[test]
    fn date_and_size_of_a_phone_video() {
        let i = parse(std::io::Cursor::new(movie(false))).unwrap();
        assert_eq!(
            i,
            Info {
                size: Some((1920, 1080)),
                taken: Some(1_700_000_000)
            }
        );
        let i = parse(std::io::Cursor::new(movie(true))).unwrap();
        assert_eq!(i.size, Some((1080, 1920)));
    }

    #[test]
    fn broken_videos_do_no_harm() {
        let good = movie(false);
        for n in 0..good.len() {
            let _ = parse(std::io::Cursor::new(&good[..n]));
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] = 255;
            let _ = parse(std::io::Cursor::new(bad));
        }
    }
}
