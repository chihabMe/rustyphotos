//! Moments and People: pages of cards instead of rows of photos.

use super::*;

/// A moment, with everything needed to show it even when the list of photos changes.
pub(super) struct Story {
    title: String,
    text: String,
    cover: Photo,
    files: Arc<HashSet<PathBuf>>,
    today: bool,
}

/// Someone, and the photo that shows this face best.
pub(super) struct Someone {
    group: Arc<people::Group>,
    face: people::Face,
    photo: Photo,
}

const EDGE: f32 = 20.0;
const SPACE: f32 = 14.0;

impl App {
    pub(super) fn is_page(&self) -> bool {
        matches!(self.shown, Shown::Moments | Shown::People)
    }

    /// Show something else in the large part of the window.
    pub(super) fn show(&mut self, what: Shown) {
        // Coming back to a page, it should be where it was.
        let back = match (&self.shown, &what) {
            (Shown::Set { from, .. }, w) if **from == *w => self.page_offset,
            (Shown::Moments | Shown::People, Shown::Set { .. }) => {
                self.page_offset = self.offset;
                0.0
            }
            _ => 0.0,
        };
        self.shown = what;
        self.selected = None;
        self.marked.clear();
        self.drawer = false;
        self.glide = None;
        self.jump = Some(back);
        self.entered = Instant::now();
        self.rebuild();
    }

    // ---- moments --------------------------------------------------------

