//! Shows one photo large. A sharp screen-sized version is loaded first;
//! the full-resolution version only when zooming in.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, Mesh, Pos2, Rect, TextureHandle, Vec2,
    emath::Rot2,
    epaint::{RectShape, Vertex},
    pos2, vec2,
};

use rustyphotos::decode::{self, Pixels};
use rustyphotos::video;

use crate::theme::mix_rect;

/// How long a photo takes to grow out of its place in the gallery, and back.
pub const HERO: f32 = 0.34;
/// Moving to the next photo, by hand and in a slideshow.
pub const STEP: f32 = 0.24;
pub const SLOW_STEP: f32 = 1.1;

pub struct Viewer {
    /// Position in the current layout.
    pub pos: usize,
    /// 1.0 means the whole photo fits the window.
    pub zoom: f32,
    pub pan: Vec2,
    /// Quarter turns clockwise. Only changes the view, never the file.
    pub spin: i32,
    pub slideshow: Option<Instant>,
    pub last_move: Instant,

    pub born: Instant,
    /// Where the photo was in the gallery when it was clicked.
    pub from: Option<Pose>,
    /// What is on screen right now, on its way to where it should be.
    pub drawn: Option<Pose>,
    pub last_draw: Instant,
    pub shown_at: Instant,
    /// The photo that is leaving, and the direction of travel.
    pub before: Option<(TextureHandle, Pose)>,
    pub way: f32,
    pub glow: Option<(u128, TextureHandle, Instant)>,
    pub old_glow: Option<TextureHandle>,
    /// Position of the filmstrip, following `pos` smoothly.
    pub strip: f32,
    pub on_controls: bool,
}

impl Viewer {
    pub fn new(pos: usize) -> Viewer {
        let now = Instant::now();
        Viewer {
            pos,
            zoom: 1.0,
            pan: Vec2::ZERO,
            spin: 0,
            slideshow: None,
            last_move: now,
            born: now,
            from: None,
            drawn: None,
            last_draw: now,
            shown_at: now,
            before: None,
            way: 0.0,
            glow: None,
            old_glow: None,
            strip: pos as f32,
            on_controls: false,
        }
    }

    pub fn show(&mut self, pos: usize) {
        self.way = if pos < self.pos { -1.0 } else { 1.0 };
        self.pos = pos;
        self.reset();
        self.spin = 0;
        self.drawn = None;
        self.shown_at = Instant::now();
    }

    pub fn turns(&self) -> u8 {
        self.spin.rem_euclid(4) as u8
    }

    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    /// Where the photo goes on screen, in points.
    pub fn rect(&self, area: Rect, size: Vec2) -> Rect {
        let s = if self.turns() % 2 == 1 {
            vec2(size.y, size.x)
        } else {
            size
        };
        Rect::from_center_size(area.center() + self.pan, s * fit(area, s) * self.zoom)
    }

    pub fn pose(&self, area: Rect, size: Vec2) -> Pose {
        let r = self.rect(area, size);
        let s = r.size();
        Pose {
            center: r.center(),
            size: if self.turns() % 2 == 1 {
                vec2(s.y, s.x)
            } else {
                s
            },
            angle: self.spin as f32 * FRAC_PI_2,
            uv: WHOLE,
            radius: if self.zoom > 1.01 { 0.0 } else { 8.0 },
        }
    }

    /// Zoom while keeping the point under the mouse in place.
    pub fn zoom_at(&mut self, area: Rect, at: Pos2, factor: f32, max: f32) {
        let new = (self.zoom * factor).clamp(1.0, max.max(1.0));
        let f = new / self.zoom;
        let from_center = at - area.center();
        self.pan = from_center - (from_center - self.pan) * f;
        self.zoom = new;
        if new <= 1.0 {
            self.pan = Vec2::ZERO;
        }
    }

    /// Stop the photo from being dragged out of the window.
    pub fn limit_pan(&mut self, area: Rect, size: Vec2) {
        let r = self.rect(area, size);
        let max = ((r.size() - area.size()) / 2.0).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-max, max);
    }
}

pub const WHOLE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

/// Place, size, rotation and visible part of a photo. Two of them can be mixed for motion.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub center: Pos2,
    /// Size before turning.
    pub size: Vec2,
    pub angle: f32,
    pub uv: Rect,
    pub radius: f32,
}

impl Pose {
    pub fn cell(r: Rect, uv: Rect, radius: f32) -> Pose {
        Pose {
            center: r.center(),
            size: r.size(),
            angle: 0.0,
            uv,
            radius,
        }
    }

