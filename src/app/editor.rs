//! Changing a photo. Everything is only a list of wishes until it is saved: another
//! thread turns them into a picture for the screen, and later into the whole photo.

use std::sync::{Condvar, Mutex};

use rustyphotos::edit::{
    self, Affine, Behind, Edit, LIGHTS, Light, Lights, MAX_LIGHTS, Mark, Part, Shape, Tone, Work,
};
use rustyphotos::heal::{self, Patch};
use rustyphotos::mask::Mask;
use rustyphotos::{filters, smart};

use super::*;

const NIGHT: Look = Look::DARK;
const PANEL: f32 = 306.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tab {
    Crop,
    Adjust,
    Filters,
    Light,
    Back,
    Erase,
    Draw,
    Enlarge,
}

const TABS: [(Tab, char, &str, &str); 8] = [
    (Tab::Crop, icon::CROP, "Crop", "1"),
    (Tab::Adjust, icon::TUNE, "Adjust", "2"),
    (Tab::Filters, icon::FILTERS, "Filters", "3"),
    (Tab::Light, icon::LIGHT, "Light", "4"),
    (Tab::Back, icon::SUBJECT, "Background", "5"),
    (Tab::Erase, icon::ERASE, "Erase", "6"),
    (Tab::Draw, icon::MARKER, "Draw", "7"),
    (Tab::Enlarge, icon::ENLARGE, "Enlarge", "8"),
];

/// A repaired place, and the size of the photo it was made for.
struct Fix {
    patch: Patch,
    w: u32,
    h: u32,
}

/// One state of the photo. Undo goes from one to the other.
#[derive(Clone, Default)]
struct Step {
    edit: Edit,
    fixes: Vec<Arc<Fix>>,
}

/// Fast: large parts are the same only if they are the very same object.
fn same(a: &Step, b: &Step) -> bool {
    fn ptr<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
    let (x, y) = (&a.edit, &b.edit);
    let how = match (&x.back.how, &y.back.how) {
        (Behind::Photo(a), Behind::Photo(b)) => Arc::ptr_eq(a, b),
        (Behind::Photo(_), _) | (_, Behind::Photo(_)) => false,
        (a, b) => a == b,
    };
    how && x.frame == y.frame
        && x.auto == y.auto
        && x.tone == y.tone
        && x.filter == y.filter
        && x.strength == y.strength
        && x.lights == y.lights
        && ptr(&x.back.mask, &y.back.mask)
        && (Arc::ptr_eq(&x.marks, &y.marks) || x.marks.is_empty() && y.marks.is_empty())
        && a.fixes.len() == b.fixes.len()
        && a.fixes.iter().zip(&b.fixes).all(|(a, b)| Arc::ptr_eq(a, b))
}

// ---- the whole photo -------------------------------------------------------

/// The photo in full size, loaded when something needs it for the first time.
#[derive(Clone, Default)]
struct Whole(Arc<Mutex<Option<Arc<Pixels>>>>);

impl Whole {
    fn get(&self, p: &Photo) -> Result<Arc<Pixels>, String> {
        let mut g = self.0.lock().unwrap();
        if g.is_none() {
            *g = Some(Arc::new(decode::load(
                &p.path,
                p.orientation,
                u32::MAX,
                u32::MAX,
            )?));
        }
        Ok(g.as_ref().unwrap().clone())
    }

    fn fixed(&self, p: &Photo, fixes: &[Arc<Fix>]) -> Result<Arc<Pixels>, String> {
        let whole = self.get(p)?;
        if fixes.is_empty() {
            return Ok(whole);
        }
        let mut new = (*whole).clone();
        fixes.iter().for_each(|f| f.patch.put(&mut new));
        Ok(Arc::new(new))
    }

    fn finish(&self, p: &Photo, s: &Step) -> Result<Pixels, String> {
        let base = self.fixed(p, &s.fixes)?;
        Ok(Work::new(base).render(&s.edit, f32::INFINITY))
    }
}

/// The same repair on the smaller photo that is on screen.
fn put_small(p: &mut Pixels, f: &Fix) {
    let (sx, sy) = (p.w as f32 / f.w as f32, p.h as f32 / f.h as f32);
    let at = |v: u32, s: f32, max: u32| ((v as f32 * s).round() as u32).min(max);
    let q = &f.patch;
    let (x, y) = (at(q.x, sx, p.w), at(q.y, sy, p.h));
    let (x1, y1) = (at(q.x + q.pixels.w, sx, p.w), at(q.y + q.pixels.h, sy, p.h));
    if x1 > x
        && y1 > y
        && let Some(pixels) = rustyphotos::pixels::resized(&q.pixels, x1 - x, y1 - y)
    {
        Patch { x, y, pixels }.put(p);
    }
}

// ---- the thread that draws -------------------------------------------------

#[derive(Default)]
struct Wishes {
    next: Option<(u64, Step)>,
    quit: bool,
}

struct Drawn {
    no: u64,
    pixels: Pixels,
    bars: Bars,
}

struct Desk {
    wishes: Arc<(Mutex<Wishes>, Condvar)>,
    drawn: Receiver<Result<Drawn, String>>,
}

impl Desk {
    fn new(ctx: &egui::Context, photo: &Photo, max: u32) -> Desk {
        let wishes: Arc<(Mutex<Wishes>, Condvar)> = Arc::default();
        let (tx, drawn) = channel();
        let (w, ctx, p) = (wishes.clone(), ctx.clone(), photo.clone());
        std::thread::spawn(move || {
            let base = match decode::load(&p.path, p.orientation, max, max) {
                Ok(b) => Arc::new(b),
                Err(e) => {
                    let _ = tx.send(Err(e));
                    ctx.request_repaint();
                    return;
                }
            };
            let mut work = Work::new(base.clone());
            let mut fixed: Vec<Arc<Fix>> = Vec::new();
            loop {
                let (no, step) = {
                    let mut g = w.0.lock().unwrap();
                    loop {
                        if g.quit {
                            return;
                        }
                        // Only the newest wish counts.
                        if let Some(n) = g.next.take() {
                            break n;
                        }
                        g = w.1.wait(g).unwrap();
                    }
                };
                let known = fixed.len() == step.fixes.len()
                    && fixed
                        .iter()
                        .zip(&step.fixes)
                        .all(|(a, b)| Arc::ptr_eq(a, b));
                if !known {
                    fixed = step.fixes.clone();
                    let mut new = (*base).clone();
                    fixed.iter().for_each(|f| put_small(&mut new, f));
                    work = Work::new(Arc::new(new));
                }
                let pixels = work.render(&step.edit, f32::INFINITY);
                let bars = histogram(&pixels);
                if tx.send(Ok(Drawn { no, pixels, bars })).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Desk { wishes, drawn }
    }

    fn wish(&self, no: u64, s: Step) {
        self.wishes.0.lock().unwrap().next = Some((no, s));
        self.wishes.1.notify_one();
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.wishes.0.lock().unwrap().quit = true;
        self.wishes.1.notify_one();
    }
}

// ---- the editor ------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Pen,
    Marker,
    Line,
    Arrow,
    Rect,
    Oval,
    Text,
    Rub,
}

const TOOLS: [(Tool, char, &str); 8] = [
    (Tool::Pen, icon::BRUSH, "Pen"),
    (Tool::Marker, icon::MARKER, "Marker"),
    (Tool::Line, icon::LINE, "Line"),
    (Tool::Arrow, icon::ARROW, "Arrow"),
    (Tool::Rect, icon::SQUARE, "Box"),
    (Tool::Oval, icon::CIRCLE, "Oval"),
    (Tool::Text, icon::TEXT, "Text"),
    (Tool::Rub, icon::ERASE, "Rubber"),
];

/// Name and width divided by height. The first two are special.
const SHAPES: [(&str, f32); 10] = [
    ("Free", 0.0),
    ("Original", -1.0),
    ("Square", 1.0),
    ("Post 4:5", 0.8),
    ("Story 9:16", 9.0 / 16.0),
    ("Video 16:9", 16.0 / 9.0),
    ("Print 3:2", 1.5),
    ("4:3", 4.0 / 3.0),
    ("Banner 3:1", 3.0),
    ("Link 1.91:1", 1.91),
];

type P2 = (f32, f32);

struct Busy {
    what: &'static str,
    stop: Arc<AtomicBool>,
    /// From 0 to 1000.
    part: Arc<AtomicUsize>,
    since: Instant,
}

pub(super) struct Editor {
    photo: Photo,
    whole: Whole,
    desk: Desk,
    tab: Tab,
    now: Step,
    /// The last state in the history.
    kept: Step,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// What the desk was asked for last.
    asked: Option<(Step, u64)>,
    tex: Option<TextureHandle>,
    shown: u64,
    /// The size of what is on screen, in pixels of the photo.
    size: Vec2,
    bars: Bars,
    error: Option<String>,
    peek: bool,
    since: Instant,
    zoom: f32,
    pan: Vec2,
    /// Radius of the brush in points.
    brush: f32,
    keep: bool,
    stroke: Vec<egui::Pos2>,
    ratio: usize,
    upright: bool,
    grab: Option<(i8, i8, Part, P2)>,
    light: usize,
    tool: Tool,
    typing: Option<(P2, String, bool)>,
    /// A drawing that is on its way to the desk, and in which picture it will be.
    fresh: Option<(Mark, u64)>,
    looks: Vec<TextureHandle>,
    looks_asked: bool,
    busy: Option<Busy>,
    factor: f32,
    /// Colour and thickness, as they were in the last frame.
    pen: Option<rustyphotos::store::Pen>,
    leave: bool,
}

impl App {
    pub(super) fn edit(&mut self, ctx: &egui::Context, path: &Path) {
        let Some(photo) = self.find_photo(path).cloned() else {
            return;
        };
        if photo.is_video() || !photo.readable() {
            self.say("Only photos can be edited here. Videos can be shortened while they play.");
            return;
        }
        if self.viewer.is_none() {
            let Some(p) = self.position(path) else { return };
            self.selected = Some(p);
            let mut v = Viewer::new(p);
            v.born -= Duration::from_secs(1);
            self.viewer = Some(v);
        }
        if let Some(v) = &mut self.viewer {
            v.slideshow = None;
        }
        self.player = None;
        let side = ctx.input(|i| i.max_texture_side).min(16384) as f32;
        let screen = ctx.content_rect().size() * ctx.pixels_per_point();
        let max = screen.max_elem().clamp(1200.0, 2000.0).min(side) as u32;
        let known = self.loader.ready.get(&photo.key());
        let bars = known.map(|l| l.bars.clone()).unwrap_or_default();
        self.editor = Some(Box::new(Editor {
            desk: Desk::new(ctx, &photo, max),
            size: vec2(photo.w as f32, photo.h as f32),
            photo,
            whole: Whole::default(),
            tab: Tab::Adjust,
            now: Step::default(),
            kept: Step::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            asked: None,
            tex: None,
            shown: 0,
            bars,
            error: None,
            peek: false,
            since: Instant::now(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            brush: 26.0,
            keep: true,
            stroke: Vec::new(),
            ratio: 0,
            upright: false,
            grab: None,
            light: 0,
            tool: Tool::Pen,
            typing: None,
            fresh: None,
            looks: Vec::new(),
            looks_asked: false,
            busy: None,
            factor: 2.0,
            pen: None,
            leave: false,
        }));
    }

    pub(super) fn editor_view(&mut self, ui: &mut Ui) {
        let Some(mut e) = self.editor.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let area = ui.max_rect();
        let look = &NIGHT;
        e.receive(&ctx);
        let t = ease(e.since.elapsed().as_secs_f32() / 0.28);
        if t < 1.0 {
            ctx.request_repaint();
        }
        ui.painter()
            .rect_filled(area, 0.0, Color32::from_rgb(12, 12, 14));
        ui.interact(area, ui.scope_id().with("editor"), Sense::click());

        // The photo.
        let panel_w = PANEL.min(area.width() * 0.45);
        let second = if two_rows(area.width() - panel_w) {
            46.0
        } else {
            0.0
        };
        let stage = Rect::from_min_max(
            pos2(area.left() + 24.0, area.top() + 72.0 + second),
            pos2(area.right() - panel_w * t - 24.0, area.bottom() - 24.0),
        );
        let room = Rect::from_min_max(
            pos2(area.left(), area.top() + 62.0 + second),
            pos2(area.right() - panel_w, area.bottom()),
        );
        e.canvas(self, ui, stage, room);

        // Tools on the right.
        let panel = area
            .with_min_x(area.right() - panel_w)
            .translate(vec2(panel_w * (1.0 - t), 0.0));
        ui.painter().rect_filled(panel, 0.0, look.side);
        let edge = panel.with_max_x(panel.left() + 1.0);
        ui.painter().rect_filled(edge, 0.0, look.line);
        let mut p = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("panel")
                .max_rect(panel.shrink2(vec2(0.0, 12.0))),
        );
        p.set_clip_rect(panel);
        egui::ScrollArea::vertical()
            .id_salt(("tools", e.tab as u8))
            .auto_shrink([false, false])
            .show(&mut p, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(18, 4))
                    .show(ui, |ui| {
                        ui.set_width(panel_w - 40.0);
                        ui.spacing_mut().item_spacing.y = 6.0;
                        match e.tab {
                            Tab::Crop => e.crop_panel(ui),
                            Tab::Adjust => e.adjust_panel(ui),
                            Tab::Filters => e.filter_panel(self, ui),
                            Tab::Light => e.light_panel(self, ui),
                            Tab::Back => e.back_panel(self, ui),
                            Tab::Erase => e.erase_panel(ui),
                            Tab::Draw => e.draw_panel(self, ui),
                            Tab::Enlarge => e.enlarge_panel(self, ui),
                        }
                    });
            });

        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("bar")
                .max_rect(area.with_max_x(area.right() - panel_w * t)),
        );
        self.editor_bar(&mut bar, &mut e, panel);

