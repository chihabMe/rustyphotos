//! What we know about one photo, and how to read it from the file header.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};

pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// File types shown in the gallery.
pub const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "webp", "gif", "bmp", "tif", "tiff", "ico", "heic",
    "heif", "svg", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "pef", "srw",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Photo {
    pub path: PathBuf,
    pub size: u64,
    /// File modification time in seconds since 1970 (UTC). Used to notice changes.
    pub mtime: i64,
    /// Same moment as local wall-clock seconds, comparable with `taken`.
    pub modified: i64,
    /// When the camera says it was taken, as local wall-clock seconds.
    pub taken: Option<i64>,
    /// Size as displayed, after applying `orientation`. Zero if unreadable.
    pub w: u32,
    pub h: u32,
    /// EXIF orientation, 1 to 8.
    pub orientation: u8,
    /// Latitude and longitude.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<(f32, f32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
}

impl Photo {
    pub fn is_video(&self) -> bool {
        crate::video::is_video(&self.path)
    }

    pub fn readable(&self) -> bool {
        self.w > 0 && self.h > 0
    }

    pub fn date(&self, sort: SortBy) -> i64 {
        match sort {
            SortBy::Taken => self.taken.unwrap_or(self.modified),
            SortBy::Modified => self.modified,
        }
    }

    /// Stable name for this exact version of the file. Changes when the file changes.
    pub fn key(&self) -> u128 {
        let mut h = Fnv::default();
        h.write(self.path.as_os_str().as_encoded_bytes());
        h.write(&self.size.to_le_bytes());
        h.write(&self.mtime.to_le_bytes());
        h.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortBy {
    #[default]
    Taken,
    Modified,
}

/// FNV-1a, 128 bit. Written out here because the standard hasher may change
/// between Rust versions, which would throw away everyone's thumbnail cache.
struct Fnv(u128);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0x6c62272e07bb014262b821756295c58d)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u128::from(*b);
            self.0 = self.0.wrapping_mul(0x0000000001000000000000000000013B);
        }
    }
}

pub fn is_photo(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Photos and videos.
pub fn is_media(path: &Path) -> bool {
    is_photo(path) || crate::video::is_video(path)
}

/// Read size, date and rotation. Only touches the start of the file for most formats.
pub fn read(path: &Path, size: u64, mtime: i64) -> Photo {
    let mut p = Photo {
        path: path.to_owned(),
        size,
        mtime,
        modified: local_seconds(mtime),
        taken: None,
        w: 0,
        h: 0,
        orientation: 1,
        ..Default::default()
    };
    if crate::video::is_video(path) {
        let i = crate::video::info(path);
        (p.w, p.h) = i.size.unwrap_or((1920, 1080));
        p.taken = i.taken.map(local_seconds);
        return p;
    }
    let Some(Header {
        w,
        h,
        tags,
        upright,
    }) = header(path)
    else {
        return p;
    };
    (p.w, p.h) = (w, h);

    if let Some(x) = tags {
        let d = describe(&x);
        p.camera = d.camera;
        p.place = d.place.map(|(a, b)| (a as f32, b as f32));
        p.taken = [
            exif::Tag::DateTimeOriginal,
            exif::Tag::DateTimeDigitized,
            exif::Tag::DateTime,
        ]
        .iter()
        .find_map(|t| match &x.get_field(*t, exif::In::PRIMARY)?.value {
            exif::Value::Ascii(v) => parse_exif_date(v.first()?),
            _ => None,
        });
        if !upright
            && let Some(o) = x
                .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|f| f.value.get_uint(0))
            && (1..=8).contains(&o)
        {
            p.orientation = o as u8;
            if o >= 5 {
                (p.w, p.h) = (h, w);
            }
        }
    }
    p
}

/// What the camera wrote down. Read only when someone asks for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub camera: Option<String>,
    pub lens: Option<String>,
    /// Such as "f/1.8", "1/250 s", "ISO 100" and "35 mm".
    pub exposure: Vec<String>,
    /// Latitude and longitude, if the photo gives them away.
    pub place: Option<(f64, f64)>,
}

pub fn details(path: &Path) -> Details {
    if crate::video::is_video(path) {
        return Details::default();
    }
    header(path)
        .and_then(|h| h.tags)
        .map(|x| describe(&x))
        .unwrap_or_default()
}

