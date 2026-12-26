//! Unprocessed files of large cameras. Each of them contains a finished JPEG as well,
//! the picture the camera showed on its own screen. That one is used here.

use std::path::Path;

const RAW: &[&str] = &[
    "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "pef", "srw",
];

fn has(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub fn is_raw(path: &Path) -> bool {
    has(path, RAW)
}

pub fn is_svg(path: &Path) -> bool {
    has(path, &["svg"])
}

/// The largest JPEG inside the file, and its size.
fn largest(file: &[u8]) -> Option<(&[u8], (u32, u32))> {
    let mut best: Option<(&[u8], (u32, u32))> = None;
    let mut at = 0;
    while let Some(i) = file[at..].windows(3).position(|w| w == [0xff, 0xd8, 0xff]) {
        at += i;
        let mut d = jpeg_decoder::Decoder::new(&file[at..]);
        if d.read_info().is_ok()
            && let Some(i) = d.info()
            // The unprocessed data itself may be stored as a kind of JPEG no one else can read.
            && matches!(
                i.pixel_format,
                jpeg_decoder::PixelFormat::RGB24 | jpeg_decoder::PixelFormat::L8
            )
            && i.coding_process != jpeg_decoder::CodingProcess::Lossless
        {
            let size = (u32::from(i.width), u32::from(i.height));
            if best.is_none_or(|b| b.1.0 * b.1.1 < size.0 * size.1) {
                best = Some((&file[at..], size));
            }
        }
        at += 2;
    }
    best
}

pub fn photo(file: &[u8]) -> Option<&[u8]> {
    largest(file).map(|b| b.0)
}

pub fn size(file: &[u8]) -> Option<(u32, u32)> {
    largest(file).map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_larger_of_two_pictures() {
        let jpeg = |w: usize, h: usize| {
            let mut v = Vec::new();
            image::codecs::jpeg::JpegEncoder::new(&mut v)
                .encode(
                    &vec![90; w * h * 3],
                    w as u32,
                    h as u32,
                    image::ColorType::Rgb8.into(),
                )
                .unwrap();
            v
        };
        let mut file = b"II*\0 some camera data \xff\xd8\xff broken".to_vec();
        file.extend(jpeg(60, 40));
        file.extend([7; 100]);
        file.extend(jpeg(300, 200));
        file.extend([7; 100]);
        assert_eq!(size(&file), Some((300, 200)));
        assert_eq!(size(b"nothing"), None);
        assert!(is_raw(Path::new("a/B.CR2")) && !is_raw(Path::new("a.jpg")));
    }
}
