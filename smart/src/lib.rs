//! Finding the subject of a photo, faces and people, and enlarging photos.
//! Small neural networks that are part of the program do this, on this computer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};

use rustyphotos_engine::mask::{Mask, guide};
use rustyphotos_engine::pixels::{Pixels, resized, sample};

fn model(cell: &'static OnceLock<Model>, data: &'static [u8]) -> &'static Model {
    cell.get_or_init(|| Model::load_static_slice(data).expect("the model is part of the program"))
}

/// Where the subject of the photo is.
pub fn subject(p: &Pixels) -> Result<Mask, String> {
    static MODEL: OnceLock<Model> = OnceLock::new();
    const N: usize = 320;
    let m = model(&MODEL, include_bytes!("../models/subject.onnx"));
    let small = resized(p, N as u32, N as u32).ok_or("the photo is empty")?;
    let top = small
        .data
        .chunks_exact(4)
        .flat_map(|c| &c[..3])
        .copied()
        .max()
        .unwrap_or(255)
        .max(1);
    let mut x = NdTensor::<f32, 4>::zeros([1, 3, N, N]);
    for (i, c) in small.data.chunks_exact(4).enumerate() {
        for (k, (mean, dev)) in [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)]
            .into_iter()
            .enumerate()
        {
            x[[0, k, i / N, i % N]] = (f32::from(c[k]) / f32::from(top) - mean) / dev;
        }
    }
    let out = m.output_ids()[0];
    let [y] = m
        .run_n(vec![(m.input_ids()[0], x.view().into())], [out], None)
        .map_err(|e| e.to_string())?;
    let y: Tensor<f32> = y.try_into().map_err(|_| "unexpected answer")?;
    let y = y.to_vec();
    let (lo, hi) = y
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let rough = Mask {
        w: N as u32,
        h: N as u32,
        data: y.iter().map(|v| (v - lo) / (hi - lo).max(1e-6)).collect(),
    };
    Ok(follow_edges(p, &rough))
}

/// The network answers coarsely. This moves its outline to the real edges in the photo
/// (a guided filter: inside every small window the mask is a straight function of brightness).
fn follow_edges(p: &Pixels, rough: &Mask) -> Mask {
    let s = (1024.0 / p.w.max(p.h) as f32).min(1.0);
    let (w, h) = (
        ((p.w as f32 * s) as u32).max(1),
        ((p.h as f32 * s) as u32).max(1),
    );
    let Some(small) = resized(p, w, h) else {
        return rough.clone();
    };
    let light: Vec<f32> = small
        .data
        .chunks_exact(4)
        .map(|c| (f32::from(c[0]) * 0.3 + f32::from(c[1]) * 0.59 + f32::from(c[2]) * 0.11) / 255.0)
        .collect();
    let mask: Vec<f32> = (0..w * h)
        .map(|i| {
            rough.at(
                ((i % w) as f32 + 0.5) / w as f32,
                ((i / w) as f32 + 0.5) / h as f32,
            )
        })
        .collect();
    let (w, h) = (w as usize, h as usize);
    let r = (w.max(h) / 110).max(2);
    let (a, b) = guide(&light, &mask, w, h, r, 1e-4);
    let data = light
        .iter()
        .zip(a.iter().zip(&b))
        .map(|(i, (a, b))| {
            // Steeper than linear: no grey veil over the background.
            let v = ((a * i + b - 0.5) * 1.7 + 0.5).clamp(0.0, 1.0);
            v * v * (3.0 - 2.0 * v)
        })
        .collect();
    Mask {
        w: w as u32,
        h: h as u32,
        data,
    }
}