    pub fn mix(self, to: Pose, t: f32) -> Pose {
        let f = |a: f32, b: f32| a + (b - a) * t;
        Pose {
            center: self.center + (to.center - self.center) * t,
            size: self.size + (to.size - self.size) * t,
            angle: f(self.angle, to.angle),
            uv: mix_rect(self.uv, to.uv, t),
            radius: f(self.radius, to.radius),
        }
    }

    pub fn scaled(self, f: f32) -> Pose {
        Pose {
            size: self.size * f,
            ..self
        }
    }

    pub fn moved(self, by: Vec2) -> Pose {
        Pose {
            center: self.center + by,
            ..self
        }
    }

    pub fn close_to(self, o: Pose) -> bool {
        (self.center - o.center).length() < 0.3
            && (self.size - o.size).length() < 0.5
            && (self.angle - o.angle).abs() < 0.002
    }

    /// Upright box around the turned photo.
    pub fn bounds(self) -> Rect {
        let (s, c) = self.angle.sin_cos();
        let (s, c) = (s.abs(), c.abs());
        let size = vec2(
            self.size.x * c + self.size.y * s,
            self.size.x * s + self.size.y * c,
        );
        Rect::from_center_size(self.center, size)
    }
}

/// Points per photo pixel when the photo fits. Small photos are not enlarged past 1:1 points,
/// except for icons and pixel art, which would be hard to see.
pub fn fit(area: Rect, size: Vec2) -> f32 {
    let most = match size.max_elem() {
        s if s <= 64.0 => 6.0,
        s if s <= 160.0 => 3.0,
        _ => 1.0,
    };
    (area.width() / size.x)
        .min(area.height() / size.y)
        .min(most)
}

/// How much there is of every brightness, for red, green and blue, from 0 to 1.
#[derive(Clone)]
pub struct Bars([[f32; 64]; 3]);

impl Default for Bars {
    fn default() -> Bars {
        Bars([[0.0; 64]; 3])
    }
}

pub fn histogram(p: &Pixels) -> Bars {
    let all = rustyphotos::edit::histogram(p);
    let mut out = Bars::default();
    for (o, a) in out.0.iter_mut().zip(&all) {
        for (v, four) in o.iter_mut().zip(a.chunks_exact(4)) {
            *v = four.iter().sum::<u32>() as f32;
        }
    }
    // Pure black and white would make everything else flat.
    let top = out
        .0
        .iter()
        .flat_map(|c| &c[1..63])
        .copied()
        .fold(1.0, f32::max);
    let show = |v: &mut f32| *v = (*v / top).min(1.0).sqrt();
    out.0.iter_mut().flatten().for_each(show);
    out
}

pub fn draw_bars(p: &egui::Painter, r: Rect, b: &Bars) {
    p.rect_filled(r, 10.0, Color32::from_black_alpha(70));
    let r = r.shrink2(vec2(8.0, 6.0));
    let step = r.width() / 63.0;
    let colors = [(230, 70, 70), (80, 200, 100), (80, 130, 245)];
    for (c, (red, green, blue)) in b.0.iter().zip(colors) {
        let mut m = Mesh::default();
        let mut line = Vec::with_capacity(64);
        for (i, v) in c.iter().enumerate() {
            let x = r.left() + i as f32 * step;
            let top = pos2(x, r.bottom() - v * r.height());
            m.colored_vertex(top, Color32::from_rgba_unmultiplied(red, green, blue, 70));
            let low = Color32::from_rgba_unmultiplied(red, green, blue, 25);
            m.colored_vertex(pos2(x, r.bottom()), low);
            line.push(top);
        }
        for i in 0..63 {
            let a = i * 2;
            m.add_triangle(a, a + 1, a + 2);
            m.add_triangle(a + 1, a + 2, a + 3);
        }
        p.add(m);
        let c = Color32::from_rgba_unmultiplied(red, green, blue, 200);
        p.add(egui::Shape::line(line, egui::Stroke::new(1.2, c)));
    }
}

pub fn paint(p: &egui::Painter, tex: &TextureHandle, pose: Pose, alpha: f32) {
    let tint = Color32::WHITE.gamma_multiply(alpha);
    if pose.angle == 0.0 {
        let r = Rect::from_center_size(pose.center, pose.size);
        let mut shape = RectShape::filled(r, pose.radius, tint).with_texture(tex.id(), pose.uv);
        // Rounding to whole pixels would make slow movements shake.
        shape.round_to_pixels = Some(false);
        p.add(shape);
        return;
    }
    // egui turns a rectangle but not the picture in it, so turned photos are drawn here.
    let mut m = Mesh::with_texture(tex.id());
    let mut add = |at: Vec2, uv: Pos2| {
        m.vertices.push(Vertex {
            pos: pose.center + Rot2::from_angle(pose.angle) * at,
            uv,
            color: tint,
        });
    };
    add(Vec2::ZERO, pose.uv.center());
    for at in outline(pose.size, pose.radius) {
        add(at, pose.uv.center() + at / pose.size * pose.uv.size());
    }
    let n = m.vertices.len() as u32 - 1;
    for i in 0..n {
        m.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(m);
}

/// Points around a rectangle with round corners, seen from its center.
fn outline(size: Vec2, radius: f32) -> Vec<Vec2> {
    const STEPS: usize = 6;
    let r = radius.min(size.x / 2.0).min(size.y / 2.0);
    let inner = size / 2.0 - Vec2::splat(r);
    let mut out = Vec::new();
    for (corner, sign) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        for step in 0..=STEPS {
            let a = (corner as f32 + step as f32 / STEPS as f32) * FRAC_PI_2;
            out.push(vec2(sign.0, sign.1) * inner + Vec2::angled(a) * r);
        }
    }
    out
}

