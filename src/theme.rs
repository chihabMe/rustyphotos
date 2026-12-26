//! Colours, type, icons and the small controls everything else is built from.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Galley,
    Mesh, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo,
    epaint::{Shadow, text::VariationCoords},
    pos2,
    text::{LayoutJob, TextFormat, TextWrapping},
    vec2,
};

/// Lucide icons, https://lucide.dev. The font in `assets` holds only the ones used here.
pub mod icon {
    pub const PHOTOS: char = '\u{e5c8}';
    pub const NO_PHOTO: char = '\u{e1bf}';
    pub const VIDEOS: char = '\u{e0d4}';
    pub const FOLDER: char = '\u{e0dc}';
    pub const FOLDER_OPEN: char = '\u{e246}';
    pub const FOLDER_PLUS: char = '\u{e0de}';
    pub const RIGHT: char = '\u{e073}';
    pub const LEFT: char = '\u{e072}';
    pub const CLOSE: char = '\u{e1b1}';
    pub const TRASH: char = '\u{e18d}';
    pub const INFO: char = '\u{e0fe}';
    pub const PLAY: char = '\u{e13f}';
    pub const PAUSE: char = '\u{e131}';
    pub const ROTATE: char = '\u{e14c}';
    pub const IMPORT: char = '\u{e0b6}';
    pub const SUN: char = '\u{e17b}';
    pub const MOON: char = '\u{e121}';
    pub const SYSTEM: char = '\u{e120}';
    pub const FULLSCREEN: char = '\u{e115}';
    pub const WINDOW: char = '\u{e11d}';
    pub const CALENDAR: char = '\u{e2b8}';
    pub const CAMERA: char = '\u{e068}';
    pub const APERTURE: char = '\u{e044}';
    pub const SIDEBAR: char = '\u{e12d}';
    pub const BACK: char = '\u{e04c}';
    pub const CHECK: char = '\u{e070}';
    pub const PLACE: char = '\u{e114}';
    pub const SORT: char = '\u{e380}';
    pub const SMALL: char = '\u{e0ec}';
    pub const LARGE: char = '\u{e503}';
    pub const PLUS: char = '\u{e140}';
    pub const MINUS: char = '\u{e11f}';
    pub const FILE: char = '\u{e31c}';
}

