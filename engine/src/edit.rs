//! Editing. An `Edit` is a list of wishes; the photo itself is never changed.
//! `Work` turns photo and wishes into pixels, on every processor core, at any size.
//! What is on screen while editing and what is saved come from the same code.

use std::sync::Arc;

use rayon::prelude::*;

use crate::filters::Filter;
use crate::mask::{Mask, box_blur, guide};
use crate::pixels::{Pixels, resized, sample};

/// A rectangle from 0 to 1: left, top, right, bottom.
pub type Part = [f32; 4];
pub const ALL: Part = [0.0, 0.0, 1.0, 1.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub frame: Frame,
    /// Strength of the automatic improvement.
    pub auto: f32,
    pub tone: Tone,
    pub filter: usize,
    pub strength: f32,
    pub lights: Lights,
    pub back: Back,
    pub marks: Arc<Vec<Mark>>,
}

impl Default for Edit {
    fn default() -> Edit {
        Edit {
            frame: Frame::default(),
            auto: 0.0,
            tone: Tone::default(),
            filter: 0,
            strength: 1.0,
            lights: Lights::default(),
            back: Back::default(),
            marks: Arc::default(),
        }
    }
}

// ---- crop, turn, straighten ------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Quarter turns clockwise.
    pub turns: u8,
    /// Mirrored left to right, before turning.
    pub flip: bool,
    /// Degrees clockwise, from -45 to 45. The photo grows so that no corner is empty.
    pub angle: f32,
    /// What is kept of the turned photo.
    pub crop: Part,
}

impl Default for Frame {
    fn default() -> Frame {
        Frame {
            turns: 0,
            flip: false,
            angle: 0.0,
            crop: ALL,
        }
    }
}

/// `x' = m[0]*x + m[1]*y + m[2]`, `y' = m[3]*x + m[4]*y + m[5]`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f32; 6]);

impl Affine {
    pub fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.0;
        (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5])
    }

    /// First `self`, then `o`.
    pub fn then(&self, o: &Affine) -> Affine {
        let (a, b) = (&self.0, &o.0);
        Affine([
            b[0] * a[0] + b[1] * a[3],
            b[0] * a[1] + b[1] * a[4],
            b[0] * a[2] + b[1] * a[5] + b[2],
            b[3] * a[0] + b[4] * a[3],
            b[3] * a[1] + b[4] * a[4],
            b[3] * a[2] + b[4] * a[5] + b[5],
        ])
    }

    pub fn back(&self) -> Affine {
        let m = &self.0;
        let d = m[0] * m[4] - m[1] * m[3];
        let (a, b, c, e) = (m[4] / d, -m[1] / d, -m[3] / d, m[0] / d);
        Affine([a, b, -(a * m[2] + b * m[5]), c, e, -(c * m[2] + e * m[5])])
    }

    /// How much longer lines get.
    pub fn scale(&self) -> f32 {
        (self.0[0] * self.0[4] - self.0[1] * self.0[3]).abs().sqrt()
    }
}

impl Frame {
    /// Size of the turned photo before cropping.
    pub fn turned(&self, w: f32, h: f32) -> (f32, f32) {
        if self.turns % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// How much the photo grows, so that a straightened one still fills its frame.
    pub fn grow(&self, w: f32, h: f32) -> f32 {
        let (s, c) = self.angle.to_radians().abs().sin_cos();
        let (w, h) = self.turned(w, h);
        c + (w / h).max(h / w) * s
    }

    /// Size of the result in pixels of the photo.
    pub fn size(&self, w: f32, h: f32) -> (f32, f32) {
        let (tw, th) = self.turned(w, h);
        let g = self.grow(w, h);
        let c = &self.crop;
        (
            ((c[2] - c[0]) * tw / g).max(1.0),
            ((c[3] - c[1]) * th / g).max(1.0),
        )
    }

    /// From places in the result to places in the photo, both from 0 to 1.
    pub fn to_photo(&self, w: f32, h: f32) -> Affine {
        let (tw, th) = self.turned(w, h);
        let c = &self.crop;
        // Result to turned photo, in pixels around its middle.
        let a = Affine([
            (c[2] - c[0]) * tw,
            0.0,
            (c[0] - 0.5) * tw,
            0.0,
            (c[3] - c[1]) * th,
            (c[1] - 0.5) * th,
        ]);
        let g = self.grow(w, h);
        let (sin, cos) = (-self.angle.to_radians()).sin_cos();
        let b = Affine([cos / g, -sin / g, 0.0, sin / g, cos / g, 0.0]);
        // Undo the quarter turns, then the mirror.
        let t = match self.turns % 4 {
            0 => [1.0, 0.0, 0.0, 1.0],
            1 => [0.0, 1.0, -1.0, 0.0],
            2 => [-1.0, 0.0, 0.0, -1.0],
            _ => [0.0, -1.0, 1.0, 0.0],
        };
        let m = if self.flip { -1.0 } else { 1.0 };
        let d = Affine([m * t[0] / w, m * t[1] / w, 0.5, t[2] / h, t[3] / h, 0.5]);
        a.then(&b).then(&d)
    }

    /// Turn a quarter to the right. The cropped part stays the same.
    pub fn turn(&mut self) {
        let c = self.crop;
        self.crop = [1.0 - c[3], c[0], 1.0 - c[1], c[2]];
        self.turns = (self.turns + 1) % 4;
    }

    /// Mirror what is on screen.
    pub fn mirror(&mut self, upside_down: bool) {
        let c = self.crop;
        self.angle = -self.angle;
        self.flip = !self.flip;
        // A mirror behind an odd number of turns acts on the other axis.
        if upside_down {
            self.crop = [c[0], 1.0 - c[3], c[2], 1.0 - c[1]];
            self.turns = (6 - self.turns) % 4;
        } else {
            self.crop = [1.0 - c[2], c[1], 1.0 - c[0], c[3]];
            self.turns = (4 - self.turns) % 4;
        }
    }
}

// ---- light and colour ------------------------------------------------------

/// All from -1 to 1, and 0 changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tone {
    pub exposure: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub vignette: f32,
    pub saturation: f32,
    pub warmth: f32,
    pub tint: f32,
    pub clarity: f32,
    pub sharpness: f32,
}

