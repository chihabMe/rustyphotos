//! The window: folders on the left, photos by month, and a year bar on the right.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, FontId, Key, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle,
    Ui, epaint::RectShape, pos2, vec2,
};

use rustyphotos::import::{self, Report};
use rustyphotos::layout::{self, GAP, HEADER, Layout};
use rustyphotos::meta::{self, Photo, SortBy};
use rustyphotos::scan::{self, Event};
use rustyphotos::store::{Settings, Store};
use rustyphotos::thumbs::{Done, Job, Thumbs};

use crate::probe::Probe;
use crate::viewer::{self, HIDE_CONTROLS, Loader, Request, Viewer};

const BG: Color32 = Color32::from_rgb(20, 19, 18);
const PANEL: Color32 = Color32::from_rgb(28, 26, 24);
const EMPTY: Color32 = Color32::from_rgb(38, 36, 33);
const TEXT: Color32 = Color32::from_rgb(236, 231, 225);
const DIM: Color32 = Color32::from_rgb(158, 150, 140);
const RUST: Color32 = Color32::from_rgb(232, 116, 66);
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// Thumbnails kept in graphics memory.
const TEXTURE_BYTES: usize = 160 << 20;

struct Thumb {
    tex: TextureHandle,
    bytes: usize,
    used: u64,
    /// Tiny preview from inside the photo, to be replaced by a good one.
    rough: bool,
}

struct Import {
    from: PathBuf,
    stop: Arc<AtomicBool>,
    progress: Arc<(AtomicUsize, AtomicUsize)>,
    result: Receiver<Result<Report, String>>,
}

struct Folder {
    path: PathBuf,
    name: String,
    depth: usize,
    count: usize,
    root: bool,
}

pub struct App {
    store: Store,
    settings: Settings,
    /// Folders given on the command line are used once and not remembered.
    temporary: bool,

    photos: Vec<Photo>,
    layout: Layout,
    folders: Vec<Folder>,
    filter: Option<PathBuf>,
    stale: bool,

    events: Option<Receiver<Event>>,
    stop: Arc<AtomicBool>,
    pending: Vec<Photo>,
    last_merge: Instant,
    first_scan: bool,
    unreadable: usize,

    thumbs: Thumbs,
    textures: HashMap<u128, Thumb>,
    texture_bytes: usize,
    inbox: VecDeque<Done>,
    asked: HashSet<u128>,
    failed: HashSet<u128>,
    frame: u64,

    selected: Option<usize>,
    offset: f32,
    jump: Option<f32>,
    page: f32,
    last_top: f32,
    down: bool,
    last_g: Option<Instant>,

