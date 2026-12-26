//! Ready-made looks. A colour look becomes a table once; art styles look at whole areas.

use std::sync::OnceLock;

use rayon::prelude::*;

use crate::edit::blur;
use crate::pixels::{Pixels, resized};

type Rgb = [f32; 3];
type Art = fn(&Pixels) -> Pixels;

enum How {
    Color(fn(Rgb) -> Rgb),
    Art(Art),
}

/// Name and look, in the order they are offered. The first one changes nothing.
const LIST: &[(&str, How)] = &[
    ("Original", How::Color(|c| c)),
    ("Vivid", How::Color(|c| curve(colour(c, 1.35), 0.35))),
    (
        "Golden",
        How::Color(|c| {
            split(
                curve(colour(tint(c, [1.08, 1.0, 0.84]), 1.12), 0.12),
                [0.02, 0.0, -0.02],
                [0.05, 0.02, -0.06],
            )
        }),
    ),
    (
        "Cool",
        How::Color(|c| curve(colour(tint(c, [0.92, 1.0, 1.1]), 0.95), 0.15)),
    ),
    (
        "Cinema",
        How::Color(|c| {
            split(
                curve(colour(c, 0.92), 0.3),
                [-0.045, 0.012, 0.05],
                [0.07, 0.015, -0.06],
            )
        }),
    ),
    (
        "Film",
        How::Color(|c| {
            lift(
                split(
                    curve(colour(c, 0.9), 0.15),
                    [0.0, 0.02, 0.03],
                    [0.04, 0.02, -0.03],
                ),
                0.055,
                0.97,
            )
        }),
    ),
    ("Fade", How::Color(|c| lift(colour(c, 0.72), 0.12, 0.94))),
    (
        "Vintage",
        How::Color(|c| {
            lift(
                split(
                    colour(tint(c, [1.06, 0.99, 0.86]), 0.72),
                    [0.03, 0.0, 0.03],
                    [0.04, 0.03, -0.09],
                ),
                0.08,
                0.95,
            )
        }),
    ),
    (
        "Rose",
        How::Color(|c| {
            lift(
                split(
                    colour(tint(c, [1.07, 0.97, 1.02]), 0.95),
                    [0.04, -0.01, 0.03],
                    [0.03, 0.0, 0.01],
                ),
                0.03,
                0.99,
            )
        }),
    ),
    (
        "Forest",
        How::Color(|c| {
            let [r, g, b] = curve(c, 0.18);
            // Yellow greens turn into deep greens.
            let green = (g - r.max(b)).max(0.0);
            [r - green * 0.55, g - green * 0.12, b + green * 0.28]
        }),
    ),
    (
        "Dusk",
        How::Color(|c| {
            split(
                curve(tint(c, [0.98, 0.9, 1.06]), 0.2),
                [0.03, -0.03, 0.09],
                [0.08, 0.01, -0.02],
            )
        }),
    ),
    ("Mono", How::Color(|c| [curve([grey(c); 3], 0.15)[0]; 3])),
    (
        "Noir",
        How::Color(|c| {
            let g = c[0] * 0.5 + c[1] * 0.42 + c[2] * 0.08;
            [curve(curve([g; 3], 0.8), 0.35)[0] * 0.98; 3]
        }),
    ),
    (
        "Silver",
        How::Color(|c| {
            let g = grey(c);
            lift(
                split([g; 3], [-0.01, 0.0, 0.02], [0.01, 0.005, 0.0]),
                0.09,
                0.97,
            )
        }),
    ),
    (
        "Sepia",
        How::Color(|c| {
            let g = curve([grey(c); 3], 0.1)[0];
            [g * 1.07 + 0.03, g * 0.93 + 0.01, g * 0.73]
        }),
    ),
    ("Painting", How::Art(painting)),
    ("Comic", How::Art(comic)),
    ("Pencil", How::Art(pencil)),
    ("Pixels", How::Art(blocks)),
];

