//! Turning files into pixels. JPEGs are decoded at reduced size when that is enough,
//! which is several times faster than decoding everything and shrinking afterwards.

use std::io::BufRead;
use std::path::Path;

use fast_image_resize as fir;
use fir::images::Image as FirImage;
use image::ImageDecoder;

/// 8-bit RGBA pixels, rotated the right way up.
#[derive(Clone)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

/// Decode so the result fits inside `max_w` x `max_h`. Never enlarges.
pub fn load(path: &Path, orientation: u8, max_w: u32, max_h: u32) -> Result<Pixels, String> {
    safely(path, orientation, max_w, max_h, 1.0)
}

/// Like `load`, but the result may be up to 30% larger when that saves a resize.
/// The graphics card shrinks the rest without visible loss.
pub fn load_about(path: &Path, orientation: u8, max_w: u32, max_h: u32) -> Result<Pixels, String> {
    safely(path, orientation, max_w, max_h, 1.3)
}

fn safely(path: &Path, orientation: u8, mw: u32, mh: u32, slack: f64) -> Result<Pixels, String> {
    std::panic::catch_unwind(|| load_inner(path, orientation, mw, mh, slack))
        .unwrap_or_else(|_| Err("this file is damaged".into()))
}

/// Decoded, not yet rotated. Three or four bytes per pixel.
struct Raw {
    w: u32,
    h: u32,
    alpha: bool,
    data: Vec<u8>,
    /// Colour profile stored in the file.
    icc: Option<Vec<u8>>,
}

fn load_inner(
    path: &Path,
    orientation: u8,
    max_w: u32,
    max_h: u32,
    slack: f64,
) -> Result<Pixels, String> {
    // The limits describe the upright image; swap them for photos stored sideways.
    let (mw, mh) = if orientation >= 5 {
        (max_h, max_w)
    } else {
        (max_w, max_h)
    };
    let file = std::fs::read(path).map_err(|e| e.to_string())?;
    let raw = if is_heic(&file) {
        load_heic(&file)?
    } else {
        match load_jpeg(&file, mw, mh) {
            Some(p) => p,
            None => load_any(&file)?,
        }
    };
    drop(file);
    let raw = to_srgb(shrink(raw, mw, mh, slack)?);
    Ok(finish(raw, orientation))
}

/// The small preview that cameras and phones store inside the photo. It takes about a
/// millisecond to read, so it can be shown until the good one is ready.
pub fn embedded(path: &Path, orientation: u8) -> Option<Pixels> {
    std::panic::catch_unwind(|| {
        let mut file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
        if is_heic(file.fill_buf().ok()?) {
            let small = point_at_preview(std::fs::read(path).ok()?)?;
            let raw = to_srgb(load_heic(&small).ok()?);
            return Some(finish(raw, orientation));
        }
        let mut d = jpeg_decoder::Decoder::new(file);
        d.read_info().ok()?;
        let x = exif::Reader::new().read_raw(d.exif_data()?.to_vec()).ok()?;
        let at = |tag| x.get_field(tag, exif::In::THUMBNAIL)?.value.get_uint(0);
        let start = at(exif::Tag::JPEGInterchangeFormat)? as usize;
        let len = at(exif::Tag::JPEGInterchangeFormatLength)? as usize;
        let small = x.buf().get(start..start.checked_add(len)?)?;
        let raw = load_jpeg(small, 640, 640)?;
        Some(finish(raw, orientation))
    })
    .ok()?
}

/// Adds the fourth channel and turns the picture upright.
fn finish(raw: Raw, orientation: u8) -> Pixels {
    let data = if raw.alpha {
        raw.data
    } else {
        let mut d = vec![255; raw.data.len() / 3 * 4];
        for (o, i) in d.chunks_exact_mut(4).zip(raw.data.chunks_exact(3)) {
            o[..3].copy_from_slice(i);
        }
        d
    };
    orient(
        Pixels {
            w: raw.w,
            h: raw.h,
            data,
        },
        orientation,
    )
}

fn fit(w: u32, h: u32, mw: u32, mh: u32) -> (u32, u32) {
    let s = (f64::from(mw) / f64::from(w))
        .min(f64::from(mh) / f64::from(h))
        .min(1.0);
    let side = |v: u32| ((f64::from(v) * s).round() as u32).max(1);
    (side(w), side(h))
}

