//! Taking things out of a photo. The hole is filled with small patches from its
//! surroundings, first coarsely and then finer and finer (after PatchMatch by Barnes
//! and others, 2009, and Wexler and others, 2007).

use rayon::prelude::*;

use crate::mask::Mask;
use crate::pixels::{Pixels, resized};

/// A repaired part of a photo.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub x: u32,
    pub y: u32,
    pub pixels: Pixels,
}

impl Patch {
    pub fn put(&self, p: &mut Pixels) {
        let line = self.pixels.w as usize * 4;
        for (i, row) in self.pixels.data.chunks_exact(line).enumerate() {
            let at = ((self.y as usize + i) * p.w as usize + self.x as usize) * 4;
            p.data[at..at + line].copy_from_slice(row);
        }
    }
}

/// Half the width of a patch.
const R: i32 = 3;
/// Finding patches happens at most at this size. Finer details are copied afterwards.
const MAX: f32 = 420.0;

struct Random(u32);
impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    fn within(&mut self, a: i32, b: i32) -> i32 {
        a + (self.next() % (b - a).max(1) as u32) as i32
    }
}

/// `mask` covers the whole photo and is 1 where something should disappear.
pub fn remove(p: &Pixels, mask: &Mask) -> Option<Patch> {
    // Where is the hole, in pixels of the photo?
    let (mw, mh) = (mask.w as usize, mask.h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (i, v) in mask.data.iter().enumerate() {
        if *v > 0.3 {
            let (x, y) = (i % mw, i / mw);
            (x0, y0) = (x0.min(x), y0.min(y));
            (x1, y1) = (x1.max(x + 1), y1.max(y + 1));
        }
    }
    if x0 >= x1 {
        return None;
    }
    let (sx, sy) = (p.w as f32 / mw as f32, p.h as f32 / mh as f32);
    let (hx0, hy0) = (x0 as f32 * sx, y0 as f32 * sy);
    let (hx1, hy1) = (x1 as f32 * sx, y1 as f32 * sy);
    // Look around it, about as far as it is large.
    let far = ((hx1 - hx0).max(hy1 - hy0) * 0.9).max(p.w.max(p.h) as f32 * 0.05);
    let (ax, ay) = ((hx0 - far).max(0.0) as u32, (hy0 - far).max(0.0) as u32);
    let (bx, by) = (
        ((hx1 + far) as u32 + 1).min(p.w),
        ((hy1 + far) as u32 + 1).min(p.h),
    );
    let (w, h) = (bx - ax, by - ay);
    let mut area = Pixels {
        w,
        h,
        data: (ay..by)
            .flat_map(|y| {
                let at = ((y * p.w + ax) * 4) as usize;
                &p.data[at..at + w as usize * 4]
            })
            .copied()
            .collect(),
    };
    let hole_at =
        |x: f32, y: f32| mask.at((ax as f32 + x) / p.w as f32, (ay as f32 + y) / p.h as f32);

    // From coarse to fine.
    let top = (MAX / w.max(h) as f32).min(1.0);
    let mut sizes = vec![top];
    let hole = (hx1 - hx0).max(hy1 - hy0);
    while hole * sizes[sizes.len() - 1] > 14.0 && w.min(h) as f32 * sizes[sizes.len() - 1] > 40.0 {
        sizes.push(sizes[sizes.len() - 1] * 0.55);
    }
    let mut before: Option<Level> = None;
    for s in sizes.iter().rev() {
        let (lw, lh) = (
            ((w as f32 * s).round() as u32).max(1),
            ((h as f32 * s).round() as u32).max(1),
        );
        let small = resized(&area, lw, lh)?;
        let hole = (0..lw * lh)
            .map(|i| {
                let x = ((i % lw) as f32 + 0.5) / lw as f32 * w as f32;
                let y = ((i / lw) as f32 + 0.5) / lh as f32 * h as f32;
                hole_at(x, y) > 0.3
            })
            .collect();
        let mut l = Level::new(small, hole)?;
        l.start(before.as_ref());
        l.solve(if before.is_none() { 10 } else { 4 });
        before = Some(l);
    }
    let l = before?;

    // Take the finest details from the photo itself, following the patches that were found.
    let (kx, ky) = (l.w as f32 / w as f32, l.h as f32 / h as f32);
    let source = area.clone();
    let wide = w as usize;
    area.data
        .par_chunks_exact_mut(wide * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, c) in row.chunks_exact_mut(4).enumerate() {
                // Soft at the edge of the hole.
                let m = hole_at(x as f32 + 0.5, y as f32 + 0.5);
                let m = ((m - 0.12) / 0.3).clamp(0.0, 1.0);
                if m == 0.0 {
                    continue;
                }
                let new = l.fine(&source, x as f32 + 0.5, y as f32 + 0.5, kx, ky);
                for k in 0..3 {
                    c[k] = (f32::from(c[k]) + (new[k] - f32::from(c[k])) * m + 0.5) as u8;
                }
            }
        });
    Some(Patch {
        x: ax,
        y: ay,
        pixels: area,
    })
}

