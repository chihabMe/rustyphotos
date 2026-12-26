//! cargo run --example thumbs -- FOLDER: time making and loading thumbnails.
use rustyphotos::{decode, meta, scan, thumbs};
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    let root = PathBuf::from(std::env::args().nth(1).expect("folder"));
    let cache = std::env::temp_dir().join(format!("rustyphotos-bench-{}", std::process::id()));
    let files: Vec<_> = scan::walk(&[root], &AtomicBool::new(false))
        .into_iter()
        .take(40)
        .collect();
    let jobs: Vec<_> = files
        .iter()
        .map(|(p, s, m)| thumbs::Job::from(&meta::read(p, *s, *m)))
        .collect();
    let time = |f: &dyn Fn(&thumbs::Job)| {
        median(
            jobs.iter()
                .map(|j| {
                    let t = Instant::now();
                    f(j);
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect(),
        )
    };
    let ms = |s: &str, v: f64| println!("{s}: {v:.1} ms");
    ms(
        "decode small",
        time(&|j| {
            drop(decode::load(&j.path, j.orientation, thumbs::WIDTH, thumbs::HEIGHT).unwrap())
        }),
    );
    ms(
        "make and save",
        time(&|j| {
            let p = thumbs::get(&cache, j).unwrap().0;
            thumbs::save(&cache, j.key, &p);
        }),
    );
    ms(
        "load from cache",
        time(&|j| drop(thumbs::get(&cache, j).unwrap())),
    );
    ms(
        "decode for screen",
        time(&|j| drop(decode::load_about(&j.path, j.orientation, 1920, 1920).unwrap())),
    );
    let _ = std::fs::remove_dir_all(cache);
}