/// What the photo needs to use the full range from black to white with neutral colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Auto {
    low: [f32; 3],
    high: [f32; 3],
    gamma: f32,
    shadows: f32,
    colour: f32,
}

pub fn auto(p: &Pixels) -> Auto {
    let mut count = [[0u32; 256]; 3];
    let step = (p.data.len() / 4 / 400_000).max(1);
    let (mut n, mut colour) = (0u32, 0.0);
    for c in p.data.chunks_exact(4).step_by(step) {
        if c[3] < 128 {
            continue;
        }
        for k in 0..3 {
            count[k][c[k] as usize] += 1;
        }
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        colour += f32::from(hi - lo) / 255.0;
        n += 1;
    }
    let n = n.max(1);
    let at = |k: usize, part: f32| {
        let mut left = (n as f32 * part) as u32;
        (0..256)
            .find(|i| {
                let c = count[k][*i];
                let found = c > left;
                left = left.saturating_sub(c);
                found
            })
            .unwrap_or(255) as f32
            / 255.0
    };
    let own_low = [0, 1, 2].map(|k| at(k, 0.004));
    let own_high = [0, 1, 2].map(|k| at(k, 0.996));
    // Mostly the same for all colours, or a sunset would lose its red.
    let low = own_low.iter().copied().fold(1.0, f32::min).min(0.16);
    let high = own_high.iter().copied().fold(0.0, f32::max).max(0.62);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let low = own_low.map(|v| mix(low, v.min(low + 0.05), 0.4));
    let high = own_high.map(|v| mix(high, v.max(high - 0.1), 0.4));
    let middle = (0..3).map(|k| at(k, 0.5)).sum::<f32>() / 3.0;
    let middle = ((middle - low[1]) / (high[1] - low[1])).clamp(0.05, 0.95);
    // Move the middle part of the way to where it looks right.
    let goal = mix(middle, 0.46, 0.45);
    Auto {
        low,
        high,
        gamma: (goal.ln() / middle.ln()).clamp(0.6, 1.35),
        shadows: ((0.4 - middle) * 0.7).clamp(0.0, 0.25),
        colour: (0.22 - colour / n as f32).clamp(0.0, 0.2) + 0.06,
    }
}

fn to_light(v: f32) -> f32 {
    v.powf(2.2)
}

/// One curve per colour. Input is a byte, so a table is exact and very fast.
fn curves(e: &Edit, a: &Auto) -> [[f32; 256]; 3] {
    let t = &e.tone;
    std::array::from_fn(|k| {
        // Warm light has more red and less blue; tint moves green against both.
        let gain = match k {
            0 => 1.0 + 0.22 * t.warmth + 0.06 * t.tint,
            1 => 1.0 + 0.02 * t.warmth - 0.16 * t.tint,
            _ => 1.0 - 0.26 * t.warmth + 0.06 * t.tint,
        };
        std::array::from_fn(|i| {
            let mut v = i as f32 / 255.0;
            if e.auto > 0.0 {
                let to = ((v - a.low[k]) / (a.high[k] - a.low[k]))
                    .clamp(0.0, 1.2)
                    .powf(a.gamma);
                v += (to - v) * e.auto;
            }
            if t.exposure != 0.0 {
                v = (to_light(v.max(0.0)) * 2f32.powf(t.exposure * 2.0)).powf(1.0 / 2.2);
                // Bright parts roll off softly instead of turning into white spots.
                if t.exposure > 0.0 && v > 0.8 {
                    v = 0.8 + 0.2 * (1.0 - (-(v - 0.8) / 0.2).exp());
                }
            }
            if t.brightness != 0.0 {
                v = v.clamp(0.0, 1.0).powf(2f32.powf(-t.brightness * 1.1));
            }
            if t.contrast != 0.0 {
                let x = v.clamp(0.0, 1.0);
                if t.contrast > 0.0 {
                    let s = if x < 0.5 {
                        2.0 * x * x
                    } else {
                        1.0 - 2.0 * (1.0 - x) * (1.0 - x)
                    };
                    v = x + (s - x) * t.contrast * 1.1;
                } else {
                    v = 0.5 + (x - 0.5) * (1.0 + t.contrast * 0.6);
                }
            }
            v * gain
        })
    })
}

// ---- lights ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Place in the photo, from 0 to 1.
    pub x: f32,
    pub y: f32,
    pub color: [u8; 3],
    /// From 0 to 1.
    pub power: f32,
    pub soft: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lights {
    pub list: Vec<Light>,
    /// Light that was there before: -1 is night, 1 is bright.
    pub ambient: f32,
}

pub const MAX_LIGHTS: usize = 3;

/// Name, ambient light and lamps.
pub const LIGHTS: &[(&str, f32, &[Light])] = {
    const fn l(x: f32, y: f32, c: u32, power: f32, soft: f32) -> Light {
        Light {
            x,
            y,
            color: [(c >> 16) as u8, (c >> 8) as u8, c as u8],
            power,
            soft,
        }
    }
    &[
        (
            "Softbox",
            -0.18,
            &[
                l(0.28, 0.2, 0xfff6ea, 0.55, 0.9),
                l(0.8, 0.45, 0xeaf2ff, 0.25, 1.0),
            ],
        ),
        ("Portrait", -0.4, &[l(0.36, 0.28, 0xffe9cf, 0.7, 0.6)]),
        ("Dramatic", -0.75, &[l(0.7, 0.25, 0xfff2e0, 0.9, 0.35)]),
        (
            "Golden hour",
            -0.25,
            &[
                l(0.9, 0.3, 0xffa24a, 0.85, 0.95),
                l(0.15, 0.7, 0xff7d5c, 0.25, 1.0),
            ],
        ),
        (
            "Neon",
            -0.6,
            &[
                l(0.08, 0.35, 0xff2bd0, 0.9, 0.7),
                l(0.92, 0.45, 0x20d8ff, 0.9, 0.7),
            ],
        ),
        ("Moonlight", -0.6, &[l(0.5, 0.02, 0x9dbdff, 0.6, 1.0)]),
    ]
};