/// None means "not a plain JPEG", so the general decoder gets a try.
fn load_jpeg(file: &[u8], mw: u32, mh: u32) -> Option<Raw> {
    let mut d = jpeg_decoder::Decoder::new(file);
    d.read_info().ok()?;
    let i = d.info()?;
    let (w, h) = fit(i.width.into(), i.height.into(), mw, mh);
    let (w, h) = d.scale(w as u16, h as u16).ok()?;
    let src = d.decode().ok()?;
    let data = match d.info()?.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => src,
        jpeg_decoder::PixelFormat::L8 => src.iter().flat_map(|v| [*v; 3]).collect(),
        _ => return None,
    };
    Some(Raw {
        w: w.into(),
        h: h.into(),
        alpha: false,
        data,
        icc: d.icc_profile(),
    })
}

fn load_any(file: &[u8]) -> Result<Raw, String> {
    let mut d = image::ImageReader::new(std::io::Cursor::new(file))
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    let icc = d.icc_profile().ok().flatten();
    let img = image::DynamicImage::from_decoder(d).map_err(|e| e.to_string())?;
    let (w, h, alpha) = (img.width(), img.height(), img.color().has_alpha());
    let data = if alpha {
        img.into_rgba8().into_raw()
    } else {
        img.into_rgb8().into_raw()
    };
    Ok(Raw {
        w,
        h,
        alpha,
        data,
        icc,
    })
}

/// iPhone photos. `start` is the beginning of the file.
pub fn is_heic(start: &[u8]) -> bool {
    start.len() >= 12
        && &start[4..8] == b"ftyp"
        && [
            b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1",
        ]
        .iter()
        .any(|b| start[8..12] == b[..])
}

fn load_heic(file: &[u8]) -> Result<Raw, String> {
    let img = heic_decoder::decode(file).map_err(|e| e.to_string())?;
    let icc = img.metadata.icc_profile.clone();
    let (w, h, alpha) = (img.width as u32, img.height as u32, img.alpha.is_some());
    let data = if alpha {
        img.to_rgba8().map(|i| i.data)
    } else {
        img.to_rgb8().map(|i| i.data)
    };
    Ok(Raw {
        w,
        h,
        alpha,
        data: data.map_err(|e| e.to_string())?,
        icc,
    })
}

/// A HEIC file holds several pictures and names one of them as the main one. This
/// changes that name, in memory only, to the small preview. None when there is none.
fn point_at_preview(mut file: Vec<u8>) -> Option<Vec<u8>> {
    // (name, start of contents, end) of every box between `at` and `end`
    let boxes = |f: &[u8], mut at: usize, end: usize| {
        let mut out = Vec::new();
        while let Some(h) = f.get(at..at + 8)
            && at + 8 <= end
        {
            let size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
            if size < 8 || at + size > end {
                break;
            }
            out.push(([h[4], h[5], h[6], h[7]], at + 8, at + size));
            at += size;
        }
        out
    };
    let word = |f: &[u8], at: usize, wide: bool| -> Option<u32> {
        Some(if wide {
            u32::from_be_bytes(f.get(at..at + 4)?.try_into().ok()?)
        } else {
            u16::from_be_bytes(f.get(at..at + 2)?.try_into().ok()?).into()
        })
    };
    let find = |list: &[([u8; 4], usize, usize)], name: &[u8; 4]| {
        list.iter().find(|b| b.0 == *name).map(|b| (b.1, b.2))
    };
    let meta = find(&boxes(&file, 0, file.len()), b"meta")?;
    let inside = boxes(&file, meta.0 + 4, meta.1);
    let (pitm, refs) = (find(&inside, b"pitm")?, find(&inside, b"iref")?);
    let wide = *file.get(pitm.0)? != 0;
    let main = word(&file, pitm.0 + 4, wide)?;
    let ref_wide = *file.get(refs.0)? != 0;
    let step = if ref_wide { 4 } else { 2 };
    // "picture `from` is a preview of picture `to`"
    let from = boxes(&file, refs.0 + 4, refs.1)
        .into_iter()
        .find_map(|(name, at, _)| {
            let to = word(&file, at + step + 2, ref_wide)?;
            (name == *b"thmb" && to == main).then(|| word(&file, at, ref_wide))?
        })?;
    if wide {
        file[pitm.0 + 4..pitm.0 + 8].copy_from_slice(&from.to_be_bytes());
    } else {
        let from = u16::try_from(from).ok()?;
        file[pitm.0 + 4..pitm.0 + 6].copy_from_slice(&from.to_be_bytes());
    }
    Some(file)
}

