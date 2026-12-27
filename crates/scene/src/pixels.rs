//! Pictures in memory and the arithmetic on them. A pixel is `0xAARRGGBB` with the colours already multiplied
//! by the alpha, which in memory is the BGRA that Wayland takes.
use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}
impl IRect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> IRect {
        IRect { x0, y0, x1, y1 }
    }
    /// All pixels that a rectangle touches.
    pub fn around(x0: f32, y0: f32, x1: f32, y1: f32) -> IRect {
        // A hair over the edge of a pixel comes from arithmetic, not from anyone's wish.
        const E: f32 = 1.0 / 128.0;
        IRect::new((x0 + E).floor() as i32, (y0 + E).floor() as i32, (x1 - E).ceil() as i32, (y1 - E).ceil() as i32)
    }
    pub fn empty(self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn and(self, o: IRect) -> IRect {
        IRect::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1))
    }
    /// The smallest rectangle around both.
    pub fn with(self, o: IRect) -> IRect {
        match (self.empty(), o.empty()) {
            (true, _) => o,
            (_, true) => self,
            _ => IRect::new(self.x0.min(o.x0), self.y0.min(o.y0), self.x1.max(o.x1), self.y1.max(o.y1)),
        }
    }
    pub fn touches(self, o: IRect) -> bool {
        !self.and(o).empty()
    }
    pub fn area(self) -> i64 {
        if self.empty() {
            0
        } else {
            (self.x1 - self.x0) as i64 * (self.y1 - self.y0) as i64
        }
    }
}

thread_local!(static VERSION: Cell<u64> = const { Cell::new(1) });

/// Something painted, to be shown by a brush.
pub struct Surface {
    size: Cell<(u32, u32)>,
    data: RefCell<Vec<u32>>,
    version: Cell<u64>,
    /// Each half as large as the one before, made when something is shown much smaller than it is.
    small: RefCell<Vec<Rc<Surface>>>,
}

impl Surface {
    pub fn new(w: u32, h: u32, data: Vec<u32>) -> Rc<Surface> {
        assert_eq!(data.len(), (w * h) as usize);
        let s = Surface { size: Cell::new((w, h)), data: RefCell::new(data), version: Cell::new(0), small: RefCell::default() };
        s.touch();
        Rc::new(s)
    }
    fn touch(&self) {
        VERSION.set(VERSION.get() + 1);
        self.version.set(VERSION.get());
        self.small.borrow_mut().clear();
        crate::mark();
    }
    /// Paint anew at this size, starting from nothing. Often it looks the same as before; then nothing has changed, and
    /// neither we nor the compositor have a picture to make.
    pub fn repaint(&self, w: u32, h: u32, paint: impl FnOnce(&mut [u32])) {
        let mut d = vec![0; (w * h) as usize];
        paint(&mut d);
        if self.size.replace((w, h)) == (w, h) && *self.data.borrow() == d {
            return;
        }
        self.data.replace(d);
        self.touch();
    }
    pub fn size(&self) -> (u32, u32) {
        self.size.get()
    }
    /// Another one after each change, and never the same for two surfaces.
    pub fn version(&self) -> u64 {
        self.version.get()
    }
    pub fn data(&self) -> Ref<'_, Vec<u32>> {
        self.data.borrow()
    }
    /// The one to take when a pixel of the screen spans `step` pixels of this one, and how much smaller it is.
    pub(crate) fn fitting(self: &Rc<Self>, step: f32) -> (Rc<Surface>, f32) {
        let mut n = 0;
        while step / (1 << n) as f32 >= 1.9 && n < 6 {
            n += 1;
        }
        let mut small = self.small.borrow_mut();
        while small.len() < n {
            let next = small.last().unwrap_or(self).half();
            small.push(next);
        }
        if n == 0 {
            (self.clone(), 1.0)
        } else {
            let (s, w) = (&small[n - 1], self.size().0);
            (s.clone(), s.size().0 as f32 / w as f32)
        }
    }
    fn half(&self) -> Rc<Surface> {
        let (w, h) = self.size();
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let d = self.data.borrow();
        let at = |x: u32, y: u32| d[(y.min(h - 1) * w + x.min(w - 1)) as usize];
        let one = |x: u32, y: u32| {
            let p = [at(x * 2, y * 2), at(x * 2 + 1, y * 2), at(x * 2, y * 2 + 1), at(x * 2 + 1, y * 2 + 1)];
            let sum = |shift: u32| ((p.iter().map(|v| v >> shift & 255).sum::<u32>() + 2) / 4) << shift;
            sum(0) | sum(8) | sum(16) | sum(24)
        };
        let data = (0..nh).flat_map(|y| (0..nw).map(move |x| (x, y))).map(|(x, y)| one(x, y)).collect();
        Rc::new(Surface { size: Cell::new((nw, nh)), data: RefCell::new(data), version: Cell::new(0), small: RefCell::default() })
    }
}