/// Twice, three or four times as many pixels in both directions, with sharp edges.
/// None if stopped. `progress` gets values from 0 to 1.
pub fn enlarge(
    p: &Pixels,
    factor: f32,
    stop: &AtomicBool,
    progress: impl Fn(f32),
) -> Result<Option<Pixels>, String> {
    static MODEL: OnceLock<Model> = OnceLock::new();
    // Pieces with some surroundings, so that no seams are visible.
    const PIECE: u32 = 192;
    const EDGE: u32 = 12;
    let m = model(&MODEL, include_bytes!("../models/enlarge.onnx"));
    let (w, h) = (
        (p.w as f32 * factor).round() as u32,
        (p.h as f32 * factor).round() as u32,
    );
    let mut out = Pixels {
        w,
        h,
        data: Vec::new(),
    };
    // Transparency is enlarged in the ordinary way.
    let plain = resized(p, w, h).ok_or("the photo is empty")?;
    out.data = plain.data;
    let (nx, ny) = (p.w.div_ceil(PIECE), p.h.div_ceil(PIECE));
    for i in 0..nx * ny {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        progress(i as f32 / (nx * ny) as f32);
        let (x0, y0) = (i % nx * PIECE, i / nx * PIECE);
        let (x1, y1) = ((x0 + PIECE).min(p.w), (y0 + PIECE).min(p.h));
        let (a, b) = (x0.saturating_sub(EDGE), y0.saturating_sub(EDGE));
        let (c, d) = ((x1 + EDGE).min(p.w), (y1 + EDGE).min(p.h));
        let (pw, ph) = ((c - a) as usize, (d - b) as usize);
        let mut x = NdTensor::<f32, 4>::zeros([1, 3, ph, pw]);
        for v in 0..ph {
            let row = ((b as usize + v) * p.w as usize + a as usize) * 4;
            for u in 0..pw {
                for k in 0..3 {
                    x[[0, k, v, u]] = f32::from(p.data[row + u * 4 + k]) / 255.0;
                }
            }
        }
        let y = m
            .run_one(x.view().into(), None)
            .map_err(|e| e.to_string())?;
        let y: NdTensor<f32, 4> = y.try_into().map_err(|_| "unexpected answer")?;
        let four = Pixels {
            w: pw as u32 * 4,
            h: ph as u32 * 4,
            data: (0..pw * ph * 16)
                .flat_map(|i| {
                    let (u, v) = (i % (pw * 4), i / (pw * 4));
                    let c = |k: usize| (y[[0, k, v, u]].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    [c(0), c(1), c(2), 255]
                })
                .collect(),
        };
        // From four times down to the wanted size.
        let f = |v: u32| (v as f32 * factor).round() as u32;
        let (tw, th) = (f(c - a).max(1), f(d - b).max(1));
        let piece = if (tw, th) == (four.w, four.h) {
            four
        } else {
            resized(&four, tw, th).ok_or("the photo is empty")?
        };
        for v in f(y0)..f(y1).min(h) {
            for u in f(x0)..f(x1).min(w) {
                let (pu, pv) = ((u - f(a)).min(tw - 1), (v - f(b)).min(th - 1));
                let from = ((pv * tw + pu) * 4) as usize;
                let to = ((v * w + u) * 4) as usize;
                out.data[to..to + 3].copy_from_slice(&piece.data[from..from + 3]);
            }
        }
    }
    Ok(Some(out))
}

/// A face, with places given from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Numbers that are similar for photos of the same person.
    pub who: Vec<f32>,
}

fn quiet() -> Option<RunOptions> {
    // Looking for people happens in the background and must not slow anything down.
    static POOL: OnceLock<Arc<ThreadPool>> = OnceLock::new();
    let pool = POOL.get_or_init(|| Arc::new(ThreadPool::with_num_threads(1)));
    Some(RunOptions::default().with_thread_pool(Some(pool.clone())))
}

