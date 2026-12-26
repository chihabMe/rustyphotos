//! cargo run --example smart -- PHOTO OUT: what the small networks see in one photo.
use rustyphotos_engine::pixels::{Pixels, resized};
use rustyphotos_smart as smart;
use std::{path::Path, sync::atomic::AtomicBool, time::Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let path = Path::new(&a[0]);
    let img = image::open(path)
        .unwrap()
        .thumbnail(1600, 1600)
        .into_rgba8();
    let img = Pixels {
        w: img.width(),
        h: img.height(),
        data: img.into_raw(),
    };
    for _ in 0..2 {
        let t = Instant::now();
        let f = smart::faces(&img).unwrap();
        println!("{} faces in {} ms", f.len(), t.elapsed().as_millis());
        for g in &f {
            let like: Vec<_> = f
                .iter()
                .map(|o| (smart::alike(&g.who, &o.who) * 100.0) as i32)
                .collect();
            println!("  {:.2} {:.2} {:.2} {:.2} {like:?}", g.x, g.y, g.w, g.h);
        }
    }
    let t = Instant::now();
    let m = smart::subject(&img).unwrap();
    println!("subject in {} ms", t.elapsed().as_millis());
    let save = |p: Pixels, name: &str| {
        let i = image::RgbaImage::from_raw(p.w, p.h, p.data).unwrap();
        i.save(format!("{}-{name}.png", a[1])).unwrap();
    };
    let mut cut = img.clone();
    for (i, c) in cut.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % img.w, i as u32 / img.w);
        let v = m.at(
            (x as f32 + 0.5) / img.w as f32,
            (y as f32 + 0.5) / img.h as f32,
        );
        for (k, back) in [40.0, 160.0, 80.0].into_iter().enumerate() {
            c[k] = (f32::from(c[k]) * v + back * (1.0 - v)) as u8;
        }
    }
    save(cut, "subject");
    let small = resized(&img, img.w / 4, img.h / 4).unwrap();
    let t = Instant::now();
    let big = smart::enlarge(&small, 4.0, &AtomicBool::new(false), |_| {})
        .unwrap()
        .unwrap();
    println!(
        "{}x{} to {}x{} in {} ms",
        small.w,
        small.h,
        big.w,
        big.h,
        t.elapsed().as_millis()
    );
    save(resized(&small, big.w, big.h).unwrap(), "plain");
    save(big, "enlarged");
}
