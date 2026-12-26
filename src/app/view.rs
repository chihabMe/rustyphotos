//! One photo, large. It grows out of its place in the gallery and returns there.

use super::*;

const NIGHT: Look = Look::DARK;
const WALL: Color32 = Color32::from_rgb(10, 10, 12);
const INFO: f32 = 316.0;
const FRAME: f32 = 54.0;

/// A closed photo on its way back into the gallery.
pub(super) struct Leaving {
    pub pos: usize,
    tex: TextureHandle,
    from: Pose,
    glow: Option<TextureHandle>,
    since: Instant,
}

impl Leaving {
    /// Its place, if it flies back there. A turned view does not fit, so it only fades.
    pub fn returning(&self) -> Option<usize> {
        (self.from.angle == 0.0).then_some(self.pos)
    }
}

fn wall(p: &egui::Painter, area: Rect, glow: Option<&TextureHandle>, alpha: f32) {
    p.rect_filled(area, 0.0, WALL.gamma_multiply(alpha));
    if let Some(g) = glow {
        let tint = Color32::WHITE.gamma_multiply(alpha);
        p.image(g.id(), area, viewer::WHOLE, tint);
    }
}

fn shadow(p: &egui::Painter, pose: Pose, alpha: f32) {
    let s = egui::Shadow {
        offset: [0, 10],
        blur: 50,
        spread: 0,
        color: Color32::from_black_alpha((110.0 * alpha) as u8),
    };
    p.add(s.as_shape(pose.bounds(), pose.radius));
}

impl App {
    /// The gallery is still visible behind a photo that is opening.
    pub(super) fn opening(&self) -> bool {
        self.viewer
            .as_ref()
            .is_some_and(|v| v.born.elapsed().as_secs_f32() < HERO && v.from.is_some())
    }