pub fn names() -> impl ExactSizeIterator<Item = &'static str> {
    LIST.iter().map(|f| f.0)
}

fn grey(c: Rgb) -> f32 {
    c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
}

fn colour(c: Rgb, s: f32) -> Rgb {
    let g = grey(c);
    c.map(|v| g + (v - g) * s)
}

fn tint(c: Rgb, t: Rgb) -> Rgb {
    std::array::from_fn(|k| c[k] * t[k])
}

/// More contrast in the middle, soft at both ends.
fn curve(c: Rgb, t: f32) -> Rgb {
    c.map(|v| {
        let v = v.clamp(0.0, 1.0);
        v + (v * v * (3.0 - 2.0 * v) - v) * t
    })
}

/// Different colours for dark and bright places.
fn split(c: Rgb, dark: Rgb, bright: Rgb) -> Rgb {
    let g = grey(c).clamp(0.0, 1.0);
    std::array::from_fn(|k| c[k] + dark[k] * (1.0 - g) * (1.0 - g) + bright[k] * g * g)
}

/// Black becomes dark grey and white becomes light grey.
fn lift(c: Rgb, black: f32, white: f32) -> Rgb {
    c.map(|v| black + v * (white - black))
}

const N: usize = 33;

pub struct Filter {
    table: Vec<Rgb>,
}

impl Filter {
    pub fn table(i: usize) -> Option<&'static Filter> {
        static TABLES: OnceLock<Vec<OnceLock<Filter>>> = OnceLock::new();
        let How::Color(f) = &LIST.get(i)?.1 else {
            return None;
        };
        if i == 0 {
            return None;
        }
        let all = TABLES.get_or_init(|| LIST.iter().map(|_| OnceLock::new()).collect());
        Some(all[i].get_or_init(|| {
            let v = |i: usize| i as f32 / (N - 1) as f32;
            Filter {
                table: (0..N * N * N)
                    .map(|i| f([v(i % N), v(i / N % N), v(i / N / N)]).map(|v| v.clamp(0.0, 1.0)))
                    .collect(),
            }
        }))
    }

    pub fn art(i: usize) -> Option<Art> {
        match LIST.get(i)?.1 {
            How::Art(f) => Some(f),
            How::Color(_) => None,
        }
    }

    pub fn apply(&self, c: Rgb, strength: f32) -> Rgb {
        let p = c.map(|v| v.clamp(0.0, 1.0) * (N - 1) as f32);
        let i = p.map(|v| (v as usize).min(N - 2));
        let f: Rgb = std::array::from_fn(|k| p[k] - i[k] as f32);
        let base = i[0] + (i[1] + i[2] * N) * N;
        let mut out = [0.0; 3];
        for corner in 0..8 {
            let on = [corner & 1, corner >> 1 & 1, corner >> 2];
            let w: f32 = (0..3)
                .map(|k| if on[k] == 1 { f[k] } else { 1.0 - f[k] })
                .product();
            let t = &self.table[base + on[0] + (on[1] + on[2] * N) * N];
            for k in 0..3 {
                out[k] += t[k] * w;
            }
        }
        std::array::from_fn(|k| c[k] + (out[k] - c[k]) * strength)
    }
}

// ---- art -------------------------------------------------------------------

/// Brush strokes do not get finer with more pixels, so large photos are painted smaller.
fn at_size(p: &Pixels, max: u32, f: impl Fn(&Pixels) -> Pixels) -> Pixels {
    let s = max as f32 / p.w.max(p.h) as f32;
    if s >= 1.0 {
        return f(p);
    }
    let small = resized(
        p,
        ((p.w as f32 * s) as u32).max(1),
        ((p.h as f32 * s) as u32).max(1),
    );
    small
        .map(|q| f(&q))
        .and_then(|q| resized(&q, p.w, p.h))
        .unwrap_or_else(|| p.clone())
}

