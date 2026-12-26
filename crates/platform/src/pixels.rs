//! A picture in memory, and what can be done with it.

/// Premultiplied BGRA.
#[derive(Clone, PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}
impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.w, self.h)
    }
}

impl Pixels {
    pub fn rgba(&self) -> Vec<u8> {
        self.bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
    }
    /// Shrink by averaging; used for colour extraction and blurring.
    pub fn shrink(&self, w: u32, h: u32) -> Pixels {
        let (w, h) = (w.clamp(1, self.w.max(1)), h.clamp(1, self.h.max(1)));
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let (y0, y1) = (y * self.h / h, ((y + 1) * self.h / h).max(y * self.h / h + 1));
            for x in 0..w {
                let (x0, x1) = (x * self.w / w, ((x + 1) * self.w / w).max(x * self.w / w + 1));
                let mut s = [0u32; 4];
                for yy in y0..y1 {
                    for p in self.bgra[((yy * self.w + x0) * 4) as usize..((yy * self.w + x1) * 4) as usize].as_chunks::<4>().0 {
                        for i in 0..4 {
                            s[i] += p[i] as u32;
                        }
                    }
                }
                let n = (y1 - y0) * (x1 - x0);
                out.extend(s.map(|v| (v / n) as u8));
            }
        }
        Pixels { w, h, bgra: out }
    }
    /// Three box passes: close to a Gaussian and fast.
    pub fn blur(&mut self, radius: usize) {
        let (w, h) = (self.w as usize, self.h as usize);
        if w == 0 || h == 0 || radius == 0 {
            return;
        }
        let mut tmp = vec![0u8; self.bgra.len()];
        let pass = |src: &[u8], dst: &mut [u8], n: usize, lines: usize, step: usize, line: usize| {
            for l in 0..lines {
                let at = |i: isize| l * line + (i.clamp(0, n as isize - 1) as usize) * step;
                for c in 0..4 {
                    let r = radius as isize;
                    let mut sum: u32 = (-r..=r).map(|i| src[at(i) + c] as u32).sum();
                    for i in 0..n as isize {
                        dst[at(i) + c] = (sum / (2 * r as u32 + 1)) as u8;
                        sum = sum + src[at(i + r + 1) + c] as u32 - src[at(i - r) + c] as u32;
                    }
                }
            }
        };
        for _ in 0..3 {
            pass(&self.bgra, &mut tmp, w, h, 4, w * 4);
            pass(&tmp, &mut self.bgra, h, w, w * 4, 4);
        }
    }
}

/// Trim transparent margins, so icons from different sources end up the same size.
pub fn trim(p: Pixels) -> Pixels {
    let (w, h) = (p.w as usize, p.h as usize);
    let on = |x: usize, y: usize| p.bgra[(y * w + x) * 4 + 3] > 12;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if on(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 {
        return p;
    }
    // Keep it square and centred.
    let s = (x1 - x0).max(y1 - y0);
    if s * 100 >= w.max(h) * 92 {
        return p;
    }
    let (cx, cy) = (x0 + x1, y0 + y1);
    let mut out = vec![0u8; s * s * 4];
    for y in 0..s {
        for x in 0..s {
            let (sx, sy) = ((cx + 2 * x) as isize - s as isize, (cy + 2 * y) as isize - s as isize);
            let (sx, sy) = (sx / 2, sy / 2);
            if sx >= 0 && sy >= 0 && (sx as usize) < w && (sy as usize) < h {
                let i = (sy as usize * w + sx as usize) * 4;
                out[(y * s + x) * 4..][..4].copy_from_slice(&p.bgra[i..i + 4]);
            }
        }
    }
    Pixels { w: s as u32, h: s as u32, bgra: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trimming_keeps_the_drawing() {
        let mut p = Pixels { w: 32, h: 32, bgra: vec![0; 32 * 32 * 4] };
        for y in 12..20 {
            for x in 8..24 {
                p.bgra[(y * 32 + x) * 4 + 3] = 255;
            }
        }
        let t = trim(p);
        assert_eq!((t.w, t.h), (16, 16));
        assert_eq!(t.bgra.as_chunks::<4>().0.iter().filter(|q| q[3] == 255).count(), 8 * 16);
    }
    #[test]
    fn blur_keeps_brightness() {
        let mut p = Pixels { w: 40, h: 20, bgra: vec![100; 40 * 20 * 4] };
        p.blur(6);
        assert!(p.bgra.iter().all(|v| *v == 100));
        assert_eq!(p.shrink(4, 4).bgra, vec![100; 64]);
    }
}
