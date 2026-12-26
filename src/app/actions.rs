//! What can be done with photos, from every menu, key and button.

use super::*;

/// A finished piece of work, on its way back to the window.
pub(super) type News = Box<dyn FnOnce(&mut App, &egui::Context) + Send>;

/// A question in the middle of the window.
pub(super) enum Ask {
    Sure {
        title: String,
        text: String,
        yes: String,
        sign: char,
        danger: bool,
        then: News,
    },
    Rename(PathBuf, String),
    Resize(Box<Photo>, u32),
    Albums(Vec<PathBuf>, String),
    RenameAlbum(usize, String),
    Person(people::Group, String),
    OpenWith(PathBuf, Option<Vec<system::Program>>),
    Keys,
}

pub(super) fn file_name(p: &Path) -> String {
    display(&p.file_name().unwrap_or_default().to_string_lossy())
}

pub(super) const BIN: &str = if cfg!(windows) {
    "Recycle Bin"
} else {
    "Trash"
};

/// Everything in the window that is worth a key.
const KEYS: &[(&str, &[(&str, &str)])] = &[
    (
        "Everywhere",
        &[
            ("Arrows or H J K L", "Move"),
            ("D", "Favorite"),
            ("E", "Edit"),
            ("F2", "Rename"),
            ("Ctrl C", "Copy"),
            ("Ctrl P", "Print"),
            ("Delete", "Move to the bin"),
            ("F or F11", "Full screen"),
            ("S", "Slideshow"),
        ],
    ),
    (
        "Gallery",
        &[
            ("Enter", "Open"),
            ("X", "Select"),
            ("Ctrl A", "Select all"),
            ("Ctrl F or /", "Search"),
            ("+ and −", "Larger, smaller"),
            ("B", "Sidebar"),
            ("G G, Shift G", "Newest, oldest"),
        ],
    ),
    (
        "Photo",
        &[
            ("Wheel, 0, 1", "Zoom, fit, real size"),
            ("I", "Details"),
            ("T", "Select text in the photo"),
            ("R, Shift R", "Turn the view"),
            ("Space", "Next, or play a video"),
            ("Esc", "Back"),
        ],
    ),
];

