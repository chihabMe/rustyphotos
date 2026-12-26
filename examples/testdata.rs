//! cargo run --example testdata -- FOLDER COUNT: makes photos to test with.
use std::time::{Duration, SystemTime};

use exif::{Field, In, Tag, Value, experimental::Writer};
use image::{ExtendedColorType::Rgb8, RgbImage, codecs::jpeg::JpegEncoder, imageops};

fn picture(n: u32, w: u32, h: u32) -> RgbImage {
    let hue = |k: u32| 90 + (n * 47 + k * 85) % 150;
    RgbImage::from_fn(w, h, |x, y| {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        let hill = |k: f32| 0.35 + 0.14 * k + 0.09 * ((u * (5.0 + k) + n as f32 + k).sin());
        let sun = ((u - 0.7).powi(2) + (v - 0.22).powi(2)).sqrt() < 0.06;
        let layer = (0..4).filter(|k| v > hill(*k as f32)).count() as u32;
        if sun && layer == 0 {
            return image::Rgb([255, 240, 200]);
        }
        image::Rgb([0, 1, 2].map(|c| {
            let sky = hue(c) as f32 + 60.0 * v;
            (sky * (1.0 - 0.2 * layer as f32)).min(255.0) as u8
        }))
    })
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let count: u32 = a[1].parse().unwrap();
    let base: Vec<_> = (0..12)
        .map(|n| {
            let (w, h) = if n % 4 == 3 {
                (900, 1200)
            } else {
                (1600, 1200)
            };
            let img = picture(n, w, h);
            let mut jpg = Vec::new();
            JpegEncoder::new_with_quality(&mut jpg, 85)
                .encode(&img, w, h, Rgb8)
                .unwrap();
            let small = imageops::thumbnail(&img, 160, 160 * h / w);
            let mut preview = Vec::new();
            JpegEncoder::new(&mut preview)
                .encode(&small, small.width(), small.height(), Rgb8)
                .unwrap();
            (jpg, preview)
        })
        .collect();
    for i in 0..count {
        let (jpg, preview) = &base[(i * 7 % 12) as usize];
        let day = 24 * 3600;
        let time = SystemTime::now() - Duration::from_secs(u64::from(i) * 5 * day);
        let date: chrono::DateTime<chrono::Local> = time.into();
        let field = Field {
            tag: Tag::DateTimeOriginal,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![
                date.format("%Y:%m:%d %H:%M:%S").to_string().into_bytes(),
            ]),
        };
        let mut w = Writer::new();
        w.push_field(&field);
        w.set_jpeg(preview, In::THUMBNAIL);
        let mut tiff = std::io::Cursor::new(Vec::new());
        w.write(&mut tiff, false).unwrap();
        let body = [b"Exif\0\0".to_vec(), tiff.into_inner()].concat();
        let size = (body.len() as u16 + 2).to_be_bytes();
        let file = [&jpg[..2], &[0xff, 0xe1], &size, &body, &jpg[2..]].concat();
        let dir =
            std::path::Path::new(&a[0]).join(["Phone", "Camera", "Trips/Norway"][i as usize % 3]);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("IMG_{:04}.jpg", count - i)), file).unwrap();
    }
}
