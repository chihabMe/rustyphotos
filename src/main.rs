#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
#[cfg_attr(not(feature = "probe"), path = "probe_off.rs")]
mod probe;
mod theme;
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
            Some("--licenses") => {
                println!("{}", include_str!("../LICENSE"));
                println!(
                    "Inter font\n\n{}",
                    include_str!("../assets/Inter-LICENSE.txt")
                );
                println!(
                    "Lucide icons\n\n{}",
                    include_str!("../assets/icons-LICENSE.txt")
                );
                println!("{}", include_str!("../assets/THIRD-PARTY.txt"));
                println!(
                    "Rust packages\n\n{}",
                    include_str!("../assets/packages.txt")
                );
                return Ok(());
            }
            Some("--data") => {
                if let Some(d) = args.next() {
                    store = Store::at(&PathBuf::from(d));
                }
            }
            _ => target = Some(std::path::absolute(&a).unwrap_or_else(|_| PathBuf::from(a))),
        }
    }
    let start = |renderer| {
        let (store, target) = (store.clone(), target.clone());
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"));
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_app_id("rustyphotos")
                .with_title("RustyPhotos")
                .with_icon(icon.unwrap_or_default())
                .with_inner_size([1240.0, 800.0])
                .with_min_inner_size([560.0, 380.0]),
            renderer,
            ..Default::default()
        };
        let probe = probe::Probe::from_env();
        eframe::run_native(
            "RustyPhotos",
            options,
            Box::new(move |cc| Ok(Box::new(app::App::new(cc, store, target, probe)))),
        )
    };
    let result = start(eframe::Renderer::Glow);
    // Old computers, virtual machines and remote desktops often have no usable OpenGL.
    // Windows can always draw with Direct3D, if necessary without a graphics card.
    #[cfg(windows)]
    let result = result.or_else(|e| {
        eprintln!("OpenGL failed ({e}), trying Direct3D");
        start(eframe::Renderer::Wgpu)
    });
    result
}