// ---- background ------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Behind {
    #[default]
    Keep,
    Blur(f32),
    /// Transparent. Saved as PNG.
    Nothing,
    Color([u8; 3]),
    Grey,
    Photo(Arc<Pixels>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Back {
    pub how: Behind,
    /// 1 where the subject is.
    pub mask: Option<Arc<Mask>>,
}

/// Paint into the mask with a round brush. Places and `radius` (of the width) from 0 to 1.
pub fn brush(m: &mut Mask, from: (f32, f32), to: (f32, f32), radius: f32, tall: f32, keep: bool) {
    // `tall` is height divided by width, so that the brush is round.
    let r = radius.max(0.002);
    let (dx, dy) = (to.0 - from.0, (to.1 - from.1) * tall);
    let len = (dx * dx + dy * dy).max(1e-9);
    let (w, h) = (m.w as f32, m.h as f32);
    let y0 = ((from.1.min(to.1) - r / tall) * h).max(0.0) as usize;
    let y1 = ((from.1.max(to.1) + r / tall) * h + 1.0).clamp(0.0, h) as usize;
    let x0 = ((from.0.min(to.0) - r) * w).max(0.0) as usize;
    let x1 = ((from.0.max(to.0) + r) * w + 1.0).clamp(0.0, w) as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let px = (x as f32 + 0.5) / w - from.0;
            let py = ((y as f32 + 0.5) / h - from.1) * tall;
            let t = ((px * dx + py * dy) / len).clamp(0.0, 1.0);
            let d = (px - dx * t).hypot(py - dy * t) / r;
            let v = ((1.0 - d) * 4.0).clamp(0.0, 1.0);
            let at = &mut m.data[y * m.w as usize + x];
            *at = if keep { at.max(v) } else { at.min(1.0 - v) };
        }
    }
}

// ---- drawing ---------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Pen(Vec<(f32, f32)>),
    Marker(Vec<(f32, f32)>),
    Line((f32, f32), (f32, f32)),
    Arrow((f32, f32), (f32, f32)),
    Rect((f32, f32), (f32, f32)),
    Oval((f32, f32), (f32, f32)),
    Text((f32, f32), String),
}

/// Something drawn on the photo. Its places are those on screen when it was drawn,
/// and `to_photo` ties it to the photo, so it stays there when the photo is turned.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub shape: Shape,
    pub color: [u8; 3],
    /// Width of the line or height of the text, as a part of the longer side of the result.
    pub size: f32,
    pub to_photo: Affine,
    /// Width divided by height of the result when it was drawn.
    pub aspect: f32,
}

fn svg(marks: &[Mark], to_result: &Affine, w: u32, h: u32) -> String {
    use std::fmt::Write;
    let mut s = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'>");
    for m in marks {
        // Draw on a page of 1000 along the longer side, then move the page into place.
        let (pw, ph) = if m.aspect >= 1.0 {
            (1000.0, 1000.0 / m.aspect)
        } else {
            (1000.0 * m.aspect, 1000.0)
        };
        let page = Affine([1.0 / pw, 0.0, 0.0, 0.0, 1.0 / ph, 0.0]);
        let end = Affine([w as f32, 0.0, 0.0, 0.0, h as f32, 0.0]);
        let t = page.then(&m.to_photo).then(to_result).then(&end).0;
        let c = format!("#{:02x}{:02x}{:02x}", m.color[0], m.color[1], m.color[2]);
        let width = m.size * 1000.0;
        let p = |q: &(f32, f32)| (q.0 * pw, q.1 * ph);
        let _ = write!(
            s,
            "<g transform='matrix({} {} {} {} {} {})' fill='none' stroke='{c}' \
             stroke-width='{width}' stroke-linecap='round' stroke-linejoin='round'>",
            t[0], t[3], t[1], t[4], t[2], t[5]
        );
        let _ = match &m.shape {
            Shape::Pen(l) | Shape::Marker(l) => {
                let more = if matches!(m.shape, Shape::Marker(_)) {
                    " stroke-opacity='0.42' stroke-linecap='butt'"
                } else {
                    ""
                };
                write!(s, "<path{more} d='{}'/>", smooth(l, p))
            }
            Shape::Line(a, b) => {
                let (a, b) = (p(a), p(b));
                write!(s, "<path d='M{} {}L{} {}'/>", a.0, a.1, b.0, b.1)
            }
            Shape::Arrow(a, b) => {
                let (a, b) = (p(a), p(b));
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = dx.hypot(dy).max(0.01);
                let head = (width * 4.5).min(len * 0.6).max(width * 1.5);
                let (ux, uy) = (dx / len * head, dy / len * head);
                let side = |s: f32| {
                    (
                        b.0 - ux * 0.82 + uy * 0.5 * s,
                        b.1 - uy * 0.82 - ux * 0.5 * s,
                    )
                };
                let (l, r) = (side(1.0), side(-1.0));
                write!(
                    s,
                    "<path d='M{} {}L{} {}M{} {}L{} {}L{} {}'/>",
                    a.0, a.1, b.0, b.1, l.0, l.1, b.0, b.1, r.0, r.1
                )
            }
            Shape::Rect(a, b) | Shape::Oval(a, b) => {
                let (a, b) = (p(a), p(b));
                let (x, y) = (a.0.min(b.0), a.1.min(b.1));
                let (w, h) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
                if matches!(m.shape, Shape::Rect(..)) {
                    write!(s, "<rect x='{x}' y='{y}' width='{w}' height='{h}'/>")
                } else {
                    let (rx, ry) = (w / 2.0, h / 2.0);
                    write!(
                        s,
                        "<ellipse cx='{}' cy='{}' rx='{rx}' ry='{ry}'/>",
                        x + rx,
                        y + ry
                    )
                }
            }
            Shape::Text(a, text) => {
                let a = p(a);
                let mut r = Ok(());
                for (i, l) in text.lines().enumerate() {
                    let l = l
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    let y = a.1 + width * (0.92 + i as f32 * 1.21);
                    r = r.and(write!(
                        s,
                        "<text x='{}' y='{y}' font-size='{width}' stroke='none' fill='{c}' \
                         font-family='Inter Variable, Segoe UI, Noto Sans, Noto Sans Arabic, sans-serif' \
                         font-weight='600' xml:space='preserve'>{l}</text>",
                        a.0
                    ));
                }
                r
            }
        };
        s += "</g>";
    }
    s + "</svg>"
}