        // A finished change goes into the history once the mouse is up.
        if !ctx.input(|i| i.pointer.any_down()) && !same(&e.now, &e.kept) {
            let old = std::mem::replace(&mut e.kept, e.now.clone());
            e.undo.push(old);
            e.redo.clear();
            if e.undo.len() > 100 {
                e.undo.remove(0);
            }
        }
        e.order();
        if !e.leave {
            self.editor = Some(e);
        }
        if self.editor.as_ref().is_some_and(|e| e.busy.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Back, tools, history and saving.
    fn editor_bar(&mut self, ui: &mut Ui, e: &mut Editor, panel: Rect) {
        let look = &NIGHT;
        let area = ui.max_rect();
        let ctx = ui.ctx().clone();
        let r = Rect::from_min_size(area.min + vec2(14.0, 13.0), Vec2::splat(38.0));
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
        let mut leave = round_button(&mut b, look, icon::BACK, "Back (Esc)", 38.0).clicked();

        // Tabs, with words where there is room for them.
        let low = two_rows(area.width());
        let (left, right) = match low {
            true => (area.left() + 14.0, area.right() - 14.0),
            false => (area.left() + 62.0, area.right() - 164.0),
        };
        let top = area.top() + if low { 60.0 } else { 11.0 };
        let room = (right - left) / TABS.len() as f32;
        let words = room > 84.0;
        let w = if words {
            room.min(96.0)
        } else {
            38.0f32.min((right - left) / 8.0)
        };
        let all = w * TABS.len() as f32;
        let x = (area.center().x - all / 2.0).clamp(left, (right - all).max(left));
        let back = Rect::from_min_size(pos2(x - 4.0, top), vec2(all + 8.0, 42.0));
        ui.painter().rect_filled(back, 13.0, look.side);
        let on = TABS.iter().position(|t| t.0 == e.tab).unwrap_or(0);
        let at = ctx.animate_value_with_time(egui::Id::unique("tab"), on as f32, 0.16);
        let knob = Rect::from_min_size(
            pos2(x + at * w, back.top() + 4.0),
            vec2(w, back.height() - 8.0),
        );
        ui.painter().rect_filled(knob, 10.0, look.soft);
        for (i, (tab, sign, name, key)) in TABS.iter().enumerate() {
            let r = Rect::from_min_size(
                pos2(x + i as f32 * w, back.top() + 4.0),
                vec2(w, back.height() - 8.0),
            );
            let resp = ui.interact(r, ui.scope_id().with(("tab", i)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, i == on, *name));
            let color = match (i == on, resp.hovered()) {
                (true, _) => look.accent,
                (_, true) => look.text,
                _ => look.dim,
            };
            let p = ui.painter();
            if words {
                let g = line(p, name, 12.5, MEDIUM, color, 80.0);
                // Only the chosen one shows its icon, if the word is long.
                let all = g.size().x + 20.0;
                if all < w - 1.0 {
                    let x = r.center().x - all / 2.0;
                    draw_icon(p, pos2(x + 7.0, r.center().y), *sign, 14.0, color);
                    p.galley(pos2(x + 20.0, r.center().y - g.size().y / 2.0), g, color);
                } else {
                    p.galley(r.center() - g.size() / 2.0, g, color);
                }
            } else {
                draw_icon(p, r.center(), *sign, 17.0, color);
            }
            if resp.on_hover_text(format!("{name} ({key})")).clicked() {
                e.go(*tab);
            }
        }

        // History.
        let r = Rect::from_min_size(
            pos2(area.right() - 152.0, area.top() + 15.0),
            vec2(144.0, 34.0),
        );
        let mut b = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        b.spacing_mut().item_spacing.x = 1.0;
        let mut undo = false;
        let mut redo = false;
        b.add_enabled_ui(!e.undo.is_empty(), |b| {
            undo = icon_button(b, look, icon::UNDO, "Undo (Ctrl Z)", false).clicked();
        });
        b.add_enabled_ui(!e.redo.is_empty(), |b| {
            redo = icon_button(b, look, icon::REDO, "Redo (Ctrl Y)", false).clicked();
        });
        let changed = !same(&e.now, &Step::default());
        b.add_enabled_ui(changed, |b| {
            if icon_button(b, look, icon::RESET, "Undo everything", false).clicked() {
                e.now = Step::default();
            }
            let tip = "Hold to see the photo as it was";
            let r = icon_button(b, look, icon::COMPARE, tip, e.peek);
            e.peek = r.is_pointer_button_down_on();
        });

        // Saving, at the bottom of the panel.
        let r = Rect::from_min_max(
            pos2(panel.left() + 18.0, panel.bottom() - 54.0),
            pos2(panel.right() - 18.0, panel.bottom() - 18.0),
        );
        let p = ui.ctx().layer_painter(ui.layer_id());
        let above = Rect::from_min_max(pos2(panel.left() + 1.0, r.top() - 34.0), panel.max);
        let clear = look.side.gamma_multiply(0.0);
        fade(&p, above.with_max_y(r.top() - 10.0), clear, look.side, true);
        p.rect_filled(above.with_min_y(r.top() - 10.0), 0.0, look.side);
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
        b.set_clip_rect(panel);
        let mut save = None;
        if let Some(busy) = &e.busy {
            let part = busy.part.load(Ordering::Relaxed) as f32 / 1000.0;
            let t = busy.since.elapsed().as_secs_f32();
            let mut s = format!("{}…", busy.what);
            if part > 0.04 && t > 3.0 {
                let left = t / part * (1.0 - part);
                s = match left {
                    l if l < 90.0 => format!("{s}   about {l:.0} s left"),
                    l => format!("{s}   about {:.0} min left", (l / 60.0).ceil()),
                };
            }
            write(
                &p,
                r.left_top(),
                Align2::LEFT_TOP,
                &s,
                12.5,
                MEDIUM,
                look.text,
            );
            let track = Rect::from_min_size(
                r.left_bottom() - vec2(0.0, 10.0),
                vec2(r.width() - 44.0, 4.0),
            );
            if part > 0.0 {
                progress(&p, look, track, part);
            } else {
                // Not known how long it takes: something moves from left to right.
                p.rect_filled(track, 2.0, look.line);
                let x = track.left() + track.width() * 0.7 * ((t * 1.6).sin() * 0.5 + 0.5);
                let bar = Rect::from_min_size(pos2(x, track.top()), vec2(track.width() * 0.3, 4.0));
                p.rect_filled(bar, 2.0, look.accent);
            }
            let x = Rect::from_min_size(r.right_top() - vec2(32.0, 0.0), Vec2::splat(34.0));
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(x));
            b.set_clip_rect(panel);
            if icon_button(&mut b, look, icon::CLOSE, "Stop", false).clicked() {
                busy.stop.store(true, Ordering::Relaxed);
                e.busy = None;
            }
            ctx.request_repaint();
        } else {
            let main = r.with_max_x(r.right() - 42.0);
            b.add_enabled_ui(changed, |b| {
                let mut c = b.new_child(egui::UiBuilder::new().max_rect(main));
                let sign = Some(icon::SAVE);
                let label = "Save a copy";
                if sized_button(&mut c, look, sign, label, Kind::Main, main.width()).clicked() {
                    save = Some(false);
                }
                let mut c =
                    b.new_child(egui::UiBuilder::new().max_rect(r.with_min_x(r.right() - 36.0)));
                let more = icon_button(&mut c, look, icon::DOWN, "More ways to save", false);
                egui::Popup::menu(&more)
                    .align(egui::RectAlign::TOP_END)
                    .gap(8.0)
                    .show(|ui| {
                        if menu_entry(ui, look, icon::SAVE, "Save a copy", "Ctrl S") {
                            save = Some(false);
                        }
                        if menu_entry(ui, look, icon::PAST, "Replace the original", "") {
                            save = Some(true);
                        }
                    });
            });
        }

        // Keys.
        if self.ask.is_none() && !ctx.egui_wants_keyboard_input() {
            undo |= with_ctrl(&ctx, Key::Z) && !ctx.input(|i| i.modifiers.shift);
            redo |= with_ctrl(&ctx, Key::Y)
                || with_ctrl(&ctx, Key::Z) && ctx.input(|i| i.modifiers.shift);
            if with_ctrl(&ctx, Key::S) && changed && e.busy.is_none() {
                save = Some(false);
            }
            leave |= pressed(&ctx, &[Key::Escape]).is_some();
            let digits = [
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
            ];
            for (k, t) in digits.iter().zip(TABS) {
                if pressed(&ctx, &[*k]).is_some() {
                    e.go(t.0);
                }
            }
            if pressed(&ctx, &[Key::OpenBracket]).is_some() {
                e.brush = (e.brush / 1.2).max(4.0);
            } else if pressed(&ctx, &[Key::CloseBracket]).is_some() {
                e.brush = (e.brush * 1.2).min(120.0);
            }
            if pressed(&ctx, &[Key::Num0]).is_some() {
                (e.zoom, e.pan) = (1.0, Vec2::ZERO);
            }
        }
        if undo && let Some(s) = e.undo.pop() {
            e.redo.push(std::mem::replace(&mut e.kept, s.clone()));
            e.now = s;
        } else if redo && let Some(s) = e.redo.pop() {
            e.undo.push(std::mem::replace(&mut e.kept, s.clone()));
            e.now = s;
        }
        match save {
            Some(true) => {
                self.ask = Some(Ask::Sure {
                    title: "Replace the original?".into(),
                    text: format!("The version from before is moved to the {BIN}."),
                    yes: "Replace".into(),
                    sign: icon::SAVE,
                    danger: false,
                    then: Box::new(|app, ctx| {
                        if let Some(mut e) = app.editor.take() {
                            app.save_edit(ctx, &mut e, true);
                            app.editor = Some(e);
                        }
                    }),
                });
            }
            Some(false) => self.save_edit(&ctx, e, false),
            None => {}
        }
        if leave {
            if changed {
                self.ask = Some(Ask::Sure {
                    title: "Leave without saving?".into(),
                    text: "Your changes to this photo would be lost.".into(),
                    yes: "Leave".into(),
                    sign: icon::EDIT,
                    danger: true,
                    then: Box::new(|app, _| app.close_editor()),
                });
            } else {
                e.leave = true;
            }
        }
    }