/// `a` out of 256.
#[inline(always)]
pub fn dim(p: u32, a: u32) -> u32 {
    let rb = (((p & 0xff00ff) * a) >> 8) & 0xff00ff;
    let ag = ((p >> 8 & 0xff00ff) * a) & 0xff00ff00;
    rb | ag
}
#[inline(always)]
pub fn over(below: u32, p: u32) -> u32 {
    let a = p >> 24;
    match a {
        0 if p == 0 => below,
        255 => p,
        // 256 - a would lose a little of what is below each time; this keeps full alpha full.
        _ => p + dim(below, 255 - a + ((255 - a) >> 7)),
    }
}
#[inline(always)]
fn mix(a: u32, b: u32, t: u32) -> u32 {
    let rb = (((a & 0xff00ff) * (256 - t) + (b & 0xff00ff) * t) >> 8) & 0xff00ff;
    let ag = ((a >> 8 & 0xff00ff) * (256 - t) + (b >> 8 & 0xff00ff) * t) & 0xff00ff00;
    rb | ag
}
/// The colour between the pixels at a point; outside there is nothing, or with `clamp` more of the edge.
#[inline(always)]
pub fn sample(d: &[u32], w: i32, h: i32, x: f32, y: f32, clamp: bool) -> u32 {
    let (fx, fy) = ((x - 0.5) * 256.0, (y - 0.5) * 256.0);
    let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = ((ix & 255) as u32, (iy & 255) as u32);
    let (px, py) = (ix >> 8, iy >> 8);
    let at = |x: i32, y: i32| {
        if clamp {
            d[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize]
        } else if x < 0 || y < 0 || x >= w || y >= h {
            0
        } else {
            d[(y * w + x) as usize]
        }
    };
    mix(mix(at(px, py), at(px + 1, py), tx), mix(at(px, py + 1), at(px + 1, py + 1), tx), ty)
}

/// A rectangle with round corners, in pixels of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r: f32,
}
impl Round {
    pub fn grow(self, by: f32) -> Round {
        Round { x0: self.x0 - by, y0: self.y0 - by, x1: self.x1 + by, y1: self.y1 + by, r: (self.r + by).max(0.0) }
    }
    pub fn bounds(self) -> IRect {
        IRect::around(self.x0, self.y0, self.x1, self.y1)
    }
    /// The pixels of a row that are whole inside, as a range that may be empty.
    pub fn inside(self, y: i32) -> (i32, i32) {
        let cy = y as f32 + 0.5;
        if cy < self.y0 + 0.5 || cy > self.y1 - 0.5 || self.x1 <= self.x0 {
            return (0, 0);
        }
        let dy = (self.y0 + self.r - cy).max(cy - self.y1 + self.r).max(0.0);
        // The half diagonal of a pixel is what its middle must be away from the edge to be whole.
        let q = (self.r - 0.75).max(0.0);
        let cut = if dy == 0.0 {
            0.5
        } else if dy >= q {
            return (0, 0);
        } else {
            self.r - (q * q - dy * dy).sqrt()
        };
        (((self.x0 + cut).ceil()) as i32, ((self.x1 - cut).floor()) as i32)
    }
    /// How much of a pixel is inside, in 256ths.
    pub fn cover(self, x: i32, y: i32) -> u32 {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        if self.r <= 0.01 {
            let part = |p: f32, a: f32, b: f32| ((p + 0.5).min(b) - (p - 0.5).max(a)).clamp(0.0, 1.0);
            return (part(px, self.x0, self.x1) * part(py, self.y0, self.y1) * 256.0) as u32;
        }
        let (hw, hh) = ((self.x1 - self.x0) / 2.0, (self.y1 - self.y0) / 2.0);
        let r = self.r.min(hw).min(hh);
        let (qx, qy) = ((px - self.x0 - hw).abs() - hw + r, (py - self.y0 - hh).abs() - hh + r);
        let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
        ((0.5 - d).clamp(0.0, 1.0) * 256.0) as u32
    }
    /// Keep of a row, which starts at `x0`, only what is inside, or only what is outside.
    pub fn cut(self, row: &mut [u32], x0: i32, y: i32, outside: bool) {
        let (a, b) = self.inside(y);
        let n = row.len() as i32;
        let (a, b) = if b > a { ((a - x0).clamp(0, n), (b - x0).clamp(0, n)) } else { (n, n) };
        if outside && b > a {
            row[a as usize..b as usize].fill(0);
        }
        let mut edge = |from: i32, to: i32| {
            for i in from..to {
                let p = &mut row[i as usize];
                if *p != 0 {
                    let c = self.cover(x0 + i, y);
                    *p = dim(*p, if outside { 256 - c } else { c });
                }
            }
        };
        edge(0, a);
        edge(b, n);
    }
    /// Whole pixels inside it, as few rectangles as its corners allow.
    pub fn region(self) -> Vec<IRect> {
        let b = self.bounds();
        let mut v: Vec<IRect> = vec![];
        for y in b.y0..b.y1 {
            let half = |x: i32| self.cover(x, y) >= 128;
            let (mut a, mut z) = (b.x0, b.x1);
            while a < z && !half(a) {
                a += 1;
            }
            while z > a && !half(z - 1) {
                z -= 1;
            }
            match v.last_mut() {
                _ if z <= a => {}
                Some(l) if l.x0 == a && l.x1 == z && l.y1 == y => l.y1 = y + 1,
                _ => v.push(IRect::new(a, y, z, y + 1)),
            }
        }
        v
    }
}

