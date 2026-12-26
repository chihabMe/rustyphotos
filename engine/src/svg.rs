//! Drawings made of lines: SVG files, and what people draw on their photos.

use std::sync::{Arc, OnceLock};

use resvg::{tiny_skia, usvg};

use crate::pixels::Pixels;

/// What the font inside the program calls itself.
const OWN: &str = "Inter Variable";

fn fonts() -> &'static usvg::FontdbResolver {
    static F: OnceLock<usvg::FontdbResolver> = OnceLock::new();
    // Reading all fonts takes a moment, so it waits until there is text.
    F.get_or_init(|| {
        usvg::FontdbResolver::new(|| {
            let mut f = usvg::fontdb::Database::new();
            f.load_system_fonts();
            f.load_font_source(usvg::fontdb::Source::Binary(Arc::new(
                include_bytes!("../../assets/Inter.ttf").as_slice(),
            )));
            // Some computers have no fonts of their own.
            let any = usvg::fontdb::Query {
                families: &[usvg::fontdb::Family::SansSerif],
                ..Default::default()
            };
            if f.query(&any).is_none() {
                f.set_sans_serif_family(OWN);
                f.set_serif_family(OWN);
                f.set_monospace_family(OWN);
            }
            f
        })
    })
}

fn read(file: &[u8]) -> Option<usvg::Tree> {
    let mut r = usvg::Resolvers {
        font: fonts(),
        ..Default::default()
    };
    // Never load anything from outside the file.
    r.image_href.resolve_string = Box::new(|_, _, _| None);
    usvg::Tree::from_data(file, &usvg::Options::default(), &r).ok()
}

/// Draw at exactly this size. The answer has premultiplied transparency.
pub fn draw(svg: &str, w: u32, h: u32) -> Option<Vec<u8>> {
    let tree = read(svg.as_bytes())?;
    let mut to = tiny_skia::Pixmap::new(w, h)?;
    let s = tree.size();
    let t = tiny_skia::Transform::from_scale(w as f32 / s.width(), h as f32 / s.height());
    resvg::render(&tree, t, &mut to.as_mut());
    Some(to.take())
}

/// The size an SVG file asks for.
pub fn size(file: &[u8]) -> Option<(u32, u32)> {
    let s = read(file)?.size();
    Some((s.width().ceil() as u32, s.height().ceil() as u32))
}

/// An SVG file as a picture, as large as fits. Lines stay sharp at every size.
pub fn load(file: &[u8], max_w: u32, max_h: u32) -> Option<Pixels> {
    let tree = read(file)?;
    let s = tree.size();
    let k = (max_w as f32 / s.width()).min(max_h as f32 / s.height());
    let (w, h) = (
        ((s.width() * k) as u32).max(1),
        ((s.height() * k) as u32).max(1),
    );
    let mut to = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(k, k),
        &mut to.as_mut(),
    );
    let mut data = to.take();
    for c in data.chunks_exact_mut(4) {
        let a = u32::from(c[3]);
        if a > 0 && a < 255 {
            for v in &mut c[..3] {
                *v = (u32::from(*v) * 255 / a).min(255) as u8;
            }
        }
    }
    Some(Pixels { w, h, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_files() {
        let s = b"<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'>\
                  <rect width='10' height='10' fill='red' fill-opacity='.5'/></svg>";
        assert_eq!(size(s), Some((20, 10)));
        let p = load(s, 200, 200).unwrap();
        assert_eq!((p.w, p.h), (200, 100));
        assert!(p.data[0] >= 254 && p.data[3].abs_diff(128) < 2);
        assert_eq!(p.data[199 * 4 + 3], 0);
        assert!(load(b"no svg", 10, 10).is_none());
    }
}
