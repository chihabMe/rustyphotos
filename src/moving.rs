//! Pictures that move: GIF, and animated WebP and PNG.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

use image::AnimationDecoder;
use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};

use crate::pixels::{Pixels, resized};

pub struct Frame {
    pub pixels: Pixels,
    pub time: Duration,
}

/// Decodes a few pictures ahead, over and over again. A picture that does not move
/// ends without sending anything.
pub struct Moving {
    frames: Receiver<Frame>,
}

fn open(path: &Path) -> Option<image::Frames<'static>> {
    let f = || Some(BufReader::new(File::open(path).ok()?));
    let kind = path.extension()?.to_string_lossy().to_lowercase();
    Some(match kind.as_str() {
        "gif" => GifDecoder::new(f()?).ok()?.into_frames(),
        "webp" => {
            let d = WebPDecoder::new(f()?).ok()?;
            if !d.has_animation() {
                return None;
            }
            d.into_frames()
        }
        "png" => {
            let d = PngDecoder::new(f()?).ok()?;
            if !d.is_apng().ok()? {
                return None;
            }
            d.apng().ok()?.into_frames()
        }
        _ => return None,
    })
}

pub fn may_move(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["gif", "webp", "png"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

impl Moving {
    /// Pictures are made smaller than `max`, if they are not already.
    pub fn open(path: &Path, max: u32, wake: impl Fn() + Send + 'static) -> Moving {
        let (tx, frames) = sync_channel(3);
        let path: PathBuf = path.to_owned();
        std::thread::spawn(move || {
            loop {
                let Some(all) = open(&path) else { return };
                let mut first = None;
                let mut n = 0;
                for f in all.map_while(Result::ok) {
                    let time = Duration::from(f.delay());
                    // Browsers do the same: 0 means "as usual" and not "as fast as possible".
                    let time = if time < Duration::from_millis(15) {
                        Duration::from_millis(100)
                    } else {
                        time
                    };
                    let b = f.into_buffer();
                    let (w, h) = b.dimensions();
                    let mut p = Pixels {
                        w,
                        h,
                        data: b.into_raw(),
                    };
                    let s = max as f32 / w.max(h) as f32;
                    if s < 1.0 {
                        let side = |v: u32| ((v as f32 * s) as u32).max(1);
                        let Some(small) = resized(&p, side(w), side(h)) else {
                            return;
                        };
                        p = small;
                    }
                    let f = Frame { pixels: p, time };
                    n += 1;
                    // The first is held back until there is a second one.
                    if n == 1 {
                        first = Some(f);
                        continue;
                    }
                    if let Some(f) = first.take()
                        && tx.send(f).is_err()
                    {
                        return;
                    }
                    if tx.send(f).is_err() {
                        return;
                    }
                    if n <= 3 {
                        wake();
                    }
                }
                if n < 2 {
                    return;
                }
            }
        });
        Moving { frames }
    }

    pub fn next(&self) -> Option<Frame> {
        self.frames.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_and_still_pictures() {
        let dir = std::env::temp_dir().join(format!("rp-gif-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, n: u8| {
            let path = dir.join(name);
            let mut e = image::codecs::gif::GifEncoder::new(File::create(&path).unwrap());
            for i in 0..n {
                let b = image::RgbaImage::from_pixel(40, 20, image::Rgba([i * 80, 0, 0, 255]));
                let delay = image::Delay::from_numer_denom_ms(50, 1);
                e.encode_frame(image::Frame::from_parts(b, 0, 0, delay))
                    .unwrap();
            }
            path
        };
        let m = Moving::open(&write("a.gif", 3), 20, || {});
        let all: Vec<Frame> = (0..7).map(|_| m.frames.recv().unwrap()).collect();
        assert_eq!((all[0].pixels.w, all[0].pixels.h), (20, 10));
        assert_eq!(all[0].time, Duration::from_millis(50));
        assert!(all[1].pixels.data[0] > all[0].pixels.data[0]);
        assert_eq!(all[6].pixels.data, all[0].pixels.data, "starts again");
        assert!(
            Moving::open(&write("b.gif", 1), 20, || {})
                .frames
                .recv()
                .is_err()
        );
        drop((m, all));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
