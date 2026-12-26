//! Making videos: a slideshow from photos, and a shorter version of a video.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::decode;
use crate::meta::Photo;
use crate::pixels::{Pixels, resized};
use rustyphotos_engine::edit::blur;

const W: u32 = 1920;
const H: u32 = 1080;
/// Seconds every photo is visible, and seconds of the soft change to the next one.
const SHOW: f32 = 3.2;
const FADE: f32 = 0.7;
#[cfg(not(windows))]
const FPS: u32 = 30;

/// A photo in the middle of a wide picture, with its own soft colours around it.
fn page(p: &Photo) -> Option<Pixels> {
    let photo = decode::load(&p.path, p.orientation, W, H).ok()?;
    let mut page = blur(&resized(&photo, W / 8, H / 8)?, 9.0);
    page.data.chunks_exact_mut(4).for_each(|c| {
        c.iter_mut()
            .take(3)
            .for_each(|v| *v = (u32::from(*v) * 45 / 100) as u8);
        c[3] = 255;
    });
    let mut page = resized(&page, W, H)?;
    let (x, y) = ((W - photo.w) / 2, (H - photo.h) / 2);
    let line = photo.w as usize * 4;
    for (i, row) in photo.data.chunks_exact(line).enumerate() {
        let at = ((y as usize + i) * W as usize + x as usize) * 4;
        for (o, c) in page.data[at..at + line]
            .chunks_exact_mut(4)
            .zip(row.chunks_exact(4))
        {
            let a = u32::from(c[3]);
            for k in 0..3 {
                o[k] = ((u32::from(c[k]) * a + u32::from(o[k]) * (255 - a)) / 255) as u8;
            }
        }
    }
    Some(page)
}

/// A video from photos. `progress` gets values from 0 to 1. False if it was stopped.
pub fn slideshow(
    photos: &[Photo],
    to: &Path,
    stop: &AtomicBool,
    progress: impl Fn(f32) + Send + Sync + 'static,
) -> Result<bool, String> {
    let r = imp::slideshow(photos, to, stop, progress);
    if !matches!(r, Ok(true)) {
        let _ = std::fs::remove_file(to);
    }
    r
}

