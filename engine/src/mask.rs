//! Pictures with one value per pixel, and soft focus.

/// One value for every pixel, from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    pub w: u32,
    pub h: u32,
    pub data: Vec<f32>,
}

impl Mask {
    pub fn new(w: u32, h: u32, value: f32) -> Mask {
        Mask {
            w,
            h,
            data: vec![value; (w * h) as usize],
        }
    }

    /// Value at a place given from 0 to 1.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let x = (x * self.w as f32 - 0.5).clamp(0.0, self.w as f32 - 1.0);
        let y = (y * self.h as f32 - 0.5).clamp(0.0, self.h as f32 - 1.0);
        let (x0, y0) = (x as usize, y as usize);
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let w = self.w as usize;
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(self.h as usize - 1));
        let v = |x: usize, y: usize| self.data[y * w + x];
        let top = v(x0, y0) + (v(x1, y0) - v(x0, y0)) * fx;
        let low = v(x0, y1) + (v(x1, y1) - v(x0, y1)) * fx;
        top + (low - top) * fy
    }
}

/// Factors of a guided filter: `out = a * guide + b`.
pub fn guide(i: &[f32], p: &[f32], w: usize, h: usize, r: usize, eps: f32) -> (Vec<f32>, Vec<f32>) {
    let mul = |a: &[f32], b: &[f32]| -> Vec<f32> { a.iter().zip(b).map(|(a, b)| a * b).collect() };
    let mean = |v: &[f32]| box_blur(v, w, h, r);
    let (mi, mp, mii, mip) = (mean(i), mean(p), mean(&mul(i, i)), mean(&mul(i, p)));
    let a: Vec<f32> = (0..i.len())
        .map(|k| (mip[k] - mi[k] * mp[k]) / (mii[k] - mi[k] * mi[k] + eps))
        .collect();
    let b: Vec<f32> = (0..i.len()).map(|k| mp[k] - a[k] * mi[k]).collect();
    (mean(&a), mean(&b))
}

/// Average over a square window. The time does not depend on its size.
pub fn box_blur(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut mid = vec![0.0; v.len()];
    for (row, out) in v.chunks_exact(w).zip(mid.chunks_exact_mut(w)) {
        let mut sum: f32 = row[..r.min(w)].iter().sum();
        let mut n = r.min(w);
        for x in 0..w {
            if x + r < w {
                sum += row[x + r];
                n += 1;
            }
            if x > r {
                sum -= row[x - r - 1];
                n -= 1;
            }
            out[x] = sum / n as f32;
        }
    }
    let mut out = vec![0.0; v.len()];
    let mut sum = vec![0.0; w];
    let mut n = r.min(h);
    for row in mid.chunks_exact(w).take(n) {
        sum.iter_mut().zip(row).for_each(|(s, v)| *s += v);
    }
    for y in 0..h {
        if y + r < h {
            let row = &mid[(y + r) * w..][..w];
            sum.iter_mut().zip(row).for_each(|(s, v)| *s += v);
            n += 1;
        }
        if y > r {
            let row = &mid[(y - r - 1) * w..][..w];
            sum.iter_mut().zip(row).for_each(|(s, v)| *s -= v);
            n -= 1;
        }
        for (o, s) in out[y * w..][..w].iter_mut().zip(&sum) {
            *o = s / n as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_of_flat_is_flat() {
        let b = box_blur(&[0.5; 60], 10, 6, 3);
        assert!(b.iter().all(|v| (v - 0.5).abs() < 1e-5));
        let mut dot = vec![0.0; 49];
        dot[24] = 9.0;
        let b = box_blur(&dot, 7, 7, 1);
        assert!((b[24] - 1.0).abs() < 1e-5 && (b[16] - 1.0).abs() < 1e-5 && b[0] == 0.0);
    }
}
