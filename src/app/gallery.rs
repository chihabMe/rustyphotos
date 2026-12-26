//! All photos by month, with a title bar floating above them and years on the right edge.

use super::*;

/// Room for the title bar. Photos scroll underneath it.
pub(super) const TOP: f32 = 76.0;
const SIDE: f32 = 20.0;
const RADIUS: f32 = 7.0;
const FADE_IN: f32 = 0.22;

/// What a click in the gallery is for.
#[derive(Clone, Copy)]
enum Hit {
    Open(usize),
    /// Select it, or not any more.
    Mark(usize),
    /// Select everything up to here.
    Until(usize),
    Menu(usize),
}

impl App {
    /// `live` is false while an opened photo covers the gallery.
    pub(super) fn gallery(&mut self, ui: &mut Ui, live: bool) {
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, self.look.bg);
        let width = (area.width() - SIDE * 2.0).max(200.0);
        if self.stale {
            self.layout.width = width;
            self.rebuild();
        } else if (width - self.layout.width).abs() > 0.5 {
            self.reflow(width);
        }
        self.area = area;
        self.page = area.height() - TOP;
        if self.is_page() && !self.photos.is_empty() {
            if self.shown == Shown::Moments {
                self.moments_page(ui, live);
            } else {
                self.people_page(ui, live);
            }
            self.top_bar(ui);
            return;
        }
        if self.photos.is_empty() || self.layout.order.is_empty() {
            self.welcome(ui);
            self.top_bar(ui);
            return;
        }

        let max = (self.layout.height - self.page).max(0.0);
        if let Some(p) = self.reveal.take()
            && let Some(to) = self.scroll_for(p, self.offset)
        {
            self.jump = Some(to);
            self.glide = None;
        }
        if ui.input(|i| i.smooth_scroll_delta.y != 0.0) || self.jump.is_some() {
            self.glide = None;
        }
        if let Some(to) = self.glide {
            let to = to.clamp(0.0, max);
            // Long ways are shortened, so they take no longer than short ones.
            let left = (to - self.offset).clamp(-1.5 * self.page, 1.5 * self.page);
            let dt = ui.input(|i| i.stable_dt).min(0.04);
            if left.abs() < 0.5 {
                self.jump = Some(to);
                self.glide = None;
            } else {
                self.jump = Some(to - left * (-dt * 15.0).exp());
            }
            ui.ctx().request_repaint();
        }