/// iPhones save photos in a wider colour range than most screens expect.
/// Without this step their colours look dull.
fn to_srgb(mut p: Raw) -> Raw {
    let Some(icc) = p.icc.take() else { return p };
    let named = |s: &[u8]| icc.windows(s.len()).any(|w| w == s);
    if named(b"sRGB") || named(b"s\0R\0G\0B") {
        return p;
    }
    let layout = if p.alpha {
        moxcms::Layout::Rgba
    } else {
        moxcms::Layout::Rgb
    };
    let mut out = vec![0; p.data.len()];
    let done = moxcms::ColorProfile::new_from_slice(&icc)
        .and_then(|from| {
            let to = moxcms::ColorProfile::new_srgb();
            from.create_transform_8bit(layout, &to, layout, Default::default())
        })
        .and_then(|t| t.transform(&p.data, &mut out));
    // An unusable profile only means the colours stay as they are.
    if done.is_ok() {
        p.data = out;
    }
    p
}

/// Decode a picture that is already in memory.
pub fn from_bytes(file: &[u8], max_w: u32, max_h: u32) -> Option<Pixels> {
    let raw = shrink(load_any(file).ok()?, max_w, max_h, 1.0).ok()?;
    Some(finish(raw, 1))
}

pub fn fit_within(p: Pixels, max_w: u32, max_h: u32) -> Option<Pixels> {
    let raw = Raw {
        w: p.w,
        h: p.h,
        alpha: true,
        data: p.data,
        icc: None,
    };
    Some(finish(shrink(raw, max_w, max_h, 1.0).ok()?, 1))
}

fn shrink(p: Raw, mw: u32, mh: u32, slack: f64) -> Result<Raw, String> {
    let (w, h) = fit(p.w, p.h, mw, mh);
    if f64::from(p.w) <= f64::from(w) * slack && f64::from(p.h) <= f64::from(h) * slack {
        return Ok(p);
    }
    let kind = if p.alpha {
        fir::PixelType::U8x4
    } else {
        fir::PixelType::U8x3
    };
    let (alpha, icc) = (p.alpha, p.icc);
    let src = FirImage::from_vec_u8(p.w, p.h, p.data, kind).map_err(|e| e.to_string())?;
    let mut dst = FirImage::new(w, h, kind);
    fir::Resizer::new()
        .resize(
            &src,
            &mut dst,
            &fir::ResizeOptions::new()
                .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom)),
        )
        .map_err(|e| e.to_string())?;
    Ok(Raw {
        w,
        h,
        alpha,
        data: dst.into_vec(),
        icc,
    })
}

/// Apply an EXIF orientation.
pub fn orient(p: Pixels, o: u8) -> Pixels {
    if !(2..=8).contains(&o) {
        return p;
    }
    let (w, h) = (p.w as usize, p.h as usize);
    let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut data = vec![0u8; p.data.len()];
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let (s, d) = ((sy * w + sx) * 4, (y * nw + x) * 4);
            data[d..d + 4].copy_from_slice(&p.data[s..s + 4]);
        }
    }
    Pixels {
        w: nw as u32,
        h: nh as u32,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(w: u32, h: u32, v: &[u8]) -> Pixels {
        Pixels {
            w,
            h,
            data: v.iter().flat_map(|v| [*v, 0, 0, 255]).collect(),
        }
    }
    fn reds(p: &Pixels) -> Vec<u8> {
        p.data.chunks(4).map(|c| c[0]).collect()
    }

    #[test]
    fn all_orientations() {
        // 1 2 3
        // 4 5 6
        let cases: [(u8, (u32, u32), [u8; 6]); 8] = [
            (1, (3, 2), [1, 2, 3, 4, 5, 6]),
            (2, (3, 2), [3, 2, 1, 6, 5, 4]),
            (3, (3, 2), [6, 5, 4, 3, 2, 1]),
            (4, (3, 2), [4, 5, 6, 1, 2, 3]),
            (5, (2, 3), [1, 4, 2, 5, 3, 6]),
            (6, (2, 3), [4, 1, 5, 2, 6, 3]),
            (7, (2, 3), [6, 3, 5, 2, 4, 1]),
            (8, (2, 3), [3, 6, 2, 5, 1, 4]),
        ];
        for (o, size, want) in cases {
            let r = orient(px(3, 2, &[1, 2, 3, 4, 5, 6]), o);
            assert_eq!((r.w, r.h), size, "orientation {o}");
            assert_eq!(reds(&r), want, "orientation {o}");
        }
    }

    #[test]
    fn fit_keeps_shape_and_never_enlarges() {
        assert_eq!(fit(4000, 3000, 400, 400), (400, 300));
        assert_eq!(fit(100, 50, 400, 400), (100, 50));
        assert_eq!(fit(10000, 2, 100, 100), (100, 1));
    }
}
