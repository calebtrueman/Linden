//! From a tree of visuals to pixels. Each picture starts as a list of what is to be seen; compared with the list
//! before it, the list says which part of the screen has to be painted.
use crate::core::Result;
use crate::pixels::{blur, dim, over, sample, IRect, Round, Surface};
use crate::tree::{at, Brush, Clock, Compositor, Data, Interface, Kind, Node, Visual};
use crate::Graphics::Effects::IGraphicsEffect;
use crate::Vector2;
use crate::UI::Color;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

/// `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f32; 6]);
impl Affine {
    const NONE: Affine = Affine([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn shift(x: f32, y: f32) -> Affine {
        Affine([1.0, 0.0, 0.0, 1.0, x, y])
    }
    /// First `self`, then `o`.
    fn then(self, o: Affine) -> Affine {
        let ([a, b, c, d, e, f], [p, q, r, s, t, u]) = (self.0, o.0);
        Affine([a * p + b * r, a * q + b * s, c * p + d * r, c * q + d * s, e * p + f * r + t, e * q + f * s + u])
    }
    fn point(self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    fn back(self) -> Option<Affine> {
        let [a, b, c, d, e, f] = self.0;
        let k = a * d - b * c;
        (k.abs() > 1e-9).then_some(Affine([d / k, -b / k, -c / k, a / k, (c * f - d * e) / k, (b * e - a * f) / k]))
    }
    fn straight(self) -> bool {
        self.0[1].abs() < 1e-4 && self.0[2].abs() < 1e-4
    }
    fn bounds(self, x0: f32, y0: f32, x1: f32, y1: f32) -> (f32, f32, f32, f32) {
        let p = [self.point(x0, y0), self.point(x1, y0), self.point(x0, y1), self.point(x1, y1)];
        let m = |f: fn(f32, f32) -> f32, i: usize| p.iter().map(|p| if i == 0 { p.0 } else { p.1 }).reduce(f).unwrap_or(0.0);
        (m(f32::min, 0), m(f32::min, 1), m(f32::max, 0), m(f32::max, 1))
    }
    fn round(self, x: f32, y: f32, w: f32, h: f32, r: f32) -> Round {
        let (x0, y0, x1, y1) = self.bounds(x, y, x + w, y + h);
        Round { x0, y0, x1, y1, r: r * (self.0[0].abs() + self.0[3].abs()) / 2.0 }
    }
    /// How many pixels of the source one of the screen steps over.
    pub fn step(self) -> f32 {
        let [a, b, c, d, ..] = self.0;
        a.hypot(b).min(c.hypot(d))
    }
}

pub type Lut = Rc<[u32; 256]>;

/// Where a colour comes from. All transforms lead from the screen into the brush.
#[derive(Clone)]
pub enum Paint {
    Solid(u32),
    /// The last number of a gradient is the same for the same colours. The colour goes along `(x, y)`; `[a, b, c]` gives the way as `a x + b y + c`.
    Linear([f32; 3], Lut, u64),
    Radial(Affine, Lut, u64),
    Picture(Affine, Rc<Surface>),
    Nine(Affine, Rc<Surface>, f32, f32, f32),
    Mask(Box<(Paint, Paint)>),
    /// Makes room for what is behind the window.
    Hole,
    /// Blurs what is below.
    Frost(f32),
}

/// One thing to be seen. What comes later lies above.
pub struct Item {
    pub paint: Paint,
    pub bounds: IRect,
    pub opacity: f32,
    /// Only what is inside of these is there, or with `true` only what is outside.
    pub cuts: Vec<(Round, bool)>,
    key: u64,
}

struct Hash2(u64);
impl Hasher for Hash2 {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for c in b.chunks(8) {
            let mut x = [0; 8];
            x[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(x));
        }
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 ^= self.0 >> 29;
    }
}
impl Hash2 {
    fn nums(&mut self, v: &[f32]) {
        v.iter().for_each(|x| self.write_u32(x.to_bits()));
    }
}

impl Paint {
    fn hash(&self, h: &mut Hash2) {
        std::mem::discriminant(self).hash(h);
        match self {
            Paint::Solid(c) => h.write_u32(*c),
            Paint::Linear(v, _, k) => {
                h.nums(v);
                h.write_u64(*k);
            }
            Paint::Radial(m, _, k) => {
                h.nums(&m.0);
                h.write_u64(*k);
            }
            Paint::Picture(m, s) => {
                h.nums(&m.0);
                h.write_u64(s.version());
            }
            Paint::Nine(m, s, w, t, i) => {
                h.nums(&m.0);
                h.nums(&[*w, *t, *i]);
                h.write_u64(s.version());
            }
            Paint::Mask(m) => {
                m.0.hash(h);
                m.1.hash(h);
            }
            Paint::Hole => {}
            Paint::Frost(s) => h.nums(&[*s]),
        }
    }
    /// The colours of a row that begins at `x`.
    fn row(&self, x: i32, y: i32, out: &mut [u32], spare: &mut Vec<u32>) {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let last = |t: f32| (t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize;
        match self {
            Paint::Solid(c) => out.fill(*c),
            Paint::Hole => out.fill(0xff000000),
            Paint::Frost(_) => {}
            Paint::Linear([a, b, c], lut, _) => {
                let t = a * fx + b * fy + c;
                if *a == 0.0 {
                    return out.fill(lut[last(t)]);
                }
                out.iter_mut().enumerate().for_each(|(i, p)| *p = lut[last(t + a * i as f32)]);
            }
            Paint::Radial(m, lut, _) => {
                let (u, v) = m.point(fx, fy);
                out.iter_mut().enumerate().for_each(|(i, p)| *p = lut[last((u + m.0[0] * i as f32).hypot(v + m.0[1] * i as f32))]);
            }
            Paint::Picture(m, s) => {
                let (w, h) = (s.size().0 as i32, s.size().1 as i32);
                let [a, b, _, d, e, f] = m.0;
                let whole = |v: f32| (v - v.round()).abs() < 1.0 / 64.0;
                if m.straight() && (a - 1.0).abs() < 1e-4 && (d - 1.0).abs() < 1e-4 && whole(e) && whole(f) {
                    let (sx, sy) = (x + e.round() as i32, y + f.round() as i32);
                    out.fill(0);
                    if sy < 0 || sy >= h {
                        return;
                    }
                    let data = s.data();
                    let (from, to) = ((-sx).max(0), (w - sx).min(out.len() as i32));
                    if to > from {
                        let at = (sy * w + sx + from) as usize;
                        out[from as usize..to as usize].copy_from_slice(&data[at..at + (to - from) as usize]);
                    }
                    return;
                }
                let (s, k) = s.fitting(m.step());
                let (w, h) = (s.size().0 as i32, s.size().1 as i32);
                let data = s.data();
                let (u, v) = m.point(fx, fy);
                out.iter_mut().enumerate().for_each(|(i, p)| *p = sample(&data, w, h, (u + a * i as f32) * k, (v + b * i as f32) * k, false));
            }
            Paint::Nine(m, s, w, h, inset) => {
                let (sw, sh) = (s.size().0 as i32, s.size().1 as i32);
                let side = |v: f32, len: f32, n: i32| {
                    let near = v.min(len - v);
                    let t = near.min(*inset + 0.5);
                    if v <= len / 2.0 {
                        t
                    } else {
                        n as f32 - t
                    }
                };
                let data = s.data();
                let (u, v) = m.point(fx, fy);
                let ty = side(v, *h, sh);
                let mut before = (f32::MIN, 0);
                for (i, p) in out.iter_mut().enumerate() {
                    let tx = side(u + m.0[0] * i as f32, *w, sw);
                    if tx != before.0 {
                        before = (tx, sample(&data, sw, sh, tx, ty, true));
                    }
                    *p = before.1;
                }
            }
            Paint::Mask(m) => {
                m.0.row(x, y, out, spare);
                let mut mask = std::mem::take(spare);
                mask.clear();
                mask.resize(out.len(), 0);
                m.1.row(x, y, &mut mask, spare);
                out.iter_mut().zip(&mask).for_each(|(p, m)| *p = dim(*p, (m >> 24) + (m >> 31)));
                *spare = mask;
            }
        }
    }
}

/// What a picture of the screen needs.
pub struct Frame {
    /// The parts that look different from the picture before.
    pub damage: Vec<IRect>,
    /// When it will look different by itself. In the past or now: with the next picture.
    pub next: Option<Instant>,
    /// Where the screen behind should be blurred, if that changed.
    pub blur: Option<Vec<IRect>>,
}

/// A still picture that lies above everything, such as the one of a window.
#[derive(Clone)]
pub struct Picture {
    pub surface: Rc<Surface>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

/// One window with a tree in it.
#[derive(Default)]
pub struct Stage {
    root: RefCell<Option<Rc<Node>>>,
    pictures: RefCell<Vec<Picture>>,
    items: RefCell<Vec<Item>>,
    blur: RefCell<Vec<IRect>>,
    ramps: RefCell<HashMap<u64, Lut>>,
    shadows: RefCell<Vec<(u64, u32, Rc<Surface>)>>,
    seen: Cell<u64>,
}

thread_local!(static STAGES: RefCell<HashMap<isize, Rc<Stage>>> = RefCell::default());

/// The stage of a window, made when it is first asked for.
pub fn stage(window: isize) -> Rc<Stage> {
    STAGES.with_borrow_mut(|s| s.entry(window).or_default().clone())
}

pub struct ICompositorDesktopInterop;
impl From<Compositor> for ICompositorDesktopInterop {
    fn from(_: Compositor) -> Self {
        Self
    }
}
impl ICompositorDesktopInterop {
    /// # Safety
    /// None is needed here; the one of Windows does.
    pub unsafe fn CreateDesktopWindowTarget(&self, window: crate::Win32::Foundation::HWND, _top: bool) -> Result<DesktopWindowTarget> {
        Ok(DesktopWindowTarget(window.0))
    }
}
/// Ties a tree to a window for as long as it lives.
pub struct DesktopWindowTarget(isize);
impl DesktopWindowTarget {
    pub fn SetRoot(&self, v: &impl Interface) -> Result<()> {
        *stage(self.0).root.borrow_mut() = Some(v.cast::<Visual>()?.node().clone());
        crate::mark();
        Ok(())
    }
}
impl Drop for DesktopWindowTarget {
    fn drop(&mut self) {
        let _ = STAGES.try_with(|s| s.try_borrow_mut().map(|mut s| s.remove(&self.0)));
    }
}

struct Walk<'a> {
    stage: &'a Stage,
    clock: &'a Clock,
    screen: IRect,
    items: Vec<Item>,
    blur: Vec<IRect>,
}

fn premultiplied(c: [f32; 4]) -> u32 {
    let q = |v: f32| (v * 255.0 + 0.5) as u32;
    q(c[3]) << 24 | q(c[0] * c[3]) << 16 | q(c[1] * c[3]) << 8 | q(c[2] * c[3])
}
fn parts(c: Color) -> [f32; 4] {
    [c.R, c.G, c.B, c.A].map(|v| v as f32 / 255.0)
}

impl Walk<'_> {
    fn ramp(&self, stops: &[Rc<Node>]) -> (Lut, u64) {
        let mut s: Vec<(f32, [f32; 4])> = stops.iter().map(|n| (n.get(0, self.clock), if let Data::Stop(c) = &*n.data() { parts(*c) } else { [0.0; 4] })).collect();
        s.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut h = Hash2(7);
        s.iter().for_each(|(t, c)| {
            h.nums(&[*t]);
            h.nums(c);
        });
        let key = h.finish();
        let mut ramps = self.stage.ramps.borrow_mut();
        if ramps.len() > 200 {
            ramps.clear();
        }
        let make = || {
            let mut l = [0; 256];
            for (i, p) in l.iter_mut().enumerate() {
                let t = i as f32 / 255.0;
                let c = match s.iter().position(|x| x.0 > t) {
                    None => s.last().map_or([0.0; 4], |x| x.1),
                    Some(0) => s[0].1,
                    Some(j) => {
                        let ((a, p), (b, q)) = (s[j - 1], s[j]);
                        let k = (t - a) / (b - a);
                        [0, 1, 2, 3].map(|n| p[n] + (q[n] - p[n]) * k)
                    }
                };
                *p = premultiplied(c);
            }
            Rc::new(l)
        };
        (ramps.entry(key).or_insert_with(make).clone(), key)
    }
    /// `back` leads from the screen to the thing with the brush, which is `w` by `h` and begins at `(x, y)`.
    fn paint(&self, n: &Rc<Node>, back: Affine, (x, y, w, h): (f32, f32, f32, f32)) -> Option<Paint> {
        let own = back.then(Affine::shift(-x, -y));
        let shift = || (n.get(at::X, self.clock), n.get(at::Y, self.clock));
        let Data::Brush(b) = &*n.data() else { return None };
        Some(match b {
            Brush::Color(c) => Paint::Solid(premultiplied(parts(*c))),
            Brush::Linear { from, to, absolute, stops } => {
                let k = if *absolute { Vector2 { X: 1.0, Y: 1.0 } } else { Vector2 { X: w, Y: h } };
                let (sx, sy) = shift();
                let (ax, ay, bx, by) = (from.X * k.X + sx, from.Y * k.Y + sy, to.X * k.X + sx, to.Y * k.Y + sy);
                let (dx, dy) = (bx - ax, by - ay);
                let len = (dx * dx + dy * dy).max(1e-9);
                let [a, b, c, d, e, f] = own.0;
                let v = [(a * dx + b * dy) / len, (c * dx + d * dy) / len, ((e - ax) * dx + (f - ay) * dy) / len];
                let (lut, key) = self.ramp(stops);
                Paint::Linear(v, lut, key)
            }
            Brush::Radial { stops } => {
                let (rx, ry) = ((w / 2.0).max(1e-3), (h / 2.0).max(1e-3));
                let (lut, key) = self.ramp(stops);
                Paint::Radial(own.then(Affine([1.0 / rx, 0.0, 0.0, 1.0 / ry, -1.0, -1.0])), lut, key)
            }
            Brush::Surface { surface, fill } => {
                let s = surface.clone()?;
                let (sx, sy) = shift();
                let (sw, sh) = s.size();
                let k = if *fill { (sw as f32 / w.max(1e-3), sh as f32 / h.max(1e-3)) } else { (1.0, 1.0) };
                Paint::Picture(own.then(Affine([k.0, 0.0, 0.0, k.1, -sx * k.0, -sy * k.1])), s)
            }
            Brush::Nine { inset, source } => {
                let Data::Brush(Brush::Surface { surface: Some(s), .. }) = &*source.as_ref()?.data() else { return None };
                Paint::Nine(own, s.clone(), w, h, *inset)
            }
            Brush::Mask { source, mask } => {
                let of = |n: &Option<Rc<Node>>| self.paint(n.as_ref()?, back, (x, y, w, h));
                Paint::Mask(Box::new((of(source)?, of(mask)?)))
            }
            Brush::Behind => Paint::Hole,
            Brush::Below => Paint::Frost(0.0),
            Brush::Effect { effect: IGraphicsEffect::Blur(s), source } => match self.paint(source.as_ref()?, back, (x, y, w, h))? {
                Paint::Frost(_) => Paint::Frost(*s),
                p => p,
            },
            // The system decides how strong the colours behind the window are.
            Brush::Effect { source, .. } => self.paint(source.as_ref()?, back, (x, y, w, h))?,
        })
    }
    fn push(&mut self, paint: Paint, area: IRect, opacity: f32, cuts: Vec<(Round, bool)>) {
        // A screen has no more shades than this, and what looks the same is not painted again.
        let opacity = (opacity * 512.0).round() / 512.0;
        let bounds = cuts.iter().filter(|c| !c.1).fold(area.and(self.screen), |b, c| b.and(c.0.bounds()));
        if bounds.empty() || opacity <= 0.002 {
            return;
        }
        let mut h = Hash2(3);
        paint.hash(&mut h);
        bounds.hash(&mut h);
        h.nums(&[opacity]);
        for (r, out) in &cuts {
            h.nums(&[r.x0, r.y0, r.x1, r.y1, r.r]);
            h.write_u32(*out as u32);
        }
        if let Paint::Hole = paint {
            if opacity >= 0.4 {
                let whole = Round { x0: bounds.x0 as f32, y0: bounds.y0 as f32, x1: bounds.x1 as f32, y1: bounds.y1 as f32, r: 0.0 };
                let shape = cuts.iter().find(|c| !c.1 && c.0.r > 0.0).map_or(whole, |c| c.0);
                self.blur.extend(shape.region().into_iter().map(|r| r.and(bounds)).filter(|r| !r.empty()));
            }
        }
        self.items.push(Item { paint, bounds, opacity, cuts, key: h.finish() });
    }
    fn rounded(&self, geo: &Node, m: Affine) -> Round {
        let v = [at::X, at::Y, at::W, at::H, at::RADIUS].map(|i| geo.get(i, self.clock));
        m.round(v[0], v[1], v[2].max(0.0), v[3].max(0.0), v[4].max(0.0))
    }
    /// The shape that a visual cuts its children to, if they are all inside a piece of glass.
    fn shape(&self, n: &Node, m: Affine) -> Option<Round> {
        let l = n.looks()?;
        let c = l.clip.clone()?;
        let shape = match &*c.data() {
            Data::Clip(Some(geo)) => Some(self.rounded(geo, m)),
            Data::Clip(None) => Some(m.round(0.0, 0.0, n.get(at::W, self.clock), n.get(at::H, self.clock), 0.0)),
            _ => None,
        };
        shape
    }
    fn place(&self, n: &Node, m: Affine) -> Affine {
        let v = |i| n.get(i, self.clock);
        let (cx, cy, turn) = (v(at::CENTRE_X), v(at::CENTRE_Y), v(at::TURN));
        let (sin, cos) = if turn == 0.0 { (0.0, 1.0) } else { turn.to_radians().sin_cos() };
        let (kx, ky) = (v(at::SCALE_X), v(at::SCALE_Y));
        Affine::shift(-cx, -cy).then(Affine([kx * cos, kx * sin, -ky * sin, ky * cos, cx + v(at::X), cy + v(at::Y)])).then(m)
    }
    fn visit(&mut self, n: &Rc<Node>, m: Affine, opacity: f32, cuts: &[(Round, bool)]) {
        let Some(l) = n.looks() else { return };
        if l.hidden {
            return;
        }
        let opacity = opacity * n.get(at::OPACITY, self.clock).clamp(0.0, 1.0);
        if opacity <= 0.002 {
            return;
        }
        let m = self.place(n, m);
        let mut cuts = cuts.to_vec();
        if let Some(s) = self.shape(n, m) {
            cuts.push((s, false));
            if s.bounds().and(self.screen).empty() {
                return;
            }
        }
        let (w, h) = (n.get(at::W, self.clock), n.get(at::H, self.clock));
        if n.kind == Kind::Shapes {
            for s in &l.children {
                self.outline(s, m, (w, h), opacity, &cuts);
            }
            return;
        }
        if let (Some(b), Some(back)) = (&l.brush, m.back()) {
            self.sprite(b, l.shadow.as_ref(), m, back, (w, h), opacity, &cuts);
        }
        for (i, c) in l.children.iter().enumerate() {
            // A shadow lies around its glass and not behind it, where it would show through.
            let nine = c.looks().is_some_and(|l| l.brush.as_ref().is_some_and(|b| matches!(&*b.data(), Data::Brush(Brush::Nine { .. }))));
            let body = l.children.get(i + 1).filter(|_| nine);
            match body.and_then(|b| self.shape(b, self.place(b, m))) {
                Some(s) => {
                    let mut cuts = cuts.clone();
                    cuts.push((s.grow(-0.5), true));
                    self.visit(c, m, opacity, &cuts);
                }
                None => self.visit(c, m, opacity, &cuts),
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn sprite(&mut self, b: &Rc<Node>, shadow: Option<&Rc<Node>>, m: Affine, back: Affine, (w, h): (f32, f32), opacity: f32, cuts: &[(Round, bool)]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(s) = shadow {
            self.shadow(s, m, (w, h), opacity, cuts);
        }
        let Some(p) = self.paint(b, back, (0.0, 0.0, w, h)) else { return };
        let mut cuts = cuts.to_vec();
        let (x0, y0, x1, y1) = m.bounds(0.0, 0.0, w, h);
        // Pictures fade at their own edges; anything else ends where the sprite does.
        if m.straight() && !matches!(p, Paint::Picture(..) | Paint::Hole | Paint::Frost(_)) {
            cuts.push((Round { x0, y0, x1, y1, r: 0.0 }, false));
        }
        if let Paint::Frost(_) = p {
            // It shows what is below, which must not have been taken away for it.
            if self.items.last().is_some_and(|i| matches!(i.paint, Paint::Hole)) {
                self.items.pop();
            }
        }
        self.push(p, IRect::around(x0, y0, x1, y1), opacity, cuts);
    }
    fn shadow(&mut self, s: &Rc<Node>, m: Affine, (w, h): (f32, f32), opacity: f32, cuts: &[(Round, bool)]) {
        let Data::Shadow { mask: Some(mask), blur: soft, offset, opacity: own } = &*s.data() else { return };
        let Data::Brush(Brush::Surface { surface: Some(src), .. }) = &*mask.data() else { return };
        let (sw, sh) = src.size();
        // Soft enough to be made a quarter as large.
        const Q: u32 = 4;
        let reach = (*soft / Q as f32).ceil() as u32 * Q;
        let key = (src.version(), soft.to_bits());
        let mut kept = self.stage.shadows.borrow_mut();
        let made = kept.iter().find(|k| (k.0, k.1) == key).map(|k| k.2.clone()).unwrap_or_else(|| {
            let (nw, nh) = (sw.div_ceil(Q) + 2 * reach / Q, sh.div_ceil(Q) + 2 * reach / Q);
            let d = src.data();
            let mut out = vec![0u32; (nw * nh) as usize];
            for y in 0..sh.div_ceil(Q) {
                for x in 0..sw.div_ceil(Q) {
                    let a = d[((y * Q + Q / 2).min(sh - 1) * sw + (x * Q + Q / 2).min(sw - 1)) as usize] >> 24;
                    out[((y + reach / Q) * nw + x + reach / Q) as usize] = a << 24;
                }
            }
            blur(&mut out, nw as usize, nh as usize, soft / 2.0 / Q as f32, false);
            let s = Surface::new(nw, nh, out);
            kept.retain(|k| k.0 + 50 > key.0);
            kept.push((key.0, key.1, s.clone()));
            s
        });
        drop(kept);
        let (kx, ky) = (w / sw as f32, h / sh as f32);
        let (x, y) = (offset.X - reach as f32 * kx, offset.Y - reach as f32 * ky);
        let (nw, nh) = made.size();
        let (bw, bh) = ((nw * Q) as f32 * kx, (nh * Q) as f32 * ky);
        let Some(back) = m.back() else { return };
        let p = Paint::Picture(back.then(Affine::shift(-x, -y)).then(Affine([1.0 / (Q as f32 * kx), 0.0, 0.0, 1.0 / (Q as f32 * ky), 0.0, 0.0])), made);
        let (x0, y0, x1, y1) = m.bounds(x, y, x + bw, y + bh);
        self.push(p, IRect::around(x0, y0, x1, y1), opacity * own, cuts.to_vec());
    }
    fn outline(&mut self, s: &Rc<Node>, m: Affine, _: (f32, f32), opacity: f32, cuts: &[(Round, bool)]) {
        let Data::Shape { geo, fill, stroke, line } = &*s.data() else { return };
        let Some(back) = m.back() else { return };
        let v = [at::X, at::Y, at::W, at::H].map(|i| geo.get(i, self.clock));
        let shape = self.rounded(geo, m);
        if shape.x1 <= shape.x0 || shape.y1 <= shape.y0 {
            return;
        }
        let area = (v[0], v[1], v[2].max(0.0), v[3].max(0.0));
        if let Some(p) = fill.as_ref().and_then(|b| self.paint(b, back, area)) {
            let mut cuts = cuts.to_vec();
            cuts.push((shape, false));
            self.push(p, shape.bounds(), opacity, cuts);
        }
        if let Some(p) = stroke.as_ref().and_then(|b| self.paint(b, back, area)) {
            let half = line * (m.0[0].abs() + m.0[3].abs()) / 4.0;
            let (outer, inner) = (shape.grow(half), shape.grow(-half));
            let mut cuts = cuts.to_vec();
            cuts.push((outer, false));
            if inner.x1 > inner.x0 && inner.y1 > inner.y0 {
                cuts.push((inner, true));
            }
            self.push(p, outer.bounds(), opacity, cuts);
        }
    }
}

impl Stage {
    pub fn show(&self, p: Vec<Picture>) {
        if !(p.is_empty() && self.pictures.borrow().is_empty()) {
            *self.pictures.borrow_mut() = p;
            crate::mark();
        }
    }
    /// Whether the tree was changed since the last picture. What moves by itself is not a change.
    /// Where the screen behind should be blurred, as of the last frame.
    pub fn blurred(&self) -> Vec<IRect> {
        self.blur.borrow().clone()
    }
    pub fn changed(&self) -> bool {
        self.seen.get() != crate::changes()
    }
    /// See what is to be painted on a window of this size.
    pub fn compose(&self, now: Instant, w: i32, h: i32) -> Frame {
        self.seen.set(crate::changes());
        let clock = Clock::picture(now);
        let screen = IRect::new(0, 0, w, h);
        let mut walk = Walk { stage: self, clock: &clock, screen, items: vec![], blur: vec![] };
        if let Some(r) = &*self.root.borrow() {
            walk.visit(r, Affine::NONE, 1.0, &[]);
        }
        for p in &*self.pictures.borrow() {
            let (sw, sh) = p.surface.size();
            let k = (sw as f32 / p.w.max(1.0), sh as f32 / p.h.max(1.0));
            let shape = Round { x0: p.x, y0: p.y, x1: p.x + p.w, y1: p.y + p.h, r: p.radius };
            walk.push(Paint::Picture(Affine([k.0, 0.0, 0.0, k.1, -p.x * k.0, -p.y * k.1]), p.surface.clone()), shape.bounds(), 1.0, vec![(shape, false)]);
        }
        let Walk { items, blur, .. } = walk;
        let mut damage = differences(&self.items.borrow(), &items);
        // What lies below frosted glass shows on all of it.
        for i in items.iter().filter(|i| matches!(i.paint, Paint::Frost(_))) {
            if damage.iter().any(|d| d.touches(i.bounds)) {
                add(&mut damage, i.bounds);
            }
        }
        *self.items.borrow_mut() = items;
        let blur = (self.blur.replace(blur.clone()) != blur).then_some(blur);
        Frame { damage, next: clock.next(), blur }
    }
    /// The things in the last picture, for those who paint them in another way.
    pub fn items<T>(&self, f: impl FnOnce(&[Item]) -> T) -> T {
        f(&self.items.borrow())
    }
    /// Paint these parts of the last picture into `px`, whose rows are `stride` pixels apart.
    pub fn paint(&self, px: &mut [u32], stride: usize, parts: &[IRect]) {
        let items = self.items.borrow();
        let (mut line, mut spare) = (vec![], vec![]);
        for part in parts.iter().filter(|p| !p.empty()) {
            for y in part.y0..part.y1 {
                let row = y as usize * stride;
                px[row + part.x0 as usize..row + part.x1 as usize].fill(0);
            }
            for i in items.iter() {
                i.paint_on(px, stride, i.bounds.and(*part), &mut line, &mut spare);
            }
        }
    }
}

impl Item {
    fn paint_on(&self, px: &mut [u32], stride: usize, area: IRect, line: &mut Vec<u32>, spare: &mut Vec<u32>) {
        if area.empty() {
            return;
        }
        if let Paint::Frost(s) = self.paint {
            return self.frost(px, stride, area, s);
        }
        let dimmed = (self.opacity * 256.0).round() as u32;
        for y in area.y0..area.y1 {
            // Of a frame or a shadow only the rim is worth looking at.
            let (mut a, mut b) = (area.x1, area.x1);
            for (r, _) in self.cuts.iter().filter(|c| c.1) {
                let (p, q) = r.inside(y);
                if q > p && p < area.x1 && q > area.x0 {
                    (a, b) = (p.max(area.x0), q.min(area.x1));
                }
            }
            for (from, to) in [(area.x0, a), (b, area.x1)] {
                if to <= from {
                    continue;
                }
                line.clear();
                line.resize((to - from) as usize, 0);
                self.paint.row(from, y, line, spare);
                for (r, out) in &self.cuts {
                    r.cut(line, from, y, *out);
                }
                if dimmed < 256 {
                    line.iter_mut().for_each(|p| *p = dim(*p, dimmed));
                }
                let at = y as usize * stride + from as usize;
                let below = &mut px[at..at + line.len()];
                if let Paint::Hole = self.paint {
                    below.iter_mut().zip(line.iter()).for_each(|(d, s)| *d = dim(*d, 256 - ((s >> 24) + (s >> 31))));
                } else {
                    below.iter_mut().zip(line.iter()).for_each(|(d, s)| *d = over(*d, *s));
                }
            }
        }
    }
    fn frost(&self, px: &mut [u32], stride: usize, area: IRect, sigma: f32) {
        const Q: usize = 4;
        let b = self.bounds;
        let (w, h) = ((b.x1 - b.x0) as usize, (b.y1 - b.y0) as usize);
        let (nw, nh) = (w.div_ceil(Q), h.div_ceil(Q));
        let mut small = vec![0u32; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0u32; 4];
                let mut n = 0;
                for v in (y * Q..(y * Q + Q).min(h)).step_by(2) {
                    for u in (x * Q..(x * Q + Q).min(w)).step_by(2) {
                        let p = px[(b.y0 as usize + v) * stride + b.x0 as usize + u];
                        [p & 255, p >> 8 & 255, p >> 16 & 255, p >> 24].iter().zip(&mut sum).for_each(|(p, s)| *s += p);
                        n += 1;
                    }
                }
                let q = sum.map(|s| s / n);
                small[y * nw + x] = q[0] | q[1] << 8 | q[2] << 16 | q[3] << 24;
            }
        }
        blur(&mut small, nw, nh, sigma / Q as f32, true);
        let mut line = vec![0u32; (area.x1 - area.x0) as usize];
        let mut keep = line.clone();
        let dimmed = (self.opacity * 256.0).round() as u32;
        for y in area.y0..area.y1 {
            for (i, p) in line.iter_mut().enumerate() {
                let x = area.x0 + i as i32 - b.x0;
                *p = sample(&small, nw as i32, nh as i32, (x as f32 + 0.5) / Q as f32, ((y - b.y0) as f32 + 0.5) / Q as f32, true);
            }
            // It takes the place of what is below instead of lying on it.
            keep.fill(0xff000000);
            for (r, out) in &self.cuts {
                r.cut(&mut keep, area.x0, y, *out);
            }
            let at = y as usize * stride + area.x0 as usize;
            for ((d, s), k) in px[at..at + line.len()].iter_mut().zip(&line).zip(&keep) {
                let k = (((k >> 24) + (k >> 31)) * dimmed) >> 8;
                *d = dim(*d, 256 - k) + dim(*s, k);
            }
        }
    }
}

/// Add a part, joined with others when painting both together is not much more work.
fn add(list: &mut Vec<IRect>, mut r: IRect) {
    if r.empty() {
        return;
    }
    while let Some(i) = list.iter().position(|l| l.with(r).area() <= (l.area() + r.area()) * 5 / 4 + 4096) {
        r = r.with(list.swap_remove(i));
    }
    list.push(r);
    if list.len() > 12 {
        let all = list.drain(..).fold(IRect::default(), IRect::with);
        list.push(all);
    }
}

/// Where two lists look different.
fn differences(old: &[Item], new: &[Item]) -> Vec<IRect> {
    let same = |(a, b): &(&Item, &Item)| a.key == b.key;
    let head = old.iter().zip(new).take_while(same).count();
    let (old, new) = (&old[head..], &new[head..]);
    let tail = old.iter().rev().zip(new.iter().rev()).take_while(same).count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let mut out = vec![];
    let mut have: HashMap<u64, i32> = HashMap::new();
    old.iter().for_each(|i| *have.entry(i.key).or_default() += 1);
    let (mut kept, mut gone) = (vec![], have.clone());
    for i in new {
        match have.get_mut(&i.key).filter(|n| **n > 0) {
            Some(n) => {
                *n -= 1;
                *gone.entry(i.key).or_default() -= 1;
                kept.push(i.key);
            }
            None => add(&mut out, i.bounds),
        }
    }
    let mut stayed = vec![];
    for i in old {
        let n = gone.entry(i.key).or_default();
        if *n > 0 {
            *n -= 1;
            add(&mut out, i.bounds);
        } else {
            stayed.push(i);
        }
    }
    // The same things in another order look different too.
    if stayed.iter().map(|i| i.key).ne(kept.iter().copied()) {
        stayed.iter().for_each(|i| add(&mut out, i.bounds));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h;
    use crate::tree::*;
    use crate::Vector3;
    const RED: Color = Color { A: 255, R: 255, G: 0, B: 0 };
    fn sprite(c: &Compositor, x: f32, y: f32, w: f32, h: f32, col: Color) -> SpriteVisual {
        let v = c.CreateSpriteVisual().unwrap();
        v.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 }).unwrap();
        v.SetSize(Vector2 { X: w, Y: h }).unwrap();
        v.SetBrush(&c.CreateColorBrushWithColor(col).unwrap()).unwrap();
        v
    }
    fn show(s: &Stage, root: &ContainerVisual) -> Vec<u32> {
        *s.root.borrow_mut() = Some(root.node().clone());
        let mut px = vec![0; 100 * 100];
        let f = s.compose(Instant::now(), 100, 100);
        s.paint(&mut px, 100, &f.damage);
        px
    }
    #[test]
    fn only_what_changed_is_painted() {
        let c = Compositor::new().unwrap();
        let root = c.CreateContainerVisual().unwrap();
        let (a, b) = (sprite(&c, 10.0, 10.0, 10.0, 10.0, RED), sprite(&c, 80.0, 80.0, 10.0, 10.0, RED));
        root.Children().unwrap().InsertAtTop(&a).unwrap();
        root.Children().unwrap().InsertAtTop(&b).unwrap();
        let s = Stage::default();
        let px = show(&s, &root);
        assert_eq!((px[1515], px[0], px[8585]), (0xffff0000, 0, 0xffff0000));
        let now = Instant::now();
        assert!(!s.changed() && s.compose(now, 100, 100).damage.is_empty());
        b.SetOffset(Vector3 { X: 82.0, Y: 80.0, Z: 0.0 }).unwrap();
        assert!(s.changed());
        assert_eq!(s.compose(now, 100, 100).damage, [IRect::new(80, 80, 92, 90)]);
        // The other way round they look different only where they are.
        root.Children().unwrap().Remove(&a).unwrap();
        root.Children().unwrap().InsertAtTop(&a).unwrap();
        assert!(!s.compose(now, 100, 100).damage.is_empty());
    }
    #[test]
    fn painting_in_parts_is_painting_at_once() {
        let c = Compositor::new().unwrap();
        let root = c.CreateContainerVisual().unwrap();
        for i in 0..6 {
            let v = sprite(&c, 7.3 * i as f32, 9.6 * i as f32, 31.0, 22.0, Color { A: 90 + 20 * i, R: 200, G: 30 * i, B: 90 });
            v.SetOpacity(0.7).unwrap();
            root.Children().unwrap().InsertAtTop(&v).unwrap();
        }
        let s = Stage::default();
        let whole = show(&s, &root);
        let mut px = vec![0x12345678; 100 * 100];
        for y in 0..10 {
            for x in 0..10 {
                s.paint(&mut px, 100, &[IRect::new(x * 10, y * 10, x * 10 + 10, y * 10 + 10)]);
            }
        }
        assert!(px == whole);
    }
    #[test]
    fn glass_makes_a_hole_and_says_where() {
        let c = Compositor::new().unwrap();
        let root = c.CreateContainerVisual().unwrap();
        root.Children().unwrap().InsertAtTop(&sprite(&c, 0.0, 0.0, 100.0, 100.0, RED)).unwrap();
        let body = c.CreateContainerVisual().unwrap();
        let geo = c.CreateRoundedRectangleGeometry().unwrap();
        geo.SetOffset(Vector2 { X: 20.0, Y: 20.0 }).unwrap();
        geo.SetSize(Vector2 { X: 60.0, Y: 40.0 }).unwrap();
        geo.SetCornerRadius(Vector2 { X: 10.0, Y: 10.0 }).unwrap();
        body.SetClip(&c.CreateGeometricClipWithGeometry(&geo).unwrap()).unwrap();
        let glass = sprite(&c, 20.0, 20.0, 60.0, 40.0, RED);
        glass.SetBrush(&c.CreateHostBackdropBrush().unwrap()).unwrap();
        body.Children().unwrap().InsertAtTop(&glass).unwrap();
        root.Children().unwrap().InsertAtTop(&body).unwrap();
        let s = Stage::default();
        let px = show(&s, &root);
        assert_eq!((px[4050], px[2020], px[1050]), (0, 0xffff0000, 0xffff0000));
        let region = s.blur.borrow().clone();
        let area: i64 = region.iter().map(|r| r.area()).sum();
        assert!((2280..2350).contains(&area), "{area}");
        assert!(s.compose(Instant::now(), 100, 100).blur.is_none());
    }
    #[test]
    fn transforms_go_there_and_back() {
        let m = Affine([0.9, 0.3, -0.2, 1.4, 12.0, -7.0]);
        let (x, y) = m.point(3.0, 5.0);
        let (u, v) = m.back().unwrap().point(x, y);
        assert!((u - 3.0).abs() < 1e-4 && (v - 5.0).abs() < 1e-4);
    }
    #[test]
    fn a_picture_grows_around_its_centre() {
        let c = Compositor::new().unwrap();
        let root = c.CreateContainerVisual().unwrap();
        let v = c.CreateSpriteVisual().unwrap();
        let b = c.CreateSurfaceBrush().unwrap();
        b.SetSurface(&Surface::new(10, 10, vec![0xff00ff00; 100])).unwrap();
        b.SetStretch(CompositionStretch::Fill).unwrap();
        v.SetBrush(&b).unwrap();
        v.SetSize(Vector2 { X: 10.0, Y: 10.0 }).unwrap();
        v.SetOffset(Vector3 { X: 40.0, Y: 40.0, Z: 0.0 }).unwrap();
        v.SetCenterPoint(Vector3 { X: 5.0, Y: 5.0, Z: 0.0 }).unwrap();
        v.SetScale(Vector3 { X: 2.0, Y: 2.0, Z: 1.0 }).unwrap();
        root.Children().unwrap().InsertAtTop(&v).unwrap();
        let px = show(&Stage::default(), &root);
        assert_eq!((px[4545], px[3838], px[3030], px[5353]), (0xff00ff00, 0xff00ff00, 0, 0xff00ff00));
        let _ = h!("x");
    }
}