    viewer: Option<Viewer>,
    loader: Loader,
    open_when_found: Option<PathBuf>,
    delete: Option<PathBuf>,
    /// Answer of the folder window, and whether it is for importing.
    picked: Option<(Receiver<Option<PathBuf>>, bool)>,
    ask_import: Option<PathBuf>,
    import: Option<Import>,
    toast: Option<(String, Instant)>,
    probe: Probe,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: Store,
        target: Option<PathBuf>,
        probe: Probe,
    ) -> App {
        style(&cc.egui_ctx);
        let mut settings = store.settings();
        let mut open = None;
        let temporary = target.is_some();
        if let Some(t) = target {
            if t.is_file() {
                settings.folders = t.parent().map(Path::to_owned).into_iter().collect();
                open = Some(t);
            } else {
                settings.folders = vec![t];
            }
        }
        let ctx = cc.egui_ctx.clone();
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let thumbs = Thumbs::new(store.thumbs(), (cores * 2 / 3).clamp(2, 8), move || {
            ctx.request_repaint()
        });
        let mut app = App {
            photos: scan::visible(&store.index())
                .into_iter()
                .filter(|p| settings.folders.iter().any(|f| p.path.starts_with(f)))
                .collect(),
            store,
            settings,
            temporary,
            layout: Layout::default(),
            folders: Vec::new(),
            filter: None,
            stale: true,
            events: None,
            stop: Arc::default(),
            pending: Vec::new(),
            last_merge: Instant::now(),
            first_scan: false,
            unreadable: 0,
            thumbs,
            textures: HashMap::new(),
            texture_bytes: 0,
            inbox: VecDeque::new(),
            asked: HashSet::new(),
            failed: HashSet::new(),
            frame: 0,
            selected: None,
            offset: 0.0,
            jump: None,
            page: 600.0,
            last_top: 0.0,
            down: true,
            last_g: None,
            viewer: None,
            loader: Loader::new(&cc.egui_ctx),
            open_when_found: open,
            delete: None,
            picked: None,
            ask_import: None,
            import: None,
            toast: None,
            probe,
        };
        app.first_scan = app.photos.is_empty();
        app.rescan();
        app
    }

    // ---- finding photos -------------------------------------------------

    fn rescan(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        let (tx, rx) = channel();
        let (roots, stop, store) = (
            self.settings.folders.clone(),
            self.stop.clone(),
            self.store.clone(),
        );
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::spawn(move || {
            let known = store.index();
            scan::scan(&roots, known, threads, &stop, &tx);
        });
        self.events = Some(rx);
        self.pending.clear();
    }

    fn receive_scan(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.events else { return };
        let mut done = None;
        loop {
            match rx.try_recv() {
                Ok(Event::Found(mut p)) => self.pending.append(&mut p),
                Ok(Event::Done { photos, ms }) => done = Some((photos, ms)),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    if done.is_none() {
                        self.events = None;
                    }
                    break;
                }
            }
        }
        if let Some((all, ms)) = done {
            self.events = None;
            self.pending.clear();
            self.first_scan = false;
            let mut now = scan::visible(&all);
            self.unreadable = all.iter().filter(|p| !p.readable()).count();
            self.probe.scanned(now.len(), ms);
            now.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            self.keep_place(|app| app.photos = now);
            self.thumbs.prepare(
                self.layout
                    .order
                    .iter()
                    .map(|i| Job::from(&self.photos[*i as usize]))
                    .collect(),
            );
            // A folder opened from the command line must not replace the saved library index.
            if !self.temporary {
                let store = self.store.clone();
                std::thread::spawn(move || store.save_index(&all));
            }
        } else if self.first_scan
            && !self.pending.is_empty()
            && self.last_merge.elapsed() > Duration::from_millis(200)
        {
            // First start: show photos as they are found.
            let new = std::mem::take(&mut self.pending);
            self.keep_place(|app| app.photos.extend(new));
            self.last_merge = Instant::now();
        }
        if self.events.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Change the photo list without losing the selected and the opened photo.
    fn keep_place(&mut self, change: impl FnOnce(&mut App)) {
        let name = |pos: Option<usize>| {
            let i = *self.layout.order.get(pos?)?;
            Some(self.photos[i as usize].path.clone())
        };
        let sel = name(self.selected);
        let open = name(self.viewer.as_ref().map(|v| v.pos));
        change(self);
        self.rebuild();
        let find = |app: &App, p: Option<PathBuf>| {
            let p = p?;
            app.layout
                .order
                .iter()
                .position(|i| app.photos[*i as usize].path == p)
        };
        if sel.is_some() {
            self.selected = find(self, sel);
        }
        // `open` is empty when `rebuild` has just opened the photo from the command line.
        if open.is_some() {
            match (find(self, open), &mut self.viewer) {
                (Some(p), Some(v)) => v.pos = p,
                _ => self.viewer = None,
            }
        }
    }

    fn rebuild(&mut self) {
        let width = self.layout.width.max(200.0);
        let filter = self.filter.clone();
        let keep = |p: &Photo| filter.as_ref().is_none_or(|f| p.path.starts_with(f));
        let by = self.settings.sort;
        let order = layout::sort(&self.photos, keep, by);
        self.layout = layout::arrange(&self.photos, order, by, width, self.settings.row_height);
        self.folders = folder_list(&self.settings.folders, &self.photos);
        self.stale = false;
        if let Some(p) = &self.open_when_found
            && let Some(pos) = self
                .layout
                .order
                .iter()
                .position(|i| self.photos[*i as usize].path == *p)
        {
            self.open(pos);
            self.open_when_found = None;
        }
    }

    /// Same photos, new page width or row height.
    fn reflow(&mut self, width: f32) {
        // Keep the photo at the top of the screen at the top.
        let top = self
            .layout
            .rows_in(self.offset, self.offset + 1.0)
            .first()
            .map(|r| r.start);
        let order = std::mem::take(&mut self.layout.order);
        self.layout = layout::arrange(
            &self.photos,
            order,
            self.settings.sort,
            width,
            self.settings.row_height,
        );
        if self.offset > 1.0
            && let Some(t) = top
        {
            self.jump = Some(self.layout.rows[self.layout.row_of(t)].y);
        }
    }

    fn change_settings(&mut self) {
        if !self.temporary
            && let Err(e) = self.store.save_settings(&self.settings)
        {
            self.say(format!("Could not save settings: {e}"));
        }
    }

    fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    fn photo_at(&self, pos: usize) -> Option<&Photo> {
        self.layout
            .order
            .get(pos)
            .map(|i| &self.photos[*i as usize])
    }

    fn open(&mut self, pos: usize) {
        self.selected = Some(pos);
        self.viewer = Some(Viewer::new(pos));
        self.probe.open_from = Instant::now();
    }

    // ---- thumbnails -----------------------------------------------------

    fn receive_thumbs(&mut self, ctx: &egui::Context) {
        self.inbox.extend(self.thumbs.done.try_iter());
        // Uploading too many at once would make scrolling stutter.
        let t = Instant::now();
        while let Some(Done { key, pixels, rough }) = self.inbox.pop_front() {
            match pixels {
                None => {
                    self.failed.insert(key);
                }
                // Scrolled past in the meantime. It is in the cache on disk now.
                Some(_) if !self.asked.contains(&key) => {}
                Some(_) if rough && self.textures.contains_key(&key) => {}
                Some(p) => {
                    let bytes = p.data.len();
                    let tex = ctx.load_texture(
                        "thumb",
                        viewer::color_image(&p),
                        egui::TextureOptions::LINEAR,
                    );
                    if let Some(old) = self.textures.insert(
                        key,
                        Thumb {
                            tex,
                            bytes,
                            used: self.frame,
                            rough,
                        },
                    ) {
                        self.texture_bytes -= old.bytes;
                    }
                    self.texture_bytes += bytes;
                }
            }
            if t.elapsed() > Duration::from_millis(4) {
                break;
            }
        }
        if !self.inbox.is_empty() {
            ctx.request_repaint();
        }
    }

    fn drop_old_textures(&mut self) {
        if self.texture_bytes <= TEXTURE_BYTES {
            return;
        }
        let mut old: Vec<(u64, u128)> = self
            .textures
            .iter()
            .filter(|(_, t)| t.used + 2 < self.frame)
            .map(|(k, t)| (t.used, *k))
            .collect();
        old.sort_unstable();
        for (_, k) in old {
            if self.texture_bytes <= TEXTURE_BYTES * 3 / 4 {
                break;
            }
            if let Some(t) = self.textures.remove(&k) {
                self.texture_bytes -= t.bytes;
            }
        }
    }

    // ---- left side ------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(14.0);
        ui.label(RichText::new("RustyPhotos").size(20.0).color(TEXT).strong());
        ui.add_space(14.0);

        let mut choose = None;
        let mut remove = None;
        if side_row(
            ui,
            "All photos",
            self.photos.len(),
            0,
            self.filter.is_none(),
            false,
        )
        .0
        {
            choose = Some(None);
        }
        ui.add_space(10.0);
        ui.label(RichText::new("Folders").size(12.0).color(DIM));
        ui.add_space(2.0);
        let many = self.folders.len() > 40;
        let bottom = 150.0;
        egui::ScrollArea::vertical()
            .max_height((ui.available_height() - bottom).max(60.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for f in &self.folders {
                    let near = self.filter.as_ref().is_some_and(|x| {
                        x.starts_with(&f.path) || f.path.parent().is_some_and(|p| x.starts_with(p))
                    });
                    if many && f.depth > 1 && !near {
                        continue;
                    }
                    let on = self.filter.as_deref() == Some(&f.path);
                    let (click, x) = side_row(ui, &f.name, f.count, f.depth, on, f.root);
                    if click {
                        choose = Some(Some(f.path.clone()));
                    }
                    if x {
                        remove = Some(f.path.clone());
                    }
                }
            });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Add folder").clicked() {
                self.pick_folder(ui.ctx(), false);
            }
            let hint = "Copy new photos from a phone or memory card";
            if ui.button("Import").on_hover_text(hint).clicked() && self.import.is_none() {
                self.pick_folder(ui.ctx(), true);
            }
        });

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(12.0);
            ui.label(RichText::new(self.status()).size(12.0).color(DIM));
            ui.add_space(6.0);
            let mut size = self.settings.row_height;
            ui.spacing_mut().slider_width = 120.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Size").size(12.0).color(DIM));
                if ui
                    .add(egui::Slider::new(&mut size, 90.0..=320.0).show_value(false))
                    .changed()
                {
                    self.set_size(size);
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Date").size(12.0).color(DIM));
                let mut by = self.settings.sort;
                ui.selectable_value(&mut by, SortBy::Taken, "taken");
                ui.selectable_value(&mut by, SortBy::Modified, "modified");
                if by != self.settings.sort {
                    self.keep_place(|a| a.settings.sort = by);
                    self.change_settings();
                }
            });
        });

        if let Some(f) = choose {
            self.filter = f;
            self.selected = None;
            self.jump = Some(0.0);
            self.rebuild();
        }
        if let Some(r) = remove {
            // Only forgets the folder. The photos stay where they are.
            self.settings.folders.retain(|f| *f != r);
            if self.filter.as_ref().is_some_and(|f| f.starts_with(&r)) {
                self.filter = None;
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
    }

    fn set_size(&mut self, size: f32) {
        self.settings.row_height = size.clamp(90.0, 320.0);
        self.reflow(self.layout.width);
        self.change_settings();
    }

    fn status(&self) -> String {
        if let Some(i) = &self.import {
            let (done, all) = (&i.progress.0, &i.progress.1);
            return match all.load(Ordering::Relaxed) {
                0 => "Looking for new photos".into(),
                n => format!(
                    "Copying {} of {}",
                    thousands(done.load(Ordering::Relaxed) + 1),
                    thousands(n)
                ),
            };
        }
        if self.events.is_some() && self.first_scan {
            return format!("Finding photos: {}", thousands(self.photos.len()));
        }
        let left = self.thumbs.idle_left();
        if left > 0 {
            return format!("Preparing previews: {} left", thousands(left));
        }
        match self.unreadable {
            0 => String::new(),
            1 => "1 file could not be opened".into(),
            n => format!("{} files could not be opened", thousands(n)),
        }
    }

    fn pick_folder(&mut self, ctx: &egui::Context, import: bool) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let title = if import {
            "Choose the memory card or phone folder"
        } else {
            "Add a photo folder"
        };
        std::thread::spawn(move || {
            let _ = tx.send(rfd::FileDialog::new().set_title(title).pick_folder());
            ctx.request_repaint();
        });
        self.picked = Some((rx, import));
    }

    fn receive_folder(&mut self) {
        let Some((rx, import)) = &self.picked else {
            return;
        };
        let import = *import;
        match rx.try_recv() {
            Ok(Some(dir)) if import => {
                self.picked = None;
                self.ask_import = Some(dir);
            }
            Ok(Some(dir)) => {
                self.picked = None;
                if self.settings.folders.iter().any(|f| dir.starts_with(f)) {
                    self.say("This folder is already included.");
                    return;
                }
                // A parent folder replaces the ones inside it.
                self.settings.folders.retain(|f| !f.starts_with(&dir));
                self.settings.folders.push(dir);
                self.change_settings();
                self.first_scan = self.photos.is_empty();
                self.rebuild();
                self.rescan();
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => self.picked = None,
            Err(_) => {}
        }
    }

    fn confirm_import(&mut self, ctx: &egui::Context) {
        let Some(from) = self.ask_import.clone() else {
            return;
        };
        let Some(into) = self.settings.folders.first().cloned() else {
            self.ask_import = None;
            self.say("Add a folder first. New photos are copied there.");
            return;
        };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("import"))
            .frame(dialog())
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(
                    RichText::new("Copy new photos and videos?")
                        .size(17.0)
                        .color(TEXT),
                );
                ui.add_space(6.0);
                for (what, path) in [("From", &from), ("To", &into)] {
                    let line = format!("{what}: {}", display(&path.to_string_lossy()));
                    ui.add(egui::Label::new(RichText::new(line).color(TEXT)).truncate());
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "They are sorted into folders by month. Photos you already have are \
                     skipped, and nothing is deleted from the card.",
                    )
                    .color(DIM),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Copy").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
        if pressed(ctx, &[Key::Escape]).is_some() {
            answer = Some(false);
        } else if pressed(ctx, &[Key::Enter]).is_some() {
            answer = Some(true);
        }
        let Some(yes) = answer else { return };
        self.ask_import = None;
        if yes {
            let (tx, result) = channel();
            let progress = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
            let stop = Arc::new(AtomicBool::new(false));
            let (p, s, c, f) = (progress.clone(), stop.clone(), ctx.clone(), from.clone());
            std::thread::spawn(move || {
                let r = import::import(&f, &into, &s, |done, all| {
                    p.0.store(done, Ordering::Relaxed);
                    p.1.store(all, Ordering::Relaxed);
                });
                let _ = tx.send(r.map_err(|e| e.to_string()));
                c.request_repaint();
            });
            self.import = Some(Import {
                from,
                stop,
                progress,
                result,
            });
        }
    }

    fn receive_import(&mut self, ctx: &egui::Context) {
        let Some(i) = &self.import else { return };
        match i.result.try_recv() {
            Ok(Ok(r)) => {
                let mut s = match r.copied {
                    0 => "Nothing new to copy".to_owned(),
                    1 => "Copied 1 new file".to_owned(),
                    n => format!("Copied {} new files", thousands(n)),
                };
                if r.known > 0 {
                    s += &format!(", {} were here already", thousands(r.known));
                }
                if let Some((path, why)) = r.failed.first() {
                    let name = display(&path.file_name().unwrap_or_default().to_string_lossy());
                    s += &format!(
                        ". {} failed, first: {name} ({why})",
                        thousands(r.failed.len())
                    );
                }
                self.import = None;
                self.say(s);
                self.rescan();
            }
            Ok(Err(e)) => {
                let from = display(&i.from.to_string_lossy());
                self.import = None;
                self.say(format!("Could not import from {from}: {e}"));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.import = None,
            Err(_) => ctx.request_repaint_after(Duration::from_millis(200)),
        }
    }

    // ---- photos ---------------------------------------------------------

    fn gallery(&mut self, ui: &mut Ui) {
        const BAR: f32 = 58.0;
        let area = ui.available_rect_before_wrap();
        let width = (area.width() - BAR).max(200.0);
        if self.stale || self.layout.order.is_empty() {
            self.layout.width = width;
            self.rebuild();
        } else if (width - self.layout.width).abs() > 0.5 {
            self.reflow(width);
        }
        if self.photos.is_empty() {
            self.welcome(ui);
            return;
        }
        self.page = area.height();

        let mut sa = egui::ScrollArea::vertical()
            .id_salt("gallery")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false]);
        if let Some(j) = self.jump.take() {
            let max = (self.layout.height - area.height()).max(0.0);
            sa = sa.vertical_scroll_offset(j.clamp(0.0, max));
        }
        let grid = Rect::from_min_size(area.min, vec2(width, area.height()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(grid));
        let mut clicked = None;
        let out = sa.show_viewport(&mut child, |ui, view| {
            ui.set_width(width);
            ui.set_height(self.layout.height);
            let origin = ui.min_rect().min;
            let resp = ui.interact(ui.clip_rect(), ui.scope_id().with("photos"), Sense::click());
            let mouse = resp.hover_pos();
            clicked = self.draw(ui, origin, view, mouse, resp.clicked());
        });
        self.offset = out.state.clamped_offset().y;
        if let Some(p) = clicked {
            self.open(p);
        }
        let bar = Rect::from_min_max(pos2(grid.right(), area.top()), area.max);
        self.year_bar(ui, bar);
    }

    fn draw(
        &mut self,
        ui: &Ui,
        origin: egui::Pos2,
        view: Rect,
        mouse: Option<egui::Pos2>,
        click: bool,
    ) -> Option<usize> {
        let paint = ui.painter();
        for s in &self.layout.sections {
            if s.y + HEADER < view.top() || s.y > view.bottom() {
                continue;
            }
            let at = origin + vec2(2.0, s.y + HEADER - 12.0);
            let r = paint.text(
                at,
                Align2::LEFT_BOTTOM,
                format!("{} {}", MONTHS[s.month as usize - 1], s.year),
                FontId::proportional(19.0),
                TEXT,
            );
            paint.text(
                r.right_bottom() + vec2(10.0, -2.0),
                Align2::LEFT_BOTTOM,
                thousands(s.count),
                FontId::proportional(13.0),
                DIM,
            );
        }

        let mut hit = None;
        let mut missing = Vec::new();
        let (mut waiting, mut blank) = (0, 0_usize);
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
                match good {
                    true => {}
                    false if self.failed.contains(&key) => {}
                    false => {
                        waiting += usize::from(shown);
                        if !queued.contains(&key) {
                            let away = (view.top() - row.y - row.h).max(row.y - view.bottom());
                            missing.push((away.max(0.0), Job::from(photo)));
                        }
                    }
                }
                if !shown {
                    continue;
                }
                let r = Rect::from_min_size(origin + vec2(x, row.y), vec2(w, row.h));
                match self.textures.get(&key) {
                    Some(t) => {
                        let uv = cover(t.tex.resolution_vec2(), r.size());
                        paint.add(
                            RectShape::filled(r, 3.0, Color32::WHITE).with_texture(t.tex.id(), uv),
                        );
                    }
                    None => {
                        paint.rect_filled(r, 3.0, EMPTY);
                        if self.failed.contains(&key) {
                            let name = photo.path.file_name().unwrap_or_default();
                            let name = display(&name.to_string_lossy());
                            let g = one_line(ui, &name, 12.0, DIM, r.width() - 12.0);
                            paint.galley(r.left_top() + vec2(8.0, 8.0), g, DIM);
                            if !photo.is_video() {
                                paint.text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    "cannot open",
                                    FontId::proportional(12.0),
                                    DIM,
                                );
                            }
                        }
                    }
                }
                if photo.is_video() {
                    play_sign(paint, r.left_bottom() + vec2(20.0, -20.0), 12.0);
                }
                if mouse.is_some_and(|m| r.contains(m)) {
                    let line = Stroke::new(2.0, Color32::from_white_alpha(110));
                    paint.rect_stroke(r, 3.0, line, StrokeKind::Inside);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if click {
                        hit = Some(pos);
                    }
                }
                if self.selected == Some(pos) {
                    paint.rect_stroke(r, 3.0, Stroke::new(3.0, RUST), StrokeKind::Inside);
                }
            }
        }
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.asked = missing.iter().map(|m| m.1.key).chain(queued).collect();
        self.thumbs.want(missing.into_iter().map(|m| m.1).collect());
        (self.probe.waiting, self.probe.blank_now) = (waiting, blank);
        if waiting > 0 {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        hit
    }

    /// Years on the right edge. Click or drag to travel through time.
    fn year_bar(&mut self, ui: &Ui, bar: Rect) {
        let r = ui.interact(bar, ui.scope_id().with("years"), Sense::click_and_drag());
        let track = bar.shrink2(vec2(0.0, 18.0));
        let total = self.layout.height.max(1.0);
        let room = (total - self.page).max(1.0);
        let paint = ui.painter_at(bar.expand2(vec2(180.0, 0.0)));
        let at = track.top() + (self.offset / room).clamp(0.0, 1.0) * track.height();
        let (mut last, mut last_dot) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut year = None;
        for s in &self.layout.sections {
            let y = track.top() + (s.y / total) * track.height();
            if y - last_dot >= 5.0 {
                paint.circle_filled(
                    pos2(bar.right() - 7.0, y),
                    1.0,
                    Color32::from_white_alpha(45),
                );
                last_dot = y;
            }
            if year != Some(s.year) && y - last >= 18.0 {
                // The marker is drawn here instead.
                if (y - at).abs() > 9.0 {
                    paint.text(
                        pos2(bar.right() - 16.0, y),
                        Align2::RIGHT_CENTER,
                        s.year.to_string(),
                        FontId::proportional(12.0),
                        DIM,
                    );
                }
                last = y;
                year = Some(s.year);
            }
        }
        let line = Rect::from_min_max(
            pos2(bar.right() - 44.0, at - 1.5),
            pos2(bar.right(), at + 1.5),
        );
        if room > 1.0 {
            paint.rect_filled(line, 1.5, RUST);
        }
        if let Some(m) = r.interact_pointer_pos()
            && (r.dragged() || r.clicked() || r.is_pointer_button_down_on())
        {
            let t = ((m.y - track.top()) / track.height()).clamp(0.0, 1.0);
            self.jump = Some(t * room);
            ui.ctx().request_repaint();
        }
        if r.hovered() || r.dragged() {
            let i = self
                .layout
                .sections
                .partition_point(|s| s.y <= self.offset + 1.0);
            if let Some(s) = self.layout.sections.get(i.saturating_sub(1)) {
                let g = paint.layout_no_wrap(
                    format!("{} {}", MONTHS[s.month as usize - 1], s.year),
                    FontId::proportional(14.0),
                    TEXT,
                );
                let size = g.size() + vec2(20.0, 12.0);
                let min = pos2(line.left() - size.x - 8.0, at - size.y / 2.0);
                paint.rect_filled(
                    Rect::from_min_size(min, size),
                    6.0,
                    Color32::from_rgb(52, 48, 44),
                );
                paint.galley(min + vec2(10.0, 6.0), g, TEXT);
            }
        }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.36);
            if self.events.is_some() {
                ui.label(RichText::new("Looking for photos").size(22.0).color(TEXT));
                return;
            }
            ui.label(RichText::new("No photos here yet").size(22.0).color(TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new("Add a folder. Your photos stay on this computer.").color(DIM));
            ui.add_space(14.0);
            if ui.button(RichText::new("Add folder").size(16.0)).clicked() {
                self.pick_folder(ui.ctx(), false);
            }
        });
    }

    fn select(&mut self, pos: usize) {
        self.selected = Some(pos);
        let Some(r) = self.layout.rows.get(self.layout.row_of(pos)) else {
            return;
        };
        let (top, bottom) = (r.y - HEADER, r.y + r.h + GAP * 2.0);
        if top < self.offset {
            self.jump = Some(top);
        } else if bottom > self.offset + self.page {
            self.jump = Some(bottom - self.page);
        }
    }

    fn gallery_keys(&mut self, ctx: &egui::Context) {
        let n = self.layout.order.len();
        if n == 0 {
            return;
        }
        let hit = |keys: &[Key]| pressed(ctx, keys).is_some();
        let shift = |key: Key| pressed(ctx, &[key]).is_some_and(|m| m.shift);
        // The first key press selects what is on screen instead of jumping to the top.
        let start = || {
            self.layout
                .rows_in(self.offset + HEADER, self.offset + self.page)
                .first()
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
        if hit(&[Key::PageDown]) {
            self.jump = Some(self.offset + self.page * 0.9);
        } else if hit(&[Key::PageUp]) {
            self.jump = Some(self.offset - self.page * 0.9);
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
        } else if hit(&[Key::Delete]) {
            self.delete = cur.and_then(|p| self.photo_at(p)).map(|p| p.path.clone());
        } else if hit(&[Key::Escape]) {
            self.selected = None;
        }
    }

    // ---- one photo ------------------------------------------------------

    fn toggle_slideshow(&mut self, ctx: &egui::Context) {
        let wait = Duration::from_secs_f32(self.settings.slideshow_seconds.clamp(1.0, 600.0));
        let Some(v) = &mut self.viewer else { return };
        let on = v.slideshow.is_none();
        v.slideshow = on.then(|| Instant::now() + wait);
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    fn close_viewer(&mut self, ctx: &egui::Context) {
        if let Some(v) = self.viewer.take() {
            self.select(v.pos);
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            self.loader.clear();
        }
    }

    fn view(&mut self, ui: &mut Ui) {
        let Some(mut v) = self.viewer.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        let n = self.layout.order.len();
        let Some(photo) = self.photo_at(v.pos).cloned() else {
            return;
        };
        let key = photo.key();
        let size = vec2(photo.w as f32, photo.h as f32);
        let ppp = ctx.pixels_per_point();

        // What to load: this photo, then its neighbours.
        let side = ctx.input(|i| i.max_texture_side).min(16384) as u32;
        let screen = area.size() * ppp;
        let fit_max = (
            (screen.x.max(screen.y).ceil() as u32).max(1600).min(side),
            (screen.x.max(screen.y).ceil() as u32).max(1600).min(side),
        );
        let request = |p: &Photo, full: bool| Request {
            key: p.key(),
            path: p.path.clone(),
            orientation: p.orientation,
            max: if full { (side, side) } else { fit_max },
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

        // Mouse.
        let resp = ui.interact(area, ui.scope_id().with("viewer"), Sense::click_and_drag());
        let natural = 1.0 / (viewer::fit(area, turned(size, v.turns)) * ppp);
        let max_zoom = (natural * 8.0).max(8.0);
        let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        if let Some(m) = resp.hover_pos() {
            let f = pinch * (scroll * 0.004).exp();
            if (f - 1.0).abs() > 0.0001 {
                v.zoom_at(area, m, f, max_zoom);
            }
            if resp.double_clicked() && !photo.is_video() {
                if v.zoom > 1.01 {
                    v.reset();
                } else {
                    v.zoom_at(area, m, natural.max(2.0), max_zoom);
                }
            }
        }
        if resp.dragged() {
            v.pan += resp.drag_delta();
        }
        v.limit_pan(area, size);
        if ctx.input(|i| i.pointer.delta().length() > 1.0) {
            v.last_move = Instant::now();
        }

        // The photo, or its thumbnail while the large version loads.
        let r = v.rect(area, size);
        let paint = ui.painter_at(area);
        if let Some(l) = self.loader.ready.get(&key) {
            viewer::paint(&paint, &l.tex, r, v.turns);
            self.probe.opened(v.pos);
        } else if let Some(t) = self.textures.get_mut(&key) {
            t.used = self.frame;
            viewer::paint(&paint, &t.tex, r, v.turns);
        }
        if photo.is_video() {
            play_sign(&paint, area.center(), 44.0);
        } else if let Some(e) = self.loader.errors.get(&key) {
            paint.text(
                area.center(),
                Align2::CENTER_CENTER,
                format!("Cannot open this photo: {e}"),
                FontId::proportional(16.0),
                TEXT,
            );
        }

        // Controls, hidden when the mouse rests.
        let mut go: Option<usize> = None;
        let mut close = false;
        let mut slideshow = false;
        let mut play = photo.is_video() && resp.clicked();
        let visible = v.last_move.elapsed() < HIDE_CONTROLS;
        if visible {
            let bar = Rect::from_min_max(pos2(area.left(), area.bottom() - 52.0), area.max);
            paint.rect_filled(bar, 0.0, Color32::from_black_alpha(190));
            let inner = bar.shrink2(vec2(16.0, 10.0));
            let mut b = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            close = b.button("Back").clicked();
            if b.button("Previous").clicked() {
                go = v.pos.checked_sub(1);
            }
            if b.button("Next").clicked() {
                go = Some(v.pos + 1);
            }
            if b.button("Rotate view").clicked() {
                v.turns = (v.turns + 1) % 4;
                v.reset();
            }
            let label = if v.slideshow.is_some() {
                "Stop"
            } else {
                "Slideshow"
            };
            slideshow = b.button(label).clicked();
            if b.button("Delete").clicked() {
                self.delete = Some(photo.path.clone());
            }
            b.add_space(10.0);
            let name = display(&photo.path.file_name().unwrap_or_default().to_string_lossy());
            let when = meta::format_date(photo.date(self.settings.sort), "%-d %B %Y, %H:%M");
            b.add(
                egui::Label::new(
                    RichText::new(format!(
                        "{name}   {when}   {} x {}   {} of {}",
                        photo.w,
                        photo.h,
                        thousands(v.pos + 1),
                        thousands(n)
                    ))
                    .color(TEXT)
                    .size(13.0),
                )
                .truncate(),
            );
            ctx.request_repaint_after(HIDE_CONTROLS);
        } else {
            ctx.set_cursor_icon(egui::CursorIcon::None);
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
                go = Some(v.pos + 1);
            } else if hit(&[Key::ArrowLeft, Key::H, Key::K, Key::ArrowUp, Key::PageUp]) {
                go = v.pos.checked_sub(1);
            } else if hit(&[Key::Home]) {
                go = Some(0);
            } else if hit(&[Key::End]) {
                go = Some(n - 1);
            }
            let c = area.center();
            if hit(&[Key::Plus, Key::Equals]) {
                v.zoom_at(area, c, 1.25, max_zoom);
            } else if hit(&[Key::Minus]) {
                v.zoom_at(area, c, 0.8, max_zoom);
            } else if hit(&[Key::Num0]) {
                v.reset();
            } else if hit(&[Key::Num1]) {
                let f = natural / v.zoom;
                v.zoom_at(area, c, f, max_zoom);
            }
            if let Some(m) = pressed(&ctx, &[Key::R]) {
                v.turns = (v.turns + if m.shift { 3 } else { 1 }) % 4;
                v.reset();
            }
            slideshow |= hit(&[Key::S]);
            close |= hit(&[Key::Escape, Key::Q]);
            if hit(&[Key::Enter]) {
                play |= photo.is_video();
                close |= !photo.is_video();
            }
            if hit(&[Key::Delete]) {
                self.delete = Some(photo.path.clone());
            }
        }

        // Slideshow: wait until the photo is really visible before counting down.
        let wait = Duration::from_secs_f32(self.settings.slideshow_seconds.clamp(1.0, 600.0));
        if let Some(t) = v.slideshow {
            let now = Instant::now();
            if self.delete.is_some() || go.is_some() {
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
                    go = Some(next);
                    v.slideshow = Some(now + wait);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            } else {
                ctx.request_repaint_after(t - now);
            }
        }

        if let Some(p) = go
            && p < n
            && p != v.pos
        {
            v.show(p);
            self.probe.open_from = Instant::now();
            self.selected = Some(p);
            ctx.request_repaint();
        }
        self.viewer = Some(v);
        if play && let Err(e) = open::that_detached(&photo.path) {
            self.say(format!("Could not start the video player: {e}"));
        }
        if slideshow {
            self.toggle_slideshow(&ctx);
        }
        if close {
            self.close_viewer(&ctx);
        }
    }

    // ---- deleting -------------------------------------------------------

    fn ask_delete(&mut self, ctx: &egui::Context) {
        let Some(path) = self.delete.clone() else {
            return;
        };
        let bin = if cfg!(windows) {
            "Recycle Bin"
        } else {
            "Trash"
        };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("delete"))
            .frame(dialog())
            .show(ctx, |ui| {
                ui.set_width(330.0);
                ui.label(
                    RichText::new(format!("Move this photo to the {bin}?"))
                        .size(17.0)
                        .color(TEXT),
                );
                ui.add_space(4.0);
                let name = display(&path.file_name().unwrap_or_default().to_string_lossy());
                ui.add(egui::Label::new(RichText::new(name).color(DIM)).truncate());
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button(format!("Move to {bin}")).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(false);
                    }
                });
            });
        // Read after the frame that opened the question, so one key press cannot do both.
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            answer = Some(false);
        } else if ctx.input(|i| i.key_pressed(Key::Enter)) {
            answer = Some(true);
        }
        match answer {
            Some(true) => {
                self.delete = None;
                match trash::delete(&path) {
                    Ok(()) => self.forget(&path),
                    // Never falls back to deleting for good.
                    Err(e) => self.say(format!("Could not move it to the {bin}: {e}")),
                }
            }
            Some(false) => self.delete = None,
            None => {}
        }
    }

    /// Remove a deleted photo from the list and show the next one.
    fn forget(&mut self, path: &Path) {
        let selected = self.selected;
        let viewer = self.viewer.take();
        self.photos.retain(|p| p.path != path);
        self.rebuild();
        let n = self.layout.order.len();
        self.selected = selected.filter(|_| n > 0).map(|p| p.min(n - 1));
        if let Some(mut v) = viewer
            && n > 0
        {
            v.show(v.pos.min(n - 1));
            self.viewer = Some(v);
        }
        self.say(if cfg!(windows) {
            "Moved to the Recycle Bin"
        } else {
            "Moved to the Trash"
        });
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((s, t)) = &self.toast else { return };
        if t.elapsed() > Duration::from_secs(4) {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -70.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(52, 48, 44))
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(s).color(TEXT)).extend())
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wait for the photo being copied, so that no half file stays behind.
        if let Some(i) = self.import.take() {
            i.stop.store(true, Ordering::Relaxed);
            let _ = i.result.recv_timeout(Duration::from_secs(30));
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let state = || {
            let v = self.viewer.as_ref();
            format!(
                "photos={} offset={:.0} selected={:?} open={:?} zoom={:.2} pan={:.0},{:.0} \
                 turns={} slideshow={} asking={} filter={:?} size={:.0}",
                self.layout.order.len(),
                self.offset,
                self.selected,
                v.map(|v| v.pos),
                v.map_or(0.0, |v| v.zoom),
                v.map_or(0.0, |v| v.pan.x),
                v.map_or(0.0, |v| v.pan.y),
                v.map_or(0, |v| v.turns),
                v.is_some_and(|v| v.slideshow.is_some()),
                self.delete.is_some() || self.ask_import.is_some(),
                self.filter.as_ref().and_then(|f| f.file_name()),
                self.settings.row_height,
            )
        };
        self.probe.script(ctx, input, state);
        if let Some(dir) = self.probe.import.take() {
            self.ask_import = Some(dir);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let began = Instant::now();
        let ctx = ui.ctx().clone();
        self.frame += 1;
        self.receive_scan(&ctx);
        self.receive_folder();
        self.receive_import(&ctx);
        self.receive_thumbs(&ctx);

        let asking = self.delete.is_some() || self.ask_import.is_some();
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.rescan();
        }
        if ctx.input(|i| i.key_pressed(Key::F11))
            || (self.viewer.is_some() && !asking && ctx.input(|i| i.key_pressed(Key::F)))
        {
            let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!on));
        }

        if self.viewer.is_some() {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK))
                .show(ui, |ui| self.view(ui));
        } else {
            egui::Panel::left("side")
                .exact_size(212.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(PANEL)
                        .inner_margin(egui::Margin::symmetric(14, 0)),
                )
                .show(ui, |ui| self.sidebar(ui));
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin {
                    left: 16,
                    right: 0,
                    top: 0,
                    bottom: 0,
                }))
                .show(ui, |ui| self.gallery(ui));
            if !asking && self.viewer.is_none() {
                self.gallery_keys(&ctx);
            }
        }
        if asking {
            self.ask_delete(&ctx);
            self.confirm_import(&ctx);
        } else if self.delete.is_some() {
            ctx.request_repaint();
        }
        if self.jump.is_some() {
            ctx.request_repaint();
        }
        self.show_toast(&ctx);
        self.drop_old_textures();

        if let Some(j) = self
            .probe
            .frame(&ctx, began, self.offset, self.layout.height - self.page)
        {
            self.jump = Some(j);
        }
    }
}