#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub bg: Color32,
    pub side: Color32,
    /// Cards, menus and buttons.
    pub raised: Color32,
    pub hover: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub line: Color32,
    pub accent: Color32,
    /// Quiet background of whatever is switched on.
    pub soft: Color32,
    pub empty: Color32,
    pub danger: Color32,
    pub shadow: Color32,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Look {
    pub const DARK: Look = Look {
        bg: rgb(0x0e0e10),
        side: rgb(0x151518),
        raised: rgb(0x222226),
        hover: rgb(0x232328),
        text: rgb(0xf3f3f5),
        dim: rgb(0xa0a0aa),
        faint: rgb(0x6c6c76),
        line: rgb(0x2a2a30),
        accent: rgb(0xff7d4a),
        soft: rgb(0x33221b),
        empty: rgb(0x1c1c20),
        danger: rgb(0xe5484d),
        shadow: Color32::from_black_alpha(120),
    };
    pub const LIGHT: Look = Look {
        bg: rgb(0xffffff),
        side: rgb(0xf6f5f4),
        raised: rgb(0xffffff),
        hover: rgb(0xebeae8),
        text: rgb(0x1a1a1c),
        dim: rgb(0x66666e),
        faint: rgb(0x92929a),
        line: rgb(0xe3e2df),
        accent: rgb(0xd4501c),
        soft: rgb(0xfbe6dc),
        empty: rgb(0xefeeec),
        danger: rgb(0xd13438),
        shadow: Color32::from_black_alpha(38),
    };

    /// Between dark (0) and light (1), for a soft change of theme.
    pub fn mix(t: f32) -> Look {
        let (a, b) = (Look::DARK, Look::LIGHT);
        if t <= 0.0 {
            return a;
        } else if t >= 1.0 {
            return b;
        }
        let m = |a: Color32, b: Color32| a.lerp_to_gamma(b, t);
        Look {
            bg: m(a.bg, b.bg),
            side: m(a.side, b.side),
            raised: m(a.raised, b.raised),
            hover: m(a.hover, b.hover),
            text: m(a.text, b.text),
            dim: m(a.dim, b.dim),
            faint: m(a.faint, b.faint),
            line: m(a.line, b.line),
            accent: m(a.accent, b.accent),
            soft: m(a.soft, b.soft),
            empty: m(a.empty, b.empty),
            danger: m(a.danger, b.danger),
            shadow: m(a.shadow, b.shadow),
        }
    }

    /// Hand the colours to the menus, tips and dialogs that egui draws itself.
    pub fn apply(&self, ctx: &egui::Context) {
        ctx.all_styles_mut(|s| {
            let v = &mut s.visuals;
            v.panel_fill = self.bg;
            v.window_fill = self.raised;
            v.window_stroke = Stroke::new(1.0, self.line);
            v.window_corner_radius = 14.into();
            v.menu_corner_radius = 12.into();
            v.override_text_color = Some(self.text);
            v.popup_shadow = self.shade(24);
            v.window_shadow = self.shade(48);
            s.spacing.menu_margin = 6.into();
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.scroll = egui::style::ScrollStyle::thin();
            s.interaction.selectable_labels = false;
            s.interaction.tooltip_delay = 0.45;
        });
    }

    pub fn shade(&self, blur: u8) -> Shadow {
        Shadow {
            offset: [0, (blur / 4) as i8],
            blur,
            spread: 0,
            color: self.shadow,
        }
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let mut add = |name: &str, data: &'static [u8]| {
        f.font_data
            .insert(name.into(), Arc::new(FontData::from_static(data)));
    };
    add("inter", include_bytes!("../assets/Inter.ttf"));
    add("icons", include_bytes!("../assets/icons.ttf"));
    f.families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".into());
    f.families
        .insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    ctx.set_fonts(f);
}

// ---- text ---------------------------------------------------------------

pub const REGULAR: f32 = 420.0;
pub const MEDIUM: f32 = 520.0;
pub const BOLD: f32 = 650.0;

pub fn format(size: f32, weight: f32, color: Color32) -> TextFormat {
    TextFormat {
        font_id: FontId::proportional(size),
        color,
        // Large text looks better slightly tighter.
        extra_letter_spacing: if size >= 18.0 { -0.018 * size } else { 0.0 },
        coords: VariationCoords::new([(b"wght", weight), (b"opsz", size.clamp(14.0, 32.0))]),
        ..Default::default()
    }
}

/// One line, cut off with dots when it does not fit.
pub fn line(
    p: &Painter,
    s: &str,
    size: f32,
    weight: f32,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(s, 0.0, format(size, weight, color));
    job.wrap = TextWrapping::truncate_at_width(width.max(8.0));
    p.layout_job(job)
}

/// Write one line and return the space it took.
pub fn write(
    p: &Painter,
    at: Pos2,
    align: Align2,
    s: &str,
    size: f32,
    weight: f32,
    color: Color32,
) -> Rect {
    let g = line(p, s, size, weight, color, f32::INFINITY);
    let r = align.anchor_size(at, g.size());
    p.galley(r.min, g, color);
    r
}

/// Text over several lines, inside a normal layout.
pub fn paragraph(ui: &mut Ui, s: &str, size: f32, weight: f32, color: Color32) -> Response {
    let mut job = LayoutJob::default();
    job.append(s, 0.0, format(size, weight, color));
    job.wrap.max_width = ui.available_width();
    ui.add(egui::Label::new(job).selectable(false))
}

pub fn draw_icon(p: &Painter, center: Pos2, c: char, size: f32, color: Color32) {
    let font = FontId::new(size, FontFamily::Name("icons".into()));
    p.text(center, Align2::CENTER_CENTER, c, font, color);
}

// ---- shapes -------------------------------------------------------------