    pub(super) fn close_editor(&mut self) {
        if let Some(e) = self.editor.take()
            && let Some(b) = &e.busy
        {
            b.stop.store(true, Ordering::Relaxed);
        }
    }

    fn save_edit(&mut self, ctx: &egui::Context, e: &mut Editor, replace: bool) {
        let (photo, whole, step) = (e.photo.clone(), e.whole.clone(), e.now.clone());
        let busy = e.start("Saving");
        let stop = busy.stop.clone();
        self.later(
            ctx,
            move || {
                let p = whole.finish(&photo, &step)?;
                if stop.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                saving::save(&p, &photo.path, "edited", replace)
                    .map(|to| Some((photo.path.clone(), to)))
            },
            move |app, ctx, r: Result<_, String>| match r {
                Ok(Some((old, new))) => {
                    app.editor = None;
                    app.loader.clear();
                    app.arrived(ctx, replace.then_some(&*old), &new);
                    app.say(match replace {
                        true => format!("Saved. The version from before is in the {BIN}."),
                        false => format!("Saved as {}", file_name(&new)),
                    });
                }
                Ok(None) => {}
                Err(err) => {
                    if let Some(e) = &mut app.editor {
                        e.busy = None;
                    }
                    app.say(format!("Could not save: {err}"));
                }
            },
        );
    }
}

/// In a narrow window the tools get a row of their own.
fn two_rows(width: f32) -> bool {
    width - 226.0 < TABS.len() as f32 * 34.0
}

impl Editor {
    pub(super) fn describe(&self) -> String {
        format!(
            "{:?} undo={} redo={} crop={:?} fixes={} marks={} busy={}",
            self.tab,
            self.undo.len(),
            self.redo.len(),
            self.now.edit.frame.crop,
            self.now.fixes.len(),
            self.now.edit.marks.len(),
            self.busy.as_ref().map_or("no", |b| b.what),
        )
    }

    fn start(&mut self, what: &'static str) -> &Busy {
        self.busy = Some(Busy {
            what,
            stop: Arc::default(),
            part: Arc::default(),
            since: Instant::now(),
        });
        self.busy.as_ref().unwrap()
    }

