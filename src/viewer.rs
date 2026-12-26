//! Shows one photo large. A sharp screen-sized version is loaded first;
//! the full-resolution version only when zooming in.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Mesh, Pos2, Rect, TextureHandle, Vec2, pos2, vec2};

use rustyphotos::decode::{self, Pixels};
use rustyphotos::video;

pub struct Viewer {
    /// Position in the current layout.
    pub pos: usize,
    /// 1.0 means the whole photo fits the window.
    pub zoom: f32,
    pub pan: Vec2,
    /// Quarter turns clockwise. Only changes the view, never the file.
    pub turns: u8,
    pub slideshow: Option<Instant>,
    pub last_move: Instant,
}

impl Viewer {
    pub fn new(pos: usize) -> Viewer {
        Viewer {
            pos,
            zoom: 1.0,
            pan: Vec2::ZERO,
            turns: 0,
            slideshow: None,
            last_move: Instant::now(),
        }
    }

    pub fn show(&mut self, pos: usize) {
        self.pos = pos;
        self.reset();
        self.turns = 0;
    }

    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    /// Where the photo goes on screen, in points.
    pub fn rect(&self, area: Rect, size: Vec2) -> Rect {
        let s = if self.turns % 2 == 1 {
            vec2(size.y, size.x)
        } else {
            size
        };
        Rect::from_center_size(area.center() + self.pan, s * fit(area, s) * self.zoom)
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

/// Points per photo pixel when the photo fits. Small photos are not enlarged past 1:1 points.
pub fn fit(area: Rect, size: Vec2) -> f32 {
    (area.width() / size.x).min(area.height() / size.y).min(1.0)
}

pub fn paint(p: &egui::Painter, tex: &TextureHandle, r: Rect, turns: u8) {
    let uv = [
        pos2(0.0, 0.0),
        pos2(1.0, 0.0),
        pos2(1.0, 1.0),
        pos2(0.0, 1.0),
    ];
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ];
    let mut m = Mesh::with_texture(tex.id());
    for (i, c) in corners.iter().enumerate() {
        m.vertices.push(egui::epaint::Vertex {
            pos: *c,
            uv: uv[(i + 4 - turns as usize % 4) % 4],
            color: Color32::WHITE,
        });
    }
    m.indices = vec![0, 1, 2, 0, 2, 3];
    p.add(m);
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
    pub full: bool,
    used: u64,
}

type Answer = (Request, Result<Pixels, String>);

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
                Ok(p) => {
                    let tex =
                        ctx.load_texture("photo", color_image(&p), egui::TextureOptions::LINEAR);
                    self.ready.insert(
                        r.key,
                        Loaded {
                            tex,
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
        v.turns = 1;
        let r = v.rect(area, vec2(4000.0, 3000.0));
        assert!(area.expand(0.1).contains_rect(r));
        assert!(r.height() > r.width());
    }
}
