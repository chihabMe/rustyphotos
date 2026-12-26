//! Arranges photos in rows under month headings, like a printed album page.

use crate::meta::{self, Photo, SortBy};

pub const GAP: f32 = 5.0;
pub const HEADER: f32 = 54.0;
const AFTER_MONTH: f32 = 14.0;
/// A row is enlarged up to this much to fill the page. Fewer photos keep their normal size.
const LARGEST: f32 = 1.5;

#[derive(Clone, Debug)]
pub struct Section {
    pub year: i32,
    pub month: u32,
    pub y: f32,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub y: f32,
    pub h: f32,
    /// Range in `Layout::order`.
    pub start: usize,
    pub end: usize,
}

#[derive(Default)]
pub struct Layout {
    /// Photo indices, newest first.
    pub order: Vec<u32>,
    pub sections: Vec<Section>,
    pub rows: Vec<Row>,
    pub height: f32,
    pub width: f32,
}

/// Width divided by height, limited so panoramas do not take over the page.
pub fn aspect(p: &Photo) -> f32 {
    (p.w as f32 / p.h.max(1) as f32).clamp(0.45, 2.6)
}

/// Newest first. The path breaks ties so the order never jumps around.
pub fn sort(photos: &[Photo], keep: impl Fn(usize, &Photo) -> bool, by: SortBy) -> Vec<u32> {
    let mut v: Vec<u32> = (0..photos.len() as u32)
        .filter(|i| keep(*i as usize, &photos[*i as usize]))
        .collect();
    v.sort_unstable_by(|a, b| {
        let (a, b) = (&photos[*a as usize], &photos[*b as usize]);
        b.date(by)
            .cmp(&a.date(by))
            .then_with(|| a.path.cmp(&b.path))
    });
    v
}

pub fn arrange(photos: &[Photo], order: Vec<u32>, by: SortBy, width: f32, target: f32) -> Layout {
    let mut l = Layout {
        order,
        width,
        ..Default::default()
    };
    let mut y = 0.0;
    let mut i = 0;
    while i < l.order.len() {
        let ym = meta::year_month(photos[l.order[i] as usize].date(by));
        let end = i + l.order[i..]
            .iter()
            .take_while(|p| meta::year_month(photos[**p as usize].date(by)) == ym)
            .count();
        l.sections.push(Section {
            year: ym.0,
            month: ym.1,
            y,
            count: end - i,
        });
        y += HEADER;
        // Spread the month evenly over as many rows as it needs, so that no row is left
        // half empty. Few photos in a wide window simply stay on the left.
        let shape = |i: usize| aspect(&photos[l.order[i] as usize]);
        let total: f32 = (i..end).map(shape).sum();
        let per_row = (width / target).max(0.1);
        // Rather a bit larger than a bit smaller, which matters most for one or two rows.
        let need = total / per_row;
        let low = need.floor().max(1.0);
        let many = need > (low * 1.3).min((low * (low + 1.0)).sqrt());
        let count = if many { low + 1.0 } else { low };
        let mut done = 0.0;
        let mut row = 1.0;
        while i < end {
            let start = i;
            let goal = total * (row / count).min(1.0);
            loop {
                done += shape(i);
                i += 1;
                // Stop where the row ends closest to its share.
                if i == end || done + shape(i) / 2.0 > goal {
                    break;
                }
            }
            row += 1.0;
            let sum: f32 = (start..i).map(shape).sum();
            let gaps = GAP * (i - start - 1) as f32;
            let full = (width - gaps) / sum;
            let h = if full > target * LARGEST {
                target
            } else {
                full.max(24.0)
            };
            l.rows.push(Row {
                y,
                h,
                start,
                end: i,
            });
            y += h + GAP;
        }
        y += AFTER_MONTH;
    }
    l.height = y;
    l
}

impl Layout {
    pub fn photo(&self, pos: usize) -> usize {
        self.order[pos] as usize
    }

    /// Rows touching the vertical range.
    pub fn rows_in(&self, top: f32, bottom: f32) -> &[Row] {
        let a = self.rows.partition_point(|r| r.y + r.h < top);
        let b = self.rows.partition_point(|r| r.y <= bottom);
        &self.rows[a..b.max(a)]
    }

    pub fn row_of(&self, pos: usize) -> usize {
        self.rows.partition_point(|r| r.end <= pos)
    }