    fn go(&mut self, tab: Tab) {
        self.finish_text();
        if self.tab != tab {
            self.tab = tab;
            self.stroke.clear();
            if tab == Tab::Crop {
                (self.zoom, self.pan) = (1.0, Vec2::ZERO);
            }
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(d) = self.desk.drawn.try_recv() {
            match d {
                Ok(d) => {
                    self.tex = Some(ctx.load_texture(
                        "edit",
                        viewer::color_image(&d.pixels),
                        egui::TextureOptions::LINEAR,
                    ));
                    self.bars = d.bars;
                    self.shown = d.no;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if self.fresh.as_ref().is_some_and(|f| self.shown >= f.1) {
            self.fresh = None;
        }
    }

    /// Ask for a new picture if anything has changed.
    fn order(&mut self) {
        let mut s = self.now.clone();
        if self.peek {
            s = Step {
                edit: Edit {
                    frame: s.edit.frame,
                    ..Edit::default()
                },
                fixes: Vec::new(),
            };
        }
        if self.tab == Tab::Crop {
            // All of the photo is visible while choosing a part of it.
            s.edit.frame.crop = edit::ALL;
        }
        if self.asked.as_ref().is_none_or(|a| !same(&a.0, &s)) {
            let no = self.asked.as_ref().map_or(1, |a| a.1 + 1);
            self.desk.wish(no, s.clone());
            self.asked = Some((s, no));
        }
    }

    fn photo_size(&self) -> (f32, f32) {
        (self.photo.w as f32, self.photo.h as f32)
    }

    /// Size of what is on screen, in pixels of the photo.
    fn result(&self) -> Vec2 {
        let (w, h) = self.photo_size();
        let mut f = self.now.edit.frame;
        if self.tab == Tab::Crop {
            f.crop = edit::ALL;
        }
        let (a, b) = f.size(w, h);
        vec2(a, b)
    }

    fn to_photo(&self) -> Affine {
        let (w, h) = self.photo_size();
        self.now.edit.frame.to_photo(w, h)
    }

    /// Radius of the brush as a part of the width of the photo.
    fn reach(&self, on: Rect) -> f32 {
        self.brush / on.width() * self.result().x / self.photo.w as f32
    }

    // ---- the photo and what happens on it -------------------------------

    fn canvas(&mut self, app: &mut App, ui: &mut Ui, stage: Rect, clip: Rect) {
        let ctx = ui.ctx().clone();
        let look = &NIGHT;
        let paint = ui.painter_at(clip);
        let resp = ui.interact(clip, ui.scope_id().with("canvas"), Sense::click_and_drag());
        // A change of size is followed softly, so that the photo does not jump.
        let goal = self.result();
        let k = 1.0 - (-ui.input(|i| i.stable_dt).min(0.05) * 22.0).exp();
        self.size = if (self.size - goal).length() < goal.length() * 0.002 {
            goal
        } else {
            ctx.request_repaint();
            self.size + (goal - self.size) * k
        };
        let fit = (stage.width() / self.size.x)
            .min(stage.height() / self.size.y)
            .min(4.0);
        let crop = self.tab == Tab::Crop;
        if !crop && let Some(m) = resp.hover_pos() {
            let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = pinch * (scroll * 0.004).exp();
            if (f - 1.0).abs() > 1e-4 {
                let new = (self.zoom * f).clamp(1.0, 16.0);
                let from = m - stage.center();
                self.pan = from - (from - self.pan) * (new / self.zoom);
                self.zoom = new;
            }
        }
        // The middle and right mouse buttons move the photo, whatever the tool is.
        let other = [egui::PointerButton::Middle, egui::PointerButton::Secondary];
        if other.iter().any(|b| resp.dragged_by(*b)) {
            self.pan += resp.drag_delta();
        }
        let size = self.size * fit * self.zoom;
        let room = ((size - stage.size()) / 2.0
            + Vec2::splat(if self.zoom > 1.01 { 60.0 } else { 0.0 }))
        .max(Vec2::ZERO);
        self.pan = self.pan.clamp(-room, room);
        let on = Rect::from_center_size(stage.center() + self.pan, size);

        if self.now.edit.back.how == Behind::Nothing || self.photo_has_holes() {
            checks(&paint, on.intersect(clip));
        }
        match (&self.tex, &self.error) {
            (Some(t), _) => {
                let mut s =
                    RectShape::filled(on, 0.0, Color32::WHITE).with_texture(t.id(), viewer::WHOLE);
                s.round_to_pixels = Some(false);
                paint.add(s);
            }
            (_, Some(e)) => {
                let s = format!("Cannot open this photo: {e}");
                let g = line(&paint, &s, 14.0, REGULAR, look.text, stage.width());
                paint.galley(stage.center() - g.size() / 2.0, g, look.text);
                return;
            }
            _ => {
                // Until it is ready, the version from the viewer does.
                let key = self.photo.key();
                let old = app.loader.ready.get(&key).map(|l| l.tex.clone());
                match old.or_else(|| app.textures.get(&key).map(|t| t.tex.clone())) {
                    Some(t) => paint.image(t.id(), on, viewer::WHOLE, Color32::WHITE),
                    None => paint.rect_filled(on, 0.0, look.empty),
                };
            }
        }
        if self.peek {
            let r = Rect::from_min_size(on.min.max(clip.min) + vec2(12.0, 12.0), vec2(64.0, 26.0));
            paint.rect_filled(r, 9.0, Color32::from_black_alpha(160));
            let mid = Align2::CENTER_CENTER;
            write(&paint, r.center(), mid, "Before", 12.5, MEDIUM, look.text);
            return;
        }
        // What is outside of the photo cannot be painted on, but strokes may begin there.
        let busy = self.busy.is_some();
        match self.tab {
            Tab::Crop => self.crop_tool(ui, &paint, on, &resp),
            Tab::Light => self.light_tool(ui, &paint, on),
            Tab::Erase if !busy => self.erase_tool(app, &ctx, &paint, on, &resp),
            Tab::Back if !busy && self.now.edit.back.how != Behind::Keep => {
                self.back_tool(&ctx, &paint, on, &resp);
            }
            Tab::Draw => self.draw_tool(app, ui, &paint, on, &resp),
            _ => {
                if resp.dragged_by(egui::PointerButton::Primary) {
                    self.pan += resp.drag_delta();
                }
                if resp.double_clicked() {
                    (self.zoom, self.pan) = (1.0, Vec2::ZERO);
                }
            }
        }
    }

    fn photo_has_holes(&self) -> bool {
        let e = self.photo.path.extension().unwrap_or_default();
        let e = e.to_string_lossy().to_lowercase();
        ["png", "webp", "svg", "gif", "ico"].contains(&e.as_str())
    }

    // ---- crop -----------------------------------------------------------

    fn locked(&self) -> Option<f32> {
        let r = SHAPES[self.ratio].1;
        let (w, h) = self.photo_size();
        let (tw, th) = self.now.edit.frame.turned(w, h);
        let r = match r {
            0.0 => return None,
            r if r < 0.0 => tw / th,
            r if self.upright => 1.0 / r,
            r => r,
        };
        // As it is in a square from 0 to 1.
        Some(r * th / tw)
    }

    fn crop_tool(&mut self, ui: &Ui, p: &egui::Painter, on: Rect, resp: &egui::Response) {
        let ctx = ui.ctx();
        let c = self.now.edit.frame.crop;
        let r = Rect::from_min_max(
            on.min + vec2(c[0], c[1]) * on.size(),
            on.min + vec2(c[2], c[3]) * on.size(),
        );
        let shade = Color32::from_black_alpha(if self.grab.is_some() { 120 } else { 170 });
        for q in [
            on.with_max_y(r.top()),
            on.with_min_y(r.bottom()),
            Rect::from_min_max(pos2(on.left(), r.top()), r.left_bottom()),
            Rect::from_min_max(r.right_top(), pos2(on.right(), r.bottom())),
        ] {
            p.rect_filled(q, 0.0, shade);
        }
        let white = Color32::from_white_alpha;
        let thin = Stroke::new(1.0, white(if self.grab.is_some() { 110 } else { 55 }));
        for i in 1..3 {
            let t = i as f32 / 3.0;
            p.vline(r.left() + r.width() * t, r.y_range(), thin);
            p.hline(r.x_range(), r.top() + r.height() * t, thin);
        }
        p.rect_stroke(r, 0.0, Stroke::new(1.5, white(230)), StrokeKind::Middle);
        let thick = Stroke::new(4.0, Color32::WHITE);
        let l = 18f32.min(r.width() / 3.0).min(r.height() / 3.0);
        for (at, x, y) in [
            (r.left_top(), 1.0, 1.0),
            (r.right_top(), -1.0, 1.0),
            (r.left_bottom(), 1.0, -1.0),
            (r.right_bottom(), -1.0, -1.0),
        ] {
            let at = at - vec2(x, y) * 1.5;
            p.line_segment([at - vec2(x * 2.0, 0.0), at + vec2(x * l, 0.0)], thick);
            p.line_segment([at - vec2(0.0, y * 2.0), at + vec2(0.0, y * l)], thick);
        }
        // Which part is the mouse at?
        let near = |a: f32, b: f32| (a - b).abs() < 16.0;
        let part = |m: egui::Pos2| -> Option<(i8, i8)> {
            if !r.expand(16.0).contains(m) {
                return None;
            }
            let x = match () {
                _ if near(m.x, r.left()) && m.x < r.center().x => -1,
                _ if near(m.x, r.right()) => 1,
                _ => 0,
            };
            let y = match () {
                _ if near(m.y, r.top()) && m.y < r.center().y => -1,
                _ if near(m.y, r.bottom()) => 1,
                _ => 0,
            };
            Some((x, y))
        };
        let mouse = resp.interact_pointer_pos().or(resp.hover_pos());
        let Some(m) = mouse else {
            self.grab = None;
            return;
        };
        let at = (m - on.min) / on.size();
        let hand = self.grab.map(|g| (g.0, g.1)).or_else(|| part(m));
        use egui::CursorIcon as C;
        if let Some(h) = hand {
            ctx.set_cursor_icon(match h {
                (0, 0) => C::Grab,
                (0, _) => C::ResizeVertical,
                (_, 0) => C::ResizeHorizontal,
                (a, b) if a == b => C::ResizeNwSe,
                _ => C::ResizeNeSw,
            });
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let start = ctx.input(|i| i.pointer.press_origin()).unwrap_or(m);
            let from = (start - on.min) / on.size();
            self.grab = part(start).map(|(x, y)| (x, y, c, (from.x, from.y)));
        }
        if !resp.dragged() {
            self.grab = None;
        }
        if let Some((x, y, start, from)) = self.grab {
            let by = (at.x - from.0, at.y - from.1);
            self.now.edit.frame.crop = drag(start, (x, y), by, self.locked());
        }
    }

    fn crop_panel(&mut self, ui: &mut Ui) {
        let look = &NIGHT;
        title(ui, look, "Crop and turn");
        let f = &mut self.now.edit.frame;
        let mut angle = f.angle;
        if wish(ui, look, "Straighten", &mut angle, -45.0..=45.0, 0.0, |v| {
            format!("{v:.1}°").replace('-', "−")
        }) {
            f.angle = angle;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let size = vec2((ui.available_width() - 18.0) / 4.0, 54.0);
            if tile(ui, look, icon::ROTATE_LEFT, "Left", false, size).clicked() {
                (0..3).for_each(|_| f.turn());
            }
            if tile(ui, look, icon::ROTATE, "Right", false, size).clicked() {
                f.turn();
            }
            if tile(ui, look, icon::FLIP, "Mirror", false, size).clicked() {
                f.mirror(false);
            }
            if tile(ui, look, icon::FLIP_DOWN, "Flip", false, size).clicked() {
                f.mirror(true);
            }
        });
        caption(ui, look, "Shape");
        let mut new = None;
        egui::Grid::new("shapes")
            .spacing(vec2(6.0, 6.0))
            .show(ui, |ui| {
                let w = (PANEL - 40.0 - 6.0) / 2.0;
                for (i, (name, r)) in SHAPES.iter().enumerate() {
                    let on = i == self.ratio;
                    let (cell, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, on, *name)
                    });
                    let p = ui.painter();
                    let back = match (on, resp.hovered()) {
                        (true, _) => look.soft,
                        (_, true) => look.hover,
                        _ => look.text.gamma_multiply(0.05),
                    };
                    p.rect_filled(cell, 10.0, back);
                    // A small picture of the shape.
                    let r = match *r {
                        r if r <= 0.0 => 1.3,
                        r if self.upright => 1.0 / r,
                        r => r,
                    };
                    let s = if r > 1.0 {
                        vec2(16.0, 16.0 / r)
                    } else {
                        vec2(16.0 * r, 16.0)
                    };
                    let color = if on { look.accent } else { look.dim };
                    let q = Rect::from_center_size(cell.left_center() + vec2(20.0, 0.0), s);
                    let line = Stroke::new(1.5, color);
                    p.rect_stroke(q, 2.0, line, StrokeKind::Middle);
                    let at = cell.left_center() + vec2(37.0, 0.0);
                    let text = if on { look.accent } else { look.text };
                    write(p, at, Align2::LEFT_CENTER, name, 12.5, MEDIUM, text);
                    if resp.clicked() {
                        new = Some(i);
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        if SHAPES[self.ratio].1 > 0.0 && SHAPES[self.ratio].1 != 1.0 {
            ui.add_space(4.0);
            let label = if self.upright {
                "Make it wide"
            } else {
                "Make it tall"
            };
            if button(ui, look, Some(icon::ROTATE), label, Kind::Plain).clicked() {
                self.upright = !self.upright;
                new = Some(self.ratio);
            }
        }
        if let Some(i) = new {
            if i != self.ratio {
                self.upright = false;
            }
            self.ratio = i;
            if let Some(r) = self.locked() {
                self.now.edit.frame.crop = shaped(self.now.edit.frame.crop, r);
            }
        }
        let (w, h) = self.photo_size();
        let (w, h) = self.now.edit.frame.size(w, h);
        ui.add_space(8.0);
        let s = format!("{w:.0} × {h:.0} pixels");
        paragraph(ui, &s, 12.5, REGULAR, look.dim);
    }

    // ---- light and colour -----------------------------------------------

    fn adjust_panel(&mut self, ui: &mut Ui) {
        let look = &NIGHT;
        title(ui, look, "Adjust");
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
        draw_bars(ui.painter(), r, &self.bars);
        ui.add_space(4.0);
        let e = &mut self.now.edit;
        let on = e.auto > 0.0;
        let w = ui.available_width();
        let (label, kind) = match on {
            true => ("Automatic is on", Kind::Plain),
            false => ("Improve automatically", Kind::Main),
        };
        if sized_button(ui, look, Some(icon::AUTO), label, kind, w).clicked() {
            e.auto = if on { 0.0 } else { 0.8 };
        }
        if on {
            wish(ui, look, "Strength", &mut e.auto, 0.0..=1.0, 0.8, percent);
        }
        let t = &mut e.tone;
        let mut group = |name: &str, list: &mut [(&str, &mut f32)]| {
            caption(ui, look, name);
            for (label, v) in list {
                wish(ui, look, label, v, -1.0..=1.0, 0.0, hundred);
            }
        };
        let Tone {
            exposure,
            brightness,
            contrast,
            highlights,
            shadows,
            vignette,
            saturation,
            warmth,
            tint,
            clarity,
            sharpness,
        } = t;
        group(
            "Light",
            &mut [
                ("Exposure", exposure),
                ("Brightness", brightness),
                ("Contrast", contrast),
                ("Highlights", highlights),
                ("Shadows", shadows),
                ("Vignette", vignette),
            ],
        );
        group(
            "Color",
            &mut [
                ("Saturation", saturation),
                ("Warmth", warmth),
                ("Tint", tint),
            ],
        );
        group(
            "Detail",
            &mut [("Clarity", clarity), ("Sharpness", sharpness)],
        );
        ui.add_space(64.0);
    }

    // ---- filters --------------------------------------------------------

    fn filter_panel(&mut self, app: &App, ui: &mut Ui) {
        let look = &NIGHT;
        let ctx = ui.ctx().clone();
        title(ui, look, "Filters");
        if !self.looks_asked {
            self.looks_asked = true;
            let p = self.photo.clone();
            app.later(
                &ctx,
                move || {
                    let base = Arc::new(decode::load(&p.path, p.orientation, 230, 230).ok()?);
                    let mut w = Work::new(base);
                    let all: Vec<Pixels> = (0..filters::names().len())
                        .map(|filter| {
                            let e = Edit {
                                filter,
                                ..Edit::default()
                            };
                            w.render(&e, f32::INFINITY)
                        })
                        .collect();
                    Some((p, all))
                },
                |app, ctx, r| {
                    if let Some((p, all)) = r
                        && let Some(e) = &mut app.editor
                        && e.photo.path == p.path
                    {
                        let load = |p: &Pixels| {
                            let o = egui::TextureOptions::LINEAR;
                            ctx.load_texture("look", viewer::color_image(p), o)
                        };
                        e.looks = all.iter().map(load).collect();
                    }
                },
            );
        }
        let e = &mut self.now.edit;
        if e.filter > 0 {
            wish(
                ui,
                look,
                "Strength",
                &mut e.strength,
                0.0..=1.0,
                1.0,
                percent,
            );
        }
        let w = (ui.available_width() - 16.0) / 3.0;
        let mut names = filters::names().enumerate();
        loop {
            let row: Vec<_> = names.by_ref().take(3).collect();
            if row.is_empty() {
                break;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (i, name) in row {
                    let (r, resp) = ui.allocate_exact_size(vec2(w, w + 22.0), Sense::click());
                    let on = e.filter == i;
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, on, name)
                    });
                    let h = ctx.animate_bool_responsive(resp.id, resp.hovered());
                    let p = ui.painter();
                    let q = r.with_max_y(r.top() + w);
                    match self.looks.get(i) {
                        Some(t) => {
                            let uv = cover(t.resolution_vec2(), q.size());
                            let uv =
                                Rect::from_center_size(uv.center(), uv.size() * (1.0 - 0.06 * h));
                            let s = RectShape::filled(q, 9.0, Color32::WHITE);
                            p.add(s.with_texture(t.id(), uv));
                        }
                        None => {
                            p.rect_filled(q, 9.0, look.empty);
                        }
                    }
                    if on {
                        let s = Stroke::new(2.5, look.accent);
                        p.rect_stroke(q.expand(1.0), 10.0, s, StrokeKind::Inside);
                    }
                    let color = if on { look.accent } else { look.dim };
                    let at = pos2(q.center().x, q.bottom() + 11.0);
                    write(p, at, Align2::CENTER_CENTER, name, 11.5, MEDIUM, color);
                    if resp.clicked() {
                        e.filter = i;
                        e.strength = 1.0;
                    }
                }
            });
        }
        ui.add_space(64.0);
    }

    // ---- lights ---------------------------------------------------------

    fn light_tool(&mut self, ui: &Ui, p: &egui::Painter, on: Rect) {
        let e = &mut self.now.edit;
        for (i, l) in e.lights.list.iter_mut().enumerate() {
            let at = on.min + vec2(l.x, l.y) * on.size();
            let r = Rect::from_center_size(at, Vec2::splat(44.0));
            let resp = ui.interact(r, ui.scope_id().with(("lamp", i)), Sense::click_and_drag());
            if resp.dragged() || resp.clicked() {
                self.light = i;
            }
            if resp.dragged() {
                let by = resp.drag_delta() / on.size();
                l.x = (l.x + by.x).clamp(-0.15, 1.15);
                l.y = (l.y + by.y).clamp(-0.15, 1.15);
            }
            let color = Color32::from_rgb(l.color[0], l.color[1], l.color[2]);
            let me = self.light == i;
            p.circle_filled(at, 15.0, Color32::from_black_alpha(110));
            p.circle(at, 9.0, color, Stroke::new(2.0, Color32::WHITE));
            let s = Stroke::new(if me { 2.0 } else { 1.0 }, Color32::WHITE);
            p.circle_stroke(at, if me { 17.0 } else { 14.0 }, s);
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
        }
    }

    fn light_panel(&mut self, app: &App, ui: &mut Ui) {
        let look = &NIGHT;
        title(ui, look, "Light");
        let e = &mut self.now.edit;
        let size = vec2((ui.available_width() - 12.0) / 3.0, 54.0);
        for row in LIGHTS.chunks(3) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (name, ambient, list) in row {
                    let l = Lights {
                        list: list.to_vec(),
                        ambient: *ambient,
                    };
                    let on = e.lights == l;
                    if tile(ui, look, icon::LIGHT, name, on, size).clicked() {
                        e.lights = if on { Lights::default() } else { l };
                        self.light = 0;
                    }
                }
            });
        }
        ui.add_space(4.0);
        let l = &mut e.lights;
        wish(
            ui,
            look,
            "Light in the room",
            &mut l.ambient,
            -1.0..=1.0,
            0.0,
            hundred,
        );
        caption(ui, look, "Lamps");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for i in 0..l.list.len() {
                let on = self.light == i;
                let name = format!("{}", i + 1);
                if tile(ui, look, icon::LIGHT, &name, on, vec2(54.0, 50.0)).clicked() {
                    self.light = i;
                }
            }
            if l.list.len() < MAX_LIGHTS
                && tile(ui, look, icon::PLUS, "Add", false, vec2(54.0, 50.0)).clicked()
            {
                l.list.push(Light {
                    x: 0.3 + 0.2 * l.list.len() as f32,
                    y: 0.3,
                    color: [255, 240, 220],
                    power: 0.6,
                    soft: 0.6,
                });
                self.light = l.list.len() - 1;
            }
        });
        if let Some(lamp) = l.list.get_mut(self.light) {
            ui.add_space(4.0);
            swatches(ui, look, &mut lamp.color);
            wish(ui, look, "Power", &mut lamp.power, 0.0..=1.0, 0.6, percent);
            wish(
                ui,
                look,
                "Softness",
                &mut lamp.soft,
                0.0..=1.0,
                0.6,
                percent,
            );
            if button(ui, look, Some(icon::TRASH), "Remove lamp", Kind::Plain).clicked() {
                l.list.remove(self.light);
                self.light = 0;
            }
            ui.add_space(4.0);
            let s = "Drag the lamps on the photo.";
            paragraph(ui, s, 12.5, REGULAR, look.dim);
        }
        let on = self.now.edit.back.mask.is_some();
        ui.add_space(6.0);
        if !self.now.edit.lights.list.is_empty() {
            if on {
                let s = "The lamps shine on the subject.";
                paragraph(ui, s, 12.5, REGULAR, look.dim);
            } else if self.busy.is_none()
                && button(
                    ui,
                    look,
                    Some(icon::SUBJECT),
                    "Only on the subject",
                    Kind::Plain,
                )
                .clicked()
            {
                self.find_subject(app, ui.ctx(), None);
            }
        }
        ui.add_space(64.0);
    }

    // ---- background -----------------------------------------------------

    /// Find out what is in front, and then change what is behind it.
    fn find_subject(&mut self, app: &App, ctx: &egui::Context, then: Option<Behind>) {
        let (photo, fixes, whole) = (
            self.photo.clone(),
            self.now.fixes.clone(),
            self.whole.clone(),
        );
        let stop = self.start("Finding the subject").stop.clone();
        let path = photo.path.clone();
        app.later(
            ctx,
            move || {
                let p = if fixes.is_empty() {
                    Arc::new(decode::load(&photo.path, photo.orientation, 1600, 1600)?)
                } else {
                    whole.fixed(&photo, &fixes)?
                };
                smart::subject(&p)
            },
            move |app, _, r| {
                let Some(e) = &mut app.editor else { return };
                if stop.load(Ordering::Relaxed) || e.photo.path != path {
                    return;
                }
                e.busy = None;
                match r {
                    Ok(m) if m.data.iter().any(|v| *v > 0.5) => {
                        e.now.edit.back.mask = Some(Arc::new(m));
                        if let Some(b) = then {
                            e.now.edit.back.how = b;
                        }
                    }
                    Ok(m) => {
                        // Nothing stands out: the user can paint it instead.
                        e.now.edit.back.mask = Some(Arc::new(Mask::new(m.w, m.h, 0.0)));
                        if let Some(b) = then {
                            e.now.edit.back.how = b;
                        }
                        app.say("No clear subject was found. Paint over it with the brush.");
                    }
                    Err(e) => app.say(format!("Could not find the subject: {e}")),
                }
            },
        );
    }

    fn back_panel(&mut self, app: &mut App, ui: &mut Ui) {
        let look = &NIGHT;
        let ctx = ui.ctx().clone();
        title(ui, look, "Background");
        let how = &self.now.edit.back.how;
        let kind = std::mem::discriminant(how);
        let list = [
            (icon::PHOTOS, "Keep", Behind::Keep),
            (icon::DROP, "Blur", Behind::Blur(0.5)),
            (icon::SCISSORS, "Remove", Behind::Nothing),
            (icon::PIPETTE, "Color", Behind::Color([255, 255, 255])),
            (icon::MOON, "Grey", Behind::Grey),
        ];
        let size = vec2((ui.available_width() - 12.0) / 3.0, 54.0);
        let mut want = None;
        for row in list.chunks(3) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (sign, name, b) in row {
                    let on = std::mem::discriminant(b) == kind;
                    if tile(ui, look, *sign, name, on, size).clicked() && !on {
                        want = Some(b.clone());
                    }
                }
                if row.len() < 3 {
                    let on = matches!(how, Behind::Photo(_));
                    if tile(ui, look, icon::PHOTOS, "Photo…", on, size).clicked() {
                        app.pick_back(&ctx);
                    }
                }
            });
        }
        if let Some(b) = want {
            self.behind(app, &ctx, b);
        }
        let back = &mut self.now.edit.back;
        match &mut back.how {
            Behind::Blur(v) => {
                wish(ui, look, "Strength", v, 0.05..=1.0, 0.5, percent);
            }
            Behind::Color(c) => {
                ui.add_space(4.0);
                swatches(ui, look, c);
            }
            Behind::Nothing => {
                ui.add_space(4.0);
                let s = "Saved as PNG, which can be transparent.";
                paragraph(ui, s, 12.5, REGULAR, look.dim);
            }
            _ => {}
        }
        if back.how != Behind::Keep && back.mask.is_some() {
            caption(ui, look, "Correct the outline");
            self.brush_controls(ui, Some(["Subject", "Background"]));
        }
        ui.add_space(64.0);
    }

    fn behind(&mut self, app: &App, ctx: &egui::Context, b: Behind) {
        if b != Behind::Keep && self.now.edit.back.mask.is_none() {
            if self.busy.is_none() {
                self.find_subject(app, ctx, Some(b));
            }
        } else {
            self.now.edit.back.how = b;
        }
    }

    fn brush_controls(&mut self, ui: &mut Ui, names: Option<[&str; 2]>) {
        let look = &NIGHT;
        if let Some(n) = names {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let size = vec2((ui.available_width() - 6.0) / 2.0, 54.0);
                if tile(ui, look, icon::PLUS, n[0], self.keep, size).clicked() {
                    self.keep = true;
                }
                if tile(ui, look, icon::MINUS, n[1], !self.keep, size).clicked() {
                    self.keep = false;
                }
            });
        }
        wish(
            ui,
            look,
            "Size of the brush",
            &mut self.brush,
            4.0..=120.0,
            26.0,
            |v| format!("{v:.0}"),
        );
        let s = "Zoom with the wheel, move the photo with the right mouse button.";
        paragraph(ui, s, 12.5, REGULAR, look.dim);
    }

    /// Follow the mouse and collect where it was. Returns true when the button is let go.
    fn follow(&mut self, ctx: &egui::Context, p: &egui::Painter, resp: &egui::Response) -> bool {
        if let Some(m) = resp.hover_pos().or(resp.interact_pointer_pos()) {
            ctx.set_cursor_icon(egui::CursorIcon::None);
            p.circle_stroke(
                m,
                self.brush,
                Stroke::new(2.5, Color32::from_black_alpha(90)),
            );
            p.circle_stroke(m, self.brush, Stroke::new(1.3, Color32::WHITE));
        }
        let down = resp.is_pointer_button_down_on()
            && ctx.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
        if down {
            if let Some(m) = resp.interact_pointer_pos()
                && self.stroke.last().is_none_or(|l| (*l - m).length() > 1.5)
            {
                self.stroke.push(m);
            }
            return false;
        }
        !self.stroke.is_empty()
    }

    fn back_tool(
        &mut self,
        ctx: &egui::Context,
        p: &egui::Painter,
        on: Rect,
        resp: &egui::Response,
    ) {
        let done = self.follow(ctx, p, resp);
        let n = self.stroke.len();
        // Every new piece is painted right away.
        if n > 0
            && !done
            && let Some(old) = &self.now.edit.back.mask
        {
            let map = self.to_photo();
            let at = |q: egui::Pos2| {
                let v = (q - on.min) / on.size();
                map.at(v.x, v.y)
            };
            let from = self.stroke[n.saturating_sub(2)];
            let to = self.stroke[n - 1];
            if n == 1 || from != to {
                let mut m = (**old).clone();
                let tall = self.photo.h as f32 / self.photo.w as f32;
                edit::brush(&mut m, at(from), at(to), self.reach(on), tall, self.keep);
                self.now.edit.back.mask = Some(Arc::new(m));
                self.stroke = vec![to];
                if n == 1 {
                    self.stroke.push(to);
                }
            }
        }
        if done {
            self.stroke.clear();
        }
    }

    // ---- erase ----------------------------------------------------------

    fn erase_panel(&mut self, ui: &mut Ui) {
        let look = &NIGHT;
        title(ui, look, "Erase");
        let s = "Paint over what should disappear. The gap is filled from what is around it.";
        paragraph(ui, s, 13.0, REGULAR, look.dim);
        ui.add_space(6.0);
        self.brush_controls(ui, None);
        ui.add_space(64.0);
    }

    fn erase_tool(
        &mut self,
        app: &App,
        ctx: &egui::Context,
        p: &egui::Painter,
        on: Rect,
        resp: &egui::Response,
    ) {
        let done = self.follow(ctx, p, resp);
        let red = Color32::from_rgba_unmultiplied(255, 90, 60, 120);
        paint_stroke(p, &self.stroke, self.brush, red);
        if !done {
            return;
        }
        let stroke = std::mem::take(&mut self.stroke);
        let map = self.to_photo();
        let (w, h) = self.photo_size();
        let s = 1100.0 / w.max(h);
        let mut m = Mask::new(((w * s) as u32).max(1), ((h * s) as u32).max(1), 0.0);
        let at = |q: egui::Pos2| {
            let v = (q - on.min) / on.size();
            map.at(v.x, v.y)
        };
        let reach = self.reach(on);
        let mut last = stroke[0];
        for q in &stroke {
            edit::brush(&mut m, at(last), at(*q), reach, h / w, true);
            last = *q;
        }
        if !m.data.iter().any(|v| *v > 0.3) {
            return;
        }
        let (photo, whole, fixes) = (
            self.photo.clone(),
            self.whole.clone(),
            self.now.fixes.clone(),
        );
        let stop = self.start("Erasing").stop.clone();
        let path = photo.path.clone();
        app.later(
            ctx,
            move || -> Result<Option<Fix>, String> {
                let p = whole.fixed(&photo, &fixes)?;
                let (w, h) = (p.w, p.h);
                Ok(heal::remove(&p, &m).map(|patch| Fix { patch, w, h }))
            },
            move |app, _, r| {
                let Some(e) = &mut app.editor else { return };
                if stop.load(Ordering::Relaxed) || e.photo.path != path {
                    return;
                }
                e.busy = None;
                match r {
                    Ok(Some(f)) => e.now.fixes.push(Arc::new(f)),
                    Ok(None) => app.say("There is nothing around it to fill the gap with."),
                    Err(e) => app.say(format!("Could not erase it: {e}")),
                }
            },
        );
    }

    // ---- drawing --------------------------------------------------------

    fn draw_panel(&mut self, app: &mut App, ui: &mut Ui) {
        let look = &NIGHT;
        title(ui, look, "Draw");
        let size = vec2((ui.available_width() - 18.0) / 4.0, 54.0);
        for row in TOOLS.chunks(4) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (tool, sign, name) in row {
                    if tile(ui, look, *sign, name, self.tool == *tool, size).clicked() {
                        self.finish_text();
                        self.tool = *tool;
                    }
                }
            });
        }
        if self.tool != Tool::Rub {
            ui.add_space(6.0);
            let mut pen = app.settings.pen;
            let mut new = swatches(ui, look, &mut pen.color);
            let name = if self.tool == Tool::Text {
                "Size of the text"
            } else {
                "Thickness"
            };
            new |= wish(ui, look, name, &mut pen.size, 0.05..=1.0, 0.3, percent);
            if new {
                app.settings.pen = pen;
                app.change_settings();
            }
        }
        let s = match self.tool {
            Tool::Text => "Click on the photo and type.",
            Tool::Rub => "Click on a drawing to remove it.",
            _ => "Draw on the photo. Hold Shift for straight lines and even shapes.",
        };
        paragraph(ui, s, 12.5, REGULAR, look.dim);
        if !self.now.edit.marks.is_empty() {
            ui.add_space(6.0);
            let sign = Some(icon::TRASH);
            if button(ui, look, sign, "Remove all drawings", Kind::Plain).clicked() {
                self.now.edit.marks = Arc::default();
            }
        }
        ui.add_space(64.0);
    }

    /// Thickness as a part of the longer side.
    fn thick(&self, pen: f32) -> f32 {
        match self.tool {
            Tool::Text => 0.015 + 0.13 * pen,
            Tool::Marker => 0.01 + 0.05 * pen,
            _ => 0.001 + 0.02 * pen,
        }
    }

    fn mark(&self, shape: Shape, pen: rustyphotos::store::Pen) -> Mark {
        let r = self.result();
        Mark {
            shape,
            color: pen.color,
            size: self.thick(pen.size),
            to_photo: self.to_photo(),
            aspect: r.x / r.y,
        }
    }

    fn add_mark(&mut self, m: Mark) {
        let mut all = (*self.now.edit.marks).clone();
        all.push(m.clone());
        self.now.edit.marks = Arc::new(all);
        let no = self.asked.as_ref().map_or(1, |a| a.1 + 1);
        self.fresh = Some((m, no));
    }

    fn finish_text(&mut self) {
        if let Some((at, text, _)) = self.typing.take()
            && !text.trim().is_empty()
            && let Some(pen) = self.pen
        {
            let m = self.mark(Shape::Text(at, text.trim_end().to_owned()), pen);
            self.add_mark(m);
        }
    }

    fn draw_tool(
        &mut self,
        app: &App,
        ui: &mut Ui,
        p: &egui::Painter,
        on: Rect,
        resp: &egui::Response,
    ) {
        let ctx = ui.ctx().clone();
        let pen = app.settings.pen;
        self.pen = Some(pen);
        let long = on.width().max(on.height());
        let part = |q: egui::Pos2| {
            let v = (q - on.min) / on.size();
            (v.x, v.y)
        };
        if let Some((m, _)) = &self.fresh {
            sketch(p, on, m, long);
        }
        if self.tool == Tool::Text {
            if resp.clicked()
                && let Some(m) = resp.interact_pointer_pos()
            {
                let had = self.typing.is_some();
                self.finish_text();
                if !had && on.contains(m) {
                    let h = self.thick(pen.size) * long;
                    let at = part(m - vec2(0.0, h * 0.6));
                    self.typing = Some((at, String::new(), true));
                }
            }
            let size = self.thick(pen.size) * long;
            let mut done = false;
            if let Some((at, text, new)) = &mut self.typing {
                let r =
                    Rect::from_min_max(on.min + vec2(at.0, at.1) * on.size(), p.clip_rect().max);
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
                c.set_clip_rect(p.clip_rect());
                let color = Color32::from_rgb(pen.color[0], pen.color[1], pen.color[2]);
                let mut lay = |ui: &Ui, s: &dyn egui::TextBuffer, _: f32| {
                    let mut j = egui::text::LayoutJob::default();
                    j.append(s.as_str(), 0.0, format(size, 600.0, color));
                    ui.painter().layout_job(j)
                };
                let id = egui::Id::unique("photo text");
                let edit = egui::TextEdit::multiline(text)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .margin(Vec2::ZERO)
                    .desired_rows(1)
                    .desired_width(r.width())
                    .layouter(&mut lay)
                    .show(&mut c);
                if std::mem::take(new) {
                    ctx.memory_mut(|m| m.request_focus(id));
                }
                let box_ = edit
                    .galley
                    .rect
                    .translate(edit.galley_pos.to_vec2())
                    .expand(6.0);
                let box_ = box_.with_max_x(box_.right().max(box_.left() + 40.0));
                let s = Stroke::new(1.0, Color32::from_white_alpha(150));
                p.rect_stroke(box_, 5.0, s, StrokeKind::Outside);
                done = ctx.input(|i| i.key_pressed(Key::Escape));
            } else if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::Text);
            }
            if done {
                self.finish_text();
            }
            return;
        }
        if self.tool == Tool::Rub {
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if (resp.clicked() || resp.dragged_by(egui::PointerButton::Primary))
                && let Some(m) = resp.interact_pointer_pos()
            {
                let back = self.to_photo().back();
                let hit = self.now.edit.marks.iter().rposition(|k| {
                    let map = k.to_photo.then(&back);
                    let line: Vec<egui::Pos2> = trace(k)
                        .iter()
                        .map(|q| {
                            let (x, y) = map.at(q.0, q.1);
                            on.min + vec2(x, y) * on.size()
                        })
                        .collect();
                    let reach = 8.0 + k.size * long / 2.0;
                    line.windows(2).any(|w| away(m, w[0], w[1]) < reach)
                        || line.len() == 1 && (line[0] - m).length() < reach
                });
                if let Some(i) = hit {
                    let mut all = (*self.now.edit.marks).clone();
                    all.remove(i);
                    self.now.edit.marks = Arc::new(all);
                }
            }
            return;
        }
        if resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let down = resp.is_pointer_button_down_on()
            && ctx.input(|i| i.pointer.button_down(egui::PointerButton::Primary));
        if down
            && let Some(m) = resp.interact_pointer_pos()
            && self.stroke.last().is_none_or(|l| (*l - m).length() > 1.5)
        {
            self.stroke.push(m);
        }
        let (Some(a), Some(b)) = (self.stroke.first(), self.stroke.last()) else {
            return;
        };
        let (a, mut b) = (*a, *b);
        if ctx.input(|i| i.modifiers.shift) {
            let d = b - a;
            b = a + match self.tool {
                Tool::Rect | Tool::Oval => {
                    let s = d.x.abs().max(d.y.abs());
                    vec2(s * d.x.signum(), s * d.y.signum())
                }
                // To the nearest eighth of a turn.
                _ => {
                    let step = std::f32::consts::FRAC_PI_4;
                    Vec2::angled((d.angle() / step).round() * step) * d.length()
                }
            };
        }
        let free = matches!(self.tool, Tool::Pen | Tool::Marker);
        let shape = match self.tool {
            Tool::Pen | Tool::Marker => {
                let l: Vec<P2> = if ctx.input(|i| i.modifiers.shift) {
                    vec![part(a), part(b)]
                } else {
                    self.stroke.iter().map(|q| part(*q)).collect()
                };
                if self.tool == Tool::Pen {
                    Shape::Pen(l)
                } else {
                    Shape::Marker(l)
                }
            }
            Tool::Line => Shape::Line(part(a), part(b)),
            Tool::Arrow => Shape::Arrow(part(a), part(b)),
            Tool::Rect => Shape::Rect(part(a), part(b)),
            _ => Shape::Oval(part(a), part(b)),
        };
        let m = self.mark(shape, pen);
        if down {
            sketch(p, on, &m, long);
        } else {
            self.stroke.clear();
            if free || (b - a).length() > 4.0 {
                sketch(p, on, &m, long);
                self.add_mark(m);
            }
        }
    }

    // ---- enlarge --------------------------------------------------------

    fn enlarge_panel(&mut self, app: &App, ui: &mut Ui) {
        let look = &NIGHT;
        title(ui, look, "Enlarge");
        let s = "Makes small or old photos larger and draws sharp edges and clean surfaces, \
                 on this computer.";
        paragraph(ui, s, 13.0, REGULAR, look.dim);
        ui.add_space(6.0);
        let (w, h) = self.photo_size();
        let (w, h) = self.now.edit.frame.size(w, h);
        let fits = |f: f32| w * f * h * f <= 120e6 && (w * f).max(h * f) <= 16000.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let size = vec2((ui.available_width() - 18.0) / 4.0, 54.0);
            for f in [2.0, 3.0, 4.0, 8.0] {
                ui.add_enabled_ui(fits(f), |ui| {
                    let on = self.factor == f;
                    if tile(ui, look, icon::ENLARGE, &format!("{f} ×"), on, size).clicked() {
                        self.factor = f;
                    }
                });
            }
        });
        ui.add_space(4.0);
        let f = self.factor;
        if !fits(f) {
            let s = "This photo is large enough already. The result would be too big.";
            paragraph(ui, s, 13.0, REGULAR, look.text);
            return;
        }
        let s = format!("{w:.0} × {h:.0}  →  {:.0} × {:.0}", w * f, h * f);
        paragraph(ui, &s, 13.0, MEDIUM, look.text);
        if w * h > 3e6 {
            let s = "This is a large photo. It can take many minutes.";
            paragraph(ui, s, 12.5, REGULAR, look.dim);
        }
        ui.add_space(8.0);
        let width = ui.available_width();
        if self.busy.is_none()
            && sized_button(
                ui,
                look,
                Some(icon::ENLARGE),
                "Enlarge and save a copy",
                Kind::Main,
                width,
            )
            .clicked()
        {
            self.enlarge(app, ui.ctx());
        }
        ui.add_space(6.0);
        let s = "Afterwards you see both versions next to each other.";
        paragraph(ui, s, 12.5, REGULAR, look.dim);
    }

    fn enlarge(&mut self, app: &App, ctx: &egui::Context) {
        let (photo, whole, step) = (self.photo.clone(), self.whole.clone(), self.now.clone());
        let factor = self.factor;
        let busy = self.start("Enlarging");
        let (stop, part) = (busy.stop.clone(), busy.part.clone());
        app.later(
            ctx,
            move || -> Result<Option<(Photo, PathBuf)>, String> {
                let p = whole.finish(&photo, &step)?;
                let big = smart::enlarge(&p, factor, &stop, |t| {
                    part.store((t * 1000.0) as usize, Ordering::Relaxed);
                })?;
                let Some(big) = big else { return Ok(None) };
                let to = saving::save(&big, &photo.path, "enlarged", false)?;
                Ok(Some((photo, to)))
            },
            |app, ctx, r| match r {
                Ok(Some((old, new))) => {
                    let still = app
                        .editor
                        .as_ref()
                        .is_some_and(|e| e.photo.path == old.path);
                    if !still {
                        app.rescan();
                        app.say(format!("Saved as {}", file_name(&new)));
                        return;
                    }
                    app.editor = None;
                    app.arrived(ctx, None, &new);
                    app.say(format!("Saved as {}", file_name(&new)));
                    if let Some(n) = app.find_photo(&new).cloned() {
                        app.compare_as(vec![old, n], ["Before", "After"]);
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    if let Some(e) = &mut app.editor {
                        e.busy = None;
                    }
                    app.say(format!("Could not enlarge it: {err}"));
                }
            },
        );
    }
}

