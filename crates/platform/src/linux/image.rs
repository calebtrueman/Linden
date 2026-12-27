//! Pictures in and out of memory.
use crate::{Error, Result};
use std::io::Cursor;

pub use crate::pixels::{trim, Pixels};

fn bad(e: impl std::fmt::Display) -> Error {
    Error::new(e.to_string())
}
/// Straight RGBA to premultiplied BGRA.
pub(crate) fn from_rgba(w: u32, h: u32, mut px: Vec<u8>) -> Pixels {
    // In place: a photo takes tens of megabytes.
    for p in px.as_chunks_mut::<4>().0 {
        *p = match p[3] {
            255 => [p[2], p[1], p[0], 255],
            a => {
                let m = |v: u8| ((v as u32 * a as u32 + 127) / 255) as u8;
                [m(p[2]), m(p[1]), m(p[0]), a]
            }
        };
    }
    Pixels { w, h, bgra: px }
}
fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    if max == 0 || w.max(h) <= max {
        return (w, h);
    }
    let k = max as f64 / w.max(h) as f64;
    (((w as f64 * k) as u32).max(1), ((h as f64 * k) as u32).max(1))
}
fn sized(p: Pixels, max: u32) -> Pixels {
    let (w, h) = fit(p.w, p.h, max);
    if (w, h) == (p.w, p.h) {
        p
    } else {
        p.shrink(w, h)
    }
}

/// A drawing, `px` pixels on its longer side.
pub(crate) fn svg(bytes: &[u8], px: u32) -> Option<Pixels> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let s = tree.size();
    let k = px as f32 / s.width().max(s.height());
    let (w, h) = (((s.width() * k).round() as u32).max(1), ((s.height() * k).round() as u32).max(1));
    let mut m = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut m.as_mut());
    // Premultiplied already, only the order differs.
    let bgra = m.data().as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    Some(Pixels { w, h, bgra })
}
fn jxl(bytes: &[u8], cores: usize, by: &dyn Fn(u32, u32) -> u32) -> Option<Pixels> {
    if let Some(p) = crate::jxl::read(bytes, cores, by) {
        return Some(p);
    }
    let i = jxl_oxide::JxlImage::builder().read(Cursor::new(bytes)).ok()?;
    let frame = i.render_frame(0).ok()?;
    let mut s = frame.stream();
    let (w, h, n) = (s.width(), s.height(), s.channels() as usize);
    let mut v = vec![0u8; w as usize * h as usize * n];
    s.write_to_buffer(&mut v);
    let rgba: Vec<u8> = match n {
        4 => v,
        3 => v.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        1 => v.iter().flat_map(|p| [*p, *p, *p, 255]).collect(),
        _ => return None,
    };
    Some(from_rgba(w, h, rgba))
}

/// Decode a picture file, scaled down so that its longer side is at most `max` (0: as it is).
pub fn load(path: &str, max: u32) -> Result<Pixels> {
    decode(&std::fs::read(path).map_err(bad)?, max)
}
/// A picture that has to cover `w`×`h` and may be bigger, but not without need.
pub(crate) fn load_for(path: &str, w: u32, h: u32) -> Result<Pixels> {
    decode_by(&std::fs::read(path).map_err(bad)?, 0, &|pw, ph| (pw / w.max(1)).min(ph / h.max(1)))
}
pub fn decode(bytes: &[u8], max: u32) -> Result<Pixels> {
    // The rest of the way is done from twice the size, or the edges of the squares would show.
    decode_by(bytes, max, &|w, h| if max == 0 { 1 } else { w.max(h) / (2 * max) })
}
/// `by`: how many points of a picture of this size may become one while it is read.
fn decode_by(bytes: &[u8], max: u32, by: &dyn Fn(u32, u32) -> u32) -> Result<Pixels> {
    if bytes.starts_with(&[0xff, 0x0a]) || bytes.starts_with(b"\0\0\0\x0cJXL ") {
        // Small ones are read several at a time, a big one is waited for.
        let cores = if max == 0 || max > 1024 { std::thread::available_parallelism().map_or(1, |n| n.get()) } else { 1 };
        return jxl(bytes, cores, by).map(|p| sized(p, max)).ok_or_else(|| Error::new("not a JPEG XL picture"));
    }
    let head = &bytes[..bytes.len().min(1024)];
    if bytes.starts_with(&[0x1f, 0x8b]) || head.windows(4).any(|w| w == b"<svg") || head.starts_with(b"<?xml") {
        return svg(bytes, if max == 0 { 512 } else { max }).ok_or_else(|| Error::new("not a drawing"));
    }
    if bytes.starts_with(b"\x89PNG") {
        if let Some(p) = crate::reduce::png(bytes, by) {
            return Ok(sized(p, max));
        }
    }
    let r = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(bad)?;
    let mut d = r.into_decoder().map_err(bad)?;
    // Photos of phones say which way is up.
    let turn = image::ImageDecoder::orientation(&mut d).unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut i = image::DynamicImage::from_decoder(d).map_err(bad)?;
    i.apply_orientation(turn);
    let i = i.into_rgba8();
    Ok(sized(from_rgba(i.width(), i.height(), i.into_raw()), max))
}
/// As a PNG file has it.
pub(crate) fn png(p: &Pixels) -> Result<Vec<u8>> {
    let mut rgba = p.rgba();
    for q in rgba.as_chunks_mut::<4>().0 {
        let a = q[3] as u32;
        if a > 0 && a < 255 {
            for v in &mut q[..3] {
                *v = (*v as u32 * 255 / a).min(255) as u8;
            }
        }
    }
    let mut out = Cursor::new(vec![]);
    image::write_buffer_with_format(&mut out, &rgba, p.w, p.h, image::ExtendedColorType::Rgba8, image::ImageFormat::Png).map_err(bad)?;
    Ok(out.into_inner())
}
pub fn save_png(path: &std::path::Path, p: &Pixels) -> Result<()> {
    std::fs::write(path, png(p)?).map_err(bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pictures_survive_a_round_trip() {
        let p = Pixels { w: 2, h: 1, bgra: vec![10, 20, 30, 255, 0, 0, 100, 128] };
        let q = decode(&png(&p).unwrap(), 0).unwrap();
        assert_eq!((q.w, q.h), (2, 1));
        assert_eq!(q.bgra[..4], [10, 20, 30, 255]);
        assert!(q.bgra[6].abs_diff(100) <= 1 && q.bgra[7] == 128);
    }
    #[test]
    fn drawings_are_as_big_as_asked() {
        let p = decode(br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><rect width="4" height="2" fill="#ff0000"/></svg>"##, 64).unwrap();
        assert_eq!((p.w, p.h, &p.bgra[..4]), (64, 32, &[0, 0, 255, 255][..]));
        assert!(decode(b"nonsense", 0).is_err());
    }
}