    /// (position, x, width) of every photo in a row.
    pub fn cells<'a>(
        &'a self,
        photos: &'a [Photo],
        row: &Row,
    ) -> impl Iterator<Item = (usize, f32, f32)> + 'a {
        let (h, mut x) = (row.h, 0.0);
        (row.start..row.end).map(move |pos| {
            let w = aspect(&photos[self.photo(pos)]) * h;
            let r = (pos, x, w);
            x += w + GAP;
            r
        })
    }

    /// The photo above or below `pos`, picked by horizontal position.
    pub fn vertical(&self, photos: &[Photo], pos: usize, down: bool) -> usize {
        let r = self.row_of(pos);
        let target = if down { r + 1 } else { r.wrapping_sub(1) };
        let (Some(from), Some(to)) = (self.rows.get(r), self.rows.get(target)) else {
            return pos;
        };
        let center = self
            .cells(photos, from)
            .find(|c| c.0 == pos)
            .map_or(0.0, |(_, x, w)| x + w / 2.0);
        self.cells(photos, to)
            .min_by(|a, b| {
                let d = |c: &(usize, f32, f32)| (c.1 + c.2 / 2.0 - center).abs();
                d(a).total_cmp(&d(b))
            })
            .map_or(pos, |c| c.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(i: i64, w: u32, h: u32) -> Photo {
        Photo {
            path: format!("/p/{i:05}.jpg").into(),
            size: 1,
            mtime: 0,
            // one every nine hours
            modified: 1_700_000_000 + i * 32_400,
            taken: None,
            w,
            h,
            orientation: 1,
            ..Default::default()
        }
    }
    fn many(n: i64) -> Vec<Photo> {
        (0..n)
            .map(|i| {
                if i % 3 == 0 {
                    photo(i, 300, 400)
                } else {
                    photo(i, 4000, 3000)
                }
            })
            .collect()
    }

    #[test]
    fn every_photo_appears_once_and_fits() {
        let p = many(2000);
        for width in [320.0, 1000.0, 2500.0] {
            let l = arrange(
                &p,
                sort(&p, |_, _| true, SortBy::Taken),
                SortBy::Taken,
                width,
                200.0,
            );
            let mut seen = 0;
            for r in &l.rows {
                assert_eq!(r.start, seen);
                seen = r.end;
                let (_, x, w) = l.cells(&p, r).last().unwrap();
                assert!(
                    x + w <= width + 0.5,
                    "row is {} wide, page is {width}",
                    x + w
                );
            }
            assert_eq!(seen, 2000);
            assert_eq!(l.sections.iter().map(|s| s.count).sum::<usize>(), 2000);
            assert!(l.rows.windows(2).all(|w| w[1].y >= w[0].y + w[0].h));
        }
    }

    #[test]
    fn full_months_have_no_holes() {
        let p = many(600);
        let order = sort(&p, |_, _| true, SortBy::Taken);
        let l = arrange(&p, order, SortBy::Taken, 1000.0, 180.0);
        for r in &l.rows {
            let (_, x, w) = l.cells(&p, r).last().unwrap();
            assert!(x + w > 999.0, "row ends at {}", x + w);
            assert!((125.0..=270.0).contains(&r.h), "row is {} high", r.h);
        }
    }

    #[test]
    fn newest_first() {
        let p = many(50);
        assert_eq!(sort(&p, |_, _| true, SortBy::Taken)[0], 49);
    }

    #[test]
    fn taken_date_wins_unless_sorting_by_modified() {
        let mut p = many(2);
        p[0].taken = Some(2_000_000_000);
        assert_eq!(sort(&p, |_, _| true, SortBy::Taken), [0, 1]);
        assert_eq!(sort(&p, |_, _| true, SortBy::Modified), [1, 0]);
    }

    #[test]
    fn keyboard_moves_between_rows_and_stops_at_the_ends() {
        let p = many(200);
        let l = arrange(
            &p,
            sort(&p, |_, _| true, SortBy::Taken),
            SortBy::Taken,
            1000.0,
            200.0,
        );
        assert_eq!(l.vertical(&p, 0, false), 0);
        let d = l.vertical(&p, 0, true);
        assert_eq!(l.row_of(d), 1);
        assert_eq!(l.vertical(&p, 199, true), 199);
    }

    #[test]
    fn finds_visible_rows() {
        let p = many(1000);
        let l = arrange(
            &p,
            sort(&p, |_, _| true, SortBy::Taken),
            SortBy::Taken,
            900.0,
            180.0,
        );
        let v = l.rows_in(3000.0, 3800.0);
        assert!(!v.is_empty() && v.len() < 8);
        assert!(v.iter().all(|r| r.y <= 3800.0 && r.y + r.h >= 3000.0));
        assert!(Layout::default().rows_in(0.0, 100.0).is_empty());
    }
}
