//! Names of places and a map, without asking anyone on the internet.
//! Cities: GeoNames, CC BY 4.0. Coastlines and borders: Natural Earth, public domain.

use std::sync::OnceLock;

use resvg::tiny_skia::{self, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::pixels::Pixels;

struct City {
    lon: f32,
    lat: f32,
    country: u8,
    /// Ten times the logarithm of the number of people.
    size: u8,
    name: &'static str,
}

struct World {
    countries: Vec<&'static str>,
    /// Sorted from south to north.
    cities: Vec<City>,
    land: Vec<Vec<(f32, f32)>>,
    borders: Vec<Vec<(f32, f32)>>,
}

struct Reader(&'static [u8]);
impl Reader {
    fn take(&mut self, n: usize) -> &'static [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn byte(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn long(&mut self) -> usize {
        u32::from_le_bytes(self.take(4).try_into().unwrap()) as usize
    }
    fn text(&mut self) -> &'static str {
        let n = self.byte() as usize;
        std::str::from_utf8(self.take(n)).unwrap_or("")
    }
    fn place(&mut self) -> (f32, f32) {
        let b = self.take(4);
        let v = |i: usize| f32::from(i16::from_le_bytes([b[i], b[i + 1]]));
        (v(0) / 182.0, v(2) / 364.0)
    }
    fn lines(&mut self) -> Vec<Vec<(f32, f32)>> {
        (0..self.long())
            .map(|_| (0..self.long()).map(|_| self.place()).collect())
            .collect()
    }
}