fn describe(x: &exif::Exif) -> Details {
    use exif::{Tag, Value};
    let field = |t| x.get_field(t, exif::In::PRIMARY).map(|f| &f.value);
    let text = |t| match field(t)? {
        Value::Ascii(v) => {
            let s = String::from_utf8_lossy(v.first()?);
            let s = s.trim_matches(['\0', ' ']).to_owned();
            (!s.is_empty()).then_some(s)
        }
        _ => None,
    };
    let number = |t| match field(t)? {
        Value::Rational(v) => Some(v.first()?.to_f64()).filter(|n| n.is_finite() && *n > 0.0),
        v => v.get_uint(0).map(f64::from).filter(|n| *n > 0.0),
    };
    let (make, model) = (text(Tag::Make), text(Tag::Model));
    // "Canon" and "Canon EOS R6" should not become "Canon Canon EOS R6".
    let camera = match (make, model) {
        (Some(a), Some(b)) => {
            let first = a.split(' ').next().unwrap_or_default().to_lowercase();
            Some(match b.to_lowercase().starts_with(&first) {
                true => b,
                false => format!("{a} {b}"),
            })
        }
        (a, b) => b.or(a),
    };
    let mut exposure = Vec::new();
    // 1.8 as "1.8" and 8.0 as "8".
    let short = |n: f64| ((n * 10.0).round() / 10.0).to_string();
    exposure.extend(number(Tag::FNumber).map(|n| format!("f/{}", short(n))));
    exposure.extend(number(Tag::ExposureTime).map(|t| match t {
        t if t < 0.4 => format!("1/{} s", (1.0 / t).round()),
        t => format!("{} s", short(t)),
    }));
    exposure.extend(number(Tag::PhotographicSensitivity).map(|n| format!("ISO {n}")));
    exposure.extend(number(Tag::FocalLength).map(|n| format!("{} mm", short(n))));
    let angle = |t, side, minus: &str| {
        let Value::Rational(v) = field(t)? else {
            return None;
        };
        let [d, m, s] = v.get(..3)? else { return None };
        let a = d.to_f64() + m.to_f64() / 60.0 + s.to_f64() / 3600.0;
        a.is_finite().then(|| {
            if text(side).as_deref() == Some(minus) {
                -a
            } else {
                a
            }
        })
    };
    let place = angle(Tag::GPSLatitude, Tag::GPSLatitudeRef, "S")
        .zip(angle(Tag::GPSLongitude, Tag::GPSLongitudeRef, "W"))
        .filter(|p| *p != (0.0, 0.0));
    Details {
        camera,
        lens: text(Tag::LensModel),
        exposure,
        place,
    }
}

/// Some programs write small mistakes into the tags. What can be read is still used.
fn forgiving(r: Result<exif::Exif, exif::Error>) -> Option<exif::Exif> {
    match r {
        Err(exif::Error::PartialResult(p)) => Some(p.into_inner().0),
        r => r.ok(),
    }
}

fn reader() -> exif::Reader {
    let mut r = exif::Reader::new();
    r.continue_on_error(true);
    r
}

struct Header {
    w: u32,
    h: u32,
    tags: Option<exif::Exif>,
    upright: bool,
}

fn header(path: &Path) -> Option<Header> {
    let plain = |(w, h), tags| Header {
        w,
        h,
        tags,
        upright: false,
    };
    if crate::raw::is_raw(path) {
        let file = std::fs::read(path).ok()?;
        return Some(plain(crate::raw::size(&file)?, tags(path)));
    }
    if crate::raw::is_svg(path) {
        let file = std::fs::read(path).ok()?;
        return Some(plain(rustyphotos_engine::svg::size(&file)?, None));
    }
    jpeg_header(path)
        .or_else(|| heic_header(path))
        .or_else(|| other_header(path))
}

/// The camera's notes in any file that can hold them.
pub fn tags(path: &Path) -> Option<exif::Exif> {
    if let Some(h) = heic_header(path) {
        return h.tags;
    }
    let f = File::open(path).ok()?;
    forgiving(reader().read_from_container(&mut BufReader::new(f)))
}

/// Reads only the first few kilobytes, which is what makes the first scan fast.
fn jpeg_header(path: &Path) -> Option<Header> {
    let mut d = jpeg_decoder::Decoder::new(BufReader::new(File::open(path).ok()?));
    d.read_info().ok()?;
    let i = d.info()?;
    let tags = d
        .exif_data()
        .and_then(|x| forgiving(reader().read_raw(x.to_vec())));
    Some(Header {
        w: i.width.into(),
        h: i.height.into(),
        tags,
        upright: false,
    })
}

/// iPhone photos. Normally the file has its own rotation field, already included in the
/// size, and the tags only repeat it. Some camera apps write nothing but the tags.
fn heic_header(path: &Path) -> Option<Header> {
    let mut start = [0; 12];
    File::open(path).ok()?.read_exact(&mut start).ok()?;
    if !crate::decode::is_heic(&start) {
        return None;
    }
    let file = std::fs::read(path).ok()?;
    let i = heic_decoder::probe(&file).ok()?;
    let start = &file[..file.len().min(1 << 16)];
    let rotated = start.windows(4).any(|w| w == b"irot" || w == b"imir");
    let tags = heic_decoder::read_metadata(&file)
        .ok()
        .and_then(|m| m.exif)
        .and_then(|x| forgiving(reader().read_raw(x)));
    Some(Header {
        w: i.width as u32,
        h: i.height as u32,
        tags,
        upright: rotated,
    })
}