    fn find_moments(&mut self, ctx: &egui::Context) {
        if self.moments.is_some() || self.moments_busy || self.first_scan {
            return;
        }
        self.moments_busy = true;
        let (photos, favorites) = (self.photos.clone(), self.library.favorites.clone());
        self.later(
            ctx,
            move || {
                let now = meta::local_seconds(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64),
                );
                moments::find(&photos, now, |p| favorites.contains(&p.path))
                    .into_iter()
                    .map(|m| Story {
                        cover: photos[m.cover as usize].clone(),
                        files: Arc::new(
                            m.photos
                                .iter()
                                .map(|i| photos[*i as usize].path.clone())
                                .collect(),
                        ),
                        title: m.title,
                        text: m.text,
                        today: m.today,
                    })
                    .collect::<Vec<_>>()
            },
            |app, _, found| {
                app.moments = Some(found);
                app.moments_busy = false;
            },
        );
    }

    pub(super) fn moments_page(&mut self, ui: &mut Ui, live: bool) {
        let ctx = ui.ctx().clone();
        self.find_moments(&ctx);
        let look = self.look;
        let Some(stories) = self.moments.take() else {
            let c = self.area.center();
            let r = Rect::from_center_size(c, Vec2::splat(24.0));
            egui::Spinner::new().color(look.accent).paint_at(ui, r);
            return;
        };
        if stories.is_empty() {
            self.note(
                ui,
                icon::MOMENTS,
                "No moments yet",
                "They appear once there are photos from different days, taken with a camera or phone.",
            );
            self.moments = Some(stories);
            return;
        }
        let mut open = None;
        let mut play = false;
        self.page(ui, live, |app, ui, width, origin, missing| {
            let per_row = ((width + SPACE) / 300.0).floor().max(1.0);
            let w = (width - SPACE * (per_row - 1.0)) / per_row;
            let h = (w * 0.72).min(270.0);
            let mut y = 0.0;
            let mut column = 0.0;
            for (i, s) in stories.iter().enumerate() {
                // What happened on this day gets the whole width.
                let large = s.today && i == 0;
                let size = if large {
                    vec2(width, (width * 0.36).clamp(210.0, 380.0))
                } else {
                    vec2(w, h)
                };
                let r = Rect::from_min_size(origin + vec2(column * (w + SPACE), y), size);
                if large {
                    y += size.y + SPACE;
                } else {
                    column += 1.0;
                    if column >= per_row {
                        column = 0.0;
                        y += h + SPACE;
                    }
                }
                let resp = ui.interact(r, ui.scope_id().with(("story", i)), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &s.title));
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let hover = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.2);
                let p = ui.painter();
                p.add(look.shade(20).as_shape(r.shrink(2.0), 16));
                app.cover_photo(p, r, 16.0, &s.cover, 1.0 - 0.05 * hover, missing);
                let black = Color32::from_black_alpha;
                let low = r.with_min_y(r.bottom() - (size.y * 0.62).min(170.0));
                let foot = low.with_min_y(low.bottom() - 16.0);
                fade(p, low.with_max_y(foot.top()), black(0), black(165), true);
                let round = egui::CornerRadius {
                    sw: 16,
                    se: 16,
                    ..egui::CornerRadius::ZERO
                };
                p.rect_filled(foot, round, black(165));
                let at = r.left_bottom() + vec2(18.0, -18.0);
                let size = if large { 28.0 } else { 18.0 };
                let room = r.width() - 80.0;
                let white = Color32::WHITE;
                let soft = Color32::from_white_alpha(200);
                let g = line(p, &s.text, 12.5, REGULAR, soft, room);
                let low = at.y - g.size().y;
                p.galley(pos2(at.x, low), g, soft);
                let g = line(p, &display(&s.title), size, BOLD, white, room);
                p.galley(pos2(at.x, low - g.size().y - 2.0), g, white);
                let c = r.right_bottom() - vec2(34.0, 34.0);
                let over = resp.hover_pos().is_some_and(|m| (m - c).length() < 22.0);
                if hover > 0.0 {
                    p.circle_filled(c, 17.0 + 2.0 * hover, black((130.0 * hover) as u8));
                    let c2 = Color32::WHITE.gamma_multiply(hover);
                    draw_icon(p, c + vec2(1.0, 0.0), icon::PLAY, 16.0, c2);
                }
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    open = Some(i);
                    play = over;
                }
            }
            if column > 0.0 {
                y += h + SPACE;
            }
            y
        });
        if let Some(s) = open.and_then(|i| stories.get(i)) {
            let set = Shown::Set {
                title: s.title.clone(),
                // The number is counted again there.
                text: match s.text.rsplit_once(", ") {
                    Some((a, b)) if b.contains(" photo") => a.to_owned(),
                    _ => s.text.clone(),
                },
                files: s.files.clone(),
                from: Box::new(Shown::Moments),
                person: None,
            };
            self.moments = Some(stories);
            self.show(set);
            if play {
                self.play_all(&ctx);
            }
        } else {
            self.moments = Some(stories);
        }
    }

    /// A photo that fills a rectangle with round corners.
    fn cover_photo(
        &mut self,
        p: &egui::Painter,
        r: Rect,
        corner: f32,
        photo: &Photo,
        part: f32,
        missing: &mut Vec<(f32, Job)>,
    ) {
        let key = photo.key();
        p.rect_filled(r, corner, self.look.empty);
        match self.textures.get_mut(&key) {
            Some(t) => {
                t.used = self.frame;
                let mut uv = cover(t.tex.resolution_vec2(), r.size());
                // Faces are rather in the upper half.
                uv = uv.translate(vec2(0.0, -uv.min.y * 0.4));
                let uv = Rect::from_center_size(uv.center(), uv.size() * part);
                let seen = (t.born.elapsed().as_secs_f32() / 0.22).min(1.0);
                let tint = Color32::WHITE.gamma_multiply(seen);
                p.add(RectShape::filled(r, corner, tint).with_texture(t.tex.id(), uv));
                if seen < 1.0 {
                    p.ctx().request_repaint();
                }
            }
            None if !self.failed.contains(&key) => missing.push((r.top(), Job::from(photo))),
            None => {}
        }
        // The preview is not sharp enough for a large card.
        let ctx = p.ctx();
        let longest = (r.width() * ctx.pixels_per_point()) as u32;
        if longest < 640 || self.viewer.is_some() || photo.is_video() {
            return;
        }
        let max = longest.clamp(1000, 2400);
        let ask = viewer::Request {
            key,
            path: photo.path.clone(),
            orientation: photo.orientation,
            max: (max, max),
            full: false,
        };
        self.loader.want(ctx, vec![ask]);
        let sharp = self.loader.ready.get(&key).map(|l| l.tex.clone());
        let id = egui::Id::unique(("sharp", key));
        let t = ctx.animate_bool_with_time(id, sharp.is_some(), 0.25);
        if let Some(tex) = sharp {
            let mut uv = cover(tex.resolution_vec2(), r.size());
            uv = uv.translate(vec2(0.0, -uv.min.y * 0.4));
            let uv = Rect::from_center_size(uv.center(), uv.size() * part);
            let tint = Color32::WHITE.gamma_multiply(t);
            p.add(RectShape::filled(r, corner, tint).with_texture(tex.id(), uv));
        }
    }

    /// A page that scrolls. `add` draws from the given corner and returns how high it is.
    fn page(
        &mut self,
        ui: &mut Ui,
        live: bool,
        add: impl FnOnce(&mut App, &mut Ui, f32, egui::Pos2, &mut Vec<(f32, Job)>) -> f32,
    ) {
        let area = self.area;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        let mut sa = egui::ScrollArea::vertical()
            .id_salt("page")
            .auto_shrink([false, false]);
        if !live {
            sa = sa.scroll_source(egui::scroll_area::ScrollSource::NONE);
        }
        if let Some(j) = self.jump.take() {
            sa = sa.vertical_scroll_offset(j.max(0.0));
        }
        let mut missing = Vec::new();
        // Comes up softly when the page is opened.
        let t = ease(self.entered.elapsed().as_secs_f32() / 0.35);
        if t < 1.0 {
            ui.ctx().request_repaint();
        }
        let out = sa.show(&mut child, |ui| {
            ui.set_width(area.width());
            ui.multiply_opacity(t);
            let origin = ui.min_rect().min + vec2(EDGE, gallery::TOP + 4.0 + 16.0 * (1.0 - t));
            let h = add(
                self,
                ui,
                area.width() - EDGE * 2.0 - 4.0,
                origin,
                &mut missing,
            );
            ui.allocate_exact_size(vec2(1.0, gallery::TOP + h + 20.0), Sense::hover());
        });
        self.offset = out.state.clamped_offset().y;
        self.probe.waiting = missing.len();
        self.ask_for(missing);
    }

    /// Ask for these previews, nearest first, and forget what was asked before.
    pub(super) fn ask_for(&mut self, mut missing: Vec<(f32, Job)>) {
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        let ready: HashSet<u128> = self.inbox.iter().map(|d| d.key).collect();
        missing.retain(|m| !ready.contains(&m.1.key));
        self.asked = missing.iter().map(|m| m.1.key).chain(ready).collect();
        self.thumbs.want(missing.into_iter().map(|m| m.1).collect());
    }

    /// Something to read in the middle of an empty page.
    fn note(&self, ui: &Ui, sign: char, title: &str, text: &str) -> egui::Pos2 {
        let look = self.look;
        let c = self.area.center() - vec2(0.0, 60.0);
        let p = ui.painter();
        p.circle_filled(c, 44.0, look.soft);
        draw_icon(p, c, sign, 36.0, look.accent);
        let mid = Align2::CENTER_CENTER;
        write(p, c + vec2(0.0, 78.0), mid, title, 21.0, BOLD, look.text);
        let w = 420f32.min(self.area.width() - 40.0);
        let r = Rect::from_min_size(c + vec2(-w / 2.0, 100.0), vec2(w, 80.0));
        let mut job = egui::text::LayoutJob::default();
        job.append(text, 0.0, format(14.0, REGULAR, look.dim));
        job.wrap.max_width = w;
        job.halign = egui::Align::Center;
        let g = p.layout_job(job);
        let bottom = r.top() + g.size().y;
        p.galley(pos2(c.x, r.top()), g, look.dim);
        pos2(c.x, bottom)
    }

    // ---- people ---------------------------------------------------------

    /// Load what is known about faces, look at new photos, sort by person.
    pub(super) fn people_work(&mut self, ctx: &egui::Context) {
        if !self.settings.people || self.temporary {
            return;
        }
        if self.faces.is_none() {
            if !self.faces_busy {
                self.faces_busy = true;
                let file = self.store.faces();
                self.later(
                    ctx,
                    move || people::load(&file),
                    |app, ctx, f| {
                        app.faces = Some(Arc::new(f));
                        app.faces_busy = false;
                        app.look_for_people(ctx);
                        app.group_people(ctx);
                    },
                );
            }
            return;
        }
        let (Some(search), Some(faces)) = (&self.face_search, &mut self.faces) else {
            return;
        };
        let done = search.receive(Arc::make_mut(faces));
        if done {
            self.face_search = None;
            let (faces, file) = (faces.clone(), self.store.faces());
            self.try_say(ctx, "Could not save the faces", move || {
                people::save(&file, &faces).map_err(|e| e.to_string())
            });
            self.group_people(ctx);
        } else if self.grouped_at.elapsed() > Duration::from_secs(3) {
            self.group_people(ctx);
        }
    }

    fn try_say(
        &self,
        ctx: &egui::Context,
        wrong: &'static str,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        self.later(ctx, work, move |app, _, r| {
            if let Err(e) = r {
                app.say(format!("{wrong}: {e}"));
            }
        });
    }

    /// Also after a scan, for new photos.
    pub(super) fn look_for_people(&mut self, ctx: &egui::Context) {
        let Some(faces) = &self.faces else { return };
        if !self.settings.people || self.face_search.is_some() || self.first_scan {
            return;
        }
        let todo = people::missing(&self.photos, faces);
        if todo.is_empty() {
            return;
        }
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 3);
        let c = ctx.clone();
        self.face_search = Some(people::Search::start(
            todo,
            threads.clamp(1, 4),
            move || c.request_repaint(),
        ));
    }

    pub(super) fn group_people(&mut self, ctx: &egui::Context) {
        let Some(faces) = self.faces.clone() else {
            return;
        };
        if self.grouping {
            self.group_again = true;
            return;
        }
        self.grouping = true;
        self.grouped_at = Instant::now();
        let known = self.library.people.clone();
        let photos = self.photos.clone();
        self.later(
            ctx,
            move || {
                let by_key: HashMap<u128, &Photo> = photos.iter().map(|p| (p.key(), p)).collect();
                people::group(&faces, &known)
                    .into_iter()
                    .filter_map(|mut g| {
                        // Photos that are gone may still be known.
                        g.faces.retain(|f| by_key.contains_key(&f.0));
                        let &(key, i) = g.faces.first()?;
                        Some(Someone {
                            face: faces.get(&key)?.get(i)?.clone(),
                            photo: (*by_key.get(&key)?).clone(),
                            group: Arc::new(g),
                        })
                    })
                    .collect::<Vec<_>>()
            },
            |app, ctx, found| {
                app.someone = found;
                app.grouping = false;
                app.words = None;
                if std::mem::take(&mut app.group_again) {
                    app.group_people(ctx);
                }
            },
        );
    }

    pub(super) fn name_person(&mut self, ctx: &egui::Context, g: &people::Group, name: &str) {
        if name.is_empty() {
            return;
        }
        match &g.name {
            Some(old) => {
                for p in self.library.people.iter_mut().filter(|p| p.name == *old) {
                    p.name = name.to_owned();
                }
            }
            None => self.library.people.push(Person {
                name: name.to_owned(),
                face: g.center.clone(),
            }),
        }
        self.save_library();
        if let Shown::Set { title, person, .. } = &mut self.shown
            && let Some(p) = person
        {
            *title = name.to_owned();
            Arc::make_mut(p).name = Some(name.to_owned());
        }
        self.group_people(ctx);
    }

    pub(super) fn people_page(&mut self, ui: &mut Ui, live: bool) {
        let ctx = ui.ctx().clone();
        let look = self.look;
        if !self.settings.people {
            let at = self.note(
                ui,
                icon::PEOPLE,
                "Find the people in your photos",
                "RustyPhotos can look for faces and put photos of the same person together. \
                 This happens on this computer only. Nothing is sent anywhere.",
            );
            let r = Rect::from_center_size(at + vec2(0.0, 40.0), vec2(170.0, 36.0));
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
            let sign = Some(icon::SEARCH);
            if sized_button(&mut b, &look, sign, "Find people", Kind::Main, 170.0).clicked() {
                self.settings.people = true;
                self.change_settings();
            }
            return;
        }
        if self.someone.is_empty() {
            let (title, text) = match &self.face_search {
                Some(_) => (
                    "Looking for faces",
                    "People appear here once they were found in at least three photos.",
                ),
                None if self.faces.is_none() || self.grouping => ("One moment", ""),
                None => (
                    "Nobody found",
                    "People appear here once they were found in at least three photos.",
                ),
            };
            let at = self.note(ui, icon::PEOPLE, title, text);
            if let Some(s) = &self.face_search {
                let t = s.done.load(Ordering::Relaxed) as f32 / s.all.max(1) as f32;
                let r = Rect::from_center_size(at + vec2(0.0, 30.0), vec2(220.0, 4.0));
                progress(ui.painter(), &look, r, t);
                ctx.request_repaint_after(Duration::from_millis(300));
            }
            return;
        }
        let someone = std::mem::take(&mut self.someone);
        let mut open = None;
        let mut name = None;
        self.page(ui, live, |app, ui, width, origin, missing| {
            const W: f32 = 148.0;
            const H: f32 = 192.0;
            let per_row = ((width + 10.0) / (W + 10.0)).floor().max(1.0);
            let step = (width - W * per_row) / (per_row - 1.0).max(1.0);
            let step = W + step.min(26.0);
            for (i, s) in someone.iter().enumerate() {
                let (x, y) = (i % per_row as usize, i / per_row as usize);
                let at = origin + vec2(x as f32 * step, y as f32 * H);
                let r = Rect::from_min_size(at, vec2(W, H - 12.0));
                let resp = ui.interact(r, ui.scope_id().with(("who", i)), Sense::click());
                let known = s.group.name.as_deref();
                let label = known.map_or("Add a name".to_owned(), display);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let h = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.16);
                let c = pos2(r.center().x, r.top() + 66.0);
                app.face(ui.painter(), c, 58.0 + 2.0 * h, s, missing);
                let p = ui.painter();
                let color = if known.is_some() {
                    look.text
                } else {
                    look.accent
                };
                let g = line(p, &label, 14.0, MEDIUM, color, W - 8.0);
                let words = Rect::from_center_size(pos2(c.x, r.top() + 144.0), vec2(W, 24.0));
                p.galley(words.center() - g.size() / 2.0, g, color);
                let n = moments::count(s.group.faces.len());
                let mid = Align2::CENTER_CENTER;
                write(
                    p,
                    pos2(c.x, r.top() + 163.0),
                    mid,
                    &n,
                    12.0,
                    REGULAR,
                    look.faint,
                );
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    let on_name = resp
                        .interact_pointer_pos()
                        .is_some_and(|m| words.contains(m));
                    if on_name && known.is_none() {
                        name = Some(i);
                    } else {
                        open = Some(i);
                    }
                }
            }
            (someone.len() as f32 / per_row).ceil() * H
        });
        if let Some(s) = name.and_then(|i| someone.get(i)) {
            let old = s.group.name.clone().unwrap_or_default();
            self.ask = Some(Ask::Person((*s.group).clone(), old));
        }
        let set = open.and_then(|i| someone.get(i)).map(|s| {
            let keys: HashSet<u128> = s.group.faces.iter().map(|f| f.0).collect();
            Shown::Set {
                title: s.group.name.clone().unwrap_or_else(|| "Someone".into()),
                text: String::new(),
                files: Arc::new(
                    self.photos
                        .iter()
                        .filter(|p| keys.contains(&p.key()))
                        .map(|p| p.path.clone())
                        .collect(),
                ),
                from: Box::new(Shown::People),
                person: Some(s.group.clone()),
            }
        });
        if self.someone.is_empty() {
            self.someone = someone;
        }
        if let Some(s) = set {
            self.show(s);
        }
    }

    /// A face in a circle, cut out of the preview.
    fn face(
        &mut self,
        p: &egui::Painter,
        c: egui::Pos2,
        radius: f32,
        s: &Someone,
        missing: &mut Vec<(f32, Job)>,
    ) {
        let r = Rect::from_center_size(c, Vec2::splat(radius * 2.0));
        p.rect_filled(r, radius, self.look.empty);
        let key = s.photo.key();
        match self.textures.get_mut(&key) {
            Some(t) => {
                t.used = self.frame;
                let size = t.tex.resolution_vec2();
                let [x, y, w, h] = s.face.at;
                // A square around the face with some hair and shoulders.
                let side = (w * size.x).max(h * size.y) * 1.65;
                let part = vec2(side / size.x, side / size.y).min(Vec2::splat(1.0));
                let mid = pos2(x + w / 2.0, y + h / 2.0);
                let low = part / 2.0;
                let mid = pos2(
                    mid.x.clamp(low.x, 1.0 - low.x),
                    mid.y.clamp(low.y, 1.0 - low.y),
                );
                let uv = Rect::from_center_size(mid, part);
                p.add(RectShape::filled(r, radius, Color32::WHITE).with_texture(t.tex.id(), uv));
            }
            None if !self.failed.contains(&key) => missing.push((r.top(), Job::from(&s.photo))),
            None => {}
        }
    }

    /// Names of the people in every photo, for searching.
    pub(super) fn names_by_photo(&self) -> HashMap<u128, String> {
        let mut out: HashMap<u128, String> = HashMap::new();
        for s in &self.someone {
            if let Some(n) = &s.group.name {
                for (key, _) in &s.group.faces {
                    let all = out.entry(*key).or_default();
                    all.push(' ');
                    all.push_str(n);
                }
            }
        }
        out
    }
}
