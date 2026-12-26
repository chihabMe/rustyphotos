//! Turning files into pixels. JPEGs are decoded at reduced size when that is enough,
//! which is several times faster than decoding everything and shrinking afterwards.

use std::path::Path;

use fast_image_resize as fir;
use fir::images::Image as FirImage;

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
    let raw = match load_jpeg(&file, mw, mh) {
        Some(p) => p,
        None => load_any(&file)?,
    };
    drop(file);
    let raw = shrink(raw, mw, mh, slack)?;
    let data = if raw.alpha {
        raw.data
    } else {
        let mut d = vec![255; raw.data.len() / 3 * 4];
        for (o, i) in d.chunks_exact_mut(4).zip(raw.data.chunks_exact(3)) {
            o[..3].copy_from_slice(i);
        }
        d
    };
    Ok(orient(
        Pixels {
            w: raw.w,
            h: raw.h,
            data,
        },
        orientation,
    ))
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
    })
}

fn load_any(file: &[u8]) -> Result<Raw, String> {
    let img = image::load_from_memory(file).map_err(|e| e.to_string())?;
    let (w, h, alpha) = (img.width(), img.height(), img.color().has_alpha());
    let data = if alpha {
        img.into_rgba8().into_raw()
    } else {
        img.into_rgb8().into_raw()
    };
    Ok(Raw { w, h, alpha, data })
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
    let alpha = p.alpha;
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