/// A colour running into another one, from top to bottom or from left to right.
pub fn fade(p: &Painter, r: Rect, from: Color32, to: Color32, down: bool) {
    let mut m = Mesh::default();
    let c = if down {
        [from, from, to, to]
    } else {
        [from, to, to, from]
    };
    for (at, c) in [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ]
    .into_iter()
    .zip(c)
    {
        m.colored_vertex(at, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
}

/// Something that floats above the photos.
pub fn float(p: &Painter, look: &Look, r: Rect, radius: impl Into<CornerRadius>) {
    let radius = radius.into();
    p.add(look.shade(18).as_shape(r, radius));
    p.rect(
        r,
        radius,
        look.raised,
        Stroke::new(1.0, look.line),
        StrokeKind::Inside,
    );
}

pub fn play_badge(p: &Painter, at: Pos2, r: f32) {
    p.circle_filled(at, r, Color32::from_black_alpha(140));
    p.circle_stroke(at, r, Stroke::new(1.0, Color32::from_white_alpha(60)));
    let c = |x: f32, y: f32| at + vec2(x, y) * r;
    let shape = vec![c(-0.26, -0.42), c(0.46, 0.0), c(-0.26, 0.42)];
    p.add(Shape::convex_polygon(shape, Color32::WHITE, Stroke::NONE));
}

// ---- motion -------------------------------------------------------------

/// Fast at first, then settling. `t` runs from 0 to 1.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}

pub fn mix_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * t, a.max + (b.max - a.max) * t)
}

// ---- controls -----------------------------------------------------------

fn named(r: &Response, name: &str) {
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
}

/// Square button with only an icon. The tip says what it does.
pub fn icon_button(ui: &mut Ui, look: &Look, c: char, tip: &str, on: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    named(&resp, tip);
    let h = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let p = ui.painter();
    let back = if on { look.soft } else { look.hover };
    let strength = if on { 1.0 } else { h };
    let press = if resp.is_pointer_button_down_on() {
        1.5
    } else {
        0.0
    };
    p.rect_filled(r.shrink(1.0 + press), 9.0, back.gamma_multiply(strength));
    let color = if on {
        look.accent
    } else {
        look.dim.lerp_to_gamma(look.text, h)
    };
    draw_icon(p, r.center(), c, 18.0, color);
    resp.on_hover_text(tip)
}

/// Round button that floats on a photo.
pub fn round_button(ui: &mut Ui, look: &Look, c: char, tip: &str, size: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    named(&resp, tip);
    let h = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let p = ui.painter();
    p.circle(
        r.center(),
        size / 2.0 - 1.0 + h,
        Color32::from_black_alpha(120).lerp_to_gamma(look.raised, h),
        Stroke::new(1.0, Color32::from_white_alpha(28)),
    );
    draw_icon(p, r.center(), c, size * 0.46, look.text);
    resp.on_hover_text(tip)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Main,
    Danger,
    Plain,
}

pub fn button(ui: &mut Ui, look: &Look, c: Option<char>, label: &str, kind: Kind) -> Response {
    sized_button(ui, look, c, label, kind, 0.0)
}

