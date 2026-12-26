//! The window: what it knows and what it does. How it looks is in the files next to it.

mod actions;
mod compare;
mod editor;
mod gallery;
mod pages;
mod sidebar;
mod view;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, Key, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
    epaint::RectShape, pos2, vec2,
};

use rustyphotos::decode::{self, Pixels};
use rustyphotos::import::{self, Report};
use rustyphotos::layout::{self, GAP, HEADER, Layout};
use rustyphotos::library::{Album, Library, Person};
use rustyphotos::meta::{self, Details, MONTHS, Photo, SortBy};
use rustyphotos::scan::{self, Event};
use rustyphotos::search::Words;
use rustyphotos::store::{Settings, Store, Theme};
use rustyphotos::thumbs::{Done, Job, Thumbs};
use rustyphotos::{moments, movie, people, places, saving, system};

use crate::probe::Probe;
use crate::theme::*;
use crate::viewer::{
    self, Bars, HERO, HIDE_CONTROLS, Loader, Pose, Request, SLOW_STEP, STEP, Viewer, draw_bars,
    histogram,
};
use actions::{Ask, BIN, News, file_name, with_ctrl};

/// Thumbnails kept in graphics memory.
const TEXTURE_BYTES: usize = 160 << 20;
/// Height of a row of photos.
const SIZES: std::ops::RangeInclusive<f32> = 90.0..=360.0;

struct Thumb {
    tex: TextureHandle,
    bytes: usize,
    used: u64,
    /// Tiny preview from inside the photo, to be replaced by a good one.
    rough: bool,
    /// When it appeared, for a soft start.
    born: Instant,
}

struct Import {
    from: PathBuf,
    stop: Arc<AtomicBool>,
    progress: Arc<(AtomicUsize, AtomicUsize)>,
    result: Receiver<Result<Report, String>>,
}

/// What the large part of the window shows.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    All,
    Videos,
    Favorites,
    Folder(PathBuf),
    /// Position in the list of albums.
    Album(usize),
    Moments,
    People,
    /// The photos of one moment or one person.
    Set {
        title: String,
        text: String,
        files: Arc<HashSet<PathBuf>>,
        from: Box<Shown>,
        person: Option<Arc<people::Group>>,
    },
}

/// Leaves out some of the photos, wherever the user is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Only {
    /// 1 for photos, 2 for videos.
    kind: u8,
    /// 1 for wide, 2 for tall, 3 for square.
    shape: u8,
    /// 1 for less than 2 megapixels, 2 for 2 to 8, 3 for more.
    size: u8,
    favorites: bool,
}

impl Only {
    fn keeps(&self, p: &Photo) -> bool {
        let r = p.w as f32 / p.h.max(1) as f32;
        let mega = p.w as f32 * p.h as f32 / 1e6;
        (match self.kind {
            0 => true,
            1 => !p.is_video(),
            _ => p.is_video(),
        }) && match self.shape {
            0 => true,
            1 => r > 1.05,
            2 => r < 0.95,
            _ => (0.95..=1.05).contains(&r),
        } && match self.size {
            0 => true,
            1 => mega < 2.0,
            2 => (2.0..=8.0).contains(&mega),
            _ => mega > 8.0,
        }
    }
}

/// A video that is being made from photos.
struct Making {
    /// Set when the user does not want it any more.
    stop: Arc<AtomicBool>,
    /// From 0 to 1000.
    part: Arc<AtomicUsize>,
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
    shown: Shown,
    only: Only,
    /// What is searched for, and whether the field for it is open.
    query: String,
    searching: bool,
    /// Typing should go to the search field as soon as it is there.
    focus_search: bool,
    words: Option<Arc<Words>>,
    words_busy: bool,
    stale: bool,
    /// Arrange again as soon as no photo is open.
    stale_after: bool,
    library: Library,
    /// Selected photos.
    marked: HashSet<u128>,
    /// Where a selection with Shift begins.
    anchor: Option<usize>,

    news: (std::sync::mpsc::Sender<News>, Receiver<News>),
    ask: Option<Ask>,
    asked_before: bool,
    making: Option<Making>,

    moments: Option<Vec<pages::Story>>,
    moments_busy: bool,
    faces: Option<Arc<people::Faces>>,
    faces_busy: bool,
    face_search: Option<people::Search>,
    someone: Vec<pages::Someone>,
    grouping: bool,
    group_again: bool,
    grouped_at: Instant,
    page_offset: f32,
    entered: Instant,

