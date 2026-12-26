//! What to show: everything, a page, an album or a folder.

use super::*;

pub(super) const WIDTH: f32 = 244.0;
const PAD: f32 = 12.0;

struct RowOf<'a> {
    icon: char,
    name: &'a str,
    count: usize,
    depth: usize,
    on: bool,
    /// Whether it can be unfolded, and whether it is.
    kids: Option<bool>,
    removable: bool,
}

#[derive(Default, PartialEq)]
enum Hit {
    #[default]
    None,
    Choose,
    Fold,
    Remove,
}

impl App {
    /// Small windows show the folders above the photos, and only when asked.
    pub(super) fn narrow(&self) -> bool {
        self.window.x < 780.0
    }

    pub(super) fn sidebar_shown(&self) -> bool {
        if self.narrow() {
            self.drawer
        } else {
            self.settings.sidebar
        }
    }

    pub(super) fn toggle_sidebar(&mut self) {
        if self.narrow() {
            self.drawer = !self.drawer;
        } else {
            self.settings.sidebar = !self.settings.sidebar;
            self.change_settings();
        }
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui) {
        let look = self.look;
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, look.side);
        let edge = area.with_min_x(area.right() - 1.0);
        ui.painter().rect_filled(edge, 0.0, look.line);
        // Swallow clicks, so they never reach photos below.
        ui.interact(area, ui.scope_id().with("side"), Sense::click());

        let logo = Rect::from_min_size(area.min + vec2(PAD + 6.0, 20.0), Vec2::splat(26.0));
        let uv = viewer::WHOLE;
        ui.painter().image(self.logo.id(), logo, uv, Color32::WHITE);
        write(
            ui.painter(),
            pos2(logo.right() + 10.0, logo.center().y),
            Align2::LEFT_CENTER,
            "RustyPhotos",
            16.0,
            BOLD,
            look.text,
        );
        let r = Rect::from_min_size(
            pos2(area.right() - PAD - 34.0, area.top() + 16.0),
            Vec2::splat(34.0),
        );
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
        if icon_button(&mut b, &look, icon::SIDEBAR, "Hide folders (B)", false).clicked() {
            self.toggle_sidebar();
        }