    pub(super) fn toggle_slideshow(&mut self, ctx: &egui::Context) {
        let wait = Duration::from_secs_f32(self.settings.slideshow_seconds.clamp(1.0, 600.0));
        let Some(v) = &mut self.viewer else { return };
        let on = v.slideshow.is_none();
        v.slideshow = on.then(|| Instant::now() + wait);
        v.shown_at = Instant::now() - Duration::from_secs(2);
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    pub(super) fn close_viewer(&mut self, ctx: &egui::Context) {
        let Some(v) = self.viewer.take() else { return };
        self.selected = Some(v.pos);
        self.reveal = Some(v.pos);
        let key = self.photo_at(v.pos).map(Photo::key);
        let tex = key.and_then(|k| {
            let sharp = self.loader.ready.get(&k).map(|l| l.tex.clone());
            sharp.or_else(|| self.textures.get(&k).map(|t| t.tex.clone()))
        });
        if let Some((tex, from)) = tex.zip(v.drawn) {
            self.leaving = Some(Leaving {
                pos: v.pos,
                tex,
                from,
                glow: v.glow.map(|g| g.1),
                since: Instant::now(),
            });
        }
        if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        self.loader.clear();
        ctx.request_repaint();
    }

    pub(super) fn leave(&mut self, ui: &Ui, area: Rect) {
        let Some(l) = &self.leaving else { return };
        let t = l.since.elapsed().as_secs_f32() / HERO;
        if t >= 1.0 {
            self.leaving = None;
            ui.ctx().request_repaint();
            return;
        }
        let e = ease(t);
        let p = ui.painter_at(area);
        wall(&p, area, l.glow.as_ref(), 1.0 - e);
        match self.cell_pose(l.pos) {
            Some(to) if l.returning().is_some() => {
                viewer::paint(&p, &l.tex, l.from.mix(to, e), 1.0);
            }
            _ => viewer::paint(&p, &l.tex, l.from.scaled(1.0 - 0.06 * e), 1.0 - e),
        }
        ui.ctx().request_repaint();
    }

    pub(super) fn view(&mut self, ui: &mut Ui) {
        let Some(mut v) = self.viewer.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let area = ui.max_rect();
        let n = self.layout.order.len();
        let Some(photo) = self.photo_at(v.pos).cloned() else {
            return;
        };
        let key = photo.key();
        let size = vec2(photo.w as f32, photo.h as f32);
        let ppp = ctx.pixels_per_point();
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let playing = v.slideshow.is_some();

        // What to load: this photo, then its neighbours.
        let side = ctx.input(|i| i.max_texture_side).min(16384) as u32;
        let screen = area.size() * ppp;
        let longest = (screen.x.max(screen.y).ceil() as u32).max(1600).min(side);
        let request = |p: &Photo, full: bool| Request {
            key: p.key(),
            path: p.path.clone(),
            orientation: p.orientation,
            max: if full {
                (side, side)
            } else {
                (longest, longest)
            },
            full,
        };
        let mut list = vec![request(&photo, false)];
        if v.zoom > 1.05 {
            list.push(request(&photo, true));
        }
        for q in [v.pos + 1, v.pos.wrapping_sub(1), v.pos + 2] {
            if let Some(p) = self.photo_at(q) {
                list.push(request(p, false));
            }
        }
        self.loader.want(&ctx, list);

        // Room for the photo. Controls never cover it while it fits the window.
        let info = ctx.animate_bool_with_time_and_easing(
            egui::Id::unique("info"),
            self.settings.info && !playing,
            0.24,
            ease,
        );
        let panel = INFO.min(area.width() * 0.5) * info;
        let free = area.with_max_x(area.right() - panel);
        let stage = if full {
            free
        } else {
            Rect::from_min_max(
                pos2(free.left() + 16.0, free.top() + 64.0),
                pos2(free.right() - 16.0, free.bottom() - 88.0),
            )
        };

        // Mouse.
        let resp = ui.interact(area, ui.scope_id().with("viewer"), Sense::click_and_drag());
        let turned = if v.turns() % 2 == 1 {
            vec2(size.y, size.x)
        } else {
            size
        };
        let natural = 1.0 / (viewer::fit(stage, turned) * ppp);
        let max_zoom = (natural * 8.0).max(8.0);
        let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        if let Some(m) = resp.hover_pos() {
            let f = pinch * (scroll * 0.004).exp();
            if (f - 1.0).abs() > 0.0001 {
                v.zoom_at(stage, m, f, max_zoom);
            }
            if resp.double_clicked() && !photo.is_video() {
                if v.zoom > 1.01 {
                    v.reset();
                } else {
                    v.zoom_at(stage, m, natural.max(2.0), max_zoom);
                }
            }
        }
        if resp.dragged() {
            v.pan += resp.drag_delta();
            if v.zoom > 1.01 {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
        }
        v.limit_pan(stage, size);
        if ctx.input(|i| i.pointer.delta().length() > 1.0) {
            v.last_move = Instant::now();
        }

        // Where the photo is on its way.
        let dt = v.last_draw.elapsed().as_secs_f32().min(0.05);
        v.last_draw = Instant::now();
        let goal = v.pose(stage, size);
        let hero = v.born.elapsed().as_secs_f32() / HERO;
        let behind = if v.from.is_some() { ease(hero) } else { 1.0 };
        let pose = match (v.from, v.drawn) {
            (Some(from), _) if hero < 1.0 => from.mix(goal, ease(hero)),
            (_, Some(d)) if !resp.dragged() && !d.close_to(goal) => {
                d.mix(goal, 1.0 - (-dt * 20.0).exp())
            }
            _ => goal,
        };
        v.drawn = Some(pose);
        if hero < 1.0 || !pose.close_to(goal) {
            ctx.request_repaint();
        }

        // The wall behind it, lit by the photo.
        let paint = ui.painter_at(area);
        let ready = self.loader.ready.get(&key);
        if let Some(l) = ready
            && v.glow.as_ref().is_none_or(|g| g.0 != key)
        {
            let new = (key, l.glow.clone(), Instant::now());
            v.old_glow = v.glow.replace(new).map(|g| g.1);
        }
        let step = if playing { SLOW_STEP } else { STEP };
        let lit = v.glow.as_ref().map_or(0.0, |g| {
            (g.2.elapsed().as_secs_f32() / (step * 1.6)).min(1.0)
        });
        wall(&paint, area, v.old_glow.as_ref(), behind);
        if let Some((_, g, _)) = &v.glow {
            let tint = Color32::WHITE.gamma_multiply(lit * behind);
            paint.image(g.id(), area, viewer::WHOLE, tint);
        }
        if lit < 1.0 && v.glow.is_some() {
            ctx.request_repaint();
        }

        // The photo, or its preview while the large version loads.
        let tex = match ready {
            Some(l) => {
                self.probe.opened(v.pos);
                Some(l.tex.clone())
            }
            None => self.textures.get_mut(&key).map(|t| {
                t.used = self.frame;
                t.tex.clone()
            }),
        };
        let since = v.shown_at.elapsed().as_secs_f32();
        let e = if v.before.is_some() {
            ease(since / step)
        } else {
            1.0
        };
        let slide = if playing { 0.0 } else { 46.0 * v.way };
        // In a slideshow every photo comes slowly closer.
        let closer = |t: f32| 1.0 + if playing { 0.012 * t.min(12.0) } else { 0.0 };
        if let Some((old, at)) = &v.before
            && e < 1.0
        {
            // Dissolve: the old photo stays below until the new one covers it.
            let (at, alpha) = if playing {
                (*at, 1.0 - (since / step * 1.6 - 0.6).clamp(0.0, 1.0))
            } else {
                (at.moved(vec2(-slide * e, 0.0)), 1.0 - e)
            };
            viewer::paint(&paint, old, at, alpha);
            ctx.request_repaint();
        }
        let shown = pose
            .moved(vec2(slide * (1.0 - e), 0.0))
            .scaled(closer(since));
        if v.zoom <= 1.01 && !full {
            shadow(&paint, shown, e * behind);
        }
        if let Some(t) = &tex {
            viewer::paint(&paint, t, shown, e);
        }
        if e >= 1.0 {
            v.before = None;
        }
        if playing {
            ctx.request_repaint();
        }
        let center = shown.center;
        if photo.is_video() {
            let over = resp.hover_pos().is_some_and(|m| shown.bounds().contains(m));
            let h = ctx.animate_bool_responsive(egui::Id::unique("play"), over);
            play_badge(&paint, center, 38.0 + 3.0 * h);
            if over {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        } else if let Some(e) = self.loader.errors.get(&key) {
            draw_icon(
                &paint,
                center - vec2(0.0, 26.0),
                icon::NO_PHOTO,
                40.0,
                NIGHT.dim,
            );
            let s = format!("Cannot open this photo: {e}");
            let g = line(&paint, &s, 14.0, REGULAR, NIGHT.text, stage.width() - 40.0);
            paint.galley(center + vec2(-g.size().x / 2.0, 14.0), g, NIGHT.text);
        }

        // Controls, hidden when the mouse rests anywhere but on them.
        let mut act = Act {
            play: photo.is_video() && resp.clicked(),
            ..Default::default()
        };
        let awake = v.last_move.elapsed() < HIDE_CONTROLS || (v.on_controls && !playing);
        let vis = ctx.animate_bool_with_time(egui::Id::unique("controls"), awake, 0.22) * behind;
        if panel > 1.0 {
            self.info_panel(ui, area.with_min_x(area.right() - panel), &photo, behind);
        }
        if vis > 0.01 {
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(free));
            c.multiply_opacity(vis);
            c.set_clip_rect(free);
            v.on_controls = self.controls(&mut c, free, &mut v, &photo, natural, &mut act);
        } else {
            v.on_controls = false;
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }
        if awake {
            ctx.request_repaint_after(HIDE_CONTROLS);
        }

        // Keys. None of them work while the delete question is open.
        if self.delete.is_none() {
            let hit = |keys: &[Key]| pressed(&ctx, keys).is_some();
            if hit(&[
                Key::ArrowRight,
                Key::L,
                Key::J,
                Key::ArrowDown,
                Key::PageDown,
                Key::Space,
            ]) {
                act.go = Some(v.pos + 1);
            } else if hit(&[Key::ArrowLeft, Key::H, Key::K, Key::ArrowUp, Key::PageUp]) {
                act.go = v.pos.checked_sub(1);
            } else if hit(&[Key::Home]) {
                act.go = Some(0);
            } else if hit(&[Key::End]) {
                act.go = Some(n - 1);
            }
            if hit(&[Key::Plus, Key::Equals]) {
                act.zoom = 1.25;
            } else if hit(&[Key::Minus]) {
                act.zoom = 0.8;
            } else if hit(&[Key::Num0]) {
                v.reset();
            } else if hit(&[Key::Num1]) {
                act.zoom = natural / v.zoom;
            }
            if let Some(m) = pressed(&ctx, &[Key::R]) {
                act.turn = if m.shift { -1 } else { 1 };
            }
            act.info |= hit(&[Key::I]);
            act.slideshow |= hit(&[Key::S]);
            act.close |= hit(&[Key::Escape, Key::Q]);
            if hit(&[Key::Enter]) {
                act.play |= photo.is_video();
                act.close |= !photo.is_video();
            }
            if hit(&[Key::Delete]) {
                self.delete = Some(photo.path.clone());
            }
        }
        if act.zoom > 0.0 {
            v.zoom_at(stage, stage.center(), act.zoom, max_zoom);
            ctx.request_repaint();
        }
        if act.turn != 0 {
            v.spin += act.turn;
            v.reset();
            ctx.request_repaint();
        }
        if act.info {
            self.settings.info = !self.settings.info;
            self.change_settings();
        }
        if act.fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }

        // Slideshow: wait until the photo is really visible before counting down.
        let wait = Duration::from_secs_f32(self.settings.slideshow_seconds.clamp(1.0, 600.0));
        if let Some(t) = v.slideshow {
            let now = Instant::now();
            if self.delete.is_some() || act.go.is_some() {
                v.slideshow = Some(now + wait);
            } else if now >= t {
                // Videos are skipped, because nothing would move.
                let next = (1..=n)
                    .map(|i| (v.pos + i) % n)
                    .find(|p| self.photo_at(*p).is_some_and(|p| !p.is_video()))
                    .unwrap_or(v.pos);
                let ready = self.photo_at(next).is_some_and(|p| {
                    let k = p.key();
                    self.loader.ready.contains_key(&k) || self.loader.errors.contains_key(&k)
                });
                if ready || next == 0 {
                    act.go = Some(next);
                    v.slideshow = Some(now + wait);
                }
            }
        }

        if let Some(p) = act.go
            && p < n
            && p != v.pos
        {
            // Turned or zoomed photos are too large to slide away nicely.
            v.before = tex.zip(Some(shown)).filter(|_| v.zoom < 1.6);
            v.show(p);
            self.probe.open_from = Instant::now();
            self.selected = Some(p);
            ctx.request_repaint();
        }
        self.viewer = Some(v);
        if act.play
            && let Err(e) = open::that_detached(&photo.path)
        {
            self.say(format!("Could not start the video player: {e}"));
        }
        if act.slideshow {
            self.toggle_slideshow(&ctx);
        }
        if act.close {
            self.close_viewer(&ctx);
        }
    }

    /// Returns whether the mouse is on one of them.
    fn controls(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        v: &mut Viewer,
        photo: &Photo,
        natural: f32,
        act: &mut Act,
    ) -> bool {
        let look = &NIGHT;
        let n = self.layout.order.len();
        let p = ui.painter().clone();
        let photo_below = v
            .drawn
            .is_some_and(|d| d.bounds().height() > area.height() - 140.0);
        let black = Color32::from_black_alpha;
        // Darker edges keep the text readable, but only where a photo is behind it.
        let low = if photo_below { 170 } else { 70 };
        let (top, bottom) = if photo_below {
            (110.0, 130.0)
        } else {
            (64.0, 88.0)
        };
        fade(
            &p,
            area.with_max_y(area.top() + top),
            black(low),
            black(0),
            true,
        );
        fade(
            &p,
            area.with_min_y(area.bottom() - bottom),
            black(0),
            black(low),
            true,
        );
        let mouse = ui.ctx().pointer_hover_pos();
        let mut on = false;
        let mut place = |r: Rect| {
            on |= mouse.is_some_and(|m| r.expand(6.0).contains(m));
            egui::UiBuilder::new()
                .max_rect(r)
                .layout(egui::Layout::left_to_right(egui::Align::Center))
        };

        // Back, and what this is.
        let r = Rect::from_min_size(area.min + vec2(14.0, 13.0), Vec2::splat(38.0));
        let mut b = ui.new_child(place(r));
        act.close |= round_button(&mut b, look, icon::BACK, "Back (Esc)", 38.0).clicked();

        const TOOLS: f32 = 34.0 * 5.0 + 12.0;
        let r = Rect::from_min_size(
            pos2(area.right() - 14.0 - TOOLS, area.top() + 13.0),
            vec2(TOOLS, 38.0),
        );
        p.rect(
            r,
            12.0,
            Color32::from_black_alpha(120),
            Stroke::new(1.0, Color32::from_white_alpha(28)),
            StrokeKind::Inside,
        );
        let mut b = ui.new_child(place(r.shrink2(vec2(6.0, 2.0))));
        b.spacing_mut().item_spacing.x = 0.0;
        let info = self.settings.info;
        act.info |= icon_button(&mut b, look, icon::INFO, "Details (I)", info).clicked();
        if icon_button(&mut b, look, icon::ROTATE, "Turn (R)", false).clicked() {
            act.turn = 1;
        }
        let (sign, tip) = match v.slideshow {
            Some(_) => (icon::PAUSE, "Stop slideshow (S)"),
            None => (icon::PLAY, "Slideshow (S)"),
        };
        act.slideshow |= icon_button(&mut b, look, sign, tip, v.slideshow.is_some()).clicked();
        let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let sign = if full { icon::WINDOW } else { icon::FULLSCREEN };
        act.fullscreen |= icon_button(&mut b, look, sign, "Full screen (F)", full).clicked();
        if icon_button(&mut b, look, icon::TRASH, "Delete (Del)", false).clicked() {
            self.delete = Some(photo.path.clone());
        }

        let left = area.left() + 66.0;
        let room = r.left() - 16.0 - left;
        if room > 80.0 {
            let date = photo.date(self.settings.sort);
            let day = meta::format_date(date, "%A, %-d %B %Y");
            let g = line(&p, &day, 14.5, 600.0, look.text, room);
            p.galley(pos2(left, area.top() + 14.0), g, look.text);
            let name = display(&photo.path.file_name().unwrap_or_default().to_string_lossy());
            let s = format!(
                "{}   {name}   {} of {}",
                meta::format_date(date, "%H:%M"),
                thousands(v.pos + 1),
                thousands(n)
            );
            let soft = Color32::from_white_alpha(170);
            let g = line(&p, &s, 12.0, REGULAR, soft, room);
            p.galley(pos2(left, area.top() + 34.0), g, soft);
        }

        // Previous and next, half way down.
        for (there, x, sign, tip, to) in [
            (
                v.pos > 0,
                area.left() + 14.0,
                icon::LEFT,
                "Previous",
                v.pos.wrapping_sub(1),
            ),
            (
                v.pos + 1 < n,
                area.right() - 58.0,
                icon::RIGHT,
                "Next",
                v.pos + 1,
            ),
        ] {
            let r = Rect::from_min_size(pos2(x, area.center().y - 22.0), Vec2::splat(44.0));
            if there {
                let mut b = ui.new_child(place(r));
                if round_button(&mut b, look, sign, tip, 44.0).clicked() {
                    act.go = Some(to);
                }
            }
        }

        // Zoom, in percent of real pixels.
        let r = Rect::from_min_size(area.max - vec2(150.0, 58.0), vec2(136.0, 38.0));
        let zoomed = !photo.is_video() && area.width() > 760.0;
        if zoomed {
            p.rect(
                r,
                12.0,
                Color32::from_black_alpha(120),
                Stroke::new(1.0, Color32::from_white_alpha(28)),
                StrokeKind::Inside,
            );
            let mut b = ui.new_child(place(r.shrink2(vec2(2.0, 2.0))));
            b.spacing_mut().item_spacing.x = 0.0;
            if icon_button(&mut b, look, icon::MINUS, "Zoom out (−)", false).clicked() {
                act.zoom = 0.8;
            }
            let (t, resp) = b.allocate_exact_size(vec2(64.0, 34.0), Sense::click());
            let s = format!("{:.0} %", v.zoom / natural * 100.0);
            let mid = Align2::CENTER_CENTER;
            write(&p, t.center(), mid, &s, 12.5, MEDIUM, look.text);
            if resp.on_hover_text("Real size (1)").clicked() {
                if v.zoom > 1.01 {
                    v.reset();
                } else {
                    act.zoom = natural / v.zoom;
                }
            }
            if icon_button(&mut b, look, icon::PLUS, "Zoom in (+)", false).clicked() {
                act.zoom = 1.25;
            }
        }

        let strip = Rect::from_min_max(
            pos2(area.left(), area.bottom() - FRAME - 16.0),
            pos2(area.right(), area.bottom() - 16.0),
        );
        let margin = if zoomed { 166.0 } else { 16.0 };
        let strip = strip.shrink2(vec2(margin, 0.0));
        if strip.width() > 150.0 {
            let _ = place(strip);
            if let Some(to) = self.filmstrip(ui, strip, v) {
                act.go = Some(to);
            }
        }
        on
    }

    /// Small pictures of what comes before and after.
    fn filmstrip(&mut self, ui: &Ui, area: Rect, v: &mut Viewer) -> Option<usize> {
        const W: f32 = 40.0;
        const GAP: f32 = 4.0;
        let n = self.layout.order.len();
        let goal = v.pos as f32;
        let dt = ui.input(|i| i.stable_dt).min(0.04);
        // Far jumps only show the last part of the way.
        v.strip = v.strip.clamp(goal - 8.0, goal + 8.0);
        v.strip = goal + (v.strip - goal) * (-dt * 14.0).exp();
        if (v.strip - goal).abs() < 0.005 {
            v.strip = goal;
        } else {
            ui.ctx().request_repaint();
        }
        let width = |i: i64| {
            let near = (1.0 - (i as f32 - v.strip).abs()).clamp(0.0, 1.0);
            let a = usize::try_from(i)
                .ok()
                .and_then(|i| self.photo_at(i))
                .map_or(1.0, layout::aspect);
            W + ((a * FRAME).clamp(W, 96.0) - W) * near
        };
        let base = v.strip.floor() as i64;
        let part = v.strip - base as f32;
        // The middle of the strip lies between the middles of two neighbours.
        let between = (width(base) + width(base + 1)) / 2.0 + GAP;
        let start = area.center().x - part * between - width(base) / 2.0;
        let mut cells = Vec::new();
        let mut x = start;
        let mut i = base;
        while x < area.right() && i < n as i64 {
            cells.push((i, x, width(i)));
            x += width(i) + GAP;
            i += 1;
        }
        (x, i) = (start, base - 1);
        while x > area.left() && i >= 0 {
            x -= width(i) + GAP;
            cells.push((i, x, width(i)));
            i -= 1;
        }

        let p = ui.painter_at(area.expand(3.0));
        let resp = ui.interact(area, ui.scope_id().with("strip"), Sense::click());
        let mouse = resp.hover_pos();
        let mut out = None;
        let mut missing = Vec::new();
        for (i, x, w) in cells {
            let i = i as usize;
            let Some(photo) = self.photo_at(i) else {
                continue;
            };
            let (key, job) = (photo.key(), Job::from(photo));
            let near = (1.0 - (i as f32 - v.strip).abs()).clamp(0.0, 1.0);
            let r = Rect::from_min_size(pos2(x, area.top()), vec2(w, FRAME));
            let r = r.shrink2(vec2(0.0, 5.0 * (1.0 - near)));
            // Fades towards both ends.
            let end = (r.center().x - area.left()).min(area.right() - r.center().x);
            let over = mouse.is_some_and(|m| r.contains(m));
            let alpha = (end / 70.0).clamp(0.0, 1.0);
            let light = if over { 1.0 } else { 0.55 + 0.45 * near };
            match self.textures.get_mut(&key) {
                Some(t) => {
                    t.used = self.frame;
                    let uv = cover(t.tex.resolution_vec2(), r.size());
                    let tint = Color32::from_gray((255.0 * light) as u8).gamma_multiply(alpha);
                    let mut s = RectShape::filled(r, 5.0, tint).with_texture(t.tex.id(), uv);
                    s.round_to_pixels = Some(false);
                    p.add(s);
                }
                None => {
                    p.rect_filled(r, 5.0, Color32::from_white_alpha((22.0 * alpha) as u8));
                    if !self.failed.contains(&key) {
                        missing.push(((i as f32 - goal).abs(), job));
                    }
                }
            }
            if near > 0.0 {
                let s = Stroke::new(1.5, Color32::WHITE.gamma_multiply(near));
                p.rect_stroke(r.expand(1.0), 6.0, s, StrokeKind::Outside);
            }
            if over {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    out = Some(i);
                }
            }
        }
        // While the gallery is visible as well, it asks for previews itself.
        if !self.opening() && !missing.is_empty() {
            missing.sort_by(|a, b| a.0.total_cmp(&b.0));
            let ready: HashSet<u128> = self.inbox.iter().map(|d| d.key).collect();
            missing.retain(|m| !ready.contains(&m.1.key));
            self.asked = missing.iter().map(|m| m.1.key).chain(ready).collect();
            self.thumbs.want(missing.into_iter().map(|m| m.1).collect());
        }
        out
    }

