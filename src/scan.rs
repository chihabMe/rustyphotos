//! Finds photos on disk. Files that did not change since last time are not opened again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};

use walkdir::WalkDir;

use crate::meta::{self, Photo};

/// Smaller than this in both directions is an icon, not a photo.
const MIN_SIDE: u32 = 100;

pub enum Event {
    /// Newly read photos, sent while the scan is still running.
    Found(Vec<Photo>),
    /// The complete, final list.
    Done { photos: Vec<Photo>, ms: u128 },
}

fn skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || name.eq_ignore_ascii_case("$RECYCLE.BIN")
        || name.eq_ignore_ascii_case("System Volume Information")
        || name == "node_modules"
}

/// Every photo and video below `roots`, with size and modification time.
pub fn walk(roots: &[PathBuf], stop: &AtomicBool) -> Vec<(PathBuf, u64, i64)> {
    walk_for(roots, stop, meta::is_media)
}

/// The same for files chosen by `want`.
pub fn walk_for(
    roots: &[PathBuf],
    stop: &AtomicBool,
    want: impl Fn(&Path) -> bool,
) -> Vec<(PathBuf, u64, i64)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for root in roots {
        let it = WalkDir::new(root).into_iter().filter_entry(|e| {
            e.depth() == 0
                || !e.file_type().is_dir()
                || !e.file_name().to_str().is_some_and(skip_dir)
        });
        // Folders we may not read are skipped instead of ending the scan.
        for e in it.filter_map(Result::ok) {
            if stop.load(Ordering::Relaxed) {
                return out;
            }
            if !e.file_type().is_file() || !want(e.path()) {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.len() == 0 || !seen.insert(e.path().to_owned()) {
                continue;
            }
            let mtime = m
                .modified()
                .map_or(0, |t| match t.duration_since(UNIX_EPOCH) {
                    Ok(d) => d.as_secs() as i64,
                    Err(e) => -(e.duration().as_secs() as i64),
                });
            out.push((e.into_path(), m.len(), mtime));
        }
    }
    out
}

/// Scan `roots`, reusing `known` entries whose size and time still match.
pub fn scan(
    roots: &[PathBuf],
    known: Vec<Photo>,
    threads: usize,
    stop: &Arc<AtomicBool>,
    send: &Sender<Event>,
) {
    let t = Instant::now();
    let files = walk(roots, stop);
    let mut known: HashMap<PathBuf, Photo> =
        known.into_iter().map(|p| (p.path.clone(), p)).collect();

    let mut photos = Vec::with_capacity(files.len());
    let mut todo = Vec::new();
    for (path, size, mtime) in files {
        match known.remove(&path) {
            Some(p) if p.size == size && p.mtime == mtime => photos.push(p),
            _ => todo.push((path, size, mtime)),
        }
    }

    let next = AtomicUsize::new(0);
    let fresh = Mutex::new(Vec::with_capacity(todo.len()));
    std::thread::scope(|s| {
        for _ in 0..threads.clamp(1, 16) {
            s.spawn(|| {
                let mut batch = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let done = i >= todo.len() || stop.load(Ordering::Relaxed);
                    if !done {
                        let (path, size, mtime) = &todo[i];
                        batch.push(read_safely(path, *size, *mtime));
                    }
                    if batch.len() >= 64 || (done && !batch.is_empty()) {
                        let b = std::mem::take(&mut batch);
                        let _ = send.send(Event::Found(visible(&b)));
                        fresh.lock().unwrap().extend(b);
                    }
                    if done {
                        break;
                    }
                }
            });
        }
    });
    if stop.load(Ordering::Relaxed) {
        return;
    }
    photos.extend(fresh.into_inner().unwrap());
    let _ = send.send(Event::Done {
        photos,
        ms: t.elapsed().as_millis(),
    });
}

/// A damaged file must never take the whole app down.
pub fn read_safely(path: &Path, size: u64, mtime: i64) -> Photo {
    std::panic::catch_unwind(|| meta::read(path, size, mtime)).unwrap_or_else(|_| Photo {
        path: path.to_owned(),
        size,
        mtime,
        modified: meta::local_seconds(mtime),
        taken: None,
        w: 0,
        h: 0,
        orientation: 1,
        ..Default::default()
    })
}

/// Only the entries worth showing. The rest stay in the index so they are not re-read.
pub fn visible(photos: &[Photo]) -> Vec<Photo> {
    photos
        .iter()
        .filter(|p| p.readable() && p.w.max(p.h) >= MIN_SIDE)
        .cloned()
        .collect()
}