/// Faces large enough to recognise.
pub fn faces(p: &Pixels) -> Result<Vec<Face>, String> {
    static FIND: OnceLock<Model> = OnceLock::new();
    static NAME: OnceLock<Model> = OnceLock::new();
    const N: usize = 384;
    let find = model(&FIND, include_bytes!("../models/face.onnx"));
    let s = (N as f32 / p.w as f32).min(N as f32 / p.h as f32);
    let (w, h) = (
        ((p.w as f32 * s) as u32).clamp(1, N as u32),
        ((p.h as f32 * s) as u32).clamp(1, N as u32),
    );
    let small = resized(p, w, h).ok_or("the photo is empty")?;
    let mut x = NdTensor::<f32, 4>::zeros([1, 3, N, N]);
    for (i, c) in small.data.chunks_exact(4).enumerate() {
        let (v, u) = (i / w as usize, i % w as usize);
        // This network was trained with blue first.
        for k in 0..3 {
            x[[0, k, v, u]] = f32::from(c[2 - k]);
        }
    }
    let ids: Vec<_> = [
        "cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16", "bbox_32",
        "kps_8", "kps_16", "kps_32",
    ]
    .iter()
    .map(|n| find.node_id(n))
    .collect::<Result<_, _>>()
    .map_err(|e| e.to_string())?;
    let out = find
        .run(vec![(find.input_ids()[0], x.view().into())], &ids, quiet())
        .map_err(|e| e.to_string())?;
    let mut parts = Vec::new();
    for v in out {
        let t: Tensor<f32> = v.try_into().map_err(|_| "unexpected answer")?;
        parts.push(t.to_vec());
    }
    struct Found {
        score: f32,
        at: [f32; 4],
        marks: [[f32; 2]; 5],
    }
    let mut found = Vec::new();
    for (k, step) in [8usize, 16, 32].into_iter().enumerate() {
        let across = N / step;
        for i in 0..across * across {
            let score = (parts[k][i].clamp(0.0, 1.0) * parts[k + 3][i].clamp(0.0, 1.0)).sqrt();
            if score < 0.75 {
                continue;
            }
            let (c, r) = ((i % across) as f32, (i / across) as f32);
            let (b, m, step) = (&parts[k + 6][i * 4..], &parts[k + 9][i * 10..], step as f32);
            let (cx, cy) = ((c + b[0]) * step, (r + b[1]) * step);
            let (fw, fh) = (b[2].exp() * step, b[3].exp() * step);
            found.push(Found {
                score,
                at: [cx - fw / 2.0, cy - fh / 2.0, fw, fh],
                marks: std::array::from_fn(|j| [(m[j * 2] + c) * step, (m[j * 2 + 1] + r) * step]),
            });
        }
    }
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut best: Vec<Found> = Vec::new();
    for f in found {
        let same = |g: &Found| {
            let side = |k: usize| {
                ((f.at[k] + f.at[k + 2]).min(g.at[k] + g.at[k + 2]) - f.at[k].max(g.at[k])).max(0.0)
            };
            let both = side(0) * side(1);
            both / (f.at[2] * f.at[3] + g.at[2] * g.at[3] - both) > 0.3
        };
        // Tiny faces in the background cannot be told apart.
        if f.at[2].min(f.at[3]) / s >= 36.0 && !best.iter().any(same) {
            best.push(f);
        }
    }
    let name = model(&NAME, include_bytes!("../models/person.onnx"));
    let mut out = Vec::new();
    for f in best.iter().take(24) {
        let marks = f.marks.map(|m| [m[0] / s, m[1] / s]);
        let x = straight_face(p, &marks);
        let y = name
            .run_one(x.view().into(), quiet())
            .map_err(|e| e.to_string())?;
        let y: Tensor<f32> = y.try_into().map_err(|_| "unexpected answer")?;
        let y = y.to_vec();
        let len = y.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        out.push(Face {
            x: f.at[0] / w as f32,
            y: f.at[1] / h as f32,
            w: f.at[2] / w as f32,
            h: f.at[3] / h as f32,
            who: y.iter().map(|v| v / len).collect(),
        });
    }
    Ok(out)
}