pub fn sized_button(
    ui: &mut Ui,
    look: &Look,
    c: Option<char>,
    label: &str,
    kind: Kind,
    min_width: f32,
) -> Response {
    let (fill, over, color) = match kind {
        Kind::Main => (look.accent, look.text, rgb(0xffffff)),
        Kind::Danger => (look.danger, look.text, rgb(0xffffff)),
        Kind::Plain => (look.text.gamma_multiply(0.08), look.text, look.text),
    };
    let g = line(ui.painter(), label, 13.5, 560.0, color, f32::INFINITY);
    let extra = if c.is_some() { 25.0 } else { 0.0 };
    let size = vec2((g.size().x + extra + 32.0).max(min_width), 36.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    named(&resp, label);
    let h = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let p = ui.painter();
    let r = if resp.is_pointer_button_down_on() {
        r.shrink(1.0)
    } else {
        r
    };
    p.rect_filled(r, 10.0, fill.lerp_to_gamma(over, h * 0.1));
    if resp.has_focus() {
        let s = Stroke::new(2.0, look.accent);
        p.rect_stroke(r.expand(2.0), 12.0, s, StrokeKind::Outside);
    }
    let left = r.center().x - (g.size().x + extra) / 2.0;
    if let Some(c) = c {
        draw_icon(p, pos2(left + 8.5, r.center().y), c, 17.0, color);
    }
    p.galley(
        pos2(left + extra, r.center().y - g.size().y / 2.0),
        g,
        color,
    );
    resp
}

/// Returns true while the value changes.
pub fn slider(
    ui: &mut Ui,
    look: &Look,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    width: f32,
    tip: &str,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::slider(true, f64::from(*value), tip));
    let track = Rect::from_center_size(r.center(), vec2(width - 14.0, 4.0));
    let mut changed = false;
    if let Some(m) = resp.interact_pointer_pos()
        && (resp.dragged() || resp.is_pointer_button_down_on() || resp.clicked())
    {
        let t = ((m.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let new = range.start() + (range.end() - range.start()) * t;
        changed = (new - *value).abs() > 0.01;
        *value = new;
    }
    let t = ((*value - range.start()) / (range.end() - range.start())).clamp(0.0, 1.0);
    let x = track.left() + track.width() * t;
    let busy = resp.hovered() || resp.dragged();
    let h = ui.ctx().animate_bool_responsive(resp.id, busy);
    let p = ui.painter();
    p.rect_filled(track, 2.0, look.line.lerp_to_gamma(look.faint, 0.35));
    let done = Rect::from_min_max(track.min, pos2(x, track.max.y));
    p.rect_filled(done, 2.0, look.dim.lerp_to_gamma(look.accent, h));
    let knob = Rect::from_center_size(pos2(x, track.center().y), Vec2::splat(13.0 + 2.0 * h));
    p.add(look.shade(6).as_shape(knob, 8));
    let ring = Stroke::new(1.0, look.shadow);
    p.circle(knob.center(), knob.width() / 2.0, Color32::WHITE, ring);
    resp.on_hover_text(tip);
    changed
}

/// A few icons of which one is switched on. Returns the one that was clicked.
pub fn choice(ui: &mut Ui, look: &Look, items: &[(char, &str)], on: usize) -> Option<usize> {
    const W: f32 = 34.0;
    let size = vec2(W * items.len() as f32 + 6.0, 32.0);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(r, 10.0, look.hover);
    let id = ui.scope_id().with("choice");
    let at = ui.ctx().animate_value_with_time(id, on as f32, 0.16);
    let cell = |i: f32| {
        Rect::from_min_size(
            pos2(r.left() + 3.0 + i * W, r.top() + 3.0),
            vec2(W, r.height() - 6.0),
        )
    };
    let knob = cell(at);
    ui.painter().add(look.shade(6).as_shape(knob, 8));
    let fill = look.raised.lerp_to_gamma(look.text, 0.06);
    ui.painter().rect_filled(knob, 8.0, fill);
    let mut out = None;
    for (i, (c, tip)) in items.iter().enumerate() {
        let r = cell(i as f32);
        let resp = ui.interact(r, id.with(i), Sense::click());
        named(&resp, tip);
        let color = if i == on || resp.hovered() {
            look.text
        } else {
            look.faint
        };
        draw_icon(ui.painter(), r.center(), *c, 15.0, color);
        if resp.on_hover_text(*tip).clicked() {
            out = Some(i);
        }
    }
    out
}

/// One line of a menu.
pub fn menu_item(ui: &mut Ui, look: &Look, label: &str, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(190.0, 34.0), Sense::click());
    named(&resp, label);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 8.0, look.hover);
    }
    let left = r.left_center();
    write(
        p,
        left + vec2(12.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        13.5,
        if on { MEDIUM } else { REGULAR },
        look.text,
    );
    if on {
        let at = r.right_center() - vec2(18.0, 0.0);
        draw_icon(p, at, icon::CHECK, 16.0, look.accent);
    }
    resp.clicked()
}