        let status = self.status();
        let foot = if status.is_some() { 126.0 } else { 62.0 };
        let list = Rect::from_min_max(
            pos2(area.left() + PAD, area.top() + 70.0),
            pos2(area.right() - PAD, area.bottom() - foot),
        );
        let mut ui2 = ui.new_child(egui::UiBuilder::new().max_rect(list));
        let mut choose = None;
        let mut remove = None;
        let mut drop_album = None;
        let mut add_folder = false;
        {
            let ui = &mut ui2;
            ui.spacing_mut().item_spacing.y = 2.0;
            let love = self.library.favorites.len();
            let page = |s: &Shown, w: &Shown| {
                s == w || matches!(s, Shown::Set { from, .. } if **from == *w)
            };
            for (what, c, name, count) in [
                (Shown::All, icon::PHOTOS, "All photos", self.photos.len()),
                (Shown::Favorites, icon::HEART, "Favorites", love),
                (Shown::Videos, icon::VIDEOS, "Videos", self.video_count),
                (Shown::Moments, icon::MOMENTS, "Moments", 0),
                (Shown::People, icon::PEOPLE, "People", self.someone.len()),
            ] {
                let on = page(&self.shown, &what);
                if what == Shown::Videos && count == 0 && !on {
                    continue;
                }
                let row = RowOf {
                    icon: c,
                    name,
                    count,
                    depth: 0,
                    on,
                    kids: None,
                    removable: false,
                };
                if side_row(ui, &look, &row).0 == Hit::Choose {
                    choose = Some(what);
                }
            }
            let mut fold = None;
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if part(ui, &look, "Albums", "New album") {
                        self.ask = Some(Ask::Albums(Vec::new(), String::new()));
                    }
                    for (i, a) in self.library.albums.iter().enumerate() {
                        let on = self.shown == Shown::Album(i);
                        let name = display(&a.name);
                        let row = RowOf {
                            icon: icon::ALBUM,
                            name: &name,
                            count: a.photos.len(),
                            depth: 0,
                            on,
                            kids: None,
                            removable: true,
                        };
                        let (hit, resp) = side_row(ui, &look, &row);
                        match hit {
                            Hit::Choose => choose = Some(Shown::Album(i)),
                            Hit::Remove => drop_album = Some(i),
                            _ => {}
                        }
                        resp.context_menu(|ui| {
                            if menu_entry(ui, &look, icon::RENAME, "Rename…", "") {
                                self.ask = Some(Ask::RenameAlbum(i, a.name.clone()));
                                ui.close();
                            }
                            if menu_entry(ui, &look, icon::TRASH, "Remove album", "") {
                                drop_album = Some(i);
                                ui.close();
                            }
                        });
                    }
                    if part(ui, &look, "Folders", "Add folder") {
                        add_folder = true;
                    }
                    // Large collections start folded below the first level.
                    let many = self.folders.len() > 24;
                    let mut hidden = usize::MAX;
                    for (i, f) in self.folders.iter().enumerate() {
                        if f.depth > hidden {
                            continue;
                        }
                        hidden = usize::MAX;
                        let kids = self.folders.get(i + 1).is_some_and(|n| n.depth > f.depth);
                        let folded = *self
                            .folded
                            .get(&f.path)
                            .unwrap_or(&(many && f.depth >= 1 && kids));
                        if kids && folded {
                            hidden = f.depth;
                        }
                        let on = matches!(&self.shown, Shown::Folder(p) if *p == f.path);
                        let row = RowOf {
                            icon: if on { icon::FOLDER_OPEN } else { icon::FOLDER },
                            name: &f.name,
                            count: f.count,
                            depth: f.depth,
                            on,
                            kids: kids.then_some(!folded),
                            removable: f.root,
                        };
                        match side_row(ui, &look, &row).0 {
                            Hit::Choose => choose = Some(Shown::Folder(f.path.clone())),
                            Hit::Fold => fold = Some((f.path.clone(), !folded)),
                            Hit::Remove => remove = Some(f.path.clone()),
                            Hit::None => {}
                        }
                    }
                });
            if let Some((path, folded)) = fold {
                self.folded.insert(path, folded);
            }
        }

        // What is going on, and below it the things that are always there.
        let foot = Rect::from_min_max(
            pos2(area.left() + PAD, area.bottom() - 48.0),
            pos2(area.right() - PAD, area.bottom() - 12.0),
        );
        if let Some((text, done)) = status {
            let r = Rect::from_min_size(foot.min - vec2(0.0, 60.0), vec2(foot.width(), 50.0));
            let p = ui.painter();
            p.rect_filled(r, 10.0, look.hover);
            let g = line(p, &text, 12.0, MEDIUM, look.dim, r.width() - 24.0);
            let y = if done.is_some() { 10.0 } else { 17.0 };
            p.galley(r.min + vec2(12.0, y), g, look.dim);
            if let Some(t) = done {
                let track = Rect::from_min_size(
                    r.left_bottom() + vec2(12.0, -16.0),
                    vec2(r.width() - 24.0, 4.0),
                );
                p.rect_filled(track, 2.0, look.line);
                let w = (track.width() * t.clamp(0.0, 1.0)).max(4.0);
                let bar = Rect::from_min_size(track.min, vec2(w, 4.0));
                p.rect_filled(bar, 2.0, look.accent);
            }
            if let Some(m) = &self.making {
                let x =
                    Rect::from_center_size(r.right_top() + vec2(-18.0, 17.0), Vec2::splat(24.0));
                let resp = ui
                    .interact(x, ui.scope_id().with("stop"), Sense::click())
                    .on_hover_text("Stop");
                let c = if resp.hovered() { look.text } else { look.dim };
                draw_icon(ui.painter(), x.center(), icon::CLOSE, 14.0, c);
                if resp.clicked() {
                    m.stop.store(true, Ordering::Relaxed);
                }
            }
        }
        let mut b = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(foot)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        let themes = [Theme::Light, Theme::System, Theme::Dark];
        let on = themes
            .iter()
            .position(|t| *t == self.settings.theme)
            .unwrap_or(1);
        let items = [
            (icon::SUN, "Light"),
            (icon::SYSTEM, "Like the system"),
            (icon::MOON, "Dark"),
        ];
        if let Some(i) = choice(&mut b, &look, &items, on) {
            self.settings.theme = themes[i];
            self.change_settings();
        }
        let hint = "Copy new photos from a phone or memory card";
        let w = b.available_width() - 2.0;
        let import = sized_button(&mut b, &look, Some(icon::IMPORT), "Import", Kind::Plain, w);
        if import.on_hover_text(hint).clicked() && self.import.is_none() {
            self.pick_folder(ui.ctx(), true);
        }

        if let Some(what) = choose {
            self.show(what);
        }
        if let Some(i) = drop_album {
            self.ask_remove_album(i);
        }
        if add_folder {
            self.pick_folder(ui.ctx(), false);
        }
        if let Some(r) = remove {
            self.remove_folder(&r);
        }
    }

    /// Only forgets the folder. The photos stay where they are.
    fn remove_folder(&mut self, r: &Path) {
        self.settings.folders.retain(|f| f != r);
        if matches!(&self.shown, Shown::Folder(f) if f.starts_with(r)) {
            self.shown = Shown::All;
        }
        let roots = self.settings.folders.clone();
        self.keep_place(|a| {
            a.photos
                .retain(|p| roots.iter().any(|f| p.path.starts_with(f)));
        });
        self.change_settings();
        self.say("Folder removed from RustyPhotos. Your files were not touched.");
        self.rescan();
    }

    /// One line of text, and how much of the work is done.
    fn status(&mut self) -> Option<(String, Option<f32>)> {
        if let Some(i) = &self.import {
            let done = i.progress.0.load(Ordering::Relaxed);
            return Some(match i.progress.1.load(Ordering::Relaxed) {
                0 => ("Looking for new photos".into(), None),
                n => (
                    format!(
                        "Copying {} of {}",
                        thousands((done + 1).min(n)),
                        thousands(n)
                    ),
                    Some(done as f32 / n as f32),
                ),
            });
        }
        if let Some(m) = &self.making {
            let t = m.part.load(Ordering::Relaxed) as f32 / 1000.0;
            return Some(("Making the video".into(), Some(t)));
        }
        if self.events.is_some() && self.first_scan {
            let n = thousands(self.photos.len());
            return Some((format!("Finding photos: {n}"), None));
        }
        let left = self.thumbs.idle_left();
        self.most_left = if left == 0 {
            0
        } else {
            self.most_left.max(left)
        };
        if left > 0 {
            return Some((
                format!("Preparing previews: {} left", thousands(left)),
                Some(1.0 - left as f32 / self.most_left as f32),
            ));
        }
        if let Some(s) = &self.face_search {
            let done = s.done.load(Ordering::Relaxed);
            let left = s.all.saturating_sub(done);
            return Some((
                format!("Looking for people: {} left", thousands(left)),
                Some(done as f32 / s.all.max(1) as f32),
            ));
        }
        match self.unreadable {
            0 => None,
            1 => Some(("1 file could not be opened".into(), None)),
            n => Some((format!("{} files could not be opened", thousands(n)), None)),
        }
    }
}