/// Curves through the middles between the points: no corners in a drawn line.
fn smooth(l: &[(f32, f32)], p: impl Fn(&(f32, f32)) -> (f32, f32)) -> String {
    let l: Vec<_> = l.iter().map(p).collect();
    let mut s = match l.first() {
        Some(a) => format!("M{} {}", a.0, a.1),
        None => return String::new(),
    };
    for w in l.windows(2).skip(1).map(|w| (w[0], w[1])) {
        let mid = ((w.0.0 + w.1.0) / 2.0, (w.0.1 + w.1.1) / 2.0);
        s += &format!("Q{} {} {} {}", w.0.0, w.0.1, mid.0, mid.1);
    }
    let end = l[l.len() - 1];
    s + &format!(
        "L{} {}",
        end.0,
        end.1 + if l.len() == 1 { 0.01 } else { 0.0 }
    )
}

// ---- making the picture ----------------------------------------------------

/// The photo at one size, with everything that does not have to be calculated again
/// for every movement of a slider.
pub struct Work {
    photo: Arc<Pixels>,
    auto: Auto,
    /// The photo after crop and turn, and what the subject mask looks like there.
    framed: Option<(Frame, (u32, u32), Pixels)>,
    /// Brightness without small details, for shadows, highlights and clarity.
    local: Option<Local>,
    drawn: Option<Drawn>,
    blurred: Option<(u32, Pixels)>,
}

/// The drawn marks, for one frame and size.
type Drawn = (Arc<Vec<Mark>>, Frame, (u32, u32), Vec<u8>);

struct Local {
    w: usize,
    h: usize,
    a: Vec<f32>,
    b: Vec<f32>,
}

fn luma(c: [f32; 3]) -> f32 {
    c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
}

impl Work {
    pub fn new(photo: Arc<Pixels>) -> Work {
        Work {
            auto: auto(&photo),
            photo,
            framed: None,
            local: None,
            drawn: None,
            blurred: None,
        }
    }

    /// Size of the result when it may be at most `max` on its longer side.
    pub fn size(&self, f: &Frame, max: f32) -> (u32, u32) {
        let (w, h) = f.size(self.photo.w as f32, self.photo.h as f32);
        let s = (max / w.max(h)).min(1.0);
        (
            ((w * s).round() as u32).max(1),
            ((h * s).round() as u32).max(1),
        )
    }

