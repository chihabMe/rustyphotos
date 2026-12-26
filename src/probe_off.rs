//! Stands in for probe.rs in normal builds and does nothing.

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;

pub struct Probe {
    pub waiting: usize,
    pub blank_now: usize,
    pub open_from: Instant,
    pub import: Option<PathBuf>,
}

impl Probe {
    pub fn from_env() -> Probe {
        Probe {
            waiting: 0,
            blank_now: 0,
            open_from: Instant::now(),
            import: None,
        }
    }
    pub fn scanned(&self, _: usize, _: u128) {}
    pub fn opened(&mut self, _: usize) {}
    pub fn frame(&mut self, _: &egui::Context, _: Instant, _: f32, _: f32) -> Option<f32> {
        None
    }
    pub fn script(&mut self, _: &egui::Context, _: &mut egui::RawInput, _: impl Fn() -> String) {}
}