fn other_header(path: &Path) -> Option<Header> {
    let (w, h) = image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .ok()?
        .into_dimensions()
        .ok()?;
    let f = File::open(path).ok()?;
    let tags = forgiving(reader().read_from_container(&mut BufReader::new(f)));
    Some(Header {
        w,
        h,
        tags,
        upright: false,
    })
}

/// "2026:12:26 14:03:00" to wall-clock seconds. Cameras with an unset clock write zeros.
pub fn parse_exif_date(raw: &[u8]) -> Option<i64> {
    let d = exif::DateTime::from_ascii(raw).ok()?;
    if d.year < 1826 {
        return None;
    }
    let day = NaiveDate::from_ymd_opt(d.year.into(), d.month.into(), d.day.into())?;
    let t = day.and_hms_opt(d.hour.into(), d.minute.into(), d.second.min(59).into())?;
    Some(t.and_utc().timestamp())
}

pub fn local_seconds(utc: i64) -> i64 {
    DateTime::from_timestamp(utc, 0)
        .map(|t| t.with_timezone(&Local).naive_local().and_utc().timestamp())
        .unwrap_or(utc)
}

/// (year, month) of wall-clock seconds.
pub fn year_month(secs: i64) -> (i32, u32) {
    use chrono::Datelike;
    DateTime::from_timestamp(secs, 0)
        .map(|t| (t.year(), t.month()))
        .unwrap_or((1970, 1))
}

pub fn format_date(secs: i64, fmt: &str) -> String {
    DateTime::from_timestamp(secs, 0)
        .map(|t| t.format(fmt).to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exif_dates() {
        let s = parse_exif_date(b"2026:12:26 14:03:09").unwrap();
        assert_eq!(format_date(s, "%Y-%m-%d %H:%M:%S"), "2026-12-26 14:03:09");
        assert_eq!(year_month(s), (2026, 12));
        assert_eq!(parse_exif_date(b"0000:00:00 00:00:00"), None);
        assert_eq!(parse_exif_date(b"    :  :     :  :  "), None);
        assert_eq!(parse_exif_date(b"2026:13:40 99:00:00"), None);
        assert_eq!(parse_exif_date(b""), None);
    }

    #[test]
    fn key_changes_with_the_file() {
        let a = Photo {
            path: "/a/b.jpg".into(),
            size: 10,
            mtime: 5,
            modified: 5,
            taken: None,
            w: 1,
            h: 1,
            orientation: 1,
            ..Photo::default()
        };
        let mut b = a.clone();
        assert_eq!(a.key(), b.key());
        b.size = 11;
        assert_ne!(a.key(), b.key());
    }

    #[test]
    fn knows_photo_names() {
        assert!(is_photo(Path::new("x/IMG_1.JPG")));
        assert!(is_photo(Path::new("صورة.webp")));
        assert!(!is_photo(Path::new("notes.txt")));
        assert!(!is_photo(Path::new("jpg")));
    }

    /// A JPEG with a date and "turned right" in its header, like a phone writes it.
    #[test]
    fn reads_date_and_rotation_from_a_jpeg() {
        use exif::{Field, In, Tag, Value, experimental::Writer};
        let fields = [
            Field {
                tag: Tag::DateTimeOriginal,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"2019:07:04 18:30:00".to_vec()]),
            },
            Field {
                tag: Tag::Orientation,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![6]),
            },
        ];
        let mut w = Writer::new();
        fields.iter().for_each(|f| w.push_field(f));
        let mut body = std::io::Cursor::new(Vec::new());
        w.write(&mut body, false).unwrap();
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(body.into_inner());

        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpg)
            .encode(&[90; 40 * 30 * 3], 40, 30, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut file = jpg[..2].to_vec();
        file.extend([0xff, 0xe1]);
        file.extend((app1.len() as u16 + 2).to_be_bytes());
        file.extend(app1);
        file.extend(&jpg[2..]);
        let path =
            std::env::temp_dir().join(format!("rustyphotos-exif-{}.jpg", std::process::id()));
        std::fs::write(&path, &file).unwrap();
        let p = read(&path, file.len() as u64, 0);
        std::fs::remove_file(&path).unwrap();
        assert_eq!((p.w, p.h, p.orientation), (30, 40, 6));
        assert_eq!(
            format_date(p.taken.unwrap(), "%Y-%m-%d %H:%M"),
            "2019-07-04 18:30"
        );
    }
}