impl App {
    /// A photo to put behind the subject.
    fn pick_back(&self, ctx: &egui::Context) {
        let dir = self.settings.folders.first().cloned();
        self.later(
            ctx,
            move || {
                let mut d = rfd::FileDialog::new()
                    .set_title("Choose a background")
                    .add_filter("Photos", meta::EXTENSIONS);
                if let Some(dir) = dir {
                    d = d.set_directory(dir);
                }
                let file = d.pick_file()?;
                let p = scan::read_safely(&file, 0, 0);
                Some(decode::load(&file, p.orientation, 2400, 2400))
            },
            |app, ctx, r| match r {
                Some(Ok(p)) => {
                    if let Some(mut e) = app.editor.take() {
                        e.behind(app, ctx, Behind::Photo(Arc::new(p)));
                        app.editor = Some(e);
                    }
                }
                Some(Err(e)) => app.say(format!("Could not open it: {e}")),
                None => {}
            },
        );
    }
}

fn title(ui: &mut Ui, look: &Look, s: &str) {
    ui.add_space(6.0);
    paragraph(ui, s, 18.0, BOLD, look.text);
    ui.add_space(4.0);
}

// ---- shapes and numbers ----------------------------------------------------

const SMALLEST: f32 = 0.03;

/// Move one side, corner or all of the frame. `ratio` is width divided by height.
fn drag(c: Part, hand: (i8, i8), by: P2, ratio: Option<f32>) -> Part {
    let [l, t, r, b] = c;
    if hand == (0, 0) {
        let x = by.0.clamp(-l, 1.0 - r);
        let y = by.1.clamp(-t, 1.0 - b);
        return [l + x, t + y, r + x, b + y];
    }
    let Some(ratio) = ratio else {
        let mut n = c;
        match hand.0 {
            -1 => n[0] = (l + by.0).clamp(0.0, r - SMALLEST),
            1 => n[2] = (r + by.0).clamp(l + SMALLEST, 1.0),
            _ => {}
        }
        match hand.1 {
            -1 => n[1] = (t + by.1).clamp(0.0, b - SMALLEST),
            1 => n[3] = (b + by.1).clamp(t + SMALLEST, 1.0),
            _ => {}
        }
        return n;
    };
    let (hx, hy) = (f32::from(hand.0), f32::from(hand.1));
    // What stays in place: the other corner, or the middle of the other side.
    let ax = [r, (l + r) / 2.0, l][(hand.0 + 1) as usize];
    let ay = [b, (t + b) / 2.0, t][(hand.1 + 1) as usize];
    let w = r - l + by.0 * hx;
    let h = b - t + by.1 * hy;
    let w = match hand {
        (_, 0) => w,
        (0, _) => h * ratio,
        _ => w.max(h * ratio),
    };
    let room = |a: f32, h: i8| match h {
        -1 => a,
        1 => 1.0 - a,
        _ => 2.0 * a.min(1.0 - a),
    };
    let w = w
        .min(room(ax, hand.0))
        .min(room(ay, hand.1) * ratio)
        .max(SMALLEST);
    let h = w / ratio;
    let x = [ax - w, ax - w / 2.0, ax][(hand.0 + 1) as usize];
    let y = [ay - h, ay - h / 2.0, ay][(hand.1 + 1) as usize];
    [x, y, x + w, y + h]
}