/// Was one of these keys pressed? Returns Shift and friends as they were at that moment,
/// which matters when several key events arrive between two frames.
fn pressed(ctx: &egui::Context, keys: &[Key]) -> Option<egui::Modifiers> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } if keys.contains(key) && !m.command && !m.ctrl && !m.alt => Some(*m),
            _ => None,
        })
    })
}

/// egui joins Arabic and Hebrew letters correctly but always puts words left to right.
/// Swap the words of each right-to-left part, so names read correctly.
fn display(name: &str) -> String {
    let rtl = |c: char| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}');
    let mut words: Vec<String> = Vec::new();
    // Split where the direction changes and around spaces.
    let kind = |c: char| {
        if c == ' ' {
            0
        } else if rtl(c) {
            1
        } else {
            2
        }
    };
    let mut last = None;
    for c in name.chars() {
        if last == Some(kind(c)) && kind(c) != 0 {
            words.last_mut().unwrap().push(c);
        } else {
            words.push(c.into());
        }
        last = Some(kind(c));
    }
    let is_rtl = |w: &String| w.chars().next().is_some_and(rtl);
    let mut i = 0;
    while i < words.len() {
        if !is_rtl(&words[i]) {
            i += 1;
            continue;
        }
        let mut end = i;
        let mut j = i;
        while j < words.len() && (is_rtl(&words[j]) || words[j] == " ") {
            if is_rtl(&words[j]) {
                end = j;
            }
            j += 1;
        }
        words[i..=end].reverse();
        i = end + 1;
    }
    words.concat()
}