/// Heading of a part of the list, with a plus behind it.
fn part(ui: &mut Ui, look: &Look, name: &str, tip: &str) -> bool {
    ui.add_space(12.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let at = r.left_center() + vec2(10.0, 0.0);
    write(
        ui.painter(),
        at,
        Align2::LEFT_CENTER,
        name,
        12.0,
        MEDIUM,
        look.faint,
    );
    let plus = Rect::from_center_size(r.right_center() - vec2(17.0, 0.0), Vec2::splat(34.0));
    let mut b = ui.new_child(egui::UiBuilder::new().max_rect(plus));
    icon_button(&mut b, look, icon::PLUS, tip, false).clicked()
}

fn side_row(ui: &mut Ui, look: &Look, row: &RowOf) -> (Hit, egui::Response) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, row.on, row.name));
    let h = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let on = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("on"), row.on, 0.15);
    let p = ui.painter();
    p.rect_filled(r, 9.0, look.hover.gamma_multiply(h * (1.0 - on)));
    p.rect_filled(r, 9.0, look.soft.gamma_multiply(on));

    let mouse = resp.hover_pos();
    let y = r.center().y;
    // The arrow sits in front of the icon and takes no room when there is none.
    let left = r.left() + 10.0 + row.depth.min(4) as f32 * 14.0;
    let mid = pos2(left + 9.0, y);
    let end = Rect::from_center_size(pos2(r.right() - 17.0, y), vec2(28.0, 28.0));
    let on_end = mouse.is_some_and(|m| end.contains(m));
    let fold = row
        .kids
        .map(|open| (open, Rect::from_center_size(mid, vec2(26.0, 30.0))));
    let on_fold = fold.is_some_and(|(_, r)| mouse.is_some_and(|m| r.contains(m)));

    let color = look
        .dim
        .lerp_to_gamma(look.text, h)
        .lerp_to_gamma(look.accent, on);
    match fold {
        // With the mouse on it, the folder icon turns into an arrow.
        Some((open, _)) if resp.hovered() => {
            let t = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("open"), open, 0.12);
            let c = if on_fold { look.text } else { color };
            let v = |x: f32, y: f32| {
                let a = t * std::f32::consts::FRAC_PI_2;
                mid + egui::emath::Rot2::from_angle(a) * vec2(x, y)
            };
            let arrow = vec![v(-2.5, -5.0), v(2.5, 0.0), v(-2.5, 5.0)];
            p.add(egui::Shape::line(arrow, Stroke::new(1.7, c)));
        }
        _ => draw_icon(p, mid, row.icon, 17.0, color),
    }
    let right = if row.removable && resp.hovered() {
        let c = if on_end { look.text } else { look.faint };
        draw_icon(p, end.center(), icon::CLOSE, 15.0, c);
        end.left()
    } else {
        write(
            p,
            pos2(r.right() - 11.0, y),
            Align2::RIGHT_CENTER,
            &if row.count > 0 {
                thousands(row.count)
            } else {
                String::new()
            },
            12.0,
            REGULAR,
            look.faint.lerp_to_gamma(look.accent, on),
        )
        .left()
    };
    let x = left + 28.0;
    let weight = if row.on { 600.0 } else { 480.0 };
    let g = line(p, row.name, 13.5, weight, look.text, right - x - 6.0);
    p.galley(pos2(x, y - g.size().y / 2.0), g, look.text);
    let hit = match resp.clicked() {
        false => Hit::None,
        true if row.removable && on_end => Hit::Remove,
        true if on_fold => Hit::Fold,
        true => Hit::Choose,
    };
    let resp = if row.removable && on_end {
        resp.on_hover_text("Remove from RustyPhotos. Files are kept.")
    } else {
        resp
    };
    (hit, resp)
}