fn painting(p: &Pixels) -> Pixels {
    at_size(p, 1800, |p| {
        let r = (p.w.max(p.h) as f32 / 260.0).max(2.0) as usize;
        let q = strokes(&strokes(p, r), (r / 2).max(1));
        by_pixel(&q, |c| curve(colour(c, 1.22), 0.15))
    })
}

fn by_pixel(p: &Pixels, f: impl Fn(Rgb) -> Rgb + Sync) -> Pixels {
    let mut q = p.clone();
    q.data.par_chunks_exact_mut(4).for_each(|c| {
        let v = f([c[0], c[1], c[2]].map(|v| f32::from(v) / 255.0));
        for k in 0..3 {
            c[k] = (v[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    });
    q
}

/// Every point takes the average of the calmest of four squares around it (Kuwahara).
/// Edges stay sharp and everything between them turns into strokes.
fn strokes(p: &Pixels, r: usize) -> Pixels {
    let (w, h) = (p.w as usize, p.h as usize);
    // Running sums of the three colours and of the squared brightness.
    let mut sums = vec![[0f64; 4]; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = [0f64; 4];
        for x in 0..w {
            let c = &p.data[(y * w + x) * 4..][..3];
            let g = grey([c[0], c[1], c[2]].map(f32::from));
            for (k, v) in [f32::from(c[0]), f32::from(c[1]), f32::from(c[2]), g * g]
                .into_iter()
                .enumerate()
            {
                row[k] += f64::from(v);
                sums[(y + 1) * (w + 1) + x + 1][k] = sums[y * (w + 1) + x + 1][k] + row[k];
            }
        }
    }
    let mut out = p.clone();
    out.data
        .par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, o) in row.chunks_exact_mut(4).enumerate() {
                let mut best = (f64::MAX, [0.0; 3]);
                for q in 0..4 {
                    let x0 = if q & 1 == 0 { x.saturating_sub(r) } else { x };
                    let y0 = if q & 2 == 0 { y.saturating_sub(r) } else { y };
                    let (x1, y1) = (
                        (x0 + r + 1).min(w).min(if q & 1 == 0 { x + 1 } else { w }),
                        (y0 + r + 1).min(h).min(if q & 2 == 0 { y + 1 } else { h }),
                    );
                    let n = ((x1 - x0) * (y1 - y0)) as f64;
                    let at = |x: usize, y: usize| &sums[y * (w + 1) + x];
                    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
                    let m: [f64; 4] = std::array::from_fn(|k| (d[k] - b[k] - c[k] + a[k]) / n);
                    let g = m[0] * 0.299 + m[1] * 0.587 + m[2] * 0.114;
                    let noise = m[3] - g * g;
                    if noise < best.0 {
                        best = (noise, [m[0], m[1], m[2]]);
                    }
                }
                for (o, v) in o.iter_mut().zip(best.1) {
                    *o = (v + 0.5) as u8;
                }
            }
        });
    out
}

fn comic(p: &Pixels) -> Pixels {
    at_size(p, 2000, |p| {
        let size = p.w.max(p.h) as f32;
        let flat = strokes(p, (size / 330.0).max(1.0) as usize);
        let (fine, wide) = (blur(p, size / 1100.0), blur(p, size / 420.0));
        let mut q = by_pixel(&flat, |c| {
            let g = grey(c).max(0.01);
            let steps = (g * 5.0).floor() + ((g * 5.0).fract() * 8.0 - 3.5).clamp(0.0, 1.0);
            let c = colour(c, 1.45);
            c.map(|v| v * (steps / 5.0 / g * 0.65 + 0.35))
        });
        q.data
            .par_chunks_exact_mut(4)
            .zip(
                fine.data
                    .par_chunks_exact(4)
                    .zip(wide.data.par_chunks_exact(4)),
            )
            .for_each(|(c, (a, b))| {
                let l = |c: &[u8]| grey([c[0], c[1], c[2]].map(f32::from));
                let ink = ((l(b) - l(a) - 5.0) / 9.0).clamp(0.0, 1.0);
                for c in c.iter_mut().take(3) {
                    *c = (f32::from(*c) * (1.0 - ink * 0.9)) as u8;
                }
            });
        q
    })
}