fn dialog() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .corner_radius(10.0)
        .inner_margin(20.0)
}

fn turned(s: egui::Vec2, turns: u8) -> egui::Vec2 {
    if turns % 2 == 1 { vec2(s.y, s.x) } else { s }
}

/// Text cut off with dots when it does not fit.
fn one_line(ui: &Ui, s: &str, size: f32, color: Color32, width: f32) -> Arc<egui::Galley> {
    let font = FontId::proportional(size);
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

fn play_sign(paint: &egui::Painter, at: egui::Pos2, r: f32) {
    paint.circle_filled(at, r, Color32::from_black_alpha(150));
    let p = |x: f32, y: f32| at + vec2(x, y) * r;
    let shape = vec![p(-0.3, -0.5), p(0.55, 0.0), p(-0.3, 0.5)];
    paint.add(egui::Shape::convex_polygon(
        shape,
        Color32::WHITE,
        Stroke::NONE,
    ));
}

/// 12345 as "12,345".
fn thousands(n: usize) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The part of the picture that fills the cell without stretching it.
fn cover(tex: egui::Vec2, cell: egui::Vec2) -> Rect {
    let s = (cell.x / tex.x).max(cell.y / tex.y);
    let part = vec2(cell.x / (tex.x * s), cell.y / (tex.y * s));
    Rect::from_center_size(pos2(0.5, 0.5), part)
}

/// Folders that contain photos, with totals including the folders inside them.
fn folder_list(roots: &[PathBuf], photos: &[Photo]) -> Vec<Folder> {
    let mut out = Vec::new();
    for root in roots {
        let mut count: BTreeMap<&Path, usize> = BTreeMap::new();
        count.insert(root, 0);
        for p in photos {
            for dir in p.path.ancestors().skip(1) {
                if !dir.starts_with(root) {
                    break;
                }
                *count.entry(dir).or_default() += 1;
            }
        }
        for (path, count) in count {
            out.push(Folder {
                name: display(
                    &path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy(),
                ),
                depth: path.components().count() - root.components().count(),
                root: path == root,
                path: path.to_owned(),
                count,
            });
        }
    }
    out
}

/// One line in the sidebar. Returns (clicked, remove clicked).
fn side_row(
    ui: &mut Ui,
    name: &str,
    count: usize,
    depth: usize,
    on: bool,
    removable: bool,
) -> (bool, bool) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 6.0, Color32::from_rgb(64, 44, 34));
    } else if r.hovered() {
        p.rect_filled(rect, 6.0, Color32::from_rgb(40, 37, 34));
    }
    let left = rect.left() + 8.0 + depth.min(4) as f32 * 12.0;
    let x_rect =
        Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), vec2(22.0, 22.0));
    let on_x = removable && r.hover_pos().is_some_and(|m| x_rect.contains(m));
    let right = if removable && r.hovered() {
        let c = if on_x { TEXT } else { DIM };
        let s = Stroke::new(1.5, c);
        let (o, d) = (x_rect.center(), 4.0);
        p.line_segment([o - vec2(d, d), o + vec2(d, d)], s);
        p.line_segment([o + vec2(-d, d), o + vec2(d, -d)], s);
        x_rect.left()
    } else {
        let t = p.text(
            rect.right_center() - vec2(8.0, 0.0),
            Align2::RIGHT_CENTER,
            thousands(count),
            FontId::proportional(12.0),
            DIM,
        );
        t.left()
    };
    let color = if on { RUST } else { TEXT };
    let g = one_line(ui, name, 14.0, color, (right - left - 6.0).max(20.0));
    let y = rect.center().y - g.size().y / 2.0;
    ui.painter().galley(pos2(left, y), g, TEXT);
    let click = r.clicked();
    if on_x {
        r.on_hover_text("Remove from RustyPhotos. Files are kept.");
    }
    (click && !on_x, click && on_x)
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals.panel_fill = BG;
        s.visuals.window_fill = PANEL;
        s.visuals.override_text_color = Some(TEXT);
        s.visuals.selection.bg_fill = Color32::from_rgb(140, 66, 36);
        s.visuals.selection.stroke.color = TEXT;
        s.visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(52, 48, 44);
        s.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(68, 62, 56);
        s.visuals.widgets.active.weak_bg_fill = Color32::from_rgb(140, 66, 36);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.item_spacing = vec2(8.0, 6.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_crops_the_long_side_only() {
        let r = cover(vec2(400.0, 200.0), vec2(100.0, 100.0));
        assert!((r.width() - 0.5).abs() < 1e-5 && (r.height() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn right_to_left_names() {
        assert_eq!(display("Trip to Norway.jpg"), "Trip to Norway.jpg");
        assert_eq!(display("صور العائلة"), "العائلة صور");
        assert_eq!(display("عيد ميلاد.jpg"), "ميلاد عيد.jpg");
        assert_eq!(display("2024 صور العائلة "), "2024 العائلة صور ");
        assert_eq!(display(""), "");
    }

    #[test]
    fn groups_digits() {
        let got = [0, 999, 1000, 12345, 1234567].map(thousands);
        assert_eq!(got, ["0", "999", "1,000", "12,345", "1,234,567"]);
    }

    #[test]
    fn folder_totals_include_subfolders() {
        let p = |s: &str| Photo {
            path: s.into(),
            size: 1,
            mtime: 0,
            modified: 0,
            taken: None,
            w: 200,
            h: 100,
            orientation: 1,
        };
        let photos = [p("/a/x.jpg"), p("/a/b/y.jpg"), p("/a/b/c/z.jpg")];
        let l = folder_list(&["/a".into()], &photos);
        let got: Vec<_> = l
            .iter()
            .map(|f| (f.name.as_str(), f.depth, f.count))
            .collect();
        assert_eq!(got, [("a", 0, 3), ("b", 1, 2), ("c", 2, 1)]);
    }
}
