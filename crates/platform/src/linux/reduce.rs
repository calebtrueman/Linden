//! Pictures made smaller while they are read. A wallpaper of 5120×2880 takes 60 MB, several times over while it is worked
//! on, and hardly anyone wants more than a part of that.
use crate::pixels::Pixels;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Adds up squares of `k`×`k` points. Lines may come in any order and from several threads.
pub(crate) struct Sums {
    k: usize,
    w: usize,
    h: usize,
    all: Vec<AtomicU32>,
}
impl Sums {
    /// `None` when there is nothing to gain. Squares of up to 4096 points a side are safe from overflowing.
    pub fn new(w: u32, h: u32, k: u32) -> Option<Sums> {
        let (k, w, h) = (k.min(4096) as usize, w as usize, h as usize);
        if k < 2 || w < k || h < k {
            return None;
        }
        let (w, h) = (w / k, h / k);
        Some(Sums { k, w, h, all: (0..w * h * 4).map(|_| AtomicU32::new(0)).collect() })
    }
    /// A piece of line `y` that begins at `x`, with `N` numbers for each point: grey, grey and alpha, RGB or RGBA.
    pub fn add<const N: usize>(&self, x: usize, y: usize, line: &[u8]) {
        let y = y / self.k;
        if y >= self.h {
            return;
        }
        let (mut x, mut line) = (x, line.as_chunks::<N>().0);
        while !line.is_empty() && x / self.k < self.w {
            let (part, rest) = line.split_at((self.k - x % self.k).min(line.len()));
            let mut s = [0u32; 4];
            for p in part {
                let (rgb, a) = match N {
                    1 => ([p[0]; 3], 255),
                    2 => ([p[0]; 3], p[1]),
                    3 => ([p[0], p[1], p[2]], 255),
                    _ => ([p[0], p[1], p[2]], p[3]),
                };
                // What is not seen must not colour what is next to it.
                let m = |v: u8| if a == 255 { v as u32 } else { (v as u32 * a as u32 + 127) / 255 };
                s[0] += m(rgb[2]);
                s[1] += m(rgb[1]);
                s[2] += m(rgb[0]);
                s[3] += a as u32;
            }
            let at = (y * self.w + x / self.k) * 4;
            for (sum, v) in self.all[at..at + 4].iter().zip(s) {
                sum.fetch_add(v, Relaxed);
            }
            x += part.len();
            line = rest;
        }
    }
    pub fn done(self) -> Pixels {
        let n = (self.k * self.k) as u32;
        Pixels { w: self.w as u32, h: self.h as u32, bgra: self.all.into_iter().map(|v| ((v.into_inner() + n / 2) / n) as u8).collect() }
    }
}

/// `by` says how many points of this size become one. `None`: it has to be read the ordinary way.
pub(crate) fn png(bytes: &[u8], by: &dyn Fn(u32, u32) -> u32) -> Option<Pixels> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().ok()?;
    let (w, h, woven) = (r.info().width, r.info().height, r.info().interlaced);
    // Photos that lie on their side are turned elsewhere.
    if woven || r.info().exif_metadata.is_some() {
        return None;
    }
    let s = Sums::new(w, h, by(w, h))?;
    let kind = r.output_color_type().0;
    for y in 0..h as usize {
        let row = r.next_row().ok()??;
        match kind {
            png::ColorType::Grayscale => s.add::<1>(0, y, row.data()),
            png::ColorType::GrayscaleAlpha => s.add::<2>(0, y, row.data()),
            png::ColorType::Rgb => s.add::<3>(0, y, row.data()),
            png::ColorType::Rgba => s.add::<4>(0, y, row.data()),
            png::ColorType::Indexed => return None,
        }
    }
    Some(s.done())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reduced_picture_is_the_mean_of_its_points() {
        // Five wide: the last column has no square of its own.
        let s = Sums::new(5, 2, 2).unwrap();
        s.add::<3>(0, 1, &[30, 0, 0, 30, 0, 0, 0, 0, 8, 0, 0, 8, 9, 9, 9]);
        // In pieces, one of which ends in the middle of a square.
        s.add::<3>(3, 0, &[0, 0, 8, 9, 9, 9]);
        s.add::<3>(0, 0, &[10, 0, 0, 10, 0, 0, 0, 0, 8]);
        let p = s.done();
        assert_eq!((p.w, p.h, p.bgra), (2, 1, vec![0, 0, 20, 255, 8, 0, 0, 255]));
        assert!(Sums::new(100, 100, 1).is_none());
    }
    #[test]
    fn it_looks_the_same_as_one_that_is_read_whole() {
        let (w, h) = (64u32, 32u32);
        let bgra = (0..w * h).flat_map(|i| [(i % w * 3) as u8, (i / w * 7) as u8, 90, 255]).collect();
        let whole = Pixels { w, h, bgra };
        let file = crate::image::png(&whole).unwrap();
        let (a, b) = (png(&file, &|_, _| 4).unwrap(), whole.shrink(16, 8));
        assert_eq!((a.w, a.h), (b.w, b.h));
        assert!(a.bgra.iter().zip(&b.bgra).all(|(a, b)| a.abs_diff(*b) <= 1));
    }
}