fn world() -> &'static World {
    static W: OnceLock<World> = OnceLock::new();
    W.get_or_init(|| {
        let mut r = Reader(include_bytes!("../assets/places.bin"));
        let n = u16::from_le_bytes(r.take(2).try_into().unwrap());
        let countries = (0..n).map(|_| r.text()).collect();
        let cities = (0..r.long())
            .map(|_| {
                let (lon, lat) = r.place();
                City {
                    lon,
                    lat,
                    country: r.byte(),
                    size: r.byte(),
                    name: r.text(),
                }
            })
            .collect();
        World {
            countries,
            cities,
            land: r.lines(),
            borders: r.lines(),
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub city: &'static str,
    pub country: &'static str,
    pub km: f32,
}

fn km(a: (f32, f32), b: (f32, f32)) -> f32 {
    let (la, lb) = (a.0.to_radians(), b.0.to_radians());
    let (dlat, dlon) = (lb - la, (b.1 - a.1).to_radians());
    let h = (dlat / 2.0).sin().powi(2) + la.cos() * lb.cos() * (dlon / 2.0).sin().powi(2);
    12742.0 * h.sqrt().min(1.0).asin()
}

/// The city around or next to this place. None in the middle of nowhere.
pub fn name(lat: f32, lon: f32) -> Option<Place> {
    let w = world();
    let from = w.cities.partition_point(|c| c.lat < lat - 1.0);
    let mut best: Option<(f32, f32, &City)> = None;
    for c in w.cities[from..].iter().take_while(|c| c.lat <= lat + 1.0) {
        let d = km((lat, lon), (c.lat, c.lon));
        if d > 90.0 {
            continue;
        }
        // Large cities reach further than small ones: a suburb is still Paris.
        let reach = 2f32.powf(f32::from(c.size) / 10.0).sqrt() * 0.011;
        let score = d - reach;
        if best.is_none_or(|b| score < b.0) {
            best = Some((score, d, c));
        }
    }
    best.map(|(_, km, c)| Place {
        city: c.name,
        country: w.countries.get(c.country as usize).copied().unwrap_or(""),
        km,
    })
}

/// A piece of the world with this place in the middle, and names of cities on it
/// (from 0 to 1, with importance).
pub struct Map {
    pub pixels: Pixels,
    pub names: Vec<(f32, f32, &'static str)>,
}

fn mercator(lat: f32) -> f32 {
    let l = lat.clamp(-85.0, 85.0).to_radians();
    (l / 2.0 + std::f32::consts::FRAC_PI_4)
        .tan()
        .ln()
        .to_degrees()
}

/// `across` is the width in degrees.
pub fn map(lat: f32, lon: f32, across: f32, w: u32, h: u32) -> Option<Map> {
    let world = world();
    let s = w as f32 / across;
    let mid = mercator(lat);
    let at = |(x, y): (f32, f32)| {
        (
            (x - lon) * s + w as f32 / 2.0,
            (mid - mercator(y)) * s + h as f32 / 2.0,
        )
    };
    let mut page = Pixmap::new(w, h)?;
    page.fill(tiny_skia::Color::from_rgba8(24, 34, 48, 255));
    let paint = |r: u8, g: u8, b: u8, a: u8| {
        let mut p = Paint::default();
        p.set_color_rgba8(r, g, b, a);
        p.anti_alias = true;
        p
    };
    let trace = |lines: &[Vec<(f32, f32)>], turn: f32, close: bool| {
        let mut b = PathBuilder::new();
        for l in lines {
            let mut seen = false;
            let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for p in l {
                let q = at((p.0 + turn, p.1));
                lo = (lo.0.min(q.0), lo.1.min(q.1));
                hi = (hi.0.max(q.0), hi.1.max(q.1));
                seen |= true;
            }
            if !seen || hi.0 < 0.0 || hi.1 < 0.0 || lo.0 > w as f32 || lo.1 > h as f32 {
                continue;
            }
            for (i, p) in l.iter().enumerate() {
                let q = at((p.0 + turn, p.1));
                if i == 0 {
                    b.move_to(q.0, q.1);
                } else {
                    b.line_to(q.0, q.1);
                }
            }
            if close {
                b.close();
            }
        }
        b.finish()
    };
    let unit = w as f32 / 270.0;
    let line = |w: f32| Stroke {
        width: w * unit,
        ..Default::default()
    };
    // Three times, so that the edge of the world map is nowhere to be seen.
    for turn in [-360.0, 0.0, 360.0] {
        if let Some(p) = trace(&world.land, turn, true) {
            let t = Transform::identity();
            page.fill_path(&p, &paint(52, 58, 62, 255), FillRule::EvenOdd, t, None);
            page.stroke_path(&p, &paint(98, 112, 122, 255), &line(0.7), t, None);
        }
        if let Some(p) = trace(&world.borders, turn, false) {
            let ink = paint(120, 126, 132, 150);
            page.stroke_path(&p, &ink, &line(0.6), Transform::identity(), None);
        }
    }
    let tall = across * h as f32 / w as f32;
    let from = world.cities.partition_point(|c| c.lat < lat - tall);
    let mut near: Vec<(&City, (f32, f32))> = world.cities[from..]
        .iter()
        .take_while(|c| c.lat <= lat + tall)
        .map(|c| (c, at((c.lon, c.lat))))
        .filter(|(_, p)| p.0 > 0.0 && p.1 > 0.0 && p.0 < w as f32 && p.1 < h as f32)
        .collect();
    near.sort_by_key(|(c, _)| std::cmp::Reverse(c.size));
    let mut names: Vec<(f32, f32, &'static str)> = Vec::new();
    for (c, p) in near {
        let q = (p.0 / w as f32, p.1 / h as f32);
        // Leave room for each name and for the pin.
        let free = |o: (f32, f32), wide: f32| (q.0 - o.0).abs() > wide || (q.1 - o.1).abs() > 0.13;
        if names.len() < 5
            && free((0.5, 0.42), 0.16)
            && names.iter().all(|n| free((n.0, n.1), 0.34))
        {
            names.push((q.0, q.1, c.name));
        }
    }
    Some(Map {
        pixels: Pixels {
            w,
            h,
            data: page.take(),
        },
        names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cities_are_where_they_should_be() {
        for (lat, lon, city, country) in [
            (48.8584, 2.2945, "Paris", "France"),
            (36.7538, 3.0588, "Algiers", "Algeria"),
            (-33.8568, 151.2153, "Sydney", "Australia"),
            (40.7484, -73.9857, "New York City", "United States"),
        ] {
            let p = name(lat, lon).unwrap();
            assert_eq!((p.city, p.country), (city, country));
        }
        // The middle of the Atlantic.
        assert_eq!(name(30.0, -45.0), None);
    }

    #[test]
    fn map_has_land_and_sea() {
        let m = map(43.3, 5.37, 12.0, 270, 150).unwrap();
        let at = |x: usize, y: usize| &m.pixels.data[(y * 270 + x) * 4..][..3];
        assert_ne!(at(135, 10), at(135, 145));
        assert!(!m.names.is_empty());
    }
}