/// The largest frame of this shape around the same middle.
fn shaped(c: Part, ratio: f32) -> Part {
    let (x, y) = ((c[0] + c[2]) / 2.0, (c[1] + c[3]) / 2.0);
    let (w, h) = (c[2] - c[0], c[3] - c[1]);
    // About the same area as before, but never outside of the photo.
    let mut nw = (w * h * ratio).sqrt();
    if w > 0.97 && h > 0.97 {
        nw = 1.0;
    }
    let nw = nw.min(1.0).min(ratio);
    let nh = nw / ratio;
    let x = (x - nw / 2.0).clamp(0.0, 1.0 - nw);
    let y = (y - nh / 2.0).clamp(0.0, 1.0 - nh);
    [x, y, x + nw, y + nh]
}

/// Points along a drawing, to find out what is under the mouse.
fn trace(m: &Mark) -> Vec<P2> {
    let box_ = |a: &P2, b: &P2| vec![*a, (b.0, a.1), *b, (a.0, b.1), *a];
    match &m.shape {
        Shape::Pen(l) | Shape::Marker(l) => l.clone(),
        Shape::Line(a, b) | Shape::Arrow(a, b) => vec![*a, *b],
        Shape::Rect(a, b) => box_(a, b),
        Shape::Oval(a, b) => (0..=24)
            .map(|i| {
                let (s, c) = (i as f32 / 24.0 * std::f32::consts::TAU).sin_cos();
                (
                    (a.0 + b.0) / 2.0 + (b.0 - a.0) / 2.0 * c,
                    (a.1 + b.1) / 2.0 + (b.1 - a.1) / 2.0 * s,
                )
            })
            .collect(),
        Shape::Text(a, t) => {
            let long = t.lines().map(|l| l.chars().count()).max().unwrap_or(1);
            // The size is a part of the longer side, places are parts of each side.
            let (sx, sy) = if m.aspect >= 1.0 {
                (1.0, m.aspect)
            } else {
                (1.0 / m.aspect, 1.0)
            };
            let w = m.size * 0.55 * long as f32 * sx;
            // A line through the middle of every row.
            let mut out = Vec::new();
            for i in 0..t.lines().count() {
                let y = a.1 + m.size * (0.55 + 1.21 * i as f32) * sy;
                out.extend([(a.0, y), (a.0 + w, y)]);
            }
            out
        }
    }
}