/// Keeps what is between two moments, in seconds. The original stays as it is.
pub fn trim(path: &Path, from: f64, until: f64, length: f64) -> Result<PathBuf, String> {
    let to = crate::saving::free_name(path, "short", "mp4");
    imp::trim(path, from, until, length, &to).inspect_err(|_| {
        let _ = std::fs::remove_file(&to);
    })?;
    if let Ok(t) = std::fs::metadata(path).and_then(|m| m.modified()) {
        let _ = std::fs::File::options()
            .write(true)
            .open(&to)
            .and_then(|f| f.set_modified(t));
    }
    Ok(to)
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub fn slideshow(
        photos: &[Photo],
        to: &Path,
        stop: &AtomicBool,
        progress: impl Fn(f32),
    ) -> Result<bool, String> {
        let mut child = Command::new("ffmpeg")
            .args([
                "-v", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "rgba",
            ])
            .args(["-s", &format!("{W}x{H}"), "-r", &FPS.to_string(), "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"])
            .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
            .arg(to)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "ffmpeg is needed to make videos".to_owned())?;
        let mut input = child.stdin.take().ok_or("ffmpeg does not listen")?;
        let mut last: Option<Pixels> = None;
        let mut go = || -> std::io::Result<bool> {
            for (i, p) in photos.iter().enumerate() {
                let Some(page) = page(p) else { continue };
                let fade = (FADE * FPS as f32) as u32;
                for f in 0..(SHOW * FPS as f32) as u32 {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                    match &last {
                        Some(l) if f < fade => {
                            let t = (f + 1) * 256 / (fade + 1);
                            let mix: Vec<u8> = l
                                .data
                                .iter()
                                .zip(&page.data)
                                .map(|(a, b)| {
                                    ((u32::from(*a) * (256 - t) + u32::from(*b) * t) >> 8) as u8
                                })
                                .collect();
                            input.write_all(&mix)?;
                        }
                        _ => input.write_all(&page.data)?,
                    }
                }
                last = Some(page);
                progress((i + 1) as f32 / photos.len() as f32);
            }
            Ok(true)
        };
        let done = go();
        drop(input);
        if matches!(done, Ok(false)) {
            let _ = child.kill();
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        match done {
            Ok(true) if out.status.success() && last.is_some() => Ok(true),
            Ok(false) => Ok(false),
            _ => Err(String::from_utf8_lossy(&out.stderr)
                .lines()
                .next()
                .unwrap_or("no photos")
                .into()),
        }
    }

    pub fn trim(path: &Path, from: f64, until: f64, _: f64, to: &Path) -> Result<(), String> {
        let out = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-ss",
                &format!("{from:.3}"),
                "-i",
            ])
            .arg(path)
            .args(["-t", &format!("{:.3}", until - from), "-map_metadata", "0"])
            .args([
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-c:a", "aac",
            ])
            .args(["-movflags", "+faststart"])
            .arg(to)
            .output()
            .map_err(|_| "ffmpeg is needed to shorten videos".to_owned())?;
        if out.status.success() {
            Ok(())
        } else {
            let e = String::from_utf8_lossy(&out.stderr);
            Err(e.lines().next().unwrap_or("it did not work").to_owned())
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::time::Duration;
    use windows::Media::Editing::{MediaClip, MediaComposition};
    use windows::Media::Transcoding::TranscodeFailureReason;
    use windows::Storage::{CreationCollisionOption, StorageFile, StorageFolder};
    use windows::core::HSTRING;

    fn span(seconds: f64) -> windows::Foundation::TimeSpan {
        windows::Foundation::TimeSpan {
            duration: (seconds.max(0.0) * 1e7) as i64,
        }
    }

    fn file(path: &Path) -> windows::core::Result<StorageFile> {
        StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()
    }

    fn render(c: &MediaComposition, to: &Path, stop: &AtomicBool) -> Result<bool, String> {
        let go = || -> windows::core::Result<_> {
            let dir = to.parent().unwrap_or(Path::new(""));
            let dir =
                StorageFolder::GetFolderFromPathAsync(&HSTRING::from(dir.as_os_str()))?.join()?;
            let name = HSTRING::from(to.file_name().unwrap_or_default());
            let file = dir
                .CreateFileAsync(&name, CreationCollisionOption::ReplaceExisting)?
                .join()?;
            c.RenderToFileAsync(&file)
        };
        let work = go().map_err(|e| e.message())?;
        loop {
            match work.Status() {
                Ok(windows::Foundation::AsyncStatus::Started) => {}
                _ => break,
            }
            if stop.load(Ordering::Relaxed) {
                let _ = work.Cancel();
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        match work.GetResults() {
            Ok(TranscodeFailureReason::None) => Ok(true),
            Ok(r) => Err(format!("Windows could not write the video ({})", r.0)),
            Err(e) => Err(e.message()),
        }
    }

    pub fn slideshow(
        photos: &[Photo],
        to: &Path,
        stop: &AtomicBool,
        progress: impl Fn(f32),
    ) -> Result<bool, String> {
        let dir = std::env::temp_dir().join(format!("rustyphotos-movie-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let go = || -> Result<bool, String> {
            let c = MediaComposition::new().map_err(|e| e.message())?;
            let clips = c.Clips().map_err(|e| e.message())?;
            let mut last: Option<Pixels> = None;
            let mut n = 0;
            // Windows joins still pictures without a soft change, so the steps between
            // two photos are pictures of their own.
            let mut add = |p: &Pixels, seconds: f32| -> Result<(), String> {
                let name = dir.join(format!("{n}.jpg"));
                n += 1;
                let b = crate::saving::encode(p, crate::saving::Format::Jpeg, None)?;
                std::fs::write(&name, b).map_err(|e| e.to_string())?;
                let clip = file(&name)
                    .and_then(|f| {
                        let t = span(f64::from(seconds));
                        MediaClip::CreateFromImageFileAsync(&f, t)?.join()
                    })
                    .map_err(|e| e.message())?;
                clips.Append(&clip).map_err(|e| e.message())
            };
            for (i, p) in photos.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                let Some(page) = page(p) else { continue };
                if let Some(l) = &last {
                    const STEPS: u32 = 8;
                    for s in 1..=STEPS {
                        let t = s * 256 / (STEPS + 1);
                        let mut mix = page.clone();
                        for (a, b) in mix.data.iter_mut().zip(&l.data) {
                            *a = ((u32::from(*b) * (256 - t) + u32::from(*a) * t) >> 8) as u8;
                        }
                        add(&mix, FADE / STEPS as f32)?;
                    }
                }
                add(&page, SHOW - FADE)?;
                last = Some(page);
                progress((i + 1) as f32 / photos.len() as f32 * 0.6);
            }
            if last.is_none() {
                return Err("there are no photos to show".into());
            }
            let r = render(&c, to, stop);
            progress(1.0);
            r
        };
        let r = go();
        let _ = std::fs::remove_dir_all(&dir);
        r
    }

    pub fn trim(path: &Path, from: f64, until: f64, length: f64, to: &Path) -> Result<(), String> {
        let make = || -> windows::core::Result<MediaComposition> {
            let clip = MediaClip::CreateFromFileAsync(&file(path)?)?.join()?;
            clip.SetTrimTimeFromStart(span(from))?;
            clip.SetTrimTimeFromEnd(span(length - until))?;
            let c = MediaComposition::new()?;
            c.Clips()?.Append(&clip)?;
            Ok(c)
        };
        let c = make().map_err(|e| e.message())?;
        render(&c, to, &AtomicBool::new(false)).map(|_| ())
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    use std::process::Command;

    fn seconds(path: &Path) -> f64 {
        let out = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(path)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    #[test]
    fn makes_and_shortens_a_video() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("rp-movie-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photos: Vec<Photo> = [[200, 30, 30], [30, 30, 200]]
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let path = dir.join(format!("{i}.png"));
                image::RgbImage::from_pixel(60, 40, image::Rgb(*c))
                    .save(&path)
                    .unwrap();
                Photo {
                    path,
                    w: 60,
                    h: 40,
                    orientation: 1,
                    ..Photo::default()
                }
            })
            .collect();
        let to = dir.join("all.mp4");
        let go = AtomicBool::new(false);
        assert_eq!(slideshow(&photos, &to, &go, |_| {}), Ok(true));
        assert!((seconds(&to) - 6.4).abs() < 0.2, "{}", seconds(&to));
        let short = trim(&to, 1.0, 3.0, 6.4).unwrap();
        assert!((seconds(&short) - 2.0).abs() < 0.3, "{}", seconds(&short));
        // Stopping leaves nothing behind.
        let to = dir.join("stopped.mp4");
        let stop = AtomicBool::new(true);
        assert_eq!(slideshow(&photos, &to, &stop, |_| {}), Ok(false));
        assert!(!to.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