struct Level {
    w: i32,
    h: i32,
    c: Vec<[f32; 3]>,
    hole: Vec<bool>,
    /// Patches around these points contain nothing of the hole.
    good: Vec<bool>,
    goods: Vec<u32>,
    /// Points whose patch touches the hole, in reading order.
    todo: Vec<u32>,
    best: Vec<(u32, f32)>,
}

impl Level {
    fn new(p: Pixels, hole: Vec<bool>) -> Option<Level> {
        let (w, h) = (p.w as i32, p.h as i32);
        let c = p
            .data
            .chunks_exact(4)
            .map(|c| [c[0], c[1], c[2]].map(f32::from))
            .collect();
        let near = |i: i32| {
            let (x, y) = (i % w, i / w);
            (y - R..=y + R).any(|y| {
                (x - R..=x + R)
                    .any(|x| x >= 0 && y >= 0 && x < w && y < h && hole[(y * w + x) as usize])
            })
        };
        let touch: Vec<bool> = (0..w * h).into_par_iter().map(near).collect();
        let inside = |i: i32| {
            let (x, y) = (i % w, i / w);
            x >= R && y >= R && x < w - R && y < h - R
        };
        let good: Vec<bool> = (0..w * h)
            .map(|i| !touch[i as usize] && inside(i))
            .collect();
        let goods: Vec<u32> = (0..good.len() as u32)
            .filter(|i| good[*i as usize])
            .collect();
        let todo = (0..touch.len() as u32)
            .filter(|i| touch[*i as usize])
            .collect();
        (!goods.is_empty()).then(|| Level {
            w,
            h,
            c,
            hole,
            best: vec![(u32::MAX, f32::MAX); good.len()],
            good,
            goods,
            todo,
        })
    }

    /// A first guess: from the coarser level, or colours flowing in from the edge.
    fn start(&mut self, before: Option<&Level>) {
        match before {
            Some(b) => {
                for &i in &self.todo {
                    let (x, y) = (i as i32 % self.w, i as i32 / self.w);
                    let bx = (x * b.w / self.w).min(b.w - 1);
                    let by = (y * b.h / self.h).min(b.h - 1);
                    let j = (by * b.w + bx) as usize;
                    if b.best[j].0 == u32::MAX {
                        continue;
                    }
                    let (sx, sy) = (b.best[j].0 as i32 % b.w, b.best[j].0 as i32 / b.w);
                    let tx = (x + (sx - bx) * self.w / b.w).clamp(R, self.w - R - 1);
                    let ty = (y + (sy - by) * self.h / b.h).clamp(R, self.h - R - 1);
                    let to = (ty * self.w + tx) as u32;
                    if self.good[to as usize] {
                        self.best[i as usize].0 = to;
                    }
                }
                self.vote();
            }
            None => {
                let mut known: Vec<bool> = self.hole.iter().map(|h| !h).collect();
                while known.iter().any(|k| !k) {
                    let mut new = Vec::new();
                    for i in 0..known.len() as i32 {
                        if known[i as usize] {
                            continue;
                        }
                        let (x, y) = (i % self.w, i / self.w);
                        let (mut sum, mut n) = ([0.0; 3], 0.0);
                        for (dx, dy) in [
                            (-1, 0),
                            (1, 0),
                            (0, -1),
                            (0, 1),
                            (-1, -1),
                            (1, 1),
                            (1, -1),
                            (-1, 1),
                        ] {
                            let (a, b) = (x + dx, y + dy);
                            if a >= 0 && b >= 0 && a < self.w && b < self.h {
                                let j = (b * self.w + a) as usize;
                                if known[j] {
                                    (0..3).for_each(|k| sum[k] += self.c[j][k]);
                                    n += 1.0;
                                }
                            }
                        }
                        if n > 0.0 {
                            new.push((i as usize, sum.map(|s| s / n)));
                        }
                    }
                    if new.is_empty() {
                        break;
                    }
                    for (i, c) in new {
                        (self.c[i], known[i]) = (c, true);
                    }
                }
            }
        }
    }