    compare: Option<compare::Compare>,
    editor: Option<Box<editor::Editor>>,
    player: Option<view::Playing>,
    moving: Option<view::Loop>,
    reading: Option<view::Reading>,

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
    /// True while an open photo is drawn, when `viewer` is on loan.
    viewing: bool,
    loader: Loader,
    open_when_found: Option<PathBuf>,
    /// Answer of the folder window, and whether it is for importing.
    picked: Option<(Receiver<Option<PathBuf>>, bool)>,
    ask_import: Option<PathBuf>,
    import: Option<Import>,
    toast: Option<(String, Instant)>,
    probe: Probe,

    look: Look,
    /// Colours egui was told about last.
    styled: Option<Look>,
    logo: TextureHandle,
    /// Size of the window, and the part of it that shows the gallery.
    window: Vec2,
    area: Rect,
    video_count: usize,
    /// Folders the user opened or closed in the sidebar.
    folded: HashMap<PathBuf, bool>,
    /// The sidebar of a small window is out.
    drawer: bool,
    most_left: usize,
    /// Settings are written once things have calmed down.
    unsaved: Option<Instant>,
    title: (String, String),
    old_title: Option<(String, String)>,
    title_at: Instant,
    /// Where the page is gliding to.
    glide: Option<f32>,
    scrolled: Instant,
    on_years: bool,
    /// Bring this photo into view as soon as the page has its size.
    reveal: Option<usize>,
    leaving: Option<view::Leaving>,
    details: Option<(u128, Receiver<view::Facts>, Option<view::Facts>)>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        store: Store,
        target: Option<PathBuf>,
        probe: Probe,
    ) -> App {
        install_fonts(&cc.egui_ctx);
        follow_system(&cc.egui_ctx);
        let look = Look::DARK;
        look.apply(&cc.egui_ctx);
        let icon = image::load_from_memory(include_bytes!("../assets/icon.png"))
            .expect("the icon is part of the program")
            .thumbnail(96, 96)
            .to_rgba8();
        let logo = cc.egui_ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [icon.width() as usize, icon.height() as usize],
                &icon,
            ),
            egui::TextureOptions::LINEAR,
        );
        let mut settings = store.settings();
        let library = store.library();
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
            shown: Shown::All,
            only: Only::default(),
            query: String::new(),
            searching: false,
            focus_search: false,
            words: None,
            words_busy: false,
            stale: true,
            stale_after: false,
            library,
            marked: HashSet::new(),
            anchor: None,
            news: channel(),
            ask: None,
            asked_before: false,
            making: None,
            moments: None,
            moments_busy: false,
            faces: None,
            faces_busy: false,
            face_search: None,
            someone: Vec::new(),
            grouping: false,
            group_again: false,
            grouped_at: Instant::now(),
            page_offset: 0.0,
            entered: Instant::now(),
            compare: None,
            editor: None,
            player: None,
            moving: None,
            reading: None,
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
            viewing: false,
            loader: Loader::new(&cc.egui_ctx),
            open_when_found: open,
            picked: None,
            ask_import: None,
            import: None,
            toast: None,
            probe,
            look,
            styled: None,
            logo,
            window: Vec2::ZERO,
            area: Rect::ZERO,
            video_count: 0,
            folded: HashMap::new(),
            drawer: false,
            most_left: 0,
            unsaved: None,
            title: Default::default(),
            old_title: None,
            title_at: Instant::now() - Duration::from_secs(1),
            glide: None,
            scrolled: Instant::now() - Duration::from_secs(9),
            on_years: false,
            reveal: None,
            leaving: None,
            details: None,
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
            if now != self.photos {
                self.words = None;
                self.moments = None;
                self.keep_place(|app| app.photos = now);
                if self.settings.people {
                    self.look_for_people(ctx);
                    self.group_people(ctx);
                }
            }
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
            self.words = None;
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
        // Positions have changed, so nothing can return to its old place.
        self.leaving = None;
        let width = self.layout.width.max(200.0);
        let hits = match &self.words {
            Some(w) if !self.query.trim().is_empty() => Some(w.find(&self.query)),
            _ => None,
        };
        let love = &self.library.favorites;
        let album = match self.shown {
            Shown::Album(i) => self.library.albums.get(i),
            _ => None,
        };
        let (shown, only) = (&self.shown, &self.only);
        let any = *only != Only::default();
        let keep = |i: usize, p: &Photo| {
            (match shown {
                Shown::All => true,
                Shown::Videos => p.is_video(),
                Shown::Favorites => love.contains(&p.path),
                Shown::Folder(f) => p.path.starts_with(f),
                Shown::Album(_) => album.is_some_and(|a| a.photos.contains(&p.path)),
                Shown::Moments | Shown::People => false,
                Shown::Set { files, .. } => files.contains(&p.path),
            }) && (!any || only.keeps(p) && (!only.favorites || love.contains(&p.path)))
                && hits.as_ref().is_none_or(|h| h.get(i) == Some(&true))
        };
        self.video_count = self.photos.iter().filter(|p| p.is_video()).count();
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

    /// Opened photos are always shown on black.
    fn dark(&self) -> bool {
        self.viewer.is_some() || self.compare.is_some()
    }

    /// Collect what can be searched for, as soon as someone searches.
    fn find_words(&mut self, ctx: &egui::Context) {
        if self.words.is_some() || self.words_busy || !self.searching && self.query.is_empty() {
            return;
        }
        self.words_busy = true;
        let photos = self.photos.clone();
        let people = self.names_by_photo();
        let n = photos.len();
        self.later(
            ctx,
            move || {
                Words::new(&photos, |p| {
                    people.get(&p.key()).cloned().unwrap_or_default()
                })
            },
            move |app, _, w| {
                app.words_busy = false;
                // Photos that came in the meantime need another round.
                if n == app.photos.len() {
                    app.words = Some(Arc::new(w));
                    if !app.query.is_empty() {
                        app.keep_place(|_| {});
                    }
                }
            },
        );
    }

    fn change_settings(&mut self) {
        self.unsaved = Some(Instant::now());
    }

    fn save_settings(&mut self) {
        self.unsaved = None;
        if !self.temporary
            && let Err(e) = self.store.save_settings(&self.settings)
        {
            self.say(format!("Could not save settings: {e}"));
        }
    }

    fn set_size(&mut self, size: f32) {
        self.settings.row_height = size.clamp(*SIZES.start(), *SIZES.end());
        self.reflow(self.layout.width);
        self.change_settings();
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
        self.leaving = None;
        let mut v = Viewer::new(pos);
        v.from = self.cell_pose(pos);
        self.viewer = Some(v);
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
                    let born = self.textures.get(&key).map_or(Instant::now(), |t| t.born);
                    if let Some(old) = self.textures.insert(
                        key,
                        Thumb {
                            tex,
                            bytes,
                            used: self.frame,
                            rough,
                            born,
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

    // ---- folders and importing -------------------------------------------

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
        let look = self.look;
        dialog(ctx, &look, "import", icon::IMPORT, look.accent, |ui| {
            paragraph(ui, "Copy new photos and videos?", 18.0, BOLD, look.text);
            ui.add_space(8.0);
            for (what, path) in [("From", &from), ("To", &into)] {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(38.0, 18.0), Sense::hover());
                    let at = r.left_center();
                    let left = Align2::LEFT_CENTER;
                    write(ui.painter(), at, left, what, 13.5, REGULAR, look.faint);
                    let path = display(&path.to_string_lossy());
                    let w = ui.available_width();
                    let g = line(ui.painter(), &path, 13.5, MEDIUM, look.text, w);
                    ui.label(g);
                });
            }
            ui.add_space(8.0);
            let text = "They are sorted into folders by month. Photos you already have are \
                        skipped, and nothing is deleted from the card.";
            paragraph(ui, text, 13.5, REGULAR, look.dim);
            answer = buttons(ui, &look, "Copy", Kind::Main);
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

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some((s, t)) = &self.toast else { return };
        let t = t.elapsed().as_secs_f32();
        if t > 4.0 {
            self.toast = None;
            return;
        }
        // Comes up quickly, leaves quietly.
        let (come, go) = (ease(t / 0.3), ((4.0 - t) / 0.3).min(1.0));
        let look = Look {
            shadow: Color32::from_black_alpha(90),
            ..Look::DARK
        };
        let bottom = if self.player.is_some() || self.reading.is_some() {
            156.0
        } else if self.viewer.is_some() || !self.marked.is_empty() {
            96.0
        } else {
            26.0
        };
        egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Foreground)
            .anchor(
                Align2::CENTER_BOTTOM,
                vec2(0.0, -bottom + 18.0 * (1.0 - come)),
            )
            .interactable(false)
            .show(ctx, |ui| {
                ui.multiply_opacity(come * go);
                let g = line(
                    ui.painter(),
                    s,
                    13.5,
                    MEDIUM,
                    look.text,
                    self.window.x - 90.0,
                );
                let (r, _) = ui.allocate_exact_size(g.size() + vec2(36.0, 22.0), Sense::hover());
                float(ui.painter(), &look, r, 12);
                let at = r.min + vec2(18.0, 11.0);
                ui.painter().galley(at, g, look.text);
            });
        if !(0.3..=3.6).contains(&t) {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

impl App {
    fn pick_look(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        ctx.set_theme(match self.settings.theme {
            Theme::System => egui::ThemePreference::System,
            Theme::Light => egui::ThemePreference::Light,
            Theme::Dark => egui::ThemePreference::Dark,
        });
        let light = ctx.theme() == egui::Theme::Light;
        // No visible change of colours while the window opens.
        let time = if self.frame < 20 { 0.0 } else { 0.3 };
        let t = ctx.animate_bool_with_time(egui::Id::unique("theme"), light, time);
        let look = Look::mix(t);
        let shown = if self.dark() { Look::DARK } else { look };
        if self.styled != Some(shown) {
            shown.apply(ctx);
            self.styled = Some(shown);
            #[cfg(windows)]
            title_bar(frame, shown);
        }
        self.look = look;
        #[cfg(not(windows))]
        let _ = frame;
    }
}

/// Windows 11 can paint the title bar in any colour. Windows 10 only knows light and dark,
/// and older versions ignore all of this.
#[cfg(windows)]
fn title_bar(frame: &eframe::Frame, look: Look) {
    use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{Foundation::HWND, Graphics::Dwm::*};
    let Ok(h) = frame.window_handle() else { return };
    let RawWindowHandle::Win32(h) = h.as_raw() else {
        return;
    };
    let window = HWND(h.hwnd.get() as *mut _);
    let bgr = |c: Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    let dark = u32::from(look.bg.r() < 128);
    for (what, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, dark),
        (DWMWA_CAPTION_COLOR, bgr(look.side)),
        (DWMWA_TEXT_COLOR, bgr(look.dim)),
        (DWMWA_BORDER_COLOR, bgr(look.line)),
    ] {
        // SAFETY: the window belongs to this thread and `value` is the four bytes promised.
        let _ = unsafe { DwmSetWindowAttribute(window, what, (&raw const value).cast(), 4) };
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.unsaved.is_some() {
            self.save_settings();
        }
        self.stop.store(true, Ordering::Relaxed);
        // Faces that were found already need not be looked for again.
        if let (Some(s), Some(f)) = (self.face_search.take(), &mut self.faces) {
            let f = Arc::make_mut(f);
            s.receive(f);
            let _ = people::save(&self.store.faces(), f);
        }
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
                 turns={} slideshow={} asking={} size={:.0} marked={} query={:?} shown={} \
                 favorites={} video={:.1} editor={}",
                self.layout.order.len(),
                self.offset,
                self.selected,
                v.map(|v| v.pos),
                v.map_or(0.0, |v| v.zoom),
                v.map_or(0.0, |v| v.pan.x),
                v.map_or(0.0, |v| v.pan.y),
                v.map_or(0, |v| v.turns()),
                v.is_some_and(|v| v.slideshow.is_some()),
                self.ask.is_some() || self.ask_import.is_some(),
                self.settings.row_height,
                self.marked.len(),
                self.query,
                match &self.shown {
                    Shown::Set { title, .. } => format!("Set({title})"),
                    s => format!("{s:?}"),
                },
                self.library.favorites.len(),
                self.player.as_ref().map_or(-1.0, |p| p.player.position()),
                self.editor.as_ref().map_or("no".into(), |e| e.describe()),
            )
        };
        self.probe.script(ctx, input, state);
        if let Some(dir) = self.probe.import.take() {
            self.ask_import = Some(dir);
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let began = Instant::now();
        let ctx = ui.ctx().clone();
        self.frame += 1;
        self.receive_scan(&ctx);
        self.receive_folder();
        self.receive_import(&ctx);
        self.receive_thumbs(&ctx);
        self.receive_news(&ctx);
        self.people_work(&ctx);
        self.find_words(&ctx);

        let asking = self.ask.is_some() || self.ask_import.is_some();
        let typing = ctx.egui_wants_keyboard_input();
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.rescan();
        }
        if ctx.input(|i| i.key_pressed(Key::F11))
            || (self.viewer.is_some() && !asking && !typing && pressed(&ctx, &[Key::F]).is_some())
        {
            let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!on));
        }

        let full = ui.max_rect();
        self.window = full.size();
        self.pick_look(&ctx, frame);
        if self
            .unsaved
            .is_some_and(|t| t.elapsed() > Duration::from_millis(600))
        {
            self.save_settings();
        } else if self.unsaved.is_some() {
            ctx.request_repaint_after(Duration::from_millis(650));
        }

        if self.stale_after && self.viewer.is_none() {
            self.stale_after = false;
            self.keep_place(|_| {});
        }
        if self.viewer.is_none() {
            // Nothing goes on playing where nobody sees it.
            self.player = None;
            self.moving = None;
            self.reading = None;
        }
        let live = self.viewer.is_none() && self.compare.is_none();
        if live || self.opening() {
            let side = ctx.animate_bool_with_time_and_easing(
                egui::Id::unique("sidebar"),
                self.sidebar_shown(),
                0.22,
                ease,
            );
            // Photos move aside once instead of being arranged again in every frame.
            let mut rest = full;
            if self.sidebar_shown() && !self.narrow() {
                rest.min.x += sidebar::WIDTH;
            }
            let mut part = |r: Rect, id: &str| {
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(id));
                c.set_clip_rect(r.intersect(full));
                c
            };
            self.gallery(&mut part(rest, "photos"), live);
            if side > 0.0 {
                if self.narrow() {
                    let dark = part(full, "shade");
                    let c = Color32::from_black_alpha((90.0 * side) as u8);
                    dark.painter().rect_filled(full, 0.0, c);
                    let r = dark.interact(full, dark.scope_id().with("out"), Sense::click());
                    self.drawer &= !r.clicked();
                }
                let at = Rect::from_min_size(
                    full.min - vec2(sidebar::WIDTH * (1.0 - side), 0.0),
                    vec2(sidebar::WIDTH, full.height()),
                );
                self.sidebar(&mut part(at, "side"));
            }
            if !asking && !typing && live && self.viewer.is_none() && self.compare.is_none() {
                self.gallery_keys(&ctx);
            }
        }
        if self.compare.is_some() {
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(full).id_salt("compare"));
            self.compare_view(&mut c);
        } else if self.editor.is_some() {
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(full).id_salt("edit"));
            self.editor_view(&mut c);
        } else if !live {
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(full).id_salt("view"));
            self.view(&mut c);
        } else {
            self.leave(ui, full);
        }
        if asking {
            self.answer(&ctx);
            self.confirm_import(&ctx);
        }
        if self.ask.is_some() && !self.asked_before {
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

/// A question in the middle of the window, with an icon above it.
fn dialog(
    ctx: &egui::Context,
    look: &Look,
    id: &str,
    sign: char,
    color: Color32,
    add: impl FnOnce(&mut Ui),
) {
    let id = egui::Id::unique(id);
    let t = ctx.animate_bool_with_time(id.with("in"), true, 0.14);
    egui::Modal::new(id)
        .backdrop_color(Color32::from_black_alpha((120.0 * t) as u8))
        .frame(
            egui::Frame::new()
                .fill(look.raised)
                .stroke(Stroke::new(1.0, look.line))
                .shadow(look.shade(60))
                .corner_radius(18.0)
                .inner_margin(24.0),
        )
        .show(ctx, |ui| {
            ui.set_width(372.0);
            let (r, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
            ui.painter()
                .rect_filled(r, 13.0, color.gamma_multiply(0.16));
            draw_icon(ui.painter(), r.center(), sign, 21.0, color);
            ui.add_space(8.0);
            add(ui);
        });
}

/// Yes on the right, where the hand already is, and no next to it.
fn buttons(ui: &mut Ui, look: &Look, yes: &str, kind: Kind) -> Option<bool> {
    let mut answer = None;
    ui.add_space(18.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 36.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if button(ui, look, None, yes, kind).clicked() {
                answer = Some(true);
            }
            if button(ui, look, None, "Cancel", Kind::Plain).clicked() {
                answer = Some(false);
            }
        },
    );
    answer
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

/// Most Linux desktops say whether they are light or dark only when asked over D-Bus.
/// Windows tells the window by itself.
fn follow_system(ctx: &egui::Context) {
    #[cfg(target_os = "linux")]
    {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let answer = std::process::Command::new("busctl")
                .args(["--user", "call", "org.freedesktop.portal.Desktop"])
                .args(["/org/freedesktop/portal/desktop"])
                .args(["org.freedesktop.portal.Settings", "Read", "ss"])
                .args(["org.freedesktop.appearance", "color-scheme"])
                .output();
            // 1 means dark, 2 means light, 0 means no wish.
            if answer.is_ok_and(|o| o.stdout.trim_ascii_end().ends_with(b" 2")) {
                ctx.options_mut(|o| o.fallback_theme = egui::Theme::Light);
                ctx.request_repaint();
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = ctx;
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
            ..Default::default()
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
