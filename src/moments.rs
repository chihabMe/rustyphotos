//! Small stories from the past: this day in other years, trips, and the best of a season.

use std::collections::HashMap;

use crate::meta::{self, MONTHS, Photo};
use crate::places;

#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    pub title: String,
    pub text: String,
    /// Positions in the list of photos, oldest first.
    pub photos: Vec<u32>,
    pub cover: u32,
    pub today: bool,
}

const DAY: i64 = 86_400;

/// `now` is in local seconds, like the dates of the photos.
pub fn find(photos: &[Photo], now: i64, favorite: impl Fn(&Photo) -> bool) -> Vec<Moment> {
    let mut order: Vec<(i64, u32)> = photos
        .iter()
        .enumerate()
        // Without a date from the camera, a copied file may have any date.
        .filter_map(|(i, p)| Some((p.taken?, i as u32)))
        .filter(|(t, _)| *t < now + DAY)
        .collect();
    order.sort_unstable();
    let love = |i: u32| favorite(&photos[i as usize]);
    let mut out = Vec::new();
    today(&order, now, &love, &mut out);
    let mut past: Vec<(i64, Moment)> = trips(photos, &order, &love);
    let used: Vec<(i64, i64)> = past
        .iter()
        .map(|(end, m)| (date(photos, m.photos[0]), *end))
        .collect();
    past.extend(events(&order, &used, &love));
    past.extend(seasons(&order, now, &love));
    past.sort_by_key(|m| std::cmp::Reverse(m.0));
    out.extend(past.into_iter().map(|m| m.1));
    // The same photo may be in several, but every one should look different.
    let mut taken = std::collections::HashSet::new();
    for m in &mut out {
        if !taken.insert(m.cover) {
            let middle = m.photos.iter().cycle().skip(m.photos.len() / 2);
            let free = middle.take(m.photos.len()).find(|i| !taken.contains(i));
            m.cover = *free.unwrap_or(&m.cover);
            taken.insert(m.cover);
        }
    }
    out
}

fn date(photos: &[Photo], i: u32) -> i64 {
    photos[i as usize].taken.unwrap_or(0)
}

/// Spread over the whole time, favourites first, and no two of the same minute.
fn best(list: &[(i64, u32)], n: usize, love: &impl Fn(u32) -> bool) -> Vec<u32> {
    let mut calm: Vec<(i64, u32)> = Vec::new();
    for &(t, i) in list {
        match calm.last_mut() {
            Some(l) if t - l.0 < 60 => {
                if love(i) && !love(l.1) {
                    *l = (t, i);
                }
            }
            _ => calm.push((t, i)),
        }
    }
    if calm.len() <= n {
        return calm.into_iter().map(|c| c.1).collect();
    }
    (0..n)
        .map(|k| {
            let part = &calm[k * calm.len() / n..(k + 1) * calm.len() / n];
            part.iter()
                .find(|c| love(c.1))
                .unwrap_or(&part[part.len() / 2])
                .1
        })
        .collect()
}

fn moment(title: String, text: String, photos: Vec<u32>, love: &impl Fn(u32) -> bool) -> Moment {
    let cover = photos
        .iter()
        .copied()
        .find(|i| love(*i))
        .unwrap_or(photos[photos.len() / 3]);
    Moment {
        title,
        text,
        photos,
        cover,
        today: false,
    }
}

pub fn count(n: usize) -> String {
    match n {
        1 => "1 photo".into(),
        n => format!("{n} photos"),
    }
}

fn today(order: &[(i64, u32)], now: i64, love: &impl Fn(u32) -> bool, out: &mut Vec<Moment>) {
    let day = meta::format_date(now, "%m-%d");
    let year: i32 = meta::year_month(now).0;
    let mut years: HashMap<i32, Vec<(i64, u32)>> = HashMap::new();
    for &(t, i) in order {
        let y = meta::year_month(t).0;
        if y < year && meta::format_date(t, "%m-%d") == day {
            years.entry(y).or_default().push((t, i));
        }
    }
    let mut years: Vec<_> = years.into_iter().collect();
    years.sort_by_key(|y| std::cmp::Reverse(y.0));
    for (y, list) in years {
        let ago = match year - y {
            1 => "One year ago today".to_owned(),
            n => format!("{n} years ago today"),
        };
        let photos = best(&list, 60, love);
        let text = format!(
            "{}, {}",
            meta::format_date(list[0].0, "%-d %B %Y"),
            count(photos.len())
        );
        let mut m = moment(ago, text, photos, love);
        m.today = true;
        out.push(m);
    }
}

/// Photos taken far from where most of them were taken.
fn trips(
    photos: &[Photo],
    order: &[(i64, u32)],
    love: &impl Fn(u32) -> bool,
) -> Vec<(i64, Moment)> {
    let mut cells: HashMap<(i32, i32), usize> = HashMap::new();
    let cell = |(a, b): (f32, f32)| ((a / 0.6).round() as i32, (b / 0.6).round() as i32);
    for p in photos.iter().filter_map(|p| p.place) {
        *cells.entry(cell(p)).or_default() += 1;
    }
    let Some((&home, _)) = cells.iter().max_by_key(|c| (c.1, c.0)) else {
        return Vec::new();
    };
    let away = |c: (i32, i32)| (c.0 - home.0).abs() > 1 || (c.1 - home.1).abs() > 1;
    let mut out = Vec::new();
    let mut now: Vec<(i64, u32)> = Vec::new();
    let mut finish = |list: &mut Vec<(i64, u32)>| {
        let list = std::mem::take(list);
        if list.len() < 6 {
            return;
        }
        let mut names: HashMap<&str, (usize, &str)> = HashMap::new();
        for (_, i) in &list {
            if let Some(l) = photos[*i as usize]
                .place
                .and_then(|(a, b)| places::name(a, b))
            {
                names.entry(l.city).or_insert((0, l.country)).0 += 1;
            }
        }
        let mut names: Vec<_> = names.into_iter().collect();
        names.sort_by_key(|n| (std::cmp::Reverse(n.1.0), n.0));
        let Some((city, (n, country))) = names.first().copied() else {
            return;
        };
        // Several places in one country are a journey through that country.
        let name = if n * 2 > list.len() { city } else { country };
        let (a, b) = (list[0].0, list[list.len() - 1].0);
        let picked = best(&list, 80, love);
        let text = format!("{}, {}", span(a, b), count(picked.len()));
        out.push((b, moment(name.to_owned(), text, picked, love)));
    };
    for &(t, i) in order {
        let far = photos[i as usize].place.map(|p| away(cell(p)));
        if now.last().is_some_and(|l| t - l.0 > 3 * DAY) || far == Some(false) {
            finish(&mut now);
        }
        // Photos without a place belong to the trip they were taken during.
        if far == Some(true) || (far.is_none() && !now.is_empty()) {
            now.push((t, i));
        }
    }
    finish(&mut now);
    out
}

