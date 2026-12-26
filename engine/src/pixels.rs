//! Pictures in memory.

use fast_image_resize as fir;
use fir::images::Image as FirImage;

/// 8-bit RGBA pixels, rotated the right way up.
#[derive(Clone, PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{} pixels", self.w, self.h)
    }
}

/// Exactly this size, larger or smaller.
pub fn resized(p: &Pixels, w: u32, h: u32) -> Option<Pixels> {
    if (p.w, p.h) == (w, h) {
        return Some(p.clone());
    }
    let kind = fir::PixelType::U8x4;
    let src = fir::images::ImageRef::new(p.w, p.h, &p.data, kind).ok()?;
    let mut dst = FirImage::new(w, h, kind);
    let how = fir::ResizeOptions::new()
        .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom));
    fir::Resizer::new().resize(&src, &mut dst, &how).ok()?;
    Some(Pixels {
        w,
        h,
        data: dst.into_vec(),
    })
}

/// Colour between pixels. Positions count from the middle of the first pixel.
pub fn sample(p: &Pixels, x: f32, y: f32) -> [f32; 3] {
    let x = x.clamp(0.0, p.w as f32 - 1.0);
    let y = y.clamp(0.0, p.h as f32 - 1.0);
    let (x0, y0) = (x as usize, y as usize);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let w = p.w as usize;
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(p.h as usize - 1));
    let at = |x: usize, y: usize| &p.data[(y * w + x) * 4..][..3];
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    std::array::from_fn(|k| {
        let f = |v: &[u8]| f32::from(v[k]);
        let top = f(a) + (f(b) - f(a)) * fx;
        let low = f(c) + (f(d) - f(c)) * fx;
        top + (low - top) * fy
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