    pub fn render(&mut self, e: &Edit, max: f32) -> Pixels {
        let size = self.size(&e.frame, max);
        let (w, h) = size;
        let map = e.frame.to_photo(self.photo.w as f32, self.photo.h as f32);
        if self
            .framed
            .as_ref()
            .is_none_or(|f| f.0 != e.frame || f.1 != size)
        {
            self.framed = Some((e.frame, size, frame(&self.photo, &e.frame, &map, w, h)));
            self.local = None;
            self.blurred = None;
        }
        let src = &self.framed.as_ref().unwrap().2;
        let t = &e.tone;
        let tables = curves(e, &self.auto);
        let shadows = t.shadows + self.auto.shadows * e.auto;
        let needs_local = shadows != 0.0 || t.highlights != 0.0 || t.clarity != 0.0;
        if needs_local && self.local.is_none() {
            self.local = Some(local(src));
        }
        let local = self.local.as_ref().filter(|_| needs_local);
        let saturation = 1.0 + t.saturation + self.auto.colour * e.auto;
        let look = Filter::table(e.filter);
        let tables2 = LightField::new(&e.lights, w as f32 / h as f32);
        let mask = e.back.mask.as_deref();
        let vignette = t.vignette;
        let mut out = Pixels {
            w,
            h,
            data: vec![0; src.data.len()],
        };
        let wide = w as usize;
        out.data
            .par_chunks_exact_mut(wide * 4)
            .enumerate()
            .for_each(|(y, row)| {
                let from = &src.data[y * wide * 4..][..wide * 4];
                let v = (y as f32 + 0.5) / h as f32;
                for (x, (o, c)) in row
                    .chunks_exact_mut(4)
                    .zip(from.chunks_exact(4))
                    .enumerate()
                {
                    let u = (x as f32 + 0.5) / w as f32;
                    let mut p: [f32; 3] = std::array::from_fn(|k| tables[k][c[k] as usize]);
                    if let Some(l) = local {
                        p = l.apply(p, c, u, v, shadows, t.highlights, t.clarity);
                    }
                    if saturation != 1.0 {
                        let g = luma(p);
                        // Colours that are strong already get less of it.
                        let hi = p[0].max(p[1]).max(p[2]);
                        let lo = p[0].min(p[1]).min(p[2]);
                        let s = if saturation > 1.0 {
                            1.0 + (saturation - 1.0) * (1.25 - (hi - lo)).clamp(0.3, 1.0)
                        } else {
                            saturation
                        };
                        p = p.map(|v| g + (v - g) * s);
                    }
                    if let Some(l) = &look {
                        p = l.apply(p, e.strength);
                    }
                    if let Some(l) = &tables2 {
                        let m = match mask {
                            Some(m) => {
                                let (a, b) = map.at(u, v);
                                m.at(a, b)
                            }
                            None => 1.0,
                        };
                        p = l.apply(p, u, v, m);
                    }
                    if vignette != 0.0 {
                        let (dx, dy) = (u - 0.5, v - 0.5);
                        let d = ((dx * dx + dy * dy) * 2.0).sqrt();
                        let edge = ((d - 0.35) / 0.65).clamp(0.0, 1.0);
                        let edge = edge * edge * (3.0 - 2.0 * edge);
                        p = p.map(|v| v * (1.0 - vignette * edge * 0.85));
                    }
                    for k in 0..3 {
                        o[k] = (p[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                    o[3] = c[3];
                }
            });
        let scale = w.max(h) as f32;
        if t.sharpness != 0.0 {
            sharpen(&mut out, t.sharpness, (scale / 2400.0).max(0.6));
        }
        if let Some(art) = Filter::art(e.filter) {
            let done = art(&out);
            mix(&mut out, &done, e.strength);
        }
        if let (Some(mask), true) = (mask, e.back.how != Behind::Keep) {
            replace(&mut out, mask, &map, &e.back.how);
        }
        if !e.marks.is_empty() {
            let old = self
                .drawn
                .take()
                .filter(|d| Arc::ptr_eq(&d.0, &e.marks) && d.1 == e.frame && d.2 == size);
            let d = old.unwrap_or_else(|| {
                let s = svg(&e.marks, &map.back(), w, h);
                let ink = crate::svg::draw(&s, w, h).unwrap_or_default();
                (e.marks.clone(), e.frame, size, ink)
            });
            if !d.3.is_empty() {
                over(&mut out.data, &d.3);
            }
            self.drawn = Some(d);
        }
        out
    }
}

/// Cut, turn and straighten.
fn frame(p: &Pixels, f: &Frame, map: &Affine, w: u32, h: u32) -> Pixels {
    let (tw, _) = f.size(p.w as f32, p.h as f32);
    let smaller = tw / w as f32;
    // Nothing between the pixels has to be guessed for a plain crop at full size.
    if f.angle == 0.0 && f.turns == 0 && !f.flip && smaller > 0.999 && smaller < 1.001 {
        let x0 = ((f.crop[0] * p.w as f32).round() as usize).min(p.w as usize - w as usize);
        let y0 = ((f.crop[1] * p.h as f32).round() as usize).min(p.h as usize - h as usize);
        let line = p.w as usize * 4;
        return Pixels {
            w,
            h,
            data: (y0..y0 + h as usize)
                .flat_map(|y| &p.data[y * line + x0 * 4..][..w as usize * 4])
                .copied()
                .collect(),
        };
    }
    // Shrink first, or fine patterns would flicker.
    let less;
    let p = if smaller > 1.6 {
        let s = smaller / 1.2;
        let (a, b) = ((p.w as f32 / s) as u32, (p.h as f32 / s) as u32);
        less = resized(p, a.max(1), b.max(1));
        less.as_ref().unwrap_or(p)
    } else {
        p
    };
    let wide = w as usize;
    let mut data = vec![0; wide * h as usize * 4];
    let clear = p.data.par_chunks_exact(4).any(|c| c[3] != 255);
    data.par_chunks_exact_mut(wide * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, o) in row.chunks_exact_mut(4).enumerate() {
                let (u, v) = map.at((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let (a, b) = (u * p.w as f32 - 0.5, v * p.h as f32 - 0.5);
                let c = sample(p, a, b);
                for k in 0..3 {
                    o[k] = (c[k] + 0.5) as u8;
                }
                o[3] = if clear {
                    let x = a.round().clamp(0.0, p.w as f32 - 1.0) as usize;
                    let y = b.round().clamp(0.0, p.h as f32 - 1.0) as usize;
                    p.data[(y * p.w as usize + x) * 4 + 3]
                } else {
                    255
                };
            }
        });
    Pixels { w, h, data }
}

fn local(p: &Pixels) -> Local {
    // A quarter of a million points are enough for something this soft.
    let s = (560.0 / p.w.max(p.h) as f32).min(1.0);
    let (w, h) = (
        ((p.w as f32 * s) as u32).max(1),
        ((p.h as f32 * s) as u32).max(1),
    );
    let small = resized(p, w, h).unwrap_or_else(|| p.clone());
    let (w, h) = (small.w as usize, small.h as usize);
    let l: Vec<f32> = small
        .data
        .chunks_exact(4)
        .map(|c| luma([c[0], c[1], c[2]].map(|v| f32::from(v) / 255.0)))
        .collect();
    let (a, b) = guide(&l, &l, w, h, (w.max(h) / 30).max(2), 0.008);
    Local { w, h, a, b }
}

impl Local {
    #[allow(clippy::too_many_arguments)]
    fn apply(
        &self,
        p: [f32; 3],
        c: &[u8],
        u: f32,
        v: f32,
        shadows: f32,
        highlights: f32,
        clarity: f32,
    ) -> [f32; 3] {
        let before = luma([c[0], c[1], c[2]].map(|v| f32::from(v) / 255.0));
        let (a, b) = self.at(u, v);
        // Brightness of the surroundings, following strong edges.
        let around = (a * before + b).clamp(0.0, 1.0);
        let now = luma(p).max(0.002);
        let mut to = now;
        if clarity != 0.0 {
            let middle = 1.0 - (2.0 * around - 1.0).abs().powi(3);
            to += (before - around) * clarity * 1.5 * middle;
        }
        if shadows != 0.0 {
            let dark = (1.0 - around / 0.6).clamp(0.0, 1.0);
            let dark = dark * dark * (3.0 - 2.0 * dark);
            to *= 2f32.powf(shadows * 1.5 * dark);
        }
        if highlights != 0.0 {
            let light = ((around - 0.4) / 0.6).clamp(0.0, 1.0);
            let light = light * light * (3.0 - 2.0 * light);
            if highlights < 0.0 {
                to *= 1.0 + highlights * 0.38 * light;
            } else {
                to += (1.0 - to) * highlights * 0.7 * light;
            }
        }
        let f = (to.max(0.0) / now).min(6.0);
        p.map(|v| v * f)
    }

    fn at(&self, u: f32, v: f32) -> (f32, f32) {
        let x = (u * self.w as f32 - 0.5).clamp(0.0, self.w as f32 - 1.001);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, self.h as f32 - 1.001);
        let (x0, y0) = (x as usize, y as usize);
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let i = y0 * self.w + x0;
        let right = usize::from(x0 + 1 < self.w);
        let down = if y0 + 1 < self.h { self.w } else { 0 };
        let f = |t: &[f32]| {
            let a = t[i] + (t[i + right] - t[i]) * fx;
            let b = t[i + down] + (t[i + down + right] - t[i + down]) * fx;
            a + (b - a) * fy
        };
        (f(&self.a), f(&self.b))
    }
}

struct LightField<'a> {
    lights: &'a Lights,
    base: f32,
    wide: f32,
}

impl LightField<'_> {
    fn new(l: &Lights, aspect: f32) -> Option<LightField<'_>> {
        (!l.list.is_empty() || l.ambient != 0.0).then(|| LightField {
            lights: l,
            base: 2f32.powf(l.ambient * if l.ambient < 0.0 { 2.6 } else { 1.0 }),
            wide: aspect,
        })
    }

    /// `m` is 1 on the subject. The background is further away and gets less light.
    fn apply(&self, p: [f32; 3], u: f32, v: f32, m: f32) -> [f32; 3] {
        let mut sum = [self.base; 3];
        let (wide, tall) = if self.wide > 1.0 {
            (self.wide, 1.0)
        } else {
            (1.0, 1.0 / self.wide)
        };
        for l in &self.lights.list {
            let (dx, dy) = ((u - l.x) * wide, (v - l.y) * tall);
            let r = 0.16 + 0.75 * l.soft;
            let d = (dx * dx + dy * dy) / (r * r);
            let near = 1.0 / (1.0 + d * 1.2 + d * d * 0.9);
            let power = l.power * 2.4 * near * (0.42 + 0.58 * m);
            for (s, c) in sum.iter_mut().zip(l.color) {
                *s += power * to_light(f32::from(c) / 255.0);
            }
        }
        std::array::from_fn(|k| {
            let v = p[k].max(0.0) * sum[k].powf(1.0 / 2.2);
            // Keep some drawing in very bright places.
            if v > 0.85 {
                0.85 + 0.15 * (1.0 - (-(v - 0.85) / 0.15 * 0.7).exp())
            } else {
                v
            }
        })
    }
}

