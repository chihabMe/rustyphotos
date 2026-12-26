//! Makes and caches thumbnails on background threads.
//!
//! The window replaces the wish list every frame with what is on screen right now,
//! so photos that scrolled past are never worked on.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use crate::decode::{self, Pixels};
use crate::meta::Photo;
use crate::store::write_whole;
use crate::video;

pub const HEIGHT: u32 = 320;
pub const WIDTH: u32 = 640;

#[derive(Clone)]
pub struct Job {
    pub key: u128,
    pub path: PathBuf,
    pub orientation: u8,
}

impl From<&Photo> for Job {
    fn from(p: &Photo) -> Job {
        Job {
            key: p.key(),
            path: p.path.clone(),
            orientation: p.orientation,
        }
    }
}

pub struct Done {
    pub key: u128,
    /// None when the file cannot be opened.
    pub pixels: Option<Pixels>,
    /// The tiny preview from inside the photo. The good one follows.
    pub rough: bool,
}

#[derive(Default)]
struct Queue {
    wanted: VecDeque<Job>,
    /// Everything else, prepared when there is nothing on screen to do.
    idle: VecDeque<Job>,
    busy: HashSet<u128>,
    /// Photos whose rough preview was tried already.
    rough: HashSet<u128>,
    idle_running: usize,
    quit: bool,
}

pub struct Thumbs {
    q: Arc<(Mutex<Queue>, Condvar)>,
    pub done: Receiver<Done>,
}

fn file(dir: &Path, key: u128) -> PathBuf {
    let name = format!("{key:032x}");
    dir.join(&name[..2]).join(name + ".jpg")
}

/// Load from the cache, or make it. The second value says whether it still has to be saved.
pub fn get(dir: &Path, job: &Job) -> Option<(Pixels, bool)> {
    let cached = file(dir, job.key);
    if cached.is_file()
        && let Ok(p) = decode::load(&cached, 1, WIDTH, HEIGHT)
    {
        return Some((p, false));
    }
    let mut p = if video::is_video(&job.path) {
        video::still(&job.path, WIDTH, HEIGHT)?
    } else {
        decode::load(&job.path, job.orientation, WIDTH, HEIGHT).ok()?
    };
    flatten(&mut p);
    Some((p, true))
}

pub fn save(dir: &Path, key: u128, p: &Pixels) {
    let rgb: Vec<u8> = p
        .data
        .chunks_exact(4)
        .flat_map(|c| [c[0], c[1], c[2]])
        .collect();
    let mut jpg = Vec::with_capacity(32 * 1024);
    // A full disk only means the thumbnail is made again next time.
    if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 82)
        .encode(&rgb, p.w, p.h, image::ExtendedColorType::Rgb8)
        .is_ok()
    {
        let _ = write_whole(&file(dir, key), &jpg);
    }
}

/// Put transparent images on a neutral background, because JPEG has no transparency.
fn flatten(p: &mut Pixels) {
    const BG: u32 = 48;
    for c in p.data.chunks_exact_mut(4) {
        let a = u32::from(c[3]);
        if a < 255 {
            for v in &mut c[..3] {
                *v = ((u32::from(*v) * a + BG * (255 - a)) / 255) as u8;
            }
            c[3] = 255;
        }
    }
}

impl Thumbs {
    pub fn new(dir: PathBuf, threads: usize, wake: impl Fn() + Send + Clone + 'static) -> Thumbs {
        let q = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, done) = channel();
        for _ in 0..threads.max(1) {
            let (q, tx, dir, wake) = (q.clone(), tx.clone(), dir.clone(), wake.clone());
            std::thread::spawn(move || work(&q, &tx, &dir, &wake));
        }
        Thumbs { q, done }
    }

    /// Replace the wish list. First entry is made first.
    pub fn want(&self, jobs: Vec<Job>) {
        let mut q = self.q.0.lock().unwrap();
        q.wanted = jobs.into();
        if !q.wanted.is_empty() {
            self.q.1.notify_all();
        }
    }

    /// Prepare these when idle, so scrolling is instant later.
    pub fn prepare(&self, jobs: Vec<Job>) {
        self.q.0.lock().unwrap().idle = jobs.into();
        self.q.1.notify_all();
    }

    pub fn idle_left(&self) -> usize {
        self.q.0.lock().unwrap().idle.len()
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.q.0.lock().unwrap().quit = true;
        self.q.1.notify_all();
    }
}

#[derive(PartialEq)]
enum Work {
    Rough,
    Good,
    Idle,
}

fn work(q: &(Mutex<Queue>, Condvar), tx: &Sender<Done>, dir: &Path, wake: &impl Fn()) {
    loop {
        let (job, what) = {
            let mut g = q.0.lock().unwrap();
            loop {
                if g.quit {
                    return;
                }
                // Fill the whole screen with rough previews before making good ones.
                let next = g
                    .wanted
                    .iter()
                    .position(|j| !g.rough.contains(&j.key))
                    .unwrap_or(0);
                if let Some(j) = g.wanted.remove(next) {
                    if g.busy.insert(j.key) {
                        let first = g.rough.insert(j.key);
                        break (j, if first { Work::Rough } else { Work::Good });
                    }
                    continue;
                }
                // At most two threads on background work, to keep the computer responsive.
                if g.idle_running < 2
                    && let Some(j) = g.idle.pop_front()
                {
                    if g.busy.insert(j.key) {
                        g.idle_running += 1;
                        break (j, Work::Idle);
                    }
                    continue;
                }
                g = q.1.wait(g).unwrap();
            }
        };
        let idle = what == Work::Idle;
        if what == Work::Rough
            && !file(dir, job.key).is_file()
            && let Some(p) = decode::embedded(&job.path, job.orientation)
        {
            if tx
                .send(Done {
                    key: job.key,
                    pixels: Some(p),
                    rough: true,
                })
                .is_err()
            {
                return;
            }
            wake();
            let mut g = q.0.lock().unwrap();
            g.busy.remove(&job.key);
            // The window may have asked for it again in the meantime.
            if !g.wanted.iter().any(|j| j.key == job.key) {
                g.wanted.push_back(job);
            }
            continue;
        }
        let mut closed = false;
        if idle {
            if !file(dir, job.key).is_file()
                && let Some((p, _)) = get(dir, &job)
            {
                save(dir, job.key, &p);
            }
        } else {
            // Show it first, save it after. Sent before clearing `busy`, so the window
            // cannot ask for the same photo in between.
            let made = get(dir, &job);
            let keep = made.as_ref().filter(|m| m.1).map(|m| m.0.clone());
            closed = tx
                .send(Done {
                    key: job.key,
                    pixels: made.map(|m| m.0),
                    rough: false,
                })
                .is_err();
            wake();
            if let Some(p) = keep {
                save(dir, job.key, &p);
            }
        }
        {
            let mut g = q.0.lock().unwrap();
            g.busy.remove(&job.key);
            if idle {
                g.idle_running -= 1;
            }
        }
        if closed {
            return;
        }
    }
}
