//! Copies new photos and videos from a memory card or phone folder into the library,
//! sorted by month. It never changes the card and never replaces a file.

use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::meta::{self, SortBy};
use crate::scan;

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub copied: usize,
    /// Were in the library already.
    pub known: usize,
    pub failed: Vec<(PathBuf, String)>,
    pub stopped: bool,
}

/// Raw photos cannot be shown yet, but leaving them behind on the card would be worse.
const ALSO: &[&str] = &[
    "dng", "cr2", "cr3", "nef", "arw", "raf", "orf", "rw2", "pef", "srw", "avif",
];

fn wanted(path: &Path) -> bool {
    meta::is_media(path)
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ALSO.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Copy everything new below `from` into `into/2026/2026-12/`.
pub fn import(
    from: &Path,
    into: &Path,
    stop: &AtomicBool,
    progress: impl Fn(usize, usize),
) -> io::Result<Report> {
    let (a, b) = (fs::canonicalize(from)?, fs::canonicalize(into)?);
    if a.starts_with(&b) || b.starts_with(&a) {
        return Err(io::Error::other("these photos are already in your library"));
    }
    let files = scan::walk_for(&[from.to_owned()], stop, wanted);
    let mut out = Report::default();
    for (i, (path, size, mtime)) in files.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            out.stopped = true;
            break;
        }
        progress(i, files.len());
        let date = scan::read_safely(path, *size, *mtime).date(SortBy::Taken);
        let (y, m) = meta::year_month(date);
        let dir = into.join(format!("{y:04}")).join(format!("{y:04}-{m:02}"));
        match copy_new(path, &dir) {
            Ok(true) => out.copied += 1,
            Ok(false) => out.known += 1,
            Err(e) => out.failed.push((path.clone(), e.to_string())),
        }
    }
    Ok(out)
}

/// True when copied, false when the same photo is there already.
fn copy_new(from: &Path, dir: &Path) -> io::Result<bool> {
    fs::create_dir_all(dir)?;
    let stem = from.file_stem().unwrap_or_default().to_string_lossy();
    let ext = from.extension().unwrap_or_default().to_string_lossy();
    for n in 1..10_000 {
        // Cameras start again at IMG_0001, so different photos often share a name.
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        let to = dir.join(name);
        if to.exists() {
            if same(from, &to)? {
                return Ok(false);
            }
            continue;
        }
        // A copy that is cut off must never look like a finished photo.
        let part = dir.join(format!(".{stem}.{ext}.part"));
        let done = copy_all(from, &part).and_then(|()| {
            if to.exists() {
                return Err(io::Error::other("another program just wrote this file"));
            }
            fs::rename(&part, &to)
        });
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        return done.map(|()| true);
    }
    Err(io::Error::other("too many files with the same name"))
}

fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let mut src = File::open(from)?;
    let info = src.metadata()?;
    let mut dst = File::create(to)?;
    if io::copy(&mut src, &mut dst)? != info.len() {
        return Err(io::Error::other("the copy is not complete"));
    }
    if let Ok(t) = info.modified() {
        dst.set_modified(t)?;
    }
    // The card may be pulled out and wiped right after this.
    dst.sync_all()
}

fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (a, b) = (File::open(a)?, File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (BufReader::new(a), BufReader::new(b));
    let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn put(path: &Path, body: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
        let t = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn copies_once_and_never_overwrites() {
        let root = std::env::temp_dir().join(format!("rustyphotos-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (card, lib) = (root.join("card"), root.join("lib"));
        put(&card.join("DCIM/100/IMG_1.JPG"), b"one");
        put(&card.join("DCIM/101/IMG_1.JPG"), b"two");
        put(&card.join("DCIM/101/CLIP.MP4"), b"video");
        put(&card.join("DCIM/101/RAW.CR3"), b"raw");
        put(&card.join("notes.txt"), b"no");
        fs::create_dir_all(&lib).unwrap();
        let go = AtomicBool::new(false);

        let r = import(&card, &lib, &go, |_, _| {}).unwrap();
        assert_eq!((r.copied, r.known, r.failed.len()), (4, 0, 0));
        let month = lib.join("2023/2023-11");
        let mut names: Vec<_> = fs::read_dir(&month)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["CLIP.MP4", "IMG_1 (2).JPG", "IMG_1.JPG", "RAW.CR3"]);
        let t = fs::metadata(month.join("IMG_1.JPG"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(
            t.duration_since(UNIX_EPOCH).unwrap().as_secs(),
            1_700_000_000
        );

        // The second time there is nothing new, and the card is untouched.
        let r = import(&card, &lib, &go, |_, _| {}).unwrap();
        assert_eq!((r.copied, r.known), (0, 4));
        assert_eq!(fs::read(card.join("DCIM/100/IMG_1.JPG")).unwrap(), b"one");

        assert!(import(&lib.join("2023"), &lib, &go, |_, _| {}).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
