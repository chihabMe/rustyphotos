//! Finding photos by what is known about them: names of files and folders, dates,
//! places, cameras and people.

use rayon::prelude::*;

use crate::meta::{self, Photo};
use crate::places;

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Everything there is to find, once for every photo, in the same order.
pub struct Words(Vec<String>);

fn plain(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'è'..='ë' | 'ē' | 'ę' | 'ě' => 'e',
            'ì'..='ï' | 'ī' | 'ı' => 'i',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'š' | 'ś' | 'ş' => 's',
            'ž' | 'ź' | 'ż' => 'z',
            'أ' | 'إ' | 'آ' => 'ا',
            'ة' => 'ه',
            '_' | '-' | '.' | '/' | '\\' | ',' => ' ',
            c => c,
        })
        .collect()
}

impl Words {
    /// `more` adds what only the library knows, such as names of people.
    pub fn new(photos: &[Photo], more: impl Fn(&Photo) -> String + Sync) -> Words {
        Words(
            photos
                .par_iter()
                .map(|p| {
                    let t = p.taken.unwrap_or(p.modified);
                    let (year, month) = meta::year_month(t);
                    let season = match month {
                        3..=5 => "spring",
                        6..=8 => "summer",
                        9..=11 => "autumn fall",
                        _ => "winter",
                    };
                    // The last folders say something; the first ones are the same everywhere.
                    let all: Vec<_> = p.path.iter().map(|s| s.to_string_lossy()).collect();
                    let names = all[all.len().saturating_sub(4)..].join(" ");
                    let day = meta::format_date(t, "%-d %A %Y-%m-%d");
                    let mut s = format!(
                        " {names} {year} {} {season} {day}",
                        MONTHS[month as usize - 1]
                    );
                    let kind = match (p.is_video(), p.w > p.h) {
                        (true, _) => " video",
                        (_, true) => " photo landscape",
                        _ => " photo portrait",
                    };
                    s += kind;
                    if let Some(c) = &p.camera {
                        s += &format!(" {c}");
                    }
                    if let Some(l) = p.place.and_then(|(a, b)| places::name(a, b)) {
                        s += &format!(" {} {}", l.city, l.country);
                    }
                    s += " ";
                    s += &more(p);
                    plain(&s)
                })
                .collect(),
        )
    }

    /// Which photos fit. Every word has to be the beginning of some word that is known.
    pub fn find(&self, query: &str) -> Vec<bool> {
        let q: Vec<String> = plain(query)
            .split_whitespace()
            .map(|w| format!(" {w}"))
            .collect();
        self.0
            .par_iter()
            .map(|s| q.iter().all(|w| s.contains(w)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_dates_and_places() {
        let photos = [
            Photo {
                path: "/home/me/Pictures/Été à la mer/IMG_0042.jpg".into(),
                taken: meta::parse_exif_date(b"2024:07:14 12:00:00"),
                w: 400,
                h: 300,
                place: Some((48.8584, 2.2945)),
                camera: Some("Canon EOS R6".into()),
                ..Default::default()
            },
            Photo {
                path: "/home/me/Pictures/صور العائلة/clip.mp4".into(),
                taken: meta::parse_exif_date(b"2023:12:01 12:00:00"),
                ..Default::default()
            },
        ];
        let w = Words::new(&photos, |p| {
            if p.is_video() {
                "Amina".into()
            } else {
                String::new()
            }
        });
        for (q, a, b) in [
            ("", true, true),
            ("ete mer", true, false),
            ("PARIS 2024", true, false),
            ("paris 2023", false, false),
            ("france july", true, false),
            ("summer canon", true, false),
            ("img 0042", true, false),
            ("video", false, true),
            ("العائلة", false, true),
            ("amina dec", false, true),
            ("2024-07-14", true, false),
            // Only beginnings of words count.
            ("anon", false, false),
        ] {
            assert_eq!(w.find(q), [a, b], "{q}");
        }
    }
}
