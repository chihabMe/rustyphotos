//! cargo run --example sheet -- PHOTO OUT: every look, light and tool on one photo, with times.
use rustyphotos_engine::{
    edit::*,
    filters, heal,
    mask::Mask,
    pixels::{Pixels, resized},
    places,
};
use std::{sync::Arc, time::Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let img = image::open(&a[0]).unwrap().into_rgba8();
    let img = Arc::new(Pixels {
        w: img.width(),
        h: img.height(),
        data: img.into_raw(),
    });
    println!("{img:?}");
    let k = 1500.0 / img.w.max(img.h) as f32;
    let small = resized(&img, (img.w as f32 * k) as u32, (img.h as f32 * k) as u32).unwrap();
    let small = Arc::new(small);
    let mut w = Work::new(small.clone());
    let mut cells: Vec<Pixels> = Vec::new();
    let mut time = |name: &str, e: &Edit, w: &mut Work| {
        w.render(e, 1500.0);
        let mut e = e.clone();
        e.tone.exposure += 0.001;
        let t = Instant::now();
        let p = w.render(&e, 1500.0);
        println!("{name:12} {:.1} ms", t.elapsed().as_secs_f32() * 1000.0);
        cells.push(resized(&p, 360, 360 * p.h / p.w).unwrap());
    };
    for (i, n) in filters::names().enumerate() {
        time(
            n,
            &Edit {
                filter: i,
                ..Default::default()
            },
            &mut w,
        );
    }
    for (n, ambient, list) in LIGHTS {
        let lights = Lights {
            list: list.to_vec(),
            ambient: *ambient,
        };
        time(
            n,
            &Edit {
                lights,
                ..Default::default()
            },
            &mut w,
        );
    }
    time(
        "auto",
        &Edit {
            auto: 1.0,
            ..Default::default()
        },
        &mut w,
    );
    type Set = fn(&mut Tone);
    let sets: [(&str, Set); 9] = [
        ("shadows+", |t| t.shadows = 1.0),
        ("highlights-", |t| t.highlights = -1.0),
        ("clarity+", |t| t.clarity = 1.0),
        ("clarity-", |t| t.clarity = -1.0),
        ("sharp+", |t| t.sharpness = 1.0),
        ("saturation+", |t| t.saturation = 1.0),
        ("exposure+", |t| t.exposure = 0.7),
        ("contrast+", |t| t.contrast = 1.0),
        ("vignette", |t| t.vignette = 1.0),
    ];
    for (n, f) in sets {
        let mut e = Edit::default();
        f(&mut e.tone);
        time(n, &e, &mut w);
    }
    let mut e = Edit::default();
    e.frame.angle = 8.0;
    time("straighten", &e, &mut w);
    let mut m = Mask::new(300, 300 * img.h / img.w, 0.0);
    let q: Vec<f32> = a
        .get(2)
        .map_or("0.5,0.5,0.5,0.5,0.05", |s| s)
        .split(',')
        .map(|v| v.parse().unwrap())
        .collect();
    brush(
        &mut m,
        (q[0], q[1]),
        (q[2], q[3]),
        q[4],
        img.h as f32 / img.w as f32,
        true,
    );
    let t = Instant::now();
    let fixed = heal::remove(&img, &m).unwrap();
    println!(
        "remove {}x{} in {} ms",
        fixed.pixels.w,
        fixed.pixels.h,
        t.elapsed().as_millis()
    );
    let mut whole = (*img).clone();
    fixed.put(&mut whole);
    save(
        resized(&whole, 1200, 1200 * img.h / img.w).unwrap(),
        &format!("{}-removed.jpg", a[1]),
    );
    let t = Instant::now();
    let mut big = Work::new(img.clone());
    let mut e = Edit {
        auto: 1.0,
        filter: 4,
        ..Default::default()
    };
    e.tone.shadows = 0.4;
    e.tone.sharpness = 0.3;
    big.render(&e, f32::MAX);
    println!("full size in {} ms", t.elapsed().as_millis());
    let (cw, ch) = (cells[0].w, cells[0].h);
    let mut sheet = image::RgbaImage::new(cw * 6, ch * cells.len().div_ceil(6) as u32);
    for (i, c) in cells.into_iter().enumerate() {
        let i = i as u32;
        let c = image::RgbaImage::from_raw(c.w, c.h, c.data).unwrap();
        image::imageops::replace(&mut sheet, &c, (i % 6 * cw).into(), (i / 6 * ch).into());
    }
    image::DynamicImage::from(sheet)
        .into_rgb8()
        .save(format!("{}-sheet.jpg", a[1]))
        .unwrap();
    let t = Instant::now();
    let m = places::map(36.75, 3.05, 14.0, 540, 300).unwrap();
    println!(
        "map in {} ms, {:?} {:?}",
        t.elapsed().as_millis(),
        m.names,
        places::name(36.75, 3.05)
    );
    save(m.pixels, &format!("{}-map.jpg", a[1]));
}

fn save(p: Pixels, name: &str) {
    let i = image::RgbaImage::from_raw(p.w, p.h, p.data).unwrap();
    image::DynamicImage::from(i).into_rgb8().save(name).unwrap();
}
