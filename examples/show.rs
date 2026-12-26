//! cargo run --example show -- PHOTO OUT.png: what RustyPhotos reads from one file.
use rustyphotos::{decode, meta, video};
use std::{path::Path, time::Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let path = Path::new(&a[0]);
    let p = meta::read(path, 0, 0);
    let t = Instant::now();
    let img = if p.is_video() {
        video::still(path, 640, 640).ok_or("no picture".to_owned())
    } else {
        decode::load(path, p.orientation, 1200, 1200)
    };
    let ms = t.elapsed().as_millis();
    println!(
        "{}x{} orientation {} taken {:?}, {ms} ms",
        p.w,
        p.h,
        p.orientation,
        p.taken.map(|t| meta::format_date(t, "%F %T"))
    );
    let t = Instant::now();
    if let Some(i) = decode::embedded(path, p.orientation) {
        println!(
            "rough preview: {}x{}, {} ms",
            i.w,
            i.h,
            t.elapsed().as_millis()
        );
        let img = image::RgbaImage::from_raw(i.w, i.h, i.data).unwrap();
        img.save(format!("{}.rough.png", a[1])).unwrap();
    }
    match img {
        Ok(i) => image::RgbaImage::from_raw(i.w, i.h, i.data)
            .unwrap()
            .save(&a[1])
            .unwrap(),
        Err(e) => println!("cannot open: {e}"),
    }
}