impl App {
    /// Do something that takes a while on another thread, and then something with the result.
    pub(super) fn later<T: Send + 'static>(
        &self,
        ctx: &egui::Context,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut App, &egui::Context, T) + Send + 'static,
    ) {
        let (tx, ctx) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = work();
            let _ = tx.send(Box::new(move |app: &mut App, ctx: &egui::Context| {
                then(app, ctx, r)
            }));
            ctx.request_repaint();
        });
    }

    pub(super) fn receive_news(&mut self, ctx: &egui::Context) {
        while let Ok(n) = self.news.1.try_recv() {
            n(self, ctx);
        }
    }

    /// Work whose only result is that it went well or not.
    fn try_later(
        &self,
        ctx: &egui::Context,
        fine: &'static str,
        wrong: &'static str,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        self.later(ctx, work, move |app, _, r| match r {
            Ok(()) if fine.is_empty() => {}
            Ok(()) => app.say(fine),
            Err(e) => app.say(format!("{wrong}: {e}")),
        });
    }

    /// The photos that the next action is for: the marked ones, or the chosen one.
    pub(super) fn chosen(&self) -> Vec<PathBuf> {
        if self.viewer.is_none() && !self.marked.is_empty() {
            return self
                .layout
                .order
                .iter()
                .map(|i| &self.photos[*i as usize])
                .filter(|p| self.marked.contains(&p.key()))
                .map(|p| p.path.clone())
                .collect();
        }
        let pos = self.viewer.as_ref().map(|v| v.pos).or(self.selected);
        pos.and_then(|p| self.photo_at(p))
            .map(|p| p.path.clone())
            .into_iter()
            .collect()
    }

    fn is_open(&self) -> bool {
        self.viewer.is_some() || self.viewing
    }

    pub(super) fn copy_words(&mut self, t: &str) {
        match system::copy_text(t) {
            Ok(()) => self.say("Text copied"),
            Err(e) => self.say(format!("Could not copy: {e}")),
        }
    }

    pub(super) fn find_photo(&self, path: &Path) -> Option<&Photo> {
        self.photos.iter().find(|p| p.path == path)
    }

    // ---- favourites and albums ------------------------------------------

    pub(super) fn save_library(&mut self) {
        if let Err(e) = self.store.save_library(&self.library) {
            self.say(format!("Could not save it: {e}"));
        }
    }

    pub(super) fn favorite(&mut self, files: &[PathBuf]) {
        if files.is_empty() {
            return;
        }
        let on = self.library.toggle(files);
        self.save_library();
        let n = files.len();
        if n > 1 || !self.is_open() {
            let what = if n == 1 {
                "Photo".into()
            } else {
                format!("{} photos", thousands(n))
            };
            self.say(match on {
                true => format!("{what} added to Favorites"),
                false => format!("{what} removed from Favorites"),
            });
        }
        // While one is open, it stays, even in the list of favourites.
        if self.shown == Shown::Favorites || self.only.favorites {
            if !self.is_open() {
                self.keep_place(|_| {});
            } else {
                self.stale_after = true;
            }
        }
    }

    pub(super) fn add_to_album(&mut self, i: usize, files: &[PathBuf]) {
        let Some(a) = self.library.albums.get_mut(i) else {
            return;
        };
        let before = a.photos.len();
        a.photos.extend(files.iter().cloned());
        let (n, name) = (a.photos.len() - before, a.name.clone());
        self.save_library();
        self.marked.clear();
        self.say(match n {
            0 => format!("Already in “{name}”"),
            1 => format!("Added to “{name}”"),
            n => format!("{} photos added to “{name}”", thousands(n)),
        });
        if self.shown == Shown::Album(i) {
            self.keep_place(|_| {});
        }
    }

    fn remove_from_album(&mut self, i: usize, files: &[PathBuf]) {
        if let Some(a) = self.library.albums.get_mut(i) {
            files.iter().for_each(|f| {
                a.photos.remove(f);
            });
            self.save_library();
            self.marked.clear();
            self.keep_place(|_| {});
            self.say("Removed from the album. The files are still there.");
        }
    }

    pub(super) fn ask_remove_album(&mut self, i: usize) {
        let Some(a) = self.library.albums.get(i) else {
            return;
        };
        self.ask = Some(Ask::Sure {
            title: format!("Remove the album “{}”?", a.name),
            text: "The photos in it stay where they are.".into(),
            yes: "Remove".into(),
            sign: icon::ALBUM,
            danger: true,
            then: Box::new(move |app, _| {
                app.library.albums.remove(i);
                app.save_library();
                match app.shown {
                    Shown::Album(j) if j == i => app.show(Shown::All),
                    Shown::Album(j) if j > i => app.shown = Shown::Album(j - 1),
                    _ => {}
                }
            }),
        });
    }

    // ---- files ----------------------------------------------------------

    pub(super) fn ask_delete(&mut self, files: Vec<PathBuf>) {
        let Some(first) = files.first() else { return };
        let video = |p: &PathBuf| rustyphotos::video::is_video(p);
        let (title, text) = match files.len() {
            1 => {
                let what = if video(first) { "video" } else { "photo" };
                (format!("Move this {what} to the {BIN}?"), file_name(first))
            }
            n => (
                format!("Move {} photos to the {BIN}?", thousands(n)),
                "You can bring them back from there.".into(),
            ),
        };
        self.ask = Some(Ask::Sure {
            title,
            text,
            yes: format!("Move to {BIN}"),
            sign: icon::TRASH,
            danger: true,
            then: Box::new(move |app, ctx| {
                app.later(
                    ctx,
                    move || {
                        let mut gone = Vec::new();
                        let mut wrong = None;
                        for f in files {
                            match trash::delete(&f) {
                                Ok(()) => gone.push(f),
                                // Never falls back to deleting for good.
                                Err(e) => wrong = Some((f, e.to_string())),
                            }
                        }
                        (gone, wrong)
                    },
                    |app, _, (gone, wrong)| {
                        app.forget(&gone);
                        match wrong {
                            Some((f, e)) => {
                                app.say(format!("Could not move {}: {e}", file_name(&f)))
                            }
                            None if gone.len() > 1 => {
                                app.say(format!("{} moved to the {BIN}", thousands(gone.len())))
                            }
                            None => app.say(format!("Moved to the {BIN}")),
                        }
                    },
                );
            }),
        });
    }

    /// Remove deleted photos from the list and show the next one.
    fn forget(&mut self, gone: &[PathBuf]) {
        if gone.is_empty() {
            return;
        }
        let set: HashSet<&PathBuf> = gone.iter().collect();
        let open = self
            .viewer
            .as_ref()
            .and_then(|v| self.photo_at(v.pos))
            .is_some_and(|p| set.contains(&p.path));
        let at = self.viewer.as_ref().map(|v| v.pos).or(self.selected);
        let viewer = if open { self.viewer.take() } else { None };
        self.keep_place(|a| a.photos.retain(|p| !set.contains(&p.path)));
        gone.iter().for_each(|p| self.library.deleted(p));
        self.save_library();
        self.words = None;
        self.moments = None;
        self.marked.clear();
        if let Some(c) = &mut self.compare {
            c.forget(gone);
        }
        let n = self.layout.order.len();
        if n == 0 {
            self.selected = None;
            return;
        }
        if self.selected.is_none() || open {
            self.selected = at.map(|p| p.min(n - 1));
        }
        if let Some(mut v) = viewer {
            v.show(v.pos.min(n - 1));
            v.before = None;
            self.viewer = Some(v);
        }
    }

    /// A file was written or has a new name. `old` is gone.
    pub(super) fn arrived(&mut self, ctx: &egui::Context, old: Option<&Path>, new: &Path) {
        let Ok(m) = std::fs::metadata(new) else {
            return;
        };
        let mtime = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        let photo = scan::read_safely(new, m.len(), mtime);
        if let Some(old) = old
            && old != new
        {
            self.library.renamed(old, new);
            self.save_library();
        } else if let Shown::Album(i) = self.shown
            && let Some(a) = self.library.albums.get_mut(i)
            && old.is_none()
        {
            a.photos.insert(new.to_owned());
            self.save_library();
        }
        let watching = self.viewer.is_some();
        self.keep_place(|a| {
            a.photos
                .retain(|p| p.path != new && old.is_none_or(|o| p.path != o));
            if photo.readable() {
                a.photos.push(photo);
            }
        });
        let pos = self.position(new);
        if let Some(p) = pos {
            self.selected = Some(p);
            match &mut self.viewer {
                Some(v) => {
                    v.show(p);
                    v.before = None;
                }
                None if watching => {
                    let mut v = Viewer::new(p);
                    v.born -= Duration::from_secs(1);
                    self.viewer = Some(v);
                }
                None => self.reveal = Some(p),
            }
        }
        self.details = None;
        self.words = None;
        self.moments = None;
        self.rescan();
        ctx.request_repaint();
    }

    pub(super) fn position(&self, path: &Path) -> Option<usize> {
        self.layout
            .order
            .iter()
            .position(|i| self.photos[*i as usize].path == path)
    }

    pub(super) fn copy(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let Some(first) = files.first() else { return };
        let one = self.find_photo(first).filter(|p| !p.is_video()).cloned();
        // An open photo is copied as a picture, for pasting into letters and messages.
        // From the gallery it is copied as a file, for pasting into folders.
        if let Some(p) = one.filter(|_| self.is_open()) {
            self.try_later(ctx, "Photo copied", "Could not copy it", move || {
                let p = decode::load(&p.path, p.orientation, 8192, 8192)?;
                system::copy_picture(&p)
            });
            return;
        }
        let n = files.len();
        match system::copy_files(&files) {
            Ok(()) if n == 1 => self.say("File copied"),
            Ok(()) => self.say(format!("{} files copied", thousands(n))),
            Err(e) => self.say(format!("Could not copy: {e}")),
        }
    }

    /// Some programs only understand JPEG and PNG, so others get a copy they can read.
    fn plain(photo: &Photo, shared: &Path) -> Result<PathBuf, String> {
        let e = photo.path.extension().unwrap_or_default().to_string_lossy();
        let known = ["jpg", "jpeg", "png", "bmp"].contains(&e.to_lowercase().as_str());
        if known && photo.orientation <= 1 {
            return Ok(photo.path.clone());
        }
        let p = decode::load(&photo.path, photo.orientation, 8192, 8192)?;
        std::fs::create_dir_all(shared).map_err(|e| e.to_string())?;
        // A new name each time: Windows keeps the old picture when the name stays.
        let to = shared.join(format!("{:032x}.jpg", photo.key()));
        let b = saving::encode(&p, saving::Format::Jpeg, None)?;
        std::fs::write(&to, b).map_err(|e| e.to_string())?;
        Ok(to)
    }

    fn give(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        fine: &'static str,
        wrong: &'static str,
        to: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
    ) {
        let Some(p) = self.find_photo(path).cloned() else {
            return;
        };
        let shared = self.store.shared();
        self.try_later(ctx, fine, wrong, move || to(&Self::plain(&p, &shared)?));
    }

    pub(super) fn print(&mut self, ctx: &egui::Context, path: &Path) {
        let path = path.to_owned();
        if cfg!(windows) {
            // Windows asks for printer and paper itself.
            self.give(ctx, &path, "", "Could not print", system::print);
            return;
        }
        self.ask = Some(Ask::Sure {
            title: "Print this photo?".into(),
            text: "It is printed on your usual printer and fitted to the page.".into(),
            yes: "Print".into(),
            sign: icon::PRINT,
            danger: false,
            then: Box::new(move |app, ctx| {
                app.give(
                    ctx,
                    &path,
                    "Sent to the printer",
                    "Could not print",
                    system::print,
                )
            }),
        });
    }

    fn share(&mut self, files: &[PathBuf]) {
        if let Err(e) = system::share(files) {
            self.say(format!("Could not share: {e}"));
        }
    }

    fn open_with(&mut self, ctx: &egui::Context, path: &Path) {
        if system::OWN_CHOOSER {
            let p = path.to_owned();
            self.try_later(ctx, "", "Could not open it", move || {
                system::choose_program(&p)
            });
            return;
        }
        self.ask = Some(Ask::OpenWith(path.to_owned(), None));
        let p = path.to_owned();
        self.later(
            ctx,
            move || system::programs(&p),
            |app, _, found| {
                if let Some(Ask::OpenWith(_, list)) = &mut app.ask {
                    *list = Some(found);
                }
            },
        );
    }

    pub(super) fn show_in_folder(&mut self, ctx: &egui::Context, path: &Path) {
        let p = path.to_owned();
        self.try_later(ctx, "", "Could not open the folder", move || {
            system::show_in_folder(&p)
        });
    }

    pub(super) fn ask_rename(&mut self, path: &Path) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        self.ask = Some(Ask::Rename(path.to_owned(), name.into_owned()));
    }

    pub(super) fn play_all(&mut self, ctx: &egui::Context) {
        let Some(p) =
            (0..self.layout.order.len()).find(|p| self.photo_at(*p).is_some_and(|p| !p.is_video()))
        else {
            return;
        };
        self.open(p);
        self.toggle_slideshow(ctx);
    }

    /// Make a video from what is marked or shown, oldest photo first.
    pub(super) fn save_movie(&mut self, ctx: &egui::Context) {
        if self.making.is_some() {
            self.say("Another video is still being made.");
            return;
        }
        let marked = &self.marked;
        let mut photos: Vec<Photo> = self
            .layout
            .order
            .iter()
            .map(|i| &self.photos[*i as usize])
            .filter(|p| !p.is_video() && (marked.is_empty() || marked.contains(&p.key())))
            .cloned()
            .collect();
        photos.reverse();
        if photos.is_empty() {
            self.say("There are no photos to make a video from.");
            return;
        }
        if photos.len() > 300 {
            self.say("That would be a very long video. Select up to 300 photos.");
            return;
        }
        let title = match &self.shown {
            Shown::Set { title, .. } => title.clone(),
            _ => "Slideshow".into(),
        };
        let clean: String = title
            .chars()
            .map(|c| if r#"/\:*?"<>|"#.contains(c) { '-' } else { c })
            .collect();
        self.marked.clear();
        let stop = Arc::new(AtomicBool::new(false));
        let part = Arc::new(AtomicUsize::new(0));
        let (tx, dir) = (part.clone(), self.settings.folders.first().cloned());
        let halt = stop.clone();
        self.making = Some(Making { stop, part });
        let wake = ctx.clone();
        self.later(
            ctx,
            move || {
                let mut d = rfd::FileDialog::new()
                    .set_title("Save the slideshow as a video")
                    .add_filter("Video", &["mp4"])
                    .set_file_name(format!("{clean}.mp4"));
                if let Some(dir) = dir {
                    d = d.set_directory(dir);
                }
                let Some(to) = d.save_file() else {
                    return Ok(None);
                };
                let to = to.with_extension("mp4");
                let r = movie::slideshow(&photos, &to, &halt, move |t| {
                    tx.store((t * 1000.0) as usize, Ordering::Relaxed);
                    wake.request_repaint();
                });
                r.map(|done| done.then_some(to))
            },
            |app, ctx, r| {
                app.making = None;
                match r {
                    Ok(Some(to)) => {
                        app.say(format!("Saved as {}", file_name(&to)));
                        if app.settings.folders.iter().any(|f| to.starts_with(f)) {
                            app.rescan();
                        }
                        ctx.request_repaint();
                    }
                    Ok(None) => {}
                    Err(e) => app.say(format!("Could not make the video: {e}")),
                }
            },
        );
    }

    // ---- the menu -------------------------------------------------------

    /// Everything that can be done with these photos. For the right mouse button and "More".
    pub(super) fn photo_menu(&mut self, ui: &mut Ui, look: &Look, files: &[PathBuf]) {
        let Some(first) = files.first() else { return };
        let ctx = ui.ctx().clone();
        let one = files.len() == 1;
        let photo = self.find_photo(first).cloned().unwrap_or_default();
        let video = photo.is_video();
        let open = self.is_open();
        ui.spacing_mut().item_spacing.y = 1.0;
        let add = |ui: &mut Ui, c, label: &str, key: &str| {
            let hit = menu_entry(ui, look, c, label, key);
            if hit {
                ui.close();
            }
            hit
        };
        if one
            && !open
            && add(ui, icon::PHOTOS, "Open", "Enter")
            && let Some(p) = self.position(first)
        {
            self.open(p);
        }
        if one && !video && add(ui, icon::EDIT, "Edit", "E") {
            self.edit(&ctx, first);
        }
        let all = files.iter().all(|f| self.library.favorites.contains(f));
        let text = if all {
            "Remove from Favorites"
        } else {
            "Add to Favorites"
        };
        if add(ui, icon::HEART, text, "D") {
            self.favorite(files);
        }
        if add(ui, icon::ALBUM, "Add to album…", "") {
            self.ask = Some(Ask::Albums(files.to_vec(), String::new()));
        }
        if let Shown::Album(i) = self.shown
            && add(ui, icon::MINUS, "Remove from this album", "")
        {
            self.remove_from_album(i, files);
        }
        if (2..=4).contains(&files.len()) && add(ui, icon::COMPARE, "Compare", "C") {
            self.compare(files);
        }
        menu_line(ui, look);
        if add(ui, icon::COPY, "Copy", "Ctrl C") {
            self.copy(&ctx, files.to_vec());
        }
        if one && add(ui, icon::FILE, "Copy path", "") {
            let r = system::copy_text(&first.to_string_lossy());
            self.say(r.map_or_else(
                |e| format!("Could not copy: {e}"),
                |()| "Path copied".into(),
            ));
        }
        if system::CAN_SHARE && add(ui, icon::SHARE, "Share…", "") {
            self.share(files);
        }
        if one {
            if add(ui, icon::RENAME, "Rename…", "F2") {
                self.ask_rename(first);
            }
            if !video && add(ui, icon::RESIZE, "Resize…", "") {
                let long = photo.w.max(photo.h);
                self.ask = Some(Ask::Resize(Box::new(photo.clone()), (long / 2).max(1)));
            }
        }
        menu_line(ui, look);
        if one && !video {
            if add(ui, icon::WALLPAPER, "Set as background", "") {
                self.give(
                    &ctx,
                    first,
                    "This is your new background",
                    "Could not change the background",
                    system::set_background,
                );
            }
            if system::CAN_LOCK && add(ui, icon::LOCK, "Set as lock screen", "") {
                self.give(
                    &ctx,
                    first,
                    "This is your new lock screen",
                    "Could not change the lock screen",
                    system::set_lock_screen,
                );
            }
            if add(ui, icon::PRINT, "Print…", "Ctrl P") {
                self.print(&ctx, first);
            }
        }
        if !one && add(ui, icon::VIDEOS, "Save as video…", "") {
            self.save_movie(&ctx);
        }
        if one {
            if add(ui, icon::OUTSIDE, "Open with…", "") {
                self.open_with(&ctx, first);
            }
            if add(ui, icon::FOLDER_OPEN, "Show in folder", "") {
                self.show_in_folder(&ctx, first);
            }
        }
        menu_line(ui, look);
        if add(ui, icon::TRASH, "Delete", "Del") {
            self.ask_delete(files.to_vec());
        }
    }

    // ---- questions ------------------------------------------------------

    pub(super) fn answer(&mut self, ctx: &egui::Context) {
        let Some(mut ask) = self.ask.take() else {
            return;
        };
        let look = if self.dark() { Look::DARK } else { self.look };
        let mut done = None;
        let mut pick = None;
        // The keys that opened the question must not answer it as well.
        let fresh = !self.asked_before;
        self.asked_before = true;
        match &mut ask {
            Ask::Sure {
                title,
                text,
                yes,
                sign,
                danger,
                ..
            } => {
                let (color, kind) = match danger {
                    true => (look.danger, Kind::Danger),
                    false => (look.accent, Kind::Main),
                };
                dialog(ctx, &look, "sure", *sign, color, |ui| {
                    paragraph(ui, title, 18.0, BOLD, look.text);
                    ui.add_space(4.0);
                    paragraph(ui, text, 13.5, REGULAR, look.dim);
                    done = buttons(ui, &look, yes, kind);
                });
            }
            Ask::Rename(_, name) => {
                done = ask_text(
                    ctx,
                    &look,
                    icon::RENAME,
                    "Rename",
                    "Name",
                    "Rename",
                    name,
                    fresh,
                )
            }
            Ask::RenameAlbum(_, name) => {
                let title = "Rename album";
                done = ask_text(
                    ctx,
                    &look,
                    icon::ALBUM,
                    title,
                    "Name",
                    "Rename",
                    name,
                    fresh,
                )
            }
            Ask::Person(_, name) => {
                let title = "Who is this?";
                done = ask_text(ctx, &look, icon::PERSON, title, "Name", "Save", name, fresh)
            }
            Ask::Albums(files, name) => {
                let n = files.len();
                dialog(ctx, &look, "albums", icon::ALBUM, look.accent, |ui| {
                    let title = match n {
                        1 => "Add to album".to_owned(),
                        n => format!("Add {} photos to album", thousands(n)),
                    };
                    paragraph(ui, &title, 18.0, BOLD, look.text);
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical()
                        .max_height(230.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for (i, a) in self.library.albums.iter().enumerate() {
                                if list_row(ui, &look, icon::ALBUM, &a.name, Some(a.photos.len())) {
                                    pick = Some(i);
                                }
                            }
                        });
                    ui.add_space(6.0);
                    let hint = "Name of a new album";
                    let w = ui.available_width();
                    let f = text_field(ui, &look, name, hint, w);
                    if fresh && self.library.albums.is_empty() {
                        f.request_focus();
                    }
                    done = buttons(ui, &look, "Create album", Kind::Main);
                });
            }
            Ask::Resize(photo, long) => {
                dialog(ctx, &look, "resize", icon::RESIZE, look.accent, |ui| {
                    paragraph(ui, "Resize", 18.0, BOLD, look.text);
                    let side = photo.w.max(photo.h);
                    let to = |v: u32| (f64::from(v) * f64::from(*long) / f64::from(side)).round();
                    let s = format!(
                        "{} × {}  →  {} × {}",
                        photo.w,
                        photo.h,
                        to(photo.w).max(1.0),
                        to(photo.h).max(1.0)
                    );
                    paragraph(ui, &s, 13.5, REGULAR, look.dim);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let size = vec2((ui.available_width() - 18.0) / 4.0, 52.0);
                        for (name, max) in [
                            ("Message", 1280),
                            ("Web", 1920),
                            ("Large", 3840),
                            ("Half", side / 2),
                        ] {
                            let on = *long == max.max(1);
                            let sign = icon::RESIZE;
                            if (max < side || max == side / 2)
                                && tile(ui, &look, sign, name, on, size).clicked()
                            {
                                *long = max.max(1);
                            }
                        }
                    });
                    ui.add_space(6.0);
                    let mut part = *long as f32 / side as f32;
                    if wish(ui, &look, "Size", &mut part, 0.05..=2.0, 1.0, percent) {
                        *long = ((side as f32 * part).round() as u32).max(1);
                    }
                    let text = "Saved as a new file. The original stays as it is.";
                    paragraph(ui, text, 12.5, REGULAR, look.faint);
                    done = buttons(ui, &look, "Save copy", Kind::Main);
                });
            }
            Ask::OpenWith(_, list) => {
                dialog(ctx, &look, "with", icon::OUTSIDE, look.accent, |ui| {
                    paragraph(ui, "Open with", 18.0, BOLD, look.text);
                    ui.add_space(8.0);
                    match list {
                        None => {
                            ui.add(egui::Spinner::new().color(look.accent));
                        }
                        Some(l) if l.is_empty() => {
                            let s = "No other program for this kind of file was found.";
                            paragraph(ui, s, 13.5, REGULAR, look.dim);
                        }
                        Some(l) => {
                            egui::ScrollArea::vertical()
                                .max_height(330.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for (i, p) in l.iter().enumerate() {
                                        if list_row(ui, &look, icon::OUTSIDE, &p.name, None) {
                                            pick = Some(i);
                                        }
                                    }
                                });
                        }
                    }
                    ui.add_space(12.0);
                    if button(ui, &look, None, "Cancel", Kind::Plain).clicked() {
                        done = Some(false);
                    }
                });
            }
            Ask::Keys => {
                dialog(ctx, &look, "keys", icon::INFO, look.accent, |ui| {
                    paragraph(ui, "Keys", 18.0, BOLD, look.text);
                    let h = self.window.y - 260.0;
                    egui::ScrollArea::vertical()
                        .max_height(h.max(120.0))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for (part, keys) in KEYS {
                                caption(ui, &look, part);
                                for (key, what) in *keys {
                                    let size = vec2(ui.available_width(), 21.0);
                                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                                    let p = ui.painter();
                                    let left = Align2::LEFT_CENTER;
                                    let at = r.left_center();
                                    write(p, at, left, what, 13.0, REGULAR, look.text);
                                    let at = at + vec2(200.0, 0.0);
                                    write(p, at, left, key, 12.5, MEDIUM, look.dim);
                                }
                            }
                        });
                    ui.add_space(12.0);
                    if button(ui, &look, None, "Close", Kind::Plain).clicked() {
                        done = Some(false);
                    }
                });
            }
        }
        if !fresh {
            // Read after the frame that opened the question, so one key press cannot do both.
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                done = Some(false);
            } else if ctx.input(|i| i.key_pressed(Key::Enter)) {
                done = Some(true);
            }
        }
        // Clicking next to the question closes it, unless something was typed.
        match (done, pick) {
            (None, None) => {
                self.ask = Some(ask);
                return;
            }
            (Some(false), None) => {
                self.asked_before = false;
                return;
            }
            _ => self.asked_before = false,
        }
        match ask {
            Ask::Sure { then, .. } => then(self, ctx),
            Ask::Rename(path, name) => match saving::rename(&path, &name) {
                Ok(new) => self.arrived(ctx, Some(&path), &new),
                Err(e) => self.say(format!("Could not rename it: {e}")),
            },
            Ask::RenameAlbum(i, name) => {
                if let Some(a) = self.library.albums.get_mut(i)
                    && !name.trim().is_empty()
                {
                    a.name = name.trim().to_owned();
                    self.save_library();
                }
            }
            Ask::Albums(files, name) => {
                let i = match pick {
                    Some(i) => i,
                    None if name.trim().is_empty() => {
                        self.say("An album needs a name.");
                        self.ask = Some(Ask::Albums(files, name));
                        return;
                    }
                    None => {
                        let name = name.trim().to_owned();
                        let old = self.library.albums.iter().position(|a| a.name == name);
                        old.unwrap_or_else(|| {
                            self.library.albums.push(Album {
                                name,
                                photos: Default::default(),
                            });
                            self.library.albums.len() - 1
                        })
                    }
                };
                if files.is_empty() {
                    self.save_library();
                    self.show(Shown::Album(i));
                } else {
                    self.add_to_album(i, &files);
                }
            }
            Ask::Person(group, name) => self.name_person(ctx, &group, name.trim()),
            Ask::Resize(photo, long) => self.later(
                ctx,
                move || saving::resize(&photo.path, photo.orientation, long),
                |app, ctx, r| match r {
                    Ok(to) => {
                        app.arrived(ctx, None, &to);
                        app.say(format!("Saved as {}", file_name(&to)));
                    }
                    Err(e) => app.say(format!("Could not resize it: {e}")),
                },
            ),
            Ask::OpenWith(path, list) => {
                if let Some(p) = pick.and_then(|i| list?.into_iter().nth(i))
                    && let Err(e) = system::open_with(&p, &path)
                {
                    self.say(e);
                }
            }
            Ask::Keys => {}
        }
    }

    /// Keys that do the same everywhere.
    pub(super) fn action_keys(&mut self, ctx: &egui::Context) {
        let hit = |keys: &[Key]| pressed(ctx, keys).is_some();
        let files = || self.chosen();
        if hit(&[Key::D]) {
            let f = files();
            self.favorite(&f);
        } else if hit(&[Key::E]) {
            if let [one] = &files()[..] {
                self.edit(ctx, one);
            }
        } else if hit(&[Key::F2]) {
            if let [one] = &files()[..] {
                self.ask_rename(one);
            }
        } else if hit(&[Key::Delete]) {
            let f = files();
            self.ask_delete(f);
        } else if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            match self.selected_text() {
                Some(t) => self.copy_words(&t),
                None => {
                    let f = files();
                    self.copy(ctx, f);
                }
            }
        } else if with_ctrl(ctx, Key::P) {
            if let [one] = &files()[..] {
                self.print(ctx, one);
            }
        } else if hit(&[Key::F1, Key::Questionmark]) {
            self.ask = Some(Ask::Keys);
        }
    }
}

