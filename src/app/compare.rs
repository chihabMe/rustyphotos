//! Two to four photos next to each other. Zooming and moving happens in all at once.

use super::*;

const NIGHT: Look = Look::DARK;

pub(super) struct Compare {
    photos: Vec<Photo>,
    /// Written under the photos instead of their names.
    labels: Vec<String>,
    zoom: f32,
    pan: Vec2,
    since: Instant,
}

impl Compare {
    /// Deleted ones are gone from here as well.
    pub(super) fn forget(&mut self, gone: &[PathBuf]) {
        self.photos.retain(|p| !gone.contains(&p.path));
    }
}

impl App {
    pub(super) fn compare(&mut self, files: &[PathBuf]) {
        let photos: Vec<Photo> = files
            .iter()
            .filter_map(|f| self.find_photo(f))
            .filter(|p| !p.is_video())
            .take(4)
            .cloned()
            .collect();
        if photos.len() < 2 {
            self.say("Select two to four photos to compare them.");
            return;
        }
        self.compare = Some(Compare {
            photos,
            labels: Vec::new(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            since: Instant::now(),
        });
    }

    pub(super) fn compare_as(&mut self, photos: Vec<Photo>, labels: [&str; 2]) {
        self.compare = Some(Compare {
            photos,
            labels: labels.map(str::to_owned).to_vec(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            since: Instant::now(),
        });
    }

    pub(super) fn compare_view(&mut self, ui: &mut Ui) {
        let Some(mut c) = self.compare.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let area = ui.max_rect();
        let look = &NIGHT;
        let t = ease(c.since.elapsed().as_secs_f32() / 0.25);
        if t < 1.0 {
            ctx.request_repaint();
        }
        ui.painter()
            .rect_filled(area, 0.0, Color32::from_rgb(10, 10, 12).gamma_multiply(t));
        ui.multiply_opacity(t);
        ui.interact(area, ui.scope_id().with("compare"), Sense::click());

        // Next to each other where there is room, else four in a square.
        let n = c.photos.len();
        let body = Rect::from_min_max(area.min + vec2(14.0, 64.0), area.max - vec2(14.0, 14.0));
        let wide = c.photos.iter().map(layout::aspect).sum::<f32>() / n as f32 > 1.0;
        let columns = match n {
            4 => 2,
            2 if wide && body.width() < body.height() * 1.5 => 1,
            3 if body.width() < 700.0 => 1,
            n => n,
        };
        let rows = n.div_ceil(columns);
        const GAP: f32 = 8.0;
        let cell = vec2(
            (body.width() - GAP * (columns - 1) as f32) / columns as f32,
            (body.height() - GAP * (rows - 1) as f32) / rows as f32,
        );

        let ppp = ctx.pixels_per_point();
        let side = ctx.input(|i| i.max_texture_side).min(16384) as u32;
        let longest = ((cell.x.max(cell.y) * ppp) as u32).clamp(1000, side);
        let zoomed = c.zoom > 1.05;
        let mut list = Vec::new();
        for full in [false, true] {
            for p in c.photos.iter().filter(|_| !full || zoomed) {
                let max = if full { side } else { longest };
                list.push(Request {
                    key: p.key(),
                    path: p.path.clone(),
                    orientation: p.orientation,
                    max: (max, max),
                    full,
                });
            }
        }
        self.loader.want(&ctx, list);

        let mut remove = None;
        let mut heart_for = None;
        for (i, p) in c.photos.iter().enumerate() {
            let at = vec2(
                (i % columns) as f32 * (cell.x + GAP),
                (i / columns) as f32 * (cell.y + GAP),
            );
            let r = Rect::from_min_size(body.min + at, cell);
            let id = ui.scope_id().with(("pane", i));
            let resp = ui.interact(r, id, Sense::click_and_drag());
            let size = vec2(p.w as f32, p.h as f32);
            let fit = (r.width() / size.x).min(r.height() / size.y);
            let max = (8.0 / (fit * ppp)).max(4.0);
            if let Some(m) = resp.hover_pos() {
                let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
                let f = pinch * (scroll * 0.004).exp();
                let new = (c.zoom * f).clamp(1.0, max);
                if resp.double_clicked() {
                    c.zoom = if zoomed {
                        1.0
                    } else {
                        (1.0 / (fit * ppp)).max(2.0)
                    };
                    c.pan = if zoomed {
                        Vec2::ZERO
                    } else {
                        (r.center() - m) / r.size() * c.zoom
                    };
                } else if (new - c.zoom).abs() > 1e-4 {
                    // The place under the mouse stays where it is, in every photo.
                    let from = (m - r.center()) / r.size();
                    c.pan = from - (from - c.pan) * (new / c.zoom);
                    c.zoom = new;
                    ctx.request_repaint();
                }
            }
            if resp.dragged() {
                c.pan += resp.drag_delta() / r.size();
            }
            let paint = ui.painter_at(r);
            paint.rect_filled(r, 10.0, Color32::from_rgb(20, 20, 23));
            let key = p.key();
            let tex = match self.loader.ready.get(&key) {
                Some(l) => Some(l.tex.clone()),
                None => self.textures.get_mut(&key).map(|t| {
                    t.used = self.frame;
                    t.tex.clone()
                }),
            };
            if let Some(t) = tex {
                let q = Rect::from_center_size(r.center() + c.pan * r.size(), size * fit * c.zoom);
                paint.image(t.id(), q, viewer::WHOLE, Color32::WHITE);
            } else {
                let q = Rect::from_center_size(r.center(), Vec2::splat(22.0));
                egui::Spinner::new().color(look.accent).paint_at(ui, q);
            }
            // Name and size, and what can be done with this one.
            let name = c
                .labels
                .get(i)
                .cloned()
                .unwrap_or_else(|| file_name(&p.path));
            let s = format!("{name}   {} × {}", p.w, p.h);
            let g = line(&paint, &s, 12.5, MEDIUM, look.text, r.width() - 130.0);
            let pill = Rect::from_min_size(
                r.left_bottom() + vec2(10.0, -g.size().y - 22.0),
                g.size() + vec2(20.0, 12.0),
            );
            paint.rect_filled(pill, 9.0, Color32::from_black_alpha(150));
            paint.galley(pill.min + vec2(10.0, 6.0), g, look.text);
            if c.labels.is_empty() {
                let tools =
                    Rect::from_min_size(r.right_bottom() - vec2(86.0, 46.0), vec2(76.0, 36.0));
                let mut b = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(tools)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                b.spacing_mut().item_spacing.x = 4.0;
                let love = self.library.favorites.contains(&p.path);
                let h = round_button(&mut b, look, icon::HEART, "Favorite", 36.0);
                if love {
                    heart(b.painter(), h.rect.center(), 16.0, look.accent);
                }
                if h.clicked() {
                    heart_for = Some(p.path.clone());
                }
                if round_button(&mut b, look, icon::TRASH, "Delete", 36.0).clicked() {
                    self.ask_delete(vec![p.path.clone()]);
                }
                if n > 2 {
                    let x =
                        Rect::from_min_size(r.right_top() + vec2(-46.0, 10.0), Vec2::splat(36.0));
                    let mut b = ui.new_child(egui::UiBuilder::new().max_rect(x));
                    let tip = "Leave out of the comparison";
                    if round_button(&mut b, look, icon::CLOSE, tip, 36.0).clicked() {
                        remove = Some(i);
                    }
                }
            }
        }
        let half = Vec2::splat((c.zoom - 1.0).max(0.0) / 2.0);
        c.pan = c.pan.clamp(-half, half);
        if let Some(f) = heart_for {
            self.favorite(&[f]);
        }
        if let Some(i) = remove {
            c.photos.remove(i);
        }

        let r = Rect::from_min_size(area.min + vec2(14.0, 13.0), Vec2::splat(38.0));
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(r));
        let back = round_button(&mut b, look, icon::BACK, "Back (Esc)", 38.0).clicked();
        let title = if c.labels.is_empty() {
            format!("Comparing {} photos", c.photos.len())
        } else {
            "Before and after".into()
        };
        let p = ui.painter();
        let left = Align2::LEFT_CENTER;
        let at = pos2(area.left() + 66.0, area.top() + 24.0);
        write(p, at, left, &title, 15.0, BOLD, look.text);
        let s = "Zoom with the wheel. All photos follow.";
        let at = at + vec2(0.0, 18.0);
        write(p, at, left, s, 12.0, REGULAR, look.dim);

        let escape = self.ask.is_none() && pressed(&ctx, &[Key::Escape, Key::Q]).is_some();
        if back || escape || c.photos.len() < 2 {
            self.loader.clear();
            self.marked.clear();
            ctx.request_repaint();
        } else {
            self.compare = Some(c);
        }
    }
}
