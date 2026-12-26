//! Measurements and scripted input for development. Not part of normal builds:
//! cargo run --features probe
//!
//! RUSTYPHOTOS_PROBE=log      print start-up times
//! RUSTYPHOTOS_PROBE=scroll   also scroll for ten seconds, print frame times and quit
//! RUSTYPHOTOS_SCRIPT=FILE    act out a file with one command per line, positions in percent:
//!   wait MS | move X Y | click X Y | double X Y | drag X Y X2 Y2 | wheel N | key NAME [shift|ctrl]
//!   right X Y | ctrlclick X Y | shiftclick X Y | type TEXT | copy | import FOLDER | state NAME | shot FILE.png | quit

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, Pos2, vec2};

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
    pub blank_now: usize,
    pub import: Option<PathBuf>,
    steps: VecDeque<Step>,
    until: Instant,
    mouse: Pos2,
}

enum Step {
    Wait(u64),
    Move(f32, f32),
    Button(egui::PointerButton, bool, Modifiers),
    Event(Event),
    Wheel(f32),
    Key(Key, bool, Modifiers),
    Import(PathBuf),
    State(String),
    Shot(PathBuf),
    Quit,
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
            blank_now: 0,
            import: None,
            steps: std::env::var_os("RUSTYPHOTOS_SCRIPT")
                .map(read_script)
                .unwrap_or_default(),
            until: Instant::now(),
            mouse: Pos2::ZERO,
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
            self.blank += usize::from(self.blank_now > 0);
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

    /// Feed the next step of the script into this frame.
    pub fn script(
        &mut self,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
        state: impl Fn() -> String,
    ) {
        if self.steps.is_empty() {
            return;
        }
        ctx.request_repaint();
        if Instant::now() < self.until {
            return;
        }
        let modifiers = Modifiers::NONE;
        let events = &mut input.events;
        match self.steps.pop_front().unwrap() {
            Step::Wait(ms) => self.until = Instant::now() + Duration::from_millis(ms),
            Step::Move(x, y) => {
                let r = ctx.content_rect();
                self.mouse = r.min + vec2(x, y) * r.size() / 100.0;
                events.push(Event::PointerMoved(self.mouse));
            }
            Step::Button(button, pressed, modifiers) => {
                events.push(Event::ModifiersChanged(modifiers));
                events.push(Event::PointerButton {
                    pos: self.mouse,
                    button,
                    pressed,
                    modifiers,
                });
            }
            Step::Event(e) => events.push(e),
            Step::Wheel(n) => events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, n),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers,
            }),
            Step::Key(key, pressed, modifiers) => {
                events.push(Event::ModifiersChanged(modifiers));
                events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                });
            }
            Step::Import(dir) => self.import = Some(dir),
            Step::State(name) => println!("{name}: {} blank={}", state(), self.blank_now),
            Step::Shot(path) => ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution().map(|v| v as u32);
                let data = img.pixels().iter().flat_map(|c| c.to_array()).collect();
                let img = image::RgbaImage::from_raw(w, h, data).unwrap();
                println!("saved {}: {:?}", path.display(), img.save(&path));
            }),
            Step::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }
}

const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

fn read_script(file: std::ffi::OsString) -> VecDeque<Step> {
    let text = std::fs::read_to_string(file).expect("script");
    let mut out = VecDeque::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
        let n: Vec<f32> = rest.split(' ').filter_map(|v| v.parse().ok()).collect();
        let click = |out: &mut VecDeque<Step>| {
            let (b, m) = (egui::PointerButton::Primary, Modifiers::NONE);
            out.extend([Step::Button(b, true, m), Step::Button(b, false, m)]);
        };
        match what {
            "wait" => out.push_back(Step::Wait(n[0] as u64)),
            "move" => out.push_back(Step::Move(n[0], n[1])),
            "click" | "double" => {
                out.push_back(Step::Move(n[0], n[1]));
                click(&mut out);
                if what == "double" {
                    click(&mut out);
                }
            }
            "right" | "ctrlclick" | "shiftclick" => {
                let (b, m) = match what {
                    "right" => (egui::PointerButton::Secondary, Modifiers::NONE),
                    "ctrlclick" => (egui::PointerButton::Primary, CTRL),
                    _ => (egui::PointerButton::Primary, Modifiers::SHIFT),
                };
                out.push_back(Step::Move(n[0], n[1]));
                out.extend([Step::Button(b, true, m), Step::Button(b, false, m)]);
            }
            "type" => out.push_back(Step::Event(Event::Text(rest.into()))),
            "copy" => out.push_back(Step::Event(Event::Copy)),
            "drag" => {
                let (b, m) = (egui::PointerButton::Primary, Modifiers::NONE);
                out.extend([Step::Move(n[0], n[1]), Step::Button(b, true, m)]);
                for i in 1..=10 {
                    let t = i as f32 / 10.0;
                    let at = |a: f32, b: f32| a + (b - a) * t;
                    out.push_back(Step::Move(at(n[0], n[2]), at(n[1], n[3])));
                }
                out.push_back(Step::Button(b, false, m));
            }
            "wheel" => out.push_back(Step::Wheel(n[0])),
            "key" => {
                let (name, with) = rest.split_once(' ').unwrap_or((rest, ""));
                let key = Key::from_name(name).unwrap_or_else(|| panic!("unknown key {name}"));
                let m = match with {
                    "shift" => Modifiers::SHIFT,
                    "ctrl" => CTRL,
                    _ => Modifiers::NONE,
                };
                out.extend([Step::Key(key, true, m), Step::Key(key, false, m)]);
            }
            "import" => out.push_back(Step::Import(rest.into())),
            "state" => out.push_back(Step::State(rest.into())),
            "shot" => out.push_back(Step::Shot(rest.into())),
            "quit" => out.push_back(Step::Quit),
            _ => panic!("unknown command {what}"),
        }
        out.push_back(Step::Wait(60));
    }
    out
}