/// Three averages in a row look like the soft blur of a lens.
pub fn blur(d: &mut [u32], w: usize, h: usize, sigma: f32, clamp: bool) {
    let r = ((sigma * sigma * 4.0 + 1.0).sqrt() / 2.0 - 0.5).round() as usize;
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let mut out = vec![0; d.len()];
    for _ in 0..3 {
        // Rows become columns, so twice is both ways and the right way round again.
        average(d, &mut out, w, h, r, clamp);
        average(&out, d, h, w, r, clamp);
    }
}
fn average(d: &[u32], out: &mut [u32], w: usize, h: usize, r: usize, clamp: bool) {
    let n = (2 * r + 1) as u32;
    let parts = |p: u32| [p & 255, p >> 8 & 255, p >> 16 & 255, p >> 24];
    for y in 0..h {
        let row = &d[y * w..(y + 1) * w];
        let at = |i: isize| {
            if i >= 0 && (i as usize) < w {
                row[i as usize]
            } else if clamp {
                row[if i < 0 { 0 } else { w - 1 }]
            } else {
                0
            }
        };
        let mut sum = [0u32; 4];
        for i in -(r as isize)..=r as isize {
            parts(at(i)).iter().zip(&mut sum).for_each(|(p, s)| *s += p);
        }
        for x in 0..w {
            let q = sum.map(|s| (s + n / 2) / n);
            out[x * h + y] = q[0] | q[1] << 8 | q[2] << 16 | q[3] << 24;
            let (new, old) = (parts(at((x + r + 1) as isize)), parts(at(x as isize - r as isize)));
            for i in 0..4 {
                sum[i] = sum[i] + new[i] - old[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn painting_over_keeps_full_alpha() {
        assert_eq!(over(0xff102030, 0), 0xff102030);
        assert_eq!(over(0xff102030, 0xff000000), 0xff000000);
        let mut p = 0xff808080;
        for _ in 0..50 {
            p = over(p, 0x01000000);
        }
        assert_eq!(p >> 24, 0xff);
        assert_eq!(dim(0xffffffff, 256), 0xffffffff);
        assert_eq!(dim(0xffffffff, 0), 0);
    }
    #[test]
    fn a_round_box_covers_what_its_area_says() {
        for (w, h, r) in [(40.0, 40.0, 20.0), (90.0, 30.0, 8.0), (31.0, 17.0, 0.0)] {
            let b = Round { x0: 5.0, y0: 5.0, x1: 5.0 + w, y1: 5.0 + h, r };
            let area = w * h - (4.0 - std::f32::consts::PI) * r * r;
            let mut sum = 0.0;
            for y in 0..60 {
                let (a, z) = b.inside(y);
                for x in 0..110 {
                    let c = b.cover(x, y);
                    if a < z && x >= a && x < z {
                        assert_eq!(c, 256, "{x} {y} of {b:?}");
                    }
                    sum += c as f32 / 256.0;
                }
            }
            assert!((sum - area).abs() < 6.0, "{sum} {area}");
            let whole: i64 = b.region().iter().map(|r| r.area()).sum();
            assert!((whole as f32 - area).abs() < 25.0);
        }
    }
    #[test]
    fn blur_spreads_and_keeps_the_sum() {
        let (w, h) = (41, 41);
        let mut d = vec![0u32; w * h];
        for y in 15..26 {
            d[y * w + 15..y * w + 26].fill(0xff000000);
        }
        blur(&mut d, w, h, 3.0, false);
        let sum: u32 = d.iter().map(|p| p >> 24).sum();
        assert!((sum as f32 / (121.0 * 255.0) - 1.0).abs() < 0.05);
        assert!(d[20 * w + 20] >> 24 > 180 && d[20 * w + 12] >> 24 > 20);
        assert_eq!(d[20 * w + 13], d[13 * w + 20]);
    }
    #[test]
    fn what_looks_the_same_has_not_changed() {
        let s = Surface::new(0, 0, vec![]);
        s.repaint(2, 1, |d| d[0] = 7);
        let (v, n) = (s.version(), crate::changes());
        s.repaint(2, 1, |d| d[0] = 7);
        assert_eq!((s.version(), crate::changes()), (v, n));
        // The same pixels in another shape, and other pixels.
        s.repaint(1, 2, |d| d[0] = 7);
        assert!(s.version() > v && s.size() == (1, 2));
        let v = s.version();
        s.repaint(1, 2, |d| d[1] = 7);
        assert!(s.version() > v && *s.data() == [0, 7]);
    }
    #[test]
    fn halves_are_the_mean() {
        let s = Surface::new(4, 2, vec![0xff000000, 0xff000000, 0, 0, 0xff000000, 0xff000000, 0, 0]);
        let (h, k) = s.fitting(2.0);
        assert_eq!((h.size(), k, h.data().clone()), ((2, 1), 0.5, vec![0xff000000, 0]));
        assert_eq!(s.fitting(1.2).1, 1.0);
    }
}