    fn solve(&mut self, rounds: usize) {
        let mut r = Random(0x9e37_79b9);
        for i in 0..self.todo.len() {
            let t = self.todo[i] as usize;
            if self.best[t].0 == u32::MAX {
                self.best[t].0 = self.goods[r.next() as usize % self.goods.len()];
            }
        }
        for round in 0..rounds {
            self.search(round as u32);
            self.vote();
        }
    }

    /// How different two patches are. Stops early when it is worse than `limit`.
    fn compare(&self, at: i32, from: i32, limit: f32) -> f32 {
        let (x, y) = (at % self.w, at / self.w);
        let mut sum = 0.0;
        for dy in -R..=R {
            let yy = y + dy;
            if yy < 0 || yy >= self.h {
                continue;
            }
            for dx in -R..=R {
                let xx = x + dx;
                if xx < 0 || xx >= self.w {
                    continue;
                }
                let i = (yy * self.w + xx) as usize;
                let (a, b) = (&self.c[i], &self.c[(from + dy * self.w + dx) as usize]);
                let d: f32 = (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum();
                // What is really there counts more than what was only guessed.
                sum += if self.hole[i] { d } else { d * 2.5 };
            }
            if sum > limit {
                return f32::MAX;
            }
        }
        sum
    }

    fn search(&mut self, round: u32) {
        // Bands are searched at the same time; each reads the state from before.
        let old = self.best.clone();
        let size = self
            .todo
            .len()
            .div_ceil(rayon::current_num_threads())
            .max(64);
        let this = &*self;
        let new: Vec<Vec<(u32, (u32, f32))>> = this
            .todo
            .par_chunks(size)
            .enumerate()
            .map(|(band, todo)| {
                let mut r = Random(1 + round * 7919 + band as u32 * 104_729);
                let mut mine: std::collections::HashMap<u32, (u32, f32)> = todo
                    .iter()
                    .map(|i| {
                        let b = old[*i as usize].0;
                        (*i, (b, this.compare(*i as i32, b as i32, f32::MAX)))
                    })
                    .collect();
                for turn in 0..2 {
                    let step = if turn == 0 { 1 } else { -1 };
                    let mut order: Vec<u32> = todo.to_vec();
                    if turn == 1 {
                        order.reverse();
                    }
                    for i in order {
                        let i = i as i32;
                        let mut b = mine[&(i as u32)];
                        // What works for a neighbour often works here too.
                        for d in [step, step * this.w] {
                            let n = i - d;
                            if n < 0 || n >= old.len() as i32 {
                                continue;
                            }
                            let nb = mine.get(&(n as u32)).map_or(old[n as usize].0, |b| b.0);
                            if nb == u32::MAX {
                                continue;
                            }
                            let to = nb as i32 + d;
                            if to >= 0 && to < old.len() as i32 && this.good[to as usize] {
                                let v = this.compare(i, to, b.1);
                                if v < b.1 {
                                    b = (to as u32, v);
                                }
                            }
                        }
                        // And look around the best one, closer and closer.
                        let mut reach = this.w.max(this.h);
                        while reach > 1 {
                            let (x, y) = (b.0 as i32 % this.w, b.0 as i32 / this.w);
                            let tx = r.within((x - reach).max(R), (x + reach).min(this.w - R));
                            let ty = r.within((y - reach).max(R), (y + reach).min(this.h - R));
                            let to = ty * this.w + tx;
                            if this.good[to as usize] {
                                let v = this.compare(i, to, b.1);
                                if v < b.1 {
                                    b = (to as u32, v);
                                }
                            }
                            reach /= 2;
                        }
                        mine.insert(i as u32, b);
                    }
                }
                mine.into_iter().collect()
            })
            .collect();
        for (i, b) in new.into_iter().flatten() {
            self.best[i as usize] = b;
        }
    }

    /// Every patch that covers a point has a say in its colour.
    fn vote(&mut self) {
        let this = &*self;
        let new: Vec<(usize, [f32; 3])> = this
            .todo
            .par_iter()
            .filter(|i| this.hole[**i as usize])
            .filter_map(|&i| {
                let (x, y) = (i as i32 % this.w, i as i32 / this.w);
                let (mut sum, mut n) = ([0.0; 3], 0.0);
                for dy in -R..=R {
                    for dx in -R..=R {
                        let (a, b) = (x + dx, y + dy);
                        if a < 0 || b < 0 || a >= this.w || b >= this.h {
                            continue;
                        }
                        let (to, d) = this.best[(b * this.w + a) as usize];
                        if to == u32::MAX {
                            continue;
                        }
                        let c = this.c[(to as i32 - dy * this.w - dx) as usize];
                        let d = if d == f32::MAX { 0.0 } else { d };
                        let v = (-d / 9000.0).exp() + 1e-6;
                        (0..3).for_each(|k| sum[k] += c[k] * v);
                        n += v;
                    }
                }
                (n > 0.0).then(|| (i as usize, sum.map(|s| s / n)))
            })
            .collect();
        for (i, c) in new {
            self.c[i] = c;
        }
    }

    /// Colour at full size: the four closest patches, moved to where they belong.
    fn fine(&self, p: &Pixels, x: f32, y: f32, kx: f32, ky: f32) -> [f32; 3] {
        let (lx, ly) = (x * kx - 0.5, y * ky - 0.5);
        let (mut sum, mut n) = ([0.0; 3], 1e-6);
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (a, b) = (lx.floor() as i32 + dx, ly.floor() as i32 + dy);
            if a < 0 || b < 0 || a >= self.w || b >= self.h {
                continue;
            }
            let i = b * self.w + a;
            let to = self.best[i as usize].0;
            let v = (1.0 - (lx - a as f32).abs()) * (1.0 - (ly - b as f32).abs()) + 1e-4;
            let c = if to == u32::MAX {
                self.c[i as usize]
            } else {
                let (sx, sy) = (to as i32 % self.w - a, to as i32 / self.w - b);
                let fx = x + sx as f32 / kx - 0.5;
                let fy = y + sy as f32 / ky - 0.5;
                let near = crate::pixels::sample(p, fx, fy);
                // The solved colour at this point corrects small differences in brightness.
                let was = self.c[(to as i32) as usize];
                let is = self.c[i as usize];
                std::array::from_fn(|k| near[k] + (is[k] - was[k]) * 0.7)
            };
            (0..3).for_each(|k| sum[k] += c[k] * v);
            n += v;
        }
        sum.map(|s| (s / n).clamp(0.0, 255.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spot_on_stripes_disappears() {
        let (w, h) = (320u32, 240u32);
        let stripe = |x: u32| if x / 10 % 2 == 0 { 200u8 } else { 90 };
        let mut p = Pixels {
            w,
            h,
            data: (0..w * h)
                .flat_map(|i| [stripe(i % w), 120, 60, 255])
                .collect(),
        };
        let clean = p.clone();
        let mut m = Mask::new(w, h, 0.0);
        for i in 0..w * h {
            let (x, y) = ((i % w) as f32 - 160.0, (i / w) as f32 - 120.0);
            if x.hypot(y) < 18.0 {
                p.data[i as usize * 4..][..3].copy_from_slice(&[0, 0, 255]);
            }
            if x.hypot(y) < 24.0 {
                m.data[i as usize] = 1.0;
            }
        }
        remove(&p, &m).unwrap().put(&mut p);
        let wrong = p
            .data
            .chunks(4)
            .zip(clean.data.chunks(4))
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 40))
            .count();
        assert!(wrong < 150, "{wrong} of 1800 points are wrong");
        assert!(remove(&p, &Mask::new(w, h, 0.0)).is_none());
        // Nothing left to copy from.
        assert!(remove(&p, &Mask::new(w, h, 1.0)).is_none());
    }
}