fn span(a: i64, b: i64) -> String {
    let f = |t, f| meta::format_date(t, f);
    if a / DAY == b / DAY {
        f(a, "%-d %B %Y")
    } else if meta::year_month(a) == meta::year_month(b) {
        format!("{} to {}", f(a, "%-d"), f(b, "%-d %B %Y"))
    } else {
        format!("{} to {}", f(a, "%-d %B"), f(b, "%-d %B %Y"))
    }
}

/// Days on which a lot happened.
fn events(
    order: &[(i64, u32)],
    used: &[(i64, i64)],
    love: &impl Fn(u32) -> bool,
) -> Vec<(i64, Moment)> {
    let mut out = Vec::new();
    let mut from = 0;
    for i in 1..=order.len() {
        // A celebration may last until the morning.
        if i < order.len() && order[i].0 - order[i - 1].0 < DAY / 4 {
            continue;
        }
        let list = &order[from..i];
        from = i;
        let (a, b) = (list[0].0, list[list.len() - 1].0);
        if list.len() < 14 || used.iter().any(|u| a >= u.0 && a <= u.1) {
            continue;
        }
        let picked = best(list, 60, love);
        if picked.len() >= 6 {
            let title = meta::format_date(a, "%A, %-d %B");
            let text = format!("{}, {}", meta::format_date(a, "%Y"), count(picked.len()));
            out.push((b, moment(title, text, picked, love)));
        }
    }
    // The largest ones only.
    out.sort_by_key(|m| std::cmp::Reverse(m.1.photos.len()));
    out.truncate(24);
    out
}

fn seasons(order: &[(i64, u32)], now: i64, love: &impl Fn(u32) -> bool) -> Vec<(i64, Moment)> {
    // December belongs to the winter of the next year.
    let key = |t: i64| {
        let (y, m) = meta::year_month(t);
        (y + i32::from(m == 12), m % 12 / 3)
    };
    let mut out = Vec::new();
    let mut from = 0;
    for i in 1..=order.len() {
        if i < order.len() && key(order[i].0) == key(order[i - 1].0) {
            continue;
        }
        let list = &order[from..i];
        from = i;
        let (y, s) = key(list[0].0);
        if list.len() < 24 || (y, s) == key(now) {
            continue;
        }
        let name = ["Winter", "Spring", "Summer", "Autumn"][s as usize];
        let picked = best(list, 40, love);
        if picked.len() < 12 {
            continue;
        }
        let months = |t: i64| MONTHS[meta::year_month(t).1 as usize - 1];
        let (a, b) = (list[0].0, list[list.len() - 1].0);
        let when = if months(a) == months(b) {
            months(a).to_owned()
        } else {
            format!("{} to {}", months(a), months(b))
        };
        let text = format!("{when}, {}", count(picked.len()));
        out.push((b + 1, moment(format!("{name} {y}"), text, picked, love)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(date: &str, place: Option<(f32, f32)>) -> Photo {
        Photo {
            path: date.into(),
            taken: meta::parse_exif_date(date.as_bytes()),
            place,
            ..Default::default()
        }
    }

    #[test]
    fn finds_this_day_trips_and_seasons() {
        let mut p = vec![
            photo("2022:12:26 10:00:00", None),
            photo("2025:12:26 10:00:00", None),
        ];
        let algiers = Some((36.75, 3.05));
        for d in 1..=28 {
            p.push(photo(&format!("2024:07:{d:02} 09:00:00"), algiers));
        }
        for h in 8..20 {
            p.push(photo(
                &format!("2024:09:10 {h:02}:00:00"),
                Some((48.86, 2.35)),
            ));
        }
        let now = meta::parse_exif_date(b"2026:12:26 20:00:00").unwrap();
        let m = find(&p, now, |p| p.path.to_str() == Some("2024:09:10 15:00:00"));
        let titles: Vec<_> = m.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "One year ago today",
                "4 years ago today",
                "Paris",
                "Summer 2024"
            ]
        );
        assert!(m[0].today && !m[2].today);
        assert_eq!(m[2].text, "10 September 2024, 12 photos");
        assert_eq!(
            p[m[2].cover as usize].path.to_str(),
            Some("2024:09:10 15:00:00")
        );
        assert_eq!(m[3].photos.len(), 28);
        assert!(find(&[], now, |_| false).is_empty());
    }

    #[test]
    fn a_burst_counts_once() {
        let list: Vec<(i64, u32)> = (0..50).map(|i| (1000 + i, i as u32)).collect();
        assert_eq!(best(&list, 10, &|i| i == 33), [33]);
    }
}