fn mix(p: &mut Pixels, to: &Pixels, t: f32) {
    p.data
        .par_chunks_exact_mut(4096)
        .zip(to.data.par_chunks_exact(4096))
        .for_each(|(a, b)| {
            for (a, b) in a.iter_mut().zip(b) {
                *a = (f32::from(*a) + (f32::from(*b) - f32::from(*a)) * t + 0.5) as u8;
            }
        });
    let done = p.data.len() / 4096 * 4096;
    for (a, b) in p.data[done..].iter_mut().zip(&to.data[done..]) {
        *a = (f32::from(*a) + (f32::from(*b) - f32::from(*a)) * t + 0.5) as u8;
    }
}

/// Soft focus with a Gaussian of this size, all colours at once.
pub fn blur(p: &Pixels, radius: f32) -> Pixels {
    // Three box blurs come close to a Gaussian. Large ones are done on a smaller copy.
    let s = (radius / 6.0).max(1.0);
    let (w, h) = (
        ((p.w as f32 / s) as u32).max(1),
        ((p.h as f32 / s) as u32).max(1),
    );
    let Some(small) = resized(p, w, h) else {
        return p.clone();
    };
    let r = ((radius / s) * 0.9).round().max(1.0) as usize;
    let planes: Vec<Vec<f32>> = (0..4)
        .into_par_iter()
        .map(|k| {
            let v: Vec<f32> = small
                .data
                .iter()
                .skip(k)
                .step_by(4)
                .map(|v| f32::from(*v))
                .collect();
            (0..3).fold(v, |v, _| box_blur(&v, w as usize, h as usize, r))
        })
        .collect();
    let data = (0..(w * h) as usize)
        .flat_map(|i| [0, 1, 2, 3].map(|k| (planes[k][i] + 0.5) as u8))
        .collect();
    let small = Pixels { w, h, data };
    resized(&small, p.w, p.h).unwrap_or(small)
}

fn sharpen(p: &mut Pixels, amount: f32, radius: f32) {
    let soft = blur_small(p, radius);
    let k = if amount > 0.0 { amount * 1.6 } else { amount };
    p.data
        .par_chunks_exact_mut(4)
        .zip(soft.par_chunks_exact(3))
        .for_each(|(c, s)| {
            for i in 0..3 {
                let v = f32::from(c[i]);
                c[i] = (v + (v - s[i]) * k + 0.5).clamp(0.0, 255.0) as u8;
            }
        });
}

/// A real Gaussian for small sizes, three values per pixel.
fn blur_small(p: &Pixels, sigma: f32) -> Vec<f32> {
    let r = (sigma * 2.6).ceil().max(1.0) as isize;
    let mut k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    let (w, h) = (p.w as usize, p.h as usize);
    let mut mid = vec![0.0; w * h * 3];
    mid.par_chunks_exact_mut(w * 3)
        .enumerate()
        .for_each(|(y, row)| {
            let src = &p.data[y * w * 4..][..w * 4];
            for x in 0..w {
                for (i, k) in k.iter().enumerate() {
                    let at = (x as isize + i as isize - r).clamp(0, w as isize - 1) as usize * 4;
                    for c in 0..3 {
                        row[x * 3 + c] += f32::from(src[at + c]) * k;
                    }
                }
            }
        });
    let mut out = vec![0.0; w * h * 3];
    out.par_chunks_exact_mut(w * 3)
        .enumerate()
        .for_each(|(y, row)| {
            for (i, k) in k.iter().enumerate() {
                let at = (y as isize + i as isize - r).clamp(0, h as isize - 1) as usize;
                for (o, v) in row.iter_mut().zip(&mid[at * w * 3..][..w * 3]) {
                    *o += v * k;
                }
            }
        });
    out
}

/// Exchange everything that does not belong to the subject.
fn replace(p: &mut Pixels, mask: &Mask, map: &Affine, how: &Behind) {
    let (w, h) = (p.w, p.h);
    let back = match how {
        Behind::Blur(n) => {
            let radius = n * w.max(h) as f32 * 0.035 + 0.5;
            Some(blur_behind(p, mask, map, radius))
        }
        Behind::Photo(q) => {
            // Fill the frame without stretching.
            let s = (w as f32 / q.w as f32).max(h as f32 / q.h as f32);
            let (cw, ch) = (w as f32 / s / q.w as f32, h as f32 / s / q.h as f32);
            let f = Frame {
                crop: [
                    0.5 - cw / 2.0,
                    0.5 - ch / 2.0,
                    0.5 + cw / 2.0,
                    0.5 + ch / 2.0,
                ],
                ..Default::default()
            };
            Some(frame(q, &f, &f.to_photo(q.w as f32, q.h as f32), w, h))
        }
        _ => None,
    };
    let wide = w as usize;
    p.data
        .par_chunks_exact_mut(wide * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, c) in row.chunks_exact_mut(4).enumerate() {
                let (u, v) = map.at((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let m = mask.at(u, v);
                if m >= 0.999 {
                    continue;
                }
                let to = match (how, &back) {
                    (Behind::Nothing, _) => {
                        c[3] = (f32::from(c[3]) * m + 0.5) as u8;
                        continue;
                    }
                    (Behind::Color(c), _) => *c,
                    (Behind::Grey, _) => {
                        let g = luma([c[0], c[1], c[2]].map(f32::from)) as u8;
                        [g; 3]
                    }
                    (_, Some(b)) => {
                        let at = (y * wide + x) * 4;
                        [b.data[at], b.data[at + 1], b.data[at + 2]]
                    }
                    _ => continue,
                };
                for k in 0..3 {
                    c[k] =
                        (f32::from(to[k]) + (f32::from(c[k]) - f32::from(to[k])) * m + 0.5) as u8;
                }
            }
        });
}