    /// When, with what and where.
    fn info_panel(&mut self, ui: &mut Ui, r: Rect, photo: &Photo, alpha: f32) {
        let look = &NIGHT;
        let key = photo.key();
        if self.details.as_ref().is_none_or(|d| d.0 != key) {
            let (tx, rx) = channel();
            let (path, ctx) = (photo.path.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let _ = tx.send(meta::details(&path));
                ctx.request_repaint();
            });
            self.details = Some((key, rx, None));
        }
        let Some((_, rx, known)) = &mut self.details else {
            return;
        };
        if known.is_none() {
            *known = rx.try_recv().ok();
        }
        let d = known.clone().unwrap_or_default();

        let full = Rect::from_min_size(r.min, vec2(INFO, r.height()));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(full.shrink(22.0)));
        ui.set_clip_rect(r);
        ui.multiply_opacity(alpha);
        ui.interact(r, ui.scope_id().with("panel"), Sense::click());
        ui.painter()
            .rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(16, 16, 19, 225));
        ui.painter()
            .rect_filled(r.with_max_x(r.left() + 1.0), 0.0, look.line);
        ui.spacing_mut().item_spacing.y = 3.0;

        ui.add_space(2.0);
        paragraph(&mut ui, "Details", 18.0, BOLD, look.text);
        ui.add_space(14.0);
        let mut item = |sign: char, title: &str, more: &[String]| {
            ui.horizontal_top(|ui| {
                let (s, _) = ui.allocate_exact_size(vec2(30.0, 38.0), Sense::hover());
                let at = pos2(s.left() + 9.0, s.top() + 9.0);
                draw_icon(ui.painter(), at, sign, 18.0, look.dim);
                ui.vertical(|ui| {
                    paragraph(ui, title, 13.5, MEDIUM, look.text);
                    for m in more.iter().filter(|m| !m.is_empty()) {
                        paragraph(ui, m, 12.5, REGULAR, look.dim);
                    }
                });
            });
            ui.add_space(12.0);
        };
        let date = photo.date(SortBy::Taken);
        let how = if photo.taken.is_some() {
            ""
        } else {
            "Date of the file. The photo has none."
        };
        item(
            icon::CALENDAR,
            &meta::format_date(date, "%-d %B %Y"),
            &[meta::format_date(date, "%A, %H:%M"), how.into()],
        );
        let name = display(&photo.path.file_name().unwrap_or_default().to_string_lossy());
        let mega = f64::from(photo.w) * f64::from(photo.h) / 1e6;
        let bytes = photo.size as f64;
        let size = if bytes < 1e6 {
            format!("{:.0} KB", bytes / 1e3)
        } else {
            format!("{:.1} MB", bytes / 1e6)
        };
        let pixels = if photo.is_video() {
            format!("{} × {}   {size}", photo.w, photo.h)
        } else {
            format!("{} × {}   {mega:.1} MP   {size}", photo.w, photo.h)
        };
        let sign = if photo.is_video() {
            icon::VIDEOS
        } else {
            icon::FILE
        };
        item(sign, &name, &[pixels]);
        if let Some(c) = &d.camera {
            item(icon::CAMERA, c, &[d.lens.clone().unwrap_or_default()]);
        }
        if !d.exposure.is_empty() {
            item(icon::APERTURE, &d.exposure.join("   "), &[]);
        }
        if let Some((lat, lon)) = d.place {
            item(
                icon::PLACE,
                &format!("{lat:.5}, {lon:.5}"),
                &["This photo contains its location.".into()],
            );
        }
        let folder = photo.path.parent().unwrap_or(Path::new(""));
        let name = display(&folder.file_name().unwrap_or_default().to_string_lossy());
        item(icon::FOLDER, &name, &[display(&folder.to_string_lossy())]);
        let c = Some(icon::FOLDER_OPEN);
        if button(&mut ui, look, c, "Open folder", Kind::Plain).clicked()
            && let Err(e) = open::that_detached(folder)
        {
            self.say(format!("Could not open the folder: {e}"));
        }
    }
}

/// What the buttons and keys asked for.
#[derive(Default)]
struct Act {
    go: Option<usize>,
    close: bool,
    slideshow: bool,
    play: bool,
    info: bool,
    fullscreen: bool,
    turn: i32,
    zoom: f32,
}