pub(super) fn with_ctrl(ctx: &egui::Context, key: Key) -> bool {
    ctx.input(|i| i.modifiers.command && i.key_pressed(key))
}

#[allow(clippy::too_many_arguments)]
fn ask_text(
    ctx: &egui::Context,
    look: &Look,
    sign: char,
    title: &str,
    hint: &str,
    yes: &str,
    value: &mut String,
    fresh: bool,
) -> Option<bool> {
    let mut out = None;
    dialog(ctx, look, title, sign, look.accent, |ui| {
        paragraph(ui, title, 18.0, BOLD, look.text);
        ui.add_space(8.0);
        let w = ui.available_width();
        let f = text_field(ui, look, value, hint, w);
        if fresh {
            f.request_focus();
            // Everything is marked, so typing replaces it.
            let mut s = egui::TextEdit::load_state(ctx, f.id).unwrap_or_default();
            let end = egui::text::CCursor::new(value.chars().count());
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), end);
            s.cursor.set_char_range(Some(all));
            s.store(ctx, f.id);
        }
        out = buttons(ui, look, yes, Kind::Main);
    });
    out
}

fn list_row(ui: &mut Ui, look: &Look, c: char, name: &str, count: Option<usize>) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 9.0, look.hover);
    }
    draw_icon(p, r.left_center() + vec2(20.0, 0.0), c, 17.0, look.dim);
    let g = line(
        p,
        &display(name),
        13.5,
        MEDIUM,
        look.text,
        r.width() - 100.0,
    );
    let at = r.left_center() + vec2(42.0, -g.size().y / 2.0);
    p.galley(at, g, look.text);
    if let Some(n) = count {
        let at = r.right_center() - vec2(12.0, 0.0);
        let right = Align2::RIGHT_CENTER;
        write(p, at, right, &thousands(n), 12.0, REGULAR, look.faint);
    }
    resp.clicked()
}