/// Blur only the background, so that the subject does not glow into it.
fn blur_behind(p: &Pixels, mask: &Mask, map: &Affine, radius: f32) -> Pixels {
    let (w, wide) = (p.w, p.w as usize);
    let mut q = p.clone();
    q.data
        .par_chunks_exact_mut(wide * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, c) in row.chunks_exact_mut(4).enumerate() {
                let (u, v) = map.at((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / p.h as f32);
                // The fourth value counts how much background there is.
                let k = 1.0 - mask.at(u, v) * 0.996;
                for c in c.iter_mut().take(3) {
                    *c = (f32::from(*c) * k + 0.5) as u8;
                }
                c[3] = (255.0 * k + 0.5) as u8;
            }
        });
    let mut b = blur(&q, radius);
    b.data.par_chunks_exact_mut(4).for_each(|c| {
        let k = 255.0 / f32::from(c[3].max(1));
        for c in c.iter_mut().take(3) {
            *c = (f32::from(*c) * k).min(255.0) as u8;
        }
        c[3] = 255;
    });
    b
}

/// Put ink (with premultiplied transparency) on top.
fn over(p: &mut [u8], ink: &[u8]) {
    p.par_chunks_exact_mut(4)
        .zip(ink.par_chunks_exact(4))
        .for_each(|(c, i)| {
            if i[3] > 0 {
                let k = 255 - u32::from(i[3]);
                for (c, i) in c.iter_mut().zip(i) {
                    *c = (u32::from(*i) + (u32::from(*c) * k + 127) / 255).min(255) as u8;
                }
            }
        });
}