/// A tiny, very soft and darker copy. Stretched over the window it looks like
/// light from the photo falling on the wall behind it.
fn glow(p: &Pixels) -> Pixels {
    const W: usize = 48;
    const H: usize = 32;
    let mut a = vec![[0f32; 3]; W * H];
    for (i, out) in a.iter_mut().enumerate() {
        let (cx, cy) = (i % W, i / W);
        for s in 0..16 {
            let x = (cx * 4 + s % 4) * p.w as usize / (W * 4);
            let y = (cy * 4 + s / 4) * p.h as usize / (H * 4);
            let at = (y * p.w as usize + x) * 4;
            for (o, v) in out.iter_mut().zip(&p.data[at..at + 3]) {
                *o += f32::from(*v) / 16.0;
            }
        }
    }
    // Three box blurs one after another are close to a real soft focus.
    for (step, len, radius) in [(1, W, 7), (W, H, 5)] {
        for _ in 0..3 {
            let b = a.clone();
            for (i, out) in a.iter_mut().enumerate() {
                let at = i / step % len;
                let start = i - at * step;
                *out = [0.0; 3];
                for d in 0..=radius * 2 {
                    let q = (at + d).saturating_sub(radius).min(len - 1);
                    for (o, v) in out.iter_mut().zip(b[start + q * step]) {
                        *o += v / (radius * 2 + 1) as f32;
                    }
                }
            }
        }
    }
    let data = a
        .iter()
        .flat_map(|c| {
            let grey = (c[0] + c[1] + c[2]) / 3.0;
            let v = c.map(|v| ((grey + (v - grey) * 1.35) * 0.42 + 6.0).clamp(0.0, 255.0) as u8);
            [v[0], v[1], v[2], 255]
        })
        .collect();
    Pixels {
        w: W as u32,
        h: H as u32,
        data,
    }
}

pub fn color_image(p: &Pixels) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([p.w as usize, p.h as usize], &p.data)
}

#[derive(Clone, PartialEq)]
pub struct Request {
    pub key: u128,
    pub path: PathBuf,
    pub orientation: u8,
    pub max: (u32, u32),
    pub full: bool,
}

pub struct Loaded {
    pub tex: TextureHandle,
    pub glow: TextureHandle,
    pub bars: Bars,
    /// The corners cannot be seen through.
    pub solid: bool,
    pub full: bool,
    used: u64,
}

type Answer = (Request, Result<(Pixels, Pixels, Bars), String>);

/// Loads large photos on two threads and keeps the last few ready.
pub struct Loader {
    q: Arc<(Mutex<Vec<Request>>, Condvar)>,
    rx: Receiver<Answer>,
    pub ready: HashMap<u128, Loaded>,
    pub errors: HashMap<u128, String>,
    asked: Vec<Request>,
    clock: u64,
}

const KEEP: usize = 6;

