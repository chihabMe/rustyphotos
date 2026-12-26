#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod probe;
mod viewer;

use std::path::PathBuf;

use eframe::egui;
use rustyphotos::store::Store;

const HELP: &str = "\
RustyPhotos: all your photos, by date.

  rustyphotos                 open your library
  rustyphotos FOLDER          show one folder, without adding it
  rustyphotos PHOTO           open a photo and its folder
  rustyphotos --data FOLDER   keep settings and previews in FOLDER (portable)";

fn main() -> eframe::Result {
    let probe = probe::Probe::from_env();
    let mut store = Store::system();
    let mut target = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("-V" | "--version") => {
                println!("rustyphotos {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--data") => {
                if let Some(d) = args.next() {
                    store = Store::at(&PathBuf::from(d));
                }
            }
            _ => target = std::fs::canonicalize(&a).ok().or(Some(PathBuf::from(a))),
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("rustyphotos")
            .with_title("RustyPhotos")
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([560.0, 380.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustyPhotos",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, store, target, probe)))),
    )
}