/// Turn and scale a face, so that eyes, nose and mouth are where the network expects them.
fn straight_face(p: &Pixels, marks: &[[f32; 2]; 5]) -> NdTensor<f32, 4> {
    const N: usize = 112;
    const GOAL: [[f32; 2]; 5] = [
        [38.2946, 51.6963],
        [73.5318, 51.5014],
        [56.0252, 71.7366],
        [41.5493, 92.3655],
        [70.7299, 92.2041],
    ];
    let mean = |m: &[[f32; 2]; 5]| [0, 1].map(|k| m.iter().map(|p| p[k]).sum::<f32>() / 5.0);
    let (from, to) = (mean(&GOAL), mean(marks));
    // The best turn and scale that takes GOAL to the marks.
    let (mut a, mut b, mut n) = (0.0, 0.0, 0.0);
    for (g, m) in GOAL.iter().zip(marks) {
        let (gx, gy) = (g[0] - from[0], g[1] - from[1]);
        let (mx, my) = (m[0] - to[0], m[1] - to[1]);
        a += gx * mx + gy * my;
        b += gx * my - gy * mx;
        n += gx * gx + gy * gy;
    }
    let (a, b) = (a / n, b / n);
    let mut out = NdTensor::<f32, 4>::zeros([1, 3, N, N]);
    let scale = a.hypot(b);
    let tries = (scale.ceil() as usize).clamp(1, 4);
    for y in 0..N {
        for x in 0..N {
            let mut sum = [0.0; 3];
            for t in 0..tries * tries {
                let part = |t: usize| (t as f32 + 0.5) / tries as f32 - 0.5;
                let gx = x as f32 + part(t % tries) - from[0];
                let gy = y as f32 + part(t / tries) - from[1];
                let c = sample(p, to[0] + a * gx - b * gy, to[1] + b * gx + a * gy);
                sum.iter_mut().zip(c).for_each(|(s, c)| *s += c);
            }
            for (k, s) in sum.iter().enumerate() {
                out[[0, k, y, x]] = s / (tries * tries) as f32;
            }
        }
    }
    out
}

/// How much two faces look like the same person. The authors of the network
/// found that above 0.363 they usually are.
pub fn alike(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_is_found_and_background_is_not() {
        // A bright ball on a dark ground.
        let (w, h) = (300, 200);
        let data = (0..w * h)
            .flat_map(|i| {
                let (x, y) = ((i % w) as f32 - 150.0, (i / w) as f32 - 100.0);
                let v = if x.hypot(y) < 60.0 { 230 } else { 30 };
                [v, v / 2, 20, 255]
            })
            .collect();
        let m = subject(&Pixels { w, h, data }).unwrap();
        assert!(m.at(0.5, 0.5) > 0.8, "center {}", m.at(0.5, 0.5));
        assert!(m.at(0.05, 0.05) < 0.1 && m.at(0.95, 0.9) < 0.1);
    }

    #[test]
    fn enlarging_keeps_shape_and_colour() {
        let (w, h) = (210, 60);
        let data = (0..w * h)
            .flat_map(|i| {
                if i % w < 100 {
                    [200, 40, 40, 255]
                } else {
                    [40, 40, 200, 255]
                }
            })
            .collect();
        let p = Pixels { w, h, data };
        let e = enlarge(&p, 2.0, &AtomicBool::new(false), |_| {})
            .unwrap()
            .unwrap();
        assert_eq!((e.w, e.h, e.data.len()), (420, 120, 420 * 120 * 4));
        let at = |x: usize, y: usize| &e.data[(y * 420 + x) * 4..][..3];
        assert!(at(60, 60)[0] > 170 && at(60, 60)[2] < 80);
        // Also behind the seam between two pieces.
        assert!(at(400, 60)[2] > 170 && at(400, 60)[0] < 80);
        let stop = AtomicBool::new(true);
        assert!(enlarge(&p, 2.0, &stop, |_| {}).unwrap().is_none());
    }
}