fn away(m: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let d = b - a;
    let t = ((m - a).dot(d) / d.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (m - (a + d * t)).length()
}

/// The drawing while the mouse is still down. The desk draws it properly afterwards.
fn sketch(p: &egui::Painter, on: Rect, m: &Mark, long: f32) {
    let c = Color32::from_rgb(m.color[0], m.color[1], m.color[2]);
    let w = m.size * long;
    let at = |q: &P2| on.min + vec2(q.0, q.1) * on.size();
    let s = Stroke::new(w, c);
    match &m.shape {
        Shape::Pen(l) => paint_stroke(p, &l.iter().map(at).collect::<Vec<_>>(), w / 2.0, c),
        Shape::Marker(l) => {
            let c = c.gamma_multiply(0.42);
            let l: Vec<_> = l.iter().map(at).collect();
            p.add(egui::Shape::line(l, Stroke::new(w, c)));
        }
        Shape::Line(a, b) => paint_stroke(p, &[at(a), at(b)], w / 2.0, c),
        Shape::Arrow(a, b) => {
            let (a, b) = (at(a), at(b));
            let d = b - a;
            let len = d.length().max(0.01);
            let head = (w * 4.5).min(len * 0.6).max(w * 1.5);
            let u = d / len * head;
            let side = |s: f32| b - u * 0.82 + vec2(u.y, -u.x) * 0.5 * s;
            paint_stroke(p, &[a, b], w / 2.0, c);
            paint_stroke(p, &[side(1.0), b, side(-1.0)], w / 2.0, c);
        }
        Shape::Rect(a, b) => {
            let r = Rect::from_two_pos(at(a), at(b));
            p.rect_stroke(r, w / 2.0, s, StrokeKind::Middle);
        }
        Shape::Oval(a, b) => {
            let r = Rect::from_two_pos(at(a), at(b));
            p.add(egui::epaint::EllipseShape::stroke(
                r.center(),
                r.size() / 2.0,
                s,
            ));
        }
        Shape::Text(a, t) => {
            let mut j = egui::text::LayoutJob::default();
            j.append(t, 0.0, format(w, 600.0, c));
            let g = p.layout_job(j);
            p.galley(at(a), g, c);
        }
    }
}

/// A line with round ends. Works for see-through colours: every place is painted once.
fn paint_stroke(p: &egui::Painter, l: &[egui::Pos2], radius: f32, c: Color32) {
    match l {
        [] => {}
        [a] => {
            p.circle_filled(*a, radius, c);
        }
        l => {
            let solid = c.a() == 255;
            p.add(egui::Shape::line(l.to_vec(), Stroke::new(radius * 2.0, c)));
            if solid {
                for q in l {
                    p.circle_filled(*q, radius, c);
                }
            }
        }
    }
}

/// Grey squares behind transparent places.
fn checks(p: &egui::Painter, r: Rect) {
    const S: f32 = 12.0;
    p.rect_filled(r, 0.0, Color32::from_gray(62));
    let mut m = egui::Mesh::default();
    let (nx, ny) = ((r.width() / S) as i32 + 1, (r.height() / S) as i32 + 1);
    for y in 0..ny {
        for x in (y % 2..nx).step_by(2) {
            let q = Rect::from_min_size(r.min + vec2(x as f32, y as f32) * S, Vec2::splat(S));
            m.add_colored_rect(q.intersect(r), Color32::from_gray(82));
        }
    }
    p.add(egui::Shape::mesh(m));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Part, b: Part) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    #[test]
    fn frame_stays_inside_the_photo() {
        let c = [0.2, 0.2, 0.8, 0.6];
        assert!(near(
            drag(c, (0, 0), (5.0, -5.0), None),
            [0.4, 0.0, 1.0, 0.4]
        ));
        assert!(near(
            drag(c, (1, 1), (0.1, 0.1), None),
            [0.2, 0.2, 0.9, 0.7]
        ));
        // Never turned inside out.
        let n = drag(c, (-1, 0), (3.0, 0.0), None);
        assert!(n[0] < n[2]);
        for hand in [(1, 1), (-1, -1), (1, -1), (0, 1), (-1, 0)] {
            for by in [(0.7, 0.7), (-0.7, -0.7), (0.1, -0.3), (9.0, 9.0)] {
                for ratio in [0.3, 1.0, 4.0] {
                    let start = shaped(c, ratio);
                    let n = drag(start, hand, by, Some(ratio));
                    let r = (n[2] - n[0]) / (n[3] - n[1]);
                    assert!((r - ratio).abs() < 0.01, "{hand:?} {by:?} {ratio}: {n:?}");
                    assert!(n.iter().all(|v| (-1e-4..=1.0001).contains(v)), "{n:?}");
                }
            }
        }
    }

    #[test]
    fn new_shape_uses_the_whole_photo_at_first() {
        assert!(near(shaped(edit::ALL, 0.5), [0.25, 0.0, 0.75, 1.0]));
        assert!(near(shaped(edit::ALL, 2.0), [0.0, 0.25, 1.0, 0.75]));
    }

    #[test]
    fn repairs_look_the_same_in_both_sizes() {
        let grey = |w: u32, h: u32, v: u8| Pixels {
            w,
            h,
            data: [v, v, v, 255].repeat((w * h) as usize),
        };
        let mut small = grey(100, 50, 10);
        let f = Fix {
            patch: Patch {
                x: 100,
                y: 100,
                pixels: grey(200, 100, 200),
            },
            w: 1000,
            h: 500,
        };
        put_small(&mut small, &f);
        let at = |x: usize, y: usize| small.data[(y * 100 + x) * 4];
        assert_eq!(
            (at(9, 10), at(10, 10), at(29, 19), at(30, 19)),
            (10, 200, 200, 10)
        );
    }
}