impl Loader {
    pub fn new(ctx: &egui::Context) -> Loader {
        let q: Arc<(Mutex<Vec<Request>>, Condvar)> = Arc::default();
        let (tx, rx) = channel();
        for _ in 0..2 {
            let (q, tx, ctx) = (q.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let r = {
                        let mut g = q.0.lock().unwrap();
                        while g.is_empty() {
                            g = q.1.wait(g).unwrap();
                        }
                        g.remove(0)
                    };
                    let p = if video::is_video(&r.path) {
                        video::still(&r.path, r.max.0.min(1920), r.max.1.min(1920))
                            .ok_or_else(|| "no picture".to_owned())
                    } else if r.full {
                        decode::load(&r.path, r.orientation, r.max.0, r.max.1)
                    } else {
                        decode::load_about(&r.path, r.orientation, r.max.0, r.max.1)
                    };
                    let p = p.map(|p| {
                        let (g, b) = (glow(&p), histogram(&p));
                        (p, g, b)
                    });
                    if tx.send((r, p)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Loader {
            q,
            rx,
            ready: HashMap::new(),
            errors: HashMap::new(),
            asked: Vec::new(),
            clock: 0,
        }
    }

    /// Ask for photos, most important first. Older requests that are not in the list are dropped.
    pub fn want(&mut self, ctx: &egui::Context, mut list: Vec<Request>) {
        self.clock += 1;
        while let Ok((r, p)) = self.rx.try_recv() {
            self.asked.retain(|a| *a != r);
            match p {
                Ok((p, g, bars)) => {
                    // The pixels of small pictures should stay squares.
                    let mut how = egui::TextureOptions::LINEAR;
                    if p.w.max(p.h) <= 160 {
                        how.magnification = egui::TextureFilter::Nearest;
                    }
                    let (w, n) = (p.w as usize, p.data.len() / 4);
                    let corners = [0, w - 1, n - w, n - 1];
                    let solid = corners.iter().all(|i| p.data[i * 4 + 3] == 255);
                    let load = |name: &str, p: &Pixels| {
                        let how = if name == "glow" {
                            egui::TextureOptions::LINEAR
                        } else {
                            how
                        };
                        ctx.load_texture(name, color_image(p), how)
                    };
                    let (tex, glow) = (load("photo", &p), load("glow", &g));
                    self.ready.insert(
                        r.key,
                        Loaded {
                            tex,
                            glow,
                            bars,
                            solid,
                            full: r.full,
                            used: self.clock,
                        },
                    );
                }
                Err(e) => {
                    self.errors.insert(r.key, e);
                }
            }
        }
        for r in &list {
            if let Some(l) = self.ready.get_mut(&r.key) {
                l.used = self.clock;
            }
        }
        while self.ready.len() > KEEP {
            let oldest = *self.ready.iter().min_by_key(|(_, l)| l.used).unwrap().0;
            self.ready.remove(&oldest);
        }
        list.retain(|r| {
            !self.errors.contains_key(&r.key)
                && !self.ready.get(&r.key).is_some_and(|l| l.full || !r.full)
        });
        let mut g = self.q.0.lock().unwrap();
        // Forget what is still waiting, keep what a thread is already working on.
        self.asked.retain(|a| !g.contains(a));
        g.clear();
        for r in list {
            if !self.asked.contains(&r) {
                self.asked.push(r.clone());
                g.push(r);
            }
        }
        if !g.is_empty() {
            self.q.1.notify_all();
        }
    }

    pub fn clear(&mut self) {
        self.ready.clear();
        self.errors.clear();
    }
}

pub const HIDE_CONTROLS: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_the_point_under_the_mouse() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0));
        let size = vec2(4000.0, 3000.0);
        let mut v = Viewer::new(0);
        let at = pos2(300.0, 200.0);
        let before = v.rect(area, size);
        let u = (at - before.min) / before.size();
        v.zoom_at(area, at, 3.0, 10.0);
        let after = v.rect(area, size);
        assert!((after.min + u * after.size() - at).length() < 0.1);
        v.zoom_at(area, at, 0.01, 10.0);
        assert_eq!((v.zoom, v.pan), (1.0, Vec2::ZERO));
    }

    #[test]
    fn sideways_photo_still_fits() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0));
        let mut v = Viewer::new(0);
        v.spin = 1;
        let r = v.rect(area, vec2(4000.0, 3000.0));
        assert!(area.expand(0.1).contains_rect(r));
        assert!(r.height() > r.width());
        // The turned drawing covers exactly the same place.
        let b = v.pose(area, vec2(4000.0, 3000.0)).bounds();
        assert!((b.min - r.min).length() < 0.1 && (b.max - r.max).length() < 0.1);
    }

    #[test]
    fn outline_goes_once_around() {
        let o = outline(vec2(300.0, 200.0), 10.0);
        let area: f32 = (0..o.len())
            .map(|i| {
                let (a, b) = (o[i], o[(i + 1) % o.len()]);
                a.x * b.y - a.y * b.x
            })
            .sum::<f32>()
            / 2.0;
        // Only the four corners are missing.
        assert!((59_850.0..60_000.0).contains(&area), "area is {area}");
        assert!(o.iter().all(|p| p.x.abs() <= 150.01 && p.y.abs() <= 100.01));
    }

    #[test]
    fn glow_of_one_colour_stays_that_colour() {
        let p = Pixels {
            w: 3,
            h: 200,
            data: [200, 100, 50, 255].repeat(600),
        };
        let g = glow(&p);
        assert_eq!(g.data.len(), (g.w * g.h * 4) as usize);
        assert!(g.data.chunks(4).all(|c| c == &g.data[..4]));
        assert!(g.data[0] > g.data[1] && g.data[1] > g.data[2]);
    }
}