        let mut sa = egui::ScrollArea::vertical()
            .id_salt("gallery")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false]);
        if !live {
            sa = sa.scroll_source(egui::scroll_area::ScrollSource::NONE);
        }
        if let Some(j) = self.jump.take() {
            sa = sa.vertical_scroll_offset(j.clamp(0.0, max));
        }
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        let mut clicked = None;
        let out = sa.show_viewport(&mut child, |ui, view| {
            ui.set_width(area.width());
            ui.set_height(TOP + self.layout.height);
            let origin = ui.min_rect().min + vec2(SIDE, TOP);
            let mut zone = ui.clip_rect();
            zone.min.y = area.top() + TOP * 0.8;
            let resp = ui.interact(zone, ui.scope_id().with("photos"), Sense::click());
            let view = view.translate(vec2(0.0, -TOP));
            let mouse = resp.hover_pos().filter(|_| live);
            let click = resp.clicked() || resp.secondary_clicked();
            clicked = self.draw(ui, origin, view, mouse, click, resp.secondary_clicked());
            if let Some(Hit::Menu(p)) = clicked {
                self.press(p);
            }
            let look = self.look;
            resp.context_menu(|ui| {
                let files = self.chosen();
                self.photo_menu(ui, &look, &files);
            });
        });
        let offset = out.state.clamped_offset().y;
        if (offset - self.offset).abs() > 0.5 {
            self.scrolled = Instant::now();
        }
        self.offset = offset;
        if live {
            // Ctrl and the wheel change the size, like in every other app.
            let zoom = ui.input(|i| i.zoom_delta());
            if (zoom - 1.0).abs() > 0.001 && ui.rect_contains_pointer(area) {
                self.set_size(self.settings.row_height * zoom);
            }
        }
        self.year_bar(ui, area);
        self.top_bar(ui);
        if live {
            self.selection_bar(ui);
        }
        match clicked {
            Some(Hit::Open(p)) => self.open(p),
            Some(Hit::Mark(p)) => self.mark(p),
            Some(Hit::Until(p)) => self.mark_until(p),
            _ => {}
        }
    }

    /// Where a photo is on screen.
    pub(super) fn cell_rect(&self, pos: usize) -> Option<Rect> {
        let row = self.layout.rows.get(self.layout.row_of(pos))?;
        let (_, x, w) = self.layout.cells(&self.photos, row).find(|c| c.0 == pos)?;
        let at = self.area.min + vec2(SIDE + x, TOP + row.y - self.offset);
        let r = Rect::from_min_size(at, vec2(w, row.h));
        self.area.intersects(r).then_some(r)
    }

    pub(super) fn cell_pose(&self, pos: usize) -> Option<Pose> {
        let r = self.cell_rect(pos)?;
        let size = self
            .textures
            .get(&self.photo_at(pos)?.key())
            .map_or(r.size(), |t| t.tex.resolution_vec2());
        Some(Pose::cell(r, cover(size, r.size()), RADIUS))
    }

    fn draw(
        &mut self,
        ui: &Ui,
        origin: egui::Pos2,
        view: Rect,
        mouse: Option<egui::Pos2>,
        click: bool,
        menu: bool,
    ) -> Option<Hit> {
        let paint = ui.painter();
        let look = self.look;
        for s in &self.layout.sections {
            if s.y + HEADER < view.top() || s.y > view.bottom() {
                continue;
            }
            let at = origin + vec2(1.0, s.y + HEADER - 14.0);
            let month = MONTHS[s.month as usize - 1];
            let bottom = Align2::LEFT_BOTTOM;
            let r = write(paint, at, bottom, month, 19.0, BOLD, look.text);
            let at = r.right_bottom() + vec2(6.0, 0.0);
            let year = s.year.to_string();
            let r = write(paint, at, bottom, &year, 19.0, REGULAR, look.dim);
            let at = r.right_bottom() + vec2(10.0, -2.5);
            write(
                paint,
                at,
                bottom,
                &thousands(s.count),
                12.5,
                REGULAR,
                look.faint,
            );
        }

        let keys = ui.input(|i| i.modifiers);
        let many = !self.marked.is_empty();
        let mut hit = None;
        let mut missing = Vec::new();
        let (mut waiting, mut blank) = (0, 0_usize);
        let mut moving = false;
        let queued: HashSet<u128> = self
            .inbox
            .iter()
            .filter(|d| !d.rough)
            .map(|d| d.key)
            .collect();
        // Prepare photos before they appear, mostly in the direction of travel.
        let moved = view.top() - self.last_top;
        self.last_top = view.top();
        if moved != 0.0 {
            self.down = moved > 0.0;
        }
        let (behind, ahead) = (view.height() * 0.5, view.height() * 2.0);
        let near = if self.down {
            Rect::from_x_y_ranges(view.x_range(), view.top() - behind..=view.bottom() + ahead)
        } else {
            Rect::from_x_y_ranges(view.x_range(), view.top() - ahead..=view.bottom() + behind)
        };
        // The opened photo has left its place in the gallery.
        let away = self
            .viewer
            .as_ref()
            .map(|v| v.pos)
            .or(self.leaving.as_ref().and_then(|l| l.returning()));
        for row in self.layout.rows_in(near.top(), near.bottom()) {
            let shown = row.y + row.h >= view.top() && row.y <= view.bottom();
            for (pos, x, w) in self.layout.cells(&self.photos, row) {
                let photo = &self.photos[self.layout.photo(pos)];
                let key = photo.key();
                let good = match self.textures.get_mut(&key) {
                    Some(t) => {
                        t.used = self.frame;
                        !t.rough
                    }
                    None => {
                        blank += usize::from(shown && !self.failed.contains(&key));
                        false
                    }
                };
                if !good && !self.failed.contains(&key) {
                    waiting += usize::from(shown);
                    if !queued.contains(&key) {
                        let away = (view.top() - row.y - row.h).max(row.y - view.bottom());
                        missing.push((away.max(0.0), Job::from(photo)));
                    }
                }
                if !shown || away == Some(pos) {
                    continue;
                }
                let cell = Rect::from_min_size(origin + vec2(x, row.y), vec2(w, row.h));
                let id = egui::Id::unique(("cell", key));
                let over = mouse.is_some_and(|m| cell.contains(m));
                let hover = ui.ctx().animate_bool_with_time(id, over, 0.18);
                let marked = many && self.marked.contains(&key);
                let on = marked || self.selected == Some(pos);
                let chosen = ui.ctx().animate_bool_with_time(id.with("on"), on, 0.14);
                // The chosen photo steps back a little and gets a ring around it.
                let r = cell.shrink(5.0 * chosen);
                let corner = RADIUS - 2.0 * chosen;
                let seen = self
                    .textures
                    .get(&key)
                    .map_or(0.0, |t| t.born.elapsed().as_secs_f32() / FADE_IN);
                if seen < 1.0 {
                    paint.rect_filled(r, corner, look.empty);
                }
                if let Some(t) = self.textures.get(&key) {
                    moving |= seen < 1.0;
                    let uv = cover(t.tex.resolution_vec2(), r.size());
                    let uv = Rect::from_center_size(uv.center(), uv.size() * (1.0 - 0.05 * hover));
                    let tint = Color32::WHITE.gamma_multiply(seen.min(1.0));
                    paint.add(RectShape::filled(r, corner, tint).with_texture(t.tex.id(), uv));
                } else if self.failed.contains(&key) {
                    let name = photo.path.file_name().unwrap_or_default();
                    let name = display(&name.to_string_lossy());
                    let c = r.center();
                    let sign = if photo.is_video() {
                        icon::VIDEOS
                    } else {
                        icon::NO_PHOTO
                    };
                    draw_icon(paint, c - vec2(0.0, 12.0), sign, 24.0, look.faint);
                    let g = line(paint, &name, 12.0, REGULAR, look.dim, r.width() - 20.0);
                    paint.galley(c + vec2(-g.size().x / 2.0, 8.0), g, look.dim);
                }
                if hover > 0.0 {
                    let black = |a: f32| Color32::from_black_alpha((a * hover) as u8);
                    let h = r.height().min(64.0);
                    let low = Rect::from_min_max(pos2(r.left(), r.bottom() - h), r.max);
                    let mut round = egui::CornerRadius::ZERO;
                    (round.sw, round.se) = (corner as u8, corner as u8);
                    fade(
                        paint,
                        low.with_max_y(low.bottom() - corner),
                        black(0.0),
                        black(130.0),
                        true,
                    );
                    let foot = low.with_min_y(low.bottom() - corner);
                    paint.rect_filled(foot, round, black(130.0));
                    let day = meta::format_date(photo.date(self.settings.sort), "%a %-d %b");
                    let white = Color32::from_white_alpha((235.0 * hover) as u8);
                    let g = line(paint, &day, 12.0, MEDIUM, white, r.width() - 20.0);
                    let left = if photo.is_video() { 38.0 } else { 10.0 };
                    if g.size().x + left < r.width() {
                        let at = r.left_bottom() + vec2(left, -10.0 - g.size().y);
                        paint.galley(at, g, white);
                    }
                }
                if self.library.favorites.contains(&photo.path) && r.width() > 50.0 {
                    let at = r.right_top() + vec2(-17.0, 17.0);
                    heart(
                        paint,
                        at + vec2(0.0, 1.0),
                        17.0,
                        Color32::from_black_alpha(90),
                    );
                    heart(paint, at, 15.0, Color32::WHITE);
                }
                // A place to select it, on every photo as soon as one is selected.
                let tick = r.left_top() + vec2(19.0, 19.0);
                let show = if many { 1.0 } else { hover };
                let on_tick = over && mouse.is_some_and(|m| (m - tick).length() < 17.0);
                if show > 0.0 && r.width() > 50.0 {
                    let t = ui
                        .ctx()
                        .animate_bool_with_time(id.with("tick"), marked, 0.12);
                    let white = Color32::WHITE.gamma_multiply(show);
                    let back = Color32::from_black_alpha(
                        (if on_tick { 130.0 } else { 80.0 } * show) as u8,
                    );
                    paint.circle(tick, 10.0, back, Stroke::new(1.5, white));
                    if t > 0.0 {
                        paint.circle_filled(tick, 11.0 * t, look.accent);
                    }
                    if t > 0.0 || on_tick {
                        draw_icon(paint, tick, icon::CHECK, 14.0, white);
                    }
                }
                if photo.is_video() && !self.failed.contains(&key) {
                    play_badge(paint, r.left_bottom() + vec2(20.0, -18.0), 11.0);
                }
                if chosen > 0.0 {
                    let s = Stroke::new(2.5 * chosen, look.accent);
                    paint.rect_stroke(cell.shrink(1.0), RADIUS + 2.0, s, StrokeKind::Inside);
                }
                if over {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if click {
                        hit = Some(match () {
                            _ if menu => Hit::Menu(pos),
                            _ if keys.shift => Hit::Until(pos),
                            _ if many || keys.command || on_tick => Hit::Mark(pos),
                            _ => Hit::Open(pos),
                        });
                    }
                }
            }
        }
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.asked = missing.iter().map(|m| m.1.key).chain(queued).collect();
        self.thumbs.want(missing.into_iter().map(|m| m.1).collect());
        (self.probe.waiting, self.probe.blank_now) = (waiting, blank);
        if moving {
            ui.ctx().request_repaint();
        } else if waiting > 0 {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        hit
    }

    // ---- title bar ------------------------------------------------------

    /// Name of what is shown, and below it how much there is.
    fn heading(&self) -> (String, String) {
        let name = match &self.shown {
            Shown::Folder(f) => display(&f.file_name().unwrap_or(f.as_os_str()).to_string_lossy()),
            Shown::Videos => "Videos".to_owned(),
            Shown::Favorites => "Favorites".to_owned(),
            Shown::Album(i) => {
                let a = self.library.albums.get(*i);
                a.map_or(String::new(), |a| display(&a.name))
            }
            Shown::Moments => return ("Moments".into(), "Small stories from your photos".into()),
            Shown::People => {
                let s = match self.someone.len() {
                    0 => String::new(),
                    1 => "1 person".into(),
                    n => format!("{} people", thousands(n)),
                };
                return ("People".into(), s);
            }
            Shown::Set { title, .. } => display(title),
            Shown::All => "All photos".to_owned(),
        };
        let n = self.layout.order.len();
        let what = match (self.shown == Shown::Videos, n) {
            (true, 1) => "video",
            (true, _) => "videos",
            (false, 1) => "photo",
            (false, _) => "photos",
        };
        let count = match &self.shown {
            Shown::Set { text, .. } if !text.is_empty() => {
                format!("{text}, {} {what}", thousands(n))
            }
            _ => format!("{} {what}", thousands(n)),
        };
        // Once a month heading has scrolled away, the bar takes over its job.
        let i = self
            .layout
            .sections
            .partition_point(|s| s.y + 26.0 < self.offset);
        match i.checked_sub(1).and_then(|i| self.layout.sections.get(i)) {
            Some(s) => (
                format!("{} {}", MONTHS[s.month as usize - 1], s.year),
                if self.shown != Shown::All {
                    format!("{name}, {count}")
                } else {
                    count
                },
            ),
            None => (name, count),
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let look = self.look;
        let bar = self.area.with_max_y(self.area.top() + TOP);
        let solid = bar.with_max_y(bar.top() + 58.0);
        ui.painter().rect_filled(solid, 0.0, look.bg);
        let soft = bar.with_min_y(solid.bottom());
        fade(
            ui.painter(),
            soft,
            look.bg,
            look.bg.gamma_multiply(0.0),
            true,
        );

        let mut left = bar.left() + SIDE;
        if !self.sidebar_shown() {
            let r = Rect::from_min_size(pos2(left - 8.0, bar.top() + 16.0), Vec2::splat(34.0));
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
            if icon_button(&mut b, &look, icon::SIDEBAR, "Show folders (B)", false).clicked() {
                self.toggle_sidebar();
            }
            left += 34.0;
        }
        if let Shown::Set { from, .. } = &self.shown {
            let r = Rect::from_min_size(pos2(left - 8.0, bar.top() + 16.0), Vec2::splat(34.0));
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
            let to = (**from).clone();
            if icon_button(&mut b, &look, icon::BACK, "Back (Esc)", false).clicked() {
                self.show(to);
            }
            left += 34.0;
        }

        let mut right = bar.right() - SIDE + 8.0;
        if !self.photos.is_empty() && !self.is_page() {
            let r = Rect::from_min_max(
                pos2((right - 620.0).max(left), bar.top() + 16.0),
                pos2(right, bar.top() + 50.0),
            );
            let mut b = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(r)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            b.spacing_mut().item_spacing.x = 2.0;
            let sort = icon_button(&mut b, &look, icon::SORT, "Sort", false);
            egui::Popup::menu(&sort)
                .align(egui::RectAlign::BOTTOM_END)
                .gap(6.0)
                .show(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (by, name) in [
                        (SortBy::Taken, "Date taken"),
                        (SortBy::Modified, "Date changed"),
                    ] {
                        if menu_item(ui, &look, name, by == self.settings.sort)
                            && by != self.settings.sort
                        {
                            self.keep_place(|a| a.settings.sort = by);
                            self.change_settings();
                        }
                    }
                });
            self.filter_button(&mut b);
            right = self.search_field(&mut b, bar.width());
            if let Shown::Set { person, title, .. } = &self.shown {
                let ask = person
                    .as_ref()
                    .map(|p| Ask::Person((**p).clone(), title.clone()))
                    .filter(|_| {
                        icon_button(&mut b, &look, icon::RENAME, "Change the name", false).clicked()
                    });
                let video = icon_button(&mut b, &look, icon::VIDEOS, "Save as video", false);
                let play = icon_button(&mut b, &look, icon::PLAY, "Slideshow (S)", false);
                right = play.rect.left() - 12.0;
                if ask.is_some() {
                    self.ask = ask;
                }
                if video.clicked() {
                    self.save_movie(ui.ctx());
                } else if play.clicked() {
                    self.play_all(ui.ctx());
                }
            }
            // The size can also be changed with the keys, so it goes first when room is short.
            if right - left > 460.0 {
                b.add_space(6.0);
                let large = icon_button(&mut b, &look, icon::LARGE, "Larger (+)", false);
                let mut size = self.settings.row_height;
                if slider(&mut b, &look, &mut size, SIZES, 96.0, "Photo size") {
                    self.set_size(size);
                }
                let small = icon_button(&mut b, &look, icon::SMALL, "Smaller (−)", false);
                if large.clicked() {
                    self.set_size(self.settings.row_height * 1.2);
                } else if small.clicked() {
                    self.set_size(self.settings.row_height / 1.2);
                }
                right = small.rect.left() - 12.0;
            }
        }

        // The title slides when it changes, up or down with the photos.
        let now = self.heading();
        if now.0 != self.title.0 {
            let old = std::mem::replace(&mut self.title, now);
            let calm = self.title_at.elapsed().as_secs_f32() > 0.2;
            self.old_title = calm.then_some(old);
            self.title_at = Instant::now();
        } else {
            self.title.1 = now.1;
        }
        let e = ease(self.title_at.elapsed().as_secs_f32() / 0.28);
        let way = if self.down { 1.0 } else { -1.0 };
        let paint = ui.painter_at(bar);
        let put = |t: &(String, String), y: f32, alpha: f32| {
            let (a, b) = (
                look.text.gamma_multiply(alpha),
                look.dim.gamma_multiply(alpha),
            );
            let g = line(&paint, &t.0, 23.0, BOLD, a, right - left);
            paint.galley(pos2(left, bar.top() + 12.0 + y), g, a);
            let g = line(&paint, &t.1, 12.5, REGULAR, b, right - left);
            paint.galley(pos2(left + 1.0, bar.top() + 41.0), g, b);
        };
        if e < 1.0 {
            if let Some(old) = &self.old_title {
                put(&(old.0.clone(), String::new()), -14.0 * way * e, 1.0 - e);
            }
            put(&self.title, 14.0 * way * (1.0 - e), e);
            ui.ctx().request_repaint();
        } else {
            put(&self.title, 0.0, 1.0);
        }
    }

    // ---- years ----------------------------------------------------------

    /// Years on the right edge. They appear while scrolling or with the mouse near them.
    fn year_bar(&mut self, ui: &Ui, area: Rect) {
        let total = self.layout.height.max(1.0);
        let room = self.layout.height - self.page;
        if room <= 1.0 {
            return;
        }
        let look = self.look;
        let ctx = ui.ctx();
        let id = ui.scope_id().with("years");
        let recent = self.scrolled.elapsed() < Duration::from_millis(1100) && self.offset > 0.0;
        if recent {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        let was = ctx.animate_bool_with_time(id.with("near"), self.on_years, 0.2);
        let wide = if self.on_years { 72.0 } else { 26.0 };
        let zone = Rect::from_min_max(pos2(area.right() - wide, area.top() + TOP - 6.0), area.max);
        let r = ui.interact(zone, id, Sense::click_and_drag());
        self.on_years = r.hovered() || r.dragged();
        let show = ctx
            .animate_bool_with_time(id.with("show"), self.on_years || recent, 0.25)
            .max(was);

        let track = zone.shrink2(vec2(0.0, 16.0));
        let t = (self.offset / room).clamp(0.0, 1.0);
        let at = track.top() + t * track.height();
        let edge = area.right();
        let mut paint = ui.painter_at(area);
        if was > 0.0 {
            let mut p = paint.clone();
            p.set_opacity(was);
            let back = Rect::from_min_max(pos2(edge - 110.0, area.top() + TOP), area.max);
            fade(&p, back, look.bg.gamma_multiply(0.0), look.bg, false);
            let (mut last, mut last_dot) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
            let mut year = None;
            for s in &self.layout.sections {
                let y = track.top() + (s.y / total) * track.height();
                if y - last_dot >= 6.0 {
                    p.circle_filled(pos2(edge - 12.0, y), 1.2, look.faint);
                    last_dot = y;
                }
                if year != Some(s.year) && y - last >= 20.0 {
                    if (y - at).abs() > 22.0 {
                        let at = pos2(edge - 22.0, y);
                        let s = s.year.to_string();
                        write(&p, at, Align2::RIGHT_CENTER, &s, 12.0, MEDIUM, look.dim);
                    }
                    last = y;
                    year = Some(s.year);
                }
            }
        }
        // A thin handle always tells how far down the page is.
        let (w, h) = (3.0 + was, 34.0 - 10.0 * was);
        let y = (at - h / 2.0).clamp(track.top() - 8.0, track.bottom() + 8.0 - h);
        let handle = Rect::from_min_size(pos2(edge - 7.0 - w, y), vec2(w, h));
        let color = look.faint.lerp_to_gamma(look.accent, was);
        paint.rect_filled(handle, 2.0, color.gamma_multiply(0.35 + 0.65 * show));

        if let Some(m) = r.interact_pointer_pos()
            && (r.dragged() || r.clicked() || r.is_pointer_button_down_on())
        {
            let t = ((m.y - track.top()) / track.height()).clamp(0.0, 1.0);
            self.glide = None;
            self.jump = Some(t * room);
            ctx.request_repaint();
        }
        if show > 0.0 {
            let i = self
                .layout
                .sections
                .partition_point(|s| s.y <= self.offset + 1.0);
            if let Some(s) = self.layout.sections.get(i.saturating_sub(1)) {
                paint.set_opacity(show);
                let label = format!("{} {}", &MONTHS[s.month as usize - 1][..3], s.year);
                let g = line(&paint, &label, 13.0, MEDIUM, look.text, 200.0);
                let size = g.size() + vec2(22.0, 13.0);
                let y = handle.center().y;
                let min = pos2(handle.left() - size.x - 9.0, y - size.y / 2.0);
                float(&paint, &look, Rect::from_min_size(min, size), 11);
                paint.galley(min + vec2(11.0, 6.5), g, look.text);
            }
        }
    }

    // ---- nothing to show ------------------------------------------------

    fn welcome(&mut self, ui: &mut Ui) {
        let look = self.look;
        let area = ui.max_rect();
        let busy = self.events.is_some();
        let (title, text) = if busy && self.photos.is_empty() {
            ("Looking for photos", "This takes a moment the first time.")
        } else if self.photos.is_empty() {
            (
                "Add your first folder",
                "Photos stay where they are, on this computer.",
            )
        } else if !self.query.trim().is_empty() {
            if self.words.is_none() {
                ("Searching", "One moment.")
            } else {
                (
                    "Nothing found",
                    "Try a month, a year, a city, a camera or a folder.",
                )
            }
        } else if self.only != Only::default() {
            ("Nothing here", "No photo fits the filter.")
        } else {
            match &self.shown {
                Shown::Videos => ("No videos", "Videos in your folders appear here."),
                Shown::Favorites => (
                    "No favorites yet",
                    "Press D on a photo you love, or use the heart.",
                ),
                Shown::Album(_) => (
                    "This album is empty",
                    "Select photos and choose “Add to album”.",
                ),
                _ => ("Nothing here", "There are no photos in here."),
            }
        };
        let c = area.center() - vec2(0.0, 50.0);
        let p = ui.painter();
        p.circle_filled(c, 44.0, look.soft);
        draw_icon(p, c, icon::PHOTOS, 36.0, look.accent);
        let mid = Align2::CENTER_CENTER;
        write(p, c + vec2(0.0, 78.0), mid, title, 21.0, BOLD, look.text);
        write(p, c + vec2(0.0, 105.0), mid, text, 14.0, REGULAR, look.dim);
        if !self.photos.is_empty() {
            return;
        }
        let r = Rect::from_center_size(c + vec2(0.0, 150.0), vec2(150.0, 36.0));
        if busy {
            let r = Rect::from_center_size(r.center(), Vec2::splat(22.0));
            egui::Spinner::new().color(look.accent).paint_at(ui, r);
            return;
        }
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
        let c = Some(icon::FOLDER_PLUS);
        if sized_button(&mut b, &look, c, "Add folder", Kind::Main, 150.0).clicked() {
            self.pick_folder(ui.ctx(), false);
        }
    }

    // ---- keyboard -------------------------------------------------------

    /// How far to scroll so that a photo is in view. None if it already is.
    fn scroll_for(&self, pos: usize, from: f32) -> Option<f32> {
        let r = self.layout.rows.get(self.layout.row_of(pos))?;
        let (top, bottom) = (r.y - HEADER, r.y + r.h + GAP * 3.0);
        if top < from {
            Some(top.max(0.0))
        } else if bottom > from + self.page {
            Some(bottom - self.page)
        } else {
            None
        }
    }

    pub(super) fn select(&mut self, pos: usize) {
        self.selected = Some(pos);
        // Holding a key down must aim from where the page is going, not from where it is.
        let from = self.glide.unwrap_or(self.offset);
        if let Some(to) = self.scroll_for(pos, from) {
            self.glide = Some(to);
        }
    }

    pub(super) fn gallery_keys(&mut self, ctx: &egui::Context) {
        let hit = |keys: &[Key]| pressed(ctx, keys).is_some();
        if hit(&[Key::B]) {
            self.toggle_sidebar();
        }
        if with_ctrl(ctx, Key::F) || hit(&[Key::Slash]) {
            if self.is_page() {
                self.show(Shown::All);
            }
            self.start_search(ctx);
            return;
        }
        if hit(&[Key::Escape]) {
            if !self.marked.is_empty() {
                self.marked.clear();
            } else if self.selected.is_some() {
                self.selected = None;
            } else if !self.query.is_empty() {
                self.stop_search();
            } else if let Shown::Set { from, .. } = &self.shown {
                let to = (**from).clone();
                self.show(to);
            }
            return;
        }
        let n = self.layout.order.len();
        if n == 0 {
            if hit(&[Key::F1, Key::Questionmark]) {
                self.ask = Some(Ask::Keys);
            }
            return;
        }
        let shift = |key: Key| pressed(ctx, &[key]).is_some_and(|m| m.shift);
        // The first key press selects what is on screen instead of jumping to the top.
        let start = || {
            self.layout
                .rows_in(self.offset + 1.0, self.offset + self.page)
                .iter()
                .find(|r| r.y >= self.offset)
                .map(|r| r.start)
        };
        let cur = self.selected.filter(|p| *p < n);
        let from = cur.or_else(start).unwrap_or(0);
        let step = |to: usize| if cur.is_none() { from } else { to };
        let mut go = None;
        if hit(&[Key::L, Key::ArrowRight]) {
            go = Some(step((from + 1).min(n - 1)));
        } else if hit(&[Key::H, Key::ArrowLeft]) {
            go = Some(step(from.saturating_sub(1)));
        } else if hit(&[Key::J, Key::ArrowDown]) {
            go = Some(step(self.layout.vertical(&self.photos, from, true)));
        } else if hit(&[Key::K, Key::ArrowUp]) {
            go = Some(step(self.layout.vertical(&self.photos, from, false)));
        } else if hit(&[Key::Home]) {
            go = Some(0);
        } else if hit(&[Key::End]) || shift(Key::G) {
            go = Some(n - 1);
        } else if hit(&[Key::G]) {
            if self
                .last_g
                .is_some_and(|t| t.elapsed() < Duration::from_millis(600))
            {
                go = Some(0);
                self.last_g = None;
            } else {
                self.last_g = Some(Instant::now());
            }
        }
        if let Some(p) = go {
            self.select(p);
        }
        let from_y = self.glide.unwrap_or(self.offset);
        if hit(&[Key::PageDown]) {
            self.glide = Some(from_y + self.page * 0.9);
        } else if hit(&[Key::PageUp]) {
            self.glide = Some((from_y - self.page * 0.9).max(0.0));
        }
        if hit(&[Key::Plus, Key::Equals]) {
            self.set_size(self.settings.row_height * 1.15);
        } else if hit(&[Key::Minus]) {
            self.set_size(self.settings.row_height / 1.15);
        }
        if hit(&[Key::Enter, Key::Space])
            && let Some(p) = cur
        {
            self.open(p);
        } else if hit(&[Key::S]) {
            self.open(from);
            self.toggle_slideshow(ctx);
        } else if hit(&[Key::X]) {
            self.mark(from);
            self.selected = Some(from);
        } else if hit(&[Key::C]) && self.marked.len() > 1 {
            let f = self.chosen();
            self.compare(&f);
        } else if with_ctrl(ctx, Key::A) {
            let all = self.layout.order.iter();
            self.marked = all.map(|i| self.photos[*i as usize].key()).collect();
        }
        self.action_keys(ctx);
    }

    // ---- selecting ------------------------------------------------------

    /// The right mouse button takes the selection it is on, or else this photo alone.
    fn press(&mut self, pos: usize) {
        let marked = self
            .photo_at(pos)
            .is_some_and(|p| self.marked.contains(&p.key()));
        if !marked {
            self.marked.clear();
        }
        self.selected = Some(pos);
    }

    fn mark(&mut self, pos: usize) {
        if let Some(k) = self.photo_at(pos).map(Photo::key)
            && !self.marked.remove(&k)
        {
            self.marked.insert(k);
        }
        self.anchor = Some(pos);
        self.selected = None;
    }

    fn mark_until(&mut self, pos: usize) {
        let from = self.anchor.or(self.selected).unwrap_or(pos);
        for p in from.min(pos)..=from.max(pos) {
            if let Some(k) = self.photo_at(p).map(Photo::key) {
                self.marked.insert(k);
            }
        }
        self.anchor = Some(pos);
        self.selected = None;
    }

    /// Floats at the bottom while photos are selected.
    fn selection_bar(&mut self, ui: &mut Ui) {
        let look = self.look;
        let ctx = ui.ctx().clone();
        let n = self.marked.len();
        let id = egui::Id::unique("selection");
        let t = ctx.animate_bool_with_time_and_easing(id, n > 0, 0.2, ease);
        if t <= 0.0 {
            return;
        }
        let compare = (2..=4).contains(&n);
        let count = match n {
            0 => String::new(),
            n => format!("{} selected", thousands(n)),
        };
        let g = line(ui.painter(), &count, 13.5, MEDIUM, look.text, 200.0);
        let tools = 6 + usize::from(compare);
        let w = g.size().x + 40.0 + tools as f32 * 38.0;
        let size = vec2(w, 50.0);
        let at = pos2(
            self.area.center().x - w / 2.0,
            self.area.bottom() - 72.0 + 40.0 * (1.0 - t),
        );
        let r = Rect::from_min_size(at, size);
        // Swallow clicks, so they never reach photos below.
        ui.interact(r, id, Sense::click());
        let mut b = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r.shrink2(vec2(10.0, 0.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        b.multiply_opacity(t);
        float(b.painter(), &look, r, 16);
        b.spacing_mut().item_spacing.x = 4.0;
        let (q, _) = b.allocate_exact_size(vec2(g.size().x + 18.0, 34.0), Sense::hover());
        let at = pos2(q.left() + 8.0, q.center().y - g.size().y / 2.0);
        b.painter().galley(at, g, look.text);
        if n == 0 {
            return;
        }
        let mut tool = |c, tip| icon_button(&mut b, &look, c, tip, false);
        let love = tool(icon::HEART, "Favorite (D)").clicked();
        let album = tool(icon::ALBUM, "Add to album").clicked();
        let copy = tool(icon::COPY, "Copy (Ctrl C)").clicked();
        let compare = compare && tool(icon::COMPARE, "Compare (C)").clicked();
        let bin = tool(icon::TRASH, "Delete (Del)").clicked();
        let more = tool(icon::MORE, "More");
        let clear = tool(icon::CLOSE, "Select nothing (Esc)").clicked();
        egui::Popup::menu(&more)
            .align(egui::RectAlign::TOP_END)
            .gap(10.0)
            .show(|ui| {
                let files = self.chosen();
                self.photo_menu(ui, &look, &files);
            });
        if love {
            let f = self.chosen();
            self.favorite(&f);
        } else if album {
            self.ask = Some(Ask::Albums(self.chosen(), String::new()));
        } else if copy {
            let f = self.chosen();
            self.copy(&ctx, f);
        } else if compare {
            let f = self.chosen();
            self.compare(&f);
        } else if bin {
            let f = self.chosen();
            self.ask_delete(f);
        } else if clear {
            self.marked.clear();
        }
    }

    // ---- searching ------------------------------------------------------

    pub(super) fn start_search(&mut self, ctx: &egui::Context) {
        self.searching = true;
        self.focus_search = true;
        ctx.request_repaint();
    }

    fn stop_search(&mut self) {
        self.searching = false;
        if !self.query.is_empty() {
            self.query.clear();
            self.keep_place(|_| {});
        }
    }

    /// Opens to the left when it is needed. Returns where it begins.
    fn search_field(&mut self, b: &mut Ui, room: f32) -> f32 {
        let look = self.look;
        let ctx = b.ctx().clone();
        let id = egui::Id::unique("search");
        let open = self.searching || !self.query.is_empty();
        let t = ctx.animate_bool_with_time_and_easing(id.with("open"), open, 0.2, ease);
        let icon_only = 34.0;
        let w = icon_only + (270f32.min(room * 0.4) - icon_only) * t;
        if t <= 0.0 {
            let r = icon_button(b, &look, icon::SEARCH, "Search (Ctrl F)", false);
            if r.clicked() {
                self.start_search(&ctx);
            }
            return r.rect.left() - 12.0;
        }
        let (r, _) = b.allocate_exact_size(vec2(w, 34.0), Sense::hover());
        let p = b.painter();
        let focus = ctx.memory(|m| m.has_focus(id));
        let color = if focus { look.accent } else { look.line };
        p.rect(
            r,
            10.0,
            look.text.gamma_multiply(0.05),
            Stroke::new(1.0, color.gamma_multiply(t)),
            StrokeKind::Inside,
        );
        draw_icon(
            p,
            r.left_center() + vec2(17.0, 0.0),
            icon::SEARCH,
            16.0,
            look.dim,
        );
        let inner = Rect::from_min_max(r.min + vec2(34.0, 0.0), pos2(r.right() - 30.0, r.bottom()));
        if inner.width() > 40.0 {
            let mut c = b.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            c.set_clip_rect(inner);
            let hint = "Place, date, person, name";
            let edit = egui::TextEdit::singleline(&mut self.query)
                .id(id)
                .frame(egui::Frame::NONE)
                .font(egui::FontId::proportional(13.5))
                .text_color(look.text)
                .hint_text(egui::RichText::new(hint).color(look.faint))
                .desired_width(f32::INFINITY);
            let resp = c.add(edit);
            if std::mem::take(&mut self.focus_search) {
                resp.request_focus();
            }
            if resp.changed() {
                self.glide = None;
                self.jump = Some(0.0);
                self.selected = None;
                self.marked.clear();
                self.rebuild();
            }
            if resp.lost_focus() {
                if ctx.input(|i| i.key_pressed(Key::Escape)) || self.query.is_empty() {
                    self.stop_search();
                } else if ctx.input(|i| i.key_pressed(Key::Enter)) && !self.layout.order.is_empty()
                {
                    self.selected = Some(0);
                }
            }
        }
        let x = Rect::from_center_size(r.right_center() - vec2(16.0, 0.0), Vec2::splat(26.0));
        let resp = b.interact(x, id.with("clear"), Sense::click());
        let color = if resp.hovered() {
            look.text
        } else {
            look.faint
        };
        draw_icon(b.painter(), x.center(), icon::CLOSE, 15.0, color);
        if resp.clicked() {
            self.stop_search();
        }
        r.left() - 12.0
    }

    fn filter_button(&mut self, b: &mut Ui) {
        let look = self.look;
        let on = self.only != Only::default();
        let r = icon_button(b, &look, icon::FILTER, "Filter", on);
        let mut only = self.only;
        egui::Popup::menu(&r)
            .align(egui::RectAlign::BOTTOM_END)
            .gap(6.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let group = |ui: &mut Ui, name: &str, v: &mut u8, items: &[&str]| {
                    caption(ui, &look, name);
                    for (i, s) in items.iter().enumerate() {
                        let i = i as u8 + 1;
                        if menu_item(ui, &look, s, *v == i) {
                            *v = if *v == i { 0 } else { i };
                        }
                    }
                };
                if menu_item(ui, &look, "Only favorites", only.favorites) {
                    only.favorites = !only.favorites;
                }
                group(ui, "Kind", &mut only.kind, &["Photos", "Videos"]);
                group(ui, "Shape", &mut only.shape, &["Wide", "Tall", "Square"]);
                let sizes = [
                    "Small, below 2 MP",
                    "Medium, 2 to 8 MP",
                    "Large, above 8 MP",
                ];
                group(ui, "Size", &mut only.size, &sizes);
                if only != Only::default() {
                    ui.add_space(6.0);
                    if sized_button(ui, &look, None, "Show everything", Kind::Plain, 190.0)
                        .clicked()
                    {
                        only = Only::default();
                        ui.close();
                    }
                }
            });
        if only != self.only {
            self.marked.clear();
            self.keep_place(|a| a.only = only);
        }
    }
}