fn pencil(p: &Pixels) -> Pixels {
    at_size(p, 2400, |p| {
        let g = by_pixel(p, |c| [grey(c); 3]);
        let soft = blur(&g, p.w.max(p.h) as f32 / 200.0);
        let mut q = g;
        let w = q.w as usize;
        q.data
            .par_chunks_exact_mut(4)
            .zip(soft.data.par_chunks_exact(4))
            .enumerate()
            .for_each(|(i, (c, s))| {
                let v = f32::from(c[0]) / f32::from(s[0].max(1));
                // A little grain, always the same for the same place.
                let n = (((i % w) * 7919 + i / w * 104_729) ^ i.wrapping_mul(31)) % 97;
                let paper = 0.985 + n as f32 / 97.0 * 0.03;
                let dark = 1.0 - (1.0 - f32::from(s[0]) / 255.0).powi(2) * 0.35;
                let v = (v.min(1.0).powf(2.6) * paper * dark).clamp(0.0, 1.0) * 250.0;
                (c[0], c[1], c[2]) = (v as u8, (v * 0.995) as u8, (v * 0.97) as u8);
            });
        q
    })
}

fn blocks(p: &Pixels) -> Pixels {
    let s = 112.0 / p.w.max(p.h) as f32;
    let (w, h) = (
        ((p.w as f32 * s).round() as u32).max(1),
        ((p.h as f32 * s).round() as u32).max(1),
    );
    let Some(small) = resized(p, w, h) else {
        return p.clone();
    };
    let small = by_pixel(&small, |c| {
        colour(c, 1.2).map(|v| (v * 11.0).round() / 11.0)
    });
    let mut q = p.clone();
    q.data
        .par_chunks_exact_mut(p.w as usize * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let sy = (y as u32 * h / p.h).min(h - 1);
            for (x, c) in row.chunks_exact_mut(4).enumerate() {
                let sx = (x as u32 * w / p.w).min(w - 1);
                c[..3].copy_from_slice(&small.data[((sy * w + sx) * 4) as usize..][..3]);
            }
        });
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_agree_with_their_looks() {
        for (i, (name, how)) in LIST.iter().enumerate().skip(1) {
            let How::Color(f) = how else {
                assert!(Filter::art(i).is_some() && Filter::table(i).is_none());
                continue;
            };
            let t = Filter::table(i).unwrap();
            for c in [
                [0.0, 0.0, 0.0],
                [1.0, 1.0, 1.0],
                [0.5, 0.25, 0.75],
                [0.31, 0.62, 0.2],
            ] {
                let (a, b) = (t.apply(c, 1.0), f(c).map(|v| v.clamp(0.0, 1.0)));
                assert!(
                    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02),
                    "{name} {c:?} {a:?} {b:?}"
                );
                assert_eq!(t.apply(c, 0.0), c);
            }
        }
        assert!(Filter::table(0).is_none() && Filter::table(999).is_none());
    }

    #[test]
    fn art_keeps_the_size_and_flat_colour() {
        let p = Pixels {
            w: 90,
            h: 41,
            data: [120, 120, 120, 200].repeat(90 * 41),
        };
        for i in (0..LIST.len()).filter(|i| Filter::art(*i).is_some()) {
            let q = Filter::art(i).unwrap()(&p);
            assert_eq!((q.w, q.h, q.data.len()), (90, 41, p.data.len()));
            assert_eq!(q.data[3], 200);
        }
        let q = strokes(&p, 4);
        assert!(q == p);
    }
}