/// How often every brightness occurs in red, green and blue.
pub fn histogram(p: &Pixels) -> [[u32; 256]; 3] {
    let mut h = [[0; 256]; 3];
    let step = (p.data.len() / 4 / 300_000).max(1);
    for c in p.data.chunks_exact(4).step_by(step) {
        for k in 0..3 {
            h[k][c[k] as usize] += 1;
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pixel has its own colour.
    fn photo(w: u32, h: u32) -> Arc<Pixels> {
        let data = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 255 / w) as u8, (y * 255 / h) as u8, 90, 255]
            })
            .collect();
        Arc::new(Pixels { w, h, data })
    }

    fn at(p: &Pixels, x: f32, y: f32) -> [u8; 3] {
        let (x, y) = ((x * p.w as f32) as u32, (y * p.h as f32) as u32);
        let i = ((y * p.w + x) * 4) as usize;
        [p.data[i], p.data[i + 1], p.data[i + 2]]
    }

    fn close(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 5)
    }

    #[test]
    fn no_wishes_no_change() {
        let p = photo(300, 200);
        let out = Work::new(p.clone()).render(&Edit::default(), 9999.0);
        assert!(out == *p);
    }

    #[test]
    fn turning_and_mirroring() {
        let p = photo(300, 200);
        let mut w = Work::new(p.clone());
        let mut e = Edit::default();
        e.frame.turn();
        let out = w.render(&e, 9999.0);
        assert_eq!((out.w, out.h), (200, 300));
        // What was at the lower left is now at the upper left.
        assert!(close(at(&out, 0.1, 0.1), at(&p, 0.1, 0.9)));
        assert!(close(at(&out, 0.9, 0.2), at(&p, 0.2, 0.1)));
        // Mirroring always acts on what is seen, however the photo was turned before.
        e.frame.angle = 7.0;
        e.frame.crop = [0.1, 0.2, 0.6, 0.9];
        for _ in 0..4 {
            let before = w.render(&e, 9999.0);
            for upside_down in [false, true] {
                let mut f = e.clone();
                f.frame.mirror(upside_down);
                let after = w.render(&f, 9999.0);
                for (x, y) in [(0.2, 0.3), (0.7, 0.8), (0.9, 0.1)] {
                    let (a, b) = if upside_down {
                        (x, 1.0 - y)
                    } else {
                        (1.0 - x, y)
                    };
                    assert!(
                        close(at(&after, a, b), at(&before, x, y)),
                        "turns {} upside_down {upside_down}: {:?} {:?}",
                        e.frame.turns,
                        at(&after, a, b),
                        at(&before, x, y)
                    );
                }
            }
            let mut f = e.clone();
            f.frame.turn();
            let after = w.render(&f, 9999.0);
            assert!(close(at(&after, 0.3, 0.2), at(&before, 0.2, 0.7)));
            e = f;
        }
    }

    #[test]
    fn crop_and_straighten_never_show_empty_corners() {
        let p = photo(400, 200);
        let mut e = Edit::default();
        e.frame.crop = [0.25, 0.5, 0.75, 1.0];
        let out = Work::new(p.clone()).render(&e, 9999.0);
        assert_eq!((out.w, out.h), (200, 100));
        assert!(close(at(&out, 0.5, 0.5), at(&p, 0.5, 0.75)));
        for angle in [-45.0f32, -12.0, 3.0, 45.0] {
            let f = Frame {
                angle,
                ..Default::default()
            };
            let m = f.to_photo(400.0, 200.0);
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let (u, v) = m.at(x, y);
                assert!((-0.001..=1.001).contains(&u) && (-0.001..=1.001).contains(&v));
            }
            let (x, y) = m.back().at(m.at(0.3, 0.8).0, m.at(0.3, 0.8).1);
            assert!((x - 0.3).abs() < 1e-3 && (y - 0.8).abs() < 1e-3);
        }
    }

    #[test]
    fn sliders_do_what_they_say() {
        let grey = |v: u8| {
            Arc::new(Pixels {
                w: 64,
                h: 64,
                data: [v, v, v, 255].repeat(64 * 64),
            })
        };
        let look = |v: u8, f: fn(&mut Tone)| {
            let mut e = Edit::default();
            f(&mut e.tone);
            at(&Work::new(grey(v)).render(&e, 99.0), 0.5, 0.5)
        };
        assert!(look(100, |t| t.exposure = 0.5)[0] > 130);
        assert!(look(100, |t| t.exposure = -0.5)[0] < 80);
        assert!(look(100, |t| t.brightness = 0.5)[0] > 115);
        assert!(look(60, |t| t.contrast = 0.8)[0] < 50 && look(190, |t| t.contrast = 0.8)[0] > 200);
        assert!(look(40, |t| t.shadows = 0.8)[0] > 55);
        assert_eq!(look(220, |t| t.shadows = 0.8)[0], 220);
        assert!(look(220, |t| t.highlights = -0.8)[0] < 205);
        assert_eq!(look(40, |t| t.highlights = -0.8)[0], 40);
        let warm = look(128, |t| t.warmth = 0.6);
        assert!(warm[0] > warm[1] && warm[1] > warm[2]);
        let green = look(128, |t| t.tint = -0.6);
        assert!(green[1] > green[0] && green[1] > green[2]);
        let mut e = Edit::default();
        e.tone.saturation = -1.0;
        let c = at(&Work::new(photo(64, 64)).render(&e, 99.0), 0.9, 0.2);
        assert!(c[0].abs_diff(c[1]) <= 1 && c[1].abs_diff(c[2]) <= 1);
        e = Edit::default();
        e.tone.vignette = 1.0;
        let v = Work::new(grey(200)).render(&e, 99.0);
        assert!(at(&v, 0.5, 0.5)[0] == 200 && at(&v, 0.01, 0.01)[0] < 70);
    }

    #[test]
    fn auto_stretches_a_dull_photo_only() {
        let dull = Arc::new(Pixels {
            w: 100,
            h: 100,
            data: (0..10_000u32)
                .flat_map(|i| {
                    let v = (90 + i % 100 * 60 / 100) as u8;
                    [v, v, v, 255]
                })
                .collect(),
        });
        let e = Edit {
            auto: 1.0,
            ..Default::default()
        };
        let out = Work::new(dull).render(&e, 999.0);
        assert!(at(&out, 0.99, 0.5)[0] as i32 - at(&out, 0.01, 0.5)[0] as i32 > 85);
    }

    #[test]
    fn background_goes_and_subject_stays() {
        let p = photo(200, 100);
        let mut m = Mask::new(200, 100, 0.0);
        brush(&mut m, (0.3, 0.5), (0.7, 0.5), 0.1, 0.5, true);
        assert!(m.at(0.5, 0.5) > 0.99 && m.at(0.5, 0.95) < 0.01 && m.at(0.9, 0.5) < 0.01);
        let mut e = Edit::default();
        e.back.mask = Some(Arc::new(m));
        e.back.how = Behind::Nothing;
        let out = Work::new(p.clone()).render(&e, 999.0);
        assert_eq!(out.data[(5 * 200 + 5) * 4 + 3], 0);
        assert_eq!(out.data[(50 * 200 + 100) * 4 + 3], 255);
        for how in [
            Behind::Color([10, 200, 30]),
            Behind::Photo(Arc::new(Pixels {
                w: 2,
                h: 2,
                data: [10, 200, 30, 255].repeat(4),
            })),
        ] {
            e.back.how = how;
            let out = Work::new(p.clone()).render(&e, 999.0);
            assert!(close(at(&out, 0.03, 0.05), [10, 200, 30]));
            assert!(close(at(&out, 0.5, 0.5), at(&p, 0.5, 0.5)));
        }
        e.back.how = Behind::Blur(1.0);
        let out = Work::new(p.clone()).render(&e, 999.0);
        assert!(close(at(&out, 0.5, 0.5), at(&p, 0.5, 0.5)));
        assert_ne!(at(&out, 0.01, 0.02), at(&p, 0.01, 0.02));
    }

    #[test]
    fn drawings_stay_on_the_photo_when_it_turns() {
        let p = Arc::new(Pixels {
            w: 200,
            h: 100,
            data: [255u8; 4].repeat(200 * 100),
        });
        let mut w = Work::new(p);
        let mark = |shape, f: &Frame| Mark {
            shape,
            color: [255, 0, 0],
            size: 0.05,
            to_photo: f.to_photo(200.0, 100.0),
            aspect: 2.0,
        };
        let mut e = Edit::default();
        let pen = Shape::Pen(vec![(0.1, 0.2), (0.15, 0.2), (0.3, 0.2)]);
        let text = Shape::Text((0.5, 0.6), "Hi <3".into());
        e.marks = Arc::new(vec![mark(pen, &e.frame), mark(text, &e.frame)]);
        let out = w.render(&e, 999.0);
        assert!(close(at(&out, 0.2, 0.2), [255, 0, 0]));
        assert!(close(at(&out, 0.2, 0.5), [255, 255, 255]));
        let red = |p: &Pixels, y0: u32| {
            let from = (y0 * p.w * 4) as usize;
            p.data[from..].chunks(4).filter(|c| c[1] < 90).count()
        };
        assert!(red(&out, 55) > 30, "text has {} pixels", red(&out, 55));
        e.frame.turn();
        let out = w.render(&e, 999.0);
        assert!(close(at(&out, 0.8, 0.2), [255, 0, 0]));
    }

    #[test]
    fn lamps_light_up_their_place() {
        let p = Arc::new(Pixels {
            w: 100,
            h: 100,
            data: [120, 120, 120, 255].repeat(10_000),
        });
        for (name, ambient, list) in LIGHTS {
            let e = Edit {
                lights: Lights {
                    list: list.to_vec(),
                    ambient: *ambient,
                },
                ..Default::default()
            };
            let out = Work::new(p.clone()).render(&e, 999.0);
            let l = &list[0];
            let near = at(&out, l.x.min(0.98), l.y);
            let far = at(&out, 1.0 - l.x.clamp(0.02, 0.98), 0.98);
            let sum = |c: [u8; 3]| c.iter().map(|v| u32::from(*v)).sum::<u32>();
            assert!(sum(near) > sum(far), "{name}: {near:?} {far:?}");
        }
    }
}
