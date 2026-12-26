use std::path::{Path, PathBuf};

use exif::{Field, In, Tag, Value, experimental::Writer};
use rustyphotos::{decode, meta};

fn jpeg(w: u32, h: u32, color: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    let data = color.repeat((w * h) as usize);
    image::codecs::jpeg::JpegEncoder::new(&mut out)
        .encode(&data, w, h, image::ExtendedColorType::Rgb8)
        .unwrap();
    out
}

fn temp(name: &str, body: &[u8]) -> PathBuf {
    let p = std::env::temp_dir().join(format!("rustyphotos-{}-{name}", std::process::id()));
    std::fs::write(&p, body).unwrap();
    p
}

#[test]
fn opens_iphone_photos() {
    let path = Path::new("tests/files/heic-rs-with-exif.heic");
    let p = meta::read(path, 1, 0);
    assert!(p.readable());
    assert_eq!(p.orientation, 1);
    let small = decode::load(path, 1, 640, 320).unwrap();
    assert!(small.h <= 320 && small.w <= 640 && small.w > 100);
    let ratio = (p.w as f32 / p.h as f32) / (small.w as f32 / small.h as f32);
    assert!((ratio - 1.0).abs() < 0.02);
}

#[test]
fn cut_iphone_photo_is_an_error_not_a_crash() {
    let all = std::fs::read("tests/files/heic-rs-with-exif.heic").unwrap();
    for n in [12, 200, all.len() / 2, all.len() - 100] {
        let path = temp(&format!("cut{n}.heic"), &all[..n]);
        let _ = meta::read(&path, 1, 0);
        let _ = decode::load(&path, 1, 640, 320);
        std::fs::remove_file(path).unwrap();
    }
}

/// The preview inside a photo has to be turned like the photo itself.
#[test]
fn finds_the_preview_inside_a_photo() {
    let small = jpeg(160, 120, [200, 30, 30]);
    let f = Field {
        tag: Tag::Orientation,
        ifd_num: In::PRIMARY,
        value: Value::Short(vec![6]),
    };
    let mut w = Writer::new();
    w.push_field(&f);
    w.set_jpeg(&small, In::THUMBNAIL);
    let mut tiff = std::io::Cursor::new(Vec::new());
    w.write(&mut tiff, false).unwrap();
    let body = [b"Exif\0\0".to_vec(), tiff.into_inner()].concat();
    let big = jpeg(1600, 1200, [30, 30, 200]);
    let size = (body.len() as u16 + 2).to_be_bytes();
    let file = [&big[..2], &[0xff, 0xe1], &size, &body, &big[2..]].concat();
    let path = temp("preview.jpg", &file);
    let p = meta::read(&path, 1, 0);
    let rough = decode::embedded(&path, p.orientation).unwrap();
    assert_eq!((p.w, p.h), (1200, 1600));
    assert_eq!((rough.w, rough.h), (120, 160));
    assert!(rough.data[0] > 150 && rough.data[2] < 90);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn reads_a_real_video() {
    let p = meta::read(Path::new("tests/files/clip.mp4"), 1, 0);
    assert!(p.is_video());
    assert_eq!((p.w, p.h), (640, 360));
    assert!(p.taken.is_some());
}
