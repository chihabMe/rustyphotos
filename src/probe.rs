//! Measurements for development. Does nothing unless RUSTYPHOTOS_PROBE is set.
//!
//! RUSTYPHOTOS_PROBE=log      print start-up times
//! RUSTYPHOTOS_PROBE=scroll   also scroll for ten seconds, print frame times and quit

use std::time::{Duration, Instant};

use eframe::egui;

pub struct Probe {
    on: bool,
    scroll: bool,
    start: Instant,
    pub waiting: usize,
    first: bool,
    full: bool,
    pub open_from: Instant,
    opened: Option<usize>,
    scroll_from: Option<Instant>,
    last: Instant,
    gaps: Vec<f32>,
    work: Vec<f32>,
    blank: usize,
}

impl Probe {
    pub fn from_env() -> Probe {
        let v = std::env::var("RUSTYPHOTOS_PROBE").unwrap_or_default();
        Probe {
            on: !v.is_empty(),
            scroll: v == "scroll",
            start: Instant::now(),
            waiting: usize::MAX,
            first: false,
            full: false,
            open_from: Instant::now(),
            opened: None,
            scroll_from: None,
            last: Instant::now(),
            gaps: Vec::new(),
            work: Vec::new(),
            blank: 0,
        }
    }

    pub fn scanned(&self, n: usize, ms: u128) {
        if self.on {
            println!("scan: {n} photos in {ms} ms");
        }
    }

    /// The sharp version of photo `pos` is on screen.
    pub fn opened(&mut self, pos: usize) {
        if self.on && self.opened != Some(pos) {
            self.opened = Some(pos);
            println!(
                "photo {pos} sharp after {} ms",
                self.open_from.elapsed().as_millis()
            );
        }
    }

    /// Returns where to scroll next while measuring.
    pub fn frame(
        &mut self,
        ctx: &egui::Context,
        began: Instant,
        offset: f32,
        max: f32,
    ) -> Option<f32> {
        if !self.on {
            return None;
        }
        if !self.first {
            self.first = true;
            println!("window drawn after {} ms", self.start.elapsed().as_millis());
        }
        if !self.full && self.waiting == 0 {
            self.full = true;
            println!(
                "all visible photos after {} ms",
                self.start.elapsed().as_millis()
            );
        }
        if !self.scroll || !self.full {
            return None;
        }
        let now = Instant::now();
        let from = *self.scroll_from.get_or_insert(now);
        if now > from + Duration::from_millis(200) {
            self.gaps
                .push(began.duration_since(self.last).as_secs_f32() * 1000.0);
            self.work.push(began.elapsed().as_secs_f32() * 1000.0);
            self.blank += usize::from(self.waiting > 0);
        }
        let dt = began.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = began;
        if now > from + Duration::from_secs(10) || offset >= max - 1.0 && self.gaps.len() > 60 {
            let n = self.gaps.len();
            let q = |v: &mut Vec<f32>, p: f32| {
                v.sort_by(f32::total_cmp);
                v[((v.len() - 1) as f32 * p) as usize]
            };
            println!(
                "scroll: {n} frames, between frames p50 {:.1} p95 {:.1} p99 {:.1} ms, our work p50 {:.2} p99 {:.2} ms, {} frames had a photo still loading",
                q(&mut self.gaps, 0.5),
                q(&mut self.gaps, 0.95),
                q(&mut self.gaps, 0.99),
                q(&mut self.work, 0.5),
                q(&mut self.work, 0.99),
                self.blank
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            self.scroll = false;
            return None;
        }
        ctx.request_repaint();
        // About three screens per second: fast, but a person could do it.
        Some(offset + 2500.0 * dt)
    }
}
