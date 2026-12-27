//! A small vocabulary for drawing interface: rounded boxes, text, icons, rings, charts.
//! All coordinates are device-independent pixels.
use cosmic_text as ct;
use smooth_scene::{dim, over, IRect, Round};
use smooth_shapes::color::Color;
use smooth_shapes::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Mutex;
use tiny_skia as sk;

/// The few icons there are, under the numbers they have on Windows. See `res/icons.py`.
const ICONS: &[u8] = include_bytes!("../../res/icons.ttf");
/// For headings: Fraunces, in the one weight they have. It knows the letters of Western Europe.
const SERIF: &[u8] = include_bytes!("../../res/fraunces-medium.ttf");
const SERIF_NAME: &str = "Fraunces";
/// Text this large and bold is a heading.
const HEADING: f32 = 15.0;
/// From here on figures are something to look at as well: a clock, a temperature.
const DISPLAY: f32 = 28.0;
/// The sizes that text has: remarks, details, text, headings, titles, and two for what is to be seen from afar.
/// Whatever a view asks for goes to the nearest one, so that all of them have the same few.
const SCALE: [f32; 7] = [11.0, 12.0, 13.0, HEADING, 20.0, DISPLAY, 40.0];
/// How much smaller a line may be so that it still fits.
const TIGHT: f32 = 0.9;
/// The size on the scale. What is much smaller or larger than it is part of a drawing, such as a letter in place of an icon.
fn step(size: f32) -> f32 {
    if !(10.0..=44.0).contains(&size) {
        return size;
    }
    SCALE.into_iter().rev().min_by(|a, b| (a - size).abs().total_cmp(&(b - size).abs())).unwrap_or(size)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub align: Align,
    pub color: Color,
    /// Break into lines instead of ending with an ellipsis.
    pub wrap: bool,
}

static SYSTEM: Mutex<String> = Mutex::new(String::new());
/// The typeface that the desktop uses, for when the user chose none.
pub fn set_system_family(name: &str) {
    if let Ok(mut s) = SYSTEM.lock() {
        *s = name.into();
    }
}

/// Fonts; the same for every device.
pub struct Shared {
    fonts: RefCell<Fonts>,
    family: RefCell<String>,
    /// Headings in the serif face, unless the user has chosen a typeface of their own.
    serif: Cell<bool>,
    /// The language of the texts. It decides which typeface stands in for signs that the chosen one does not have.
    locale: RefCell<String>,
    widths: RefCell<Widths>,
    /// Texts that did not fit where they were drawn, once somebody asked for them.
    cut: RefCell<Option<std::collections::BTreeSet<String>>>,
}
struct Fonts {
    system: ct::FontSystem,
    glyphs: ct::SwashCache,
    /// By font, number and size: what `glyphs` cannot draw.
    emoji: HashMap<(ct::fontdb::ID, u16, u32), Option<ct::SwashImage>>,
    laid: HashMap<Wish, Rc<Laid>>,
}

/// A text as it was asked for: the size, how many pixels a unit has, the room as bits, the weight, and whether it is
/// broken into lines.
type Wish = (String, [u32; 4], u16, bool);
/// Where the letters of a text go. Finding that out takes far longer than drawing them, and most of what is drawn was
/// there before.
struct Laid {
    h: f32,
    lines: Vec<Line>,
}
struct Line {
    w: f32,
    /// How far down its letters stand.
    y: f32,
    /// The space it begins with, which is not to be seen.
    gap: f32,
    glyphs: Vec<ct::LayoutGlyph>,
}
impl Laid {
    fn new(b: &ct::Buffer) -> Laid {
        let mut line = None;
        let one = |run: ct::LayoutRun| {
            // The space at which a line was broken belongs to neither half.
            let broken = line.replace(run.line_i) == Some(run.line_i) && !run.rtl;
            let gap = run.glyphs.iter().find(|g| !run.text[g.start..g.end].trim().is_empty()).map_or(0.0, |g| if broken { g.x } else { 0.0 });
            Line { w: run.line_w, y: run.line_y, gap, glyphs: run.glyphs.to_vec() }
        };
        Laid { h: extent(b).1, lines: b.layout_runs().map(one).collect() }
    }
}
/// So many texts are kept, and so many pictures of letters, which are a few hundred bytes each. A panel shows some 60
/// texts with 200 different letters.
const TEXTS: usize = 600;
const LETTERS: usize = 2500;

/// The size of a line of text, by its text, size and weight.
type Widths = HashMap<(String, u32, u16), (f32, f32)>;

/// How high a line is, in sizes of its letters.
const LINE: f32 = 1.34;

/// The fonts of the system. To look into all of them takes a while, so it is done once, for the bar and the desktop.
fn all_fonts() -> ct::fontdb::Database {
    static ALL: Mutex<Option<ct::fontdb::Database>> = Mutex::new(None);
    let load = || {
        let mut db = ct::fontdb::Database::new();
        db.load_system_fonts();
        db.load_font_data(SERIF.to_vec());
        db
    };
    ALL.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(load).clone()
}
/// Begin with that while something else is going on.
pub fn warm() {
    let _ = std::thread::Builder::new().name("fonts".into()).spawn(|| drop(all_fonts()));
}
fn system(locale: &str) -> ct::FontSystem {
    let db = all_fonts();
    ct::FontSystem::new_with_locale_and_db(if locale.is_empty() { "en-US".into() } else { locale.into() }, db)
}

impl Shared {
    pub(crate) fn new() -> Self {
        let s = Self {
            fonts: RefCell::new(Fonts { system: system(""), glyphs: ct::SwashCache::new(), emoji: HashMap::new(), laid: HashMap::new() }),
            family: Default::default(),
            serif: Default::default(),
            locale: Default::default(),
            widths: Default::default(),
            cut: Default::default(),
        };
        s.set_family("");
        s
    }
    /// Empty name: the system's own typeface.
    pub fn set_family(&self, name: &str) {
        let own = SYSTEM.lock().map(|s| s.clone()).unwrap_or_default();
        let known = [name, &own, "Inter", "Noto Sans", "Adwaita Sans", "Red Hat Text", "DejaVu Sans"].into_iter().find(|n| !n.is_empty() && self.has_family(n));
        *self.family.borrow_mut() = known.unwrap_or("sans-serif").into();
        self.serif.set(name.is_empty() || known != Some(name));
        self.widths.borrow_mut().clear();
        self.fonts.borrow_mut().laid.clear();
    }
    /// Texts that were drawn since the last call and had to be cut. Nothing is collected before the first one.
    pub fn cut(&self) -> Vec<String> {
        self.cut.replace(Some(Default::default())).into_iter().flatten().collect()
    }
    /// A tag such as `ja-JP`.
    pub fn set_locale(&self, tag: &str) {
        if *self.locale.borrow() != tag {
            *self.locale.borrow_mut() = tag.into();
            let mut f = self.fonts.borrow_mut();
            let old = std::mem::replace(&mut f.system, ct::FontSystem::new_with_locale_and_db("en".into(), Default::default()));
            // Reading all fonts again takes longer than handing them over.
            f.system = ct::FontSystem::new_with_locale_and_db(tag.into(), old.into_locale_and_db().1);
            f.laid.clear();
            self.widths.borrow_mut().clear();
        }
    }
    pub fn has_family(&self, name: &str) -> bool {
        self.fonts.borrow().system.db().faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
    }
    pub(crate) fn trim(&self) {
        // Letters and texts stay: they are small, and the next panel is there at once.
        self.fonts.borrow_mut().emoji.clear();
    }
    /// A text, laid out for `size` pixels with `k` of them to a unit. What does not fit on its line ends with an ellipsis.
    fn laid(&self, f: &mut Fonts, text: &str, (size, k): (f32, f32), weight: u16, wrap: bool, room: (f32, f32)) -> Rc<Laid> {
        let wish = (text.to_string(), [size, k, room.0, room.1].map(f32::to_bits), weight, wrap);
        if let Some(l) = f.laid.get(&wish) {
            return l.clone();
        }
        let mut b = self.layout(&mut f.system, text, size, k, weight, wrap, wrap.then_some((room.0 + 0.5, room.1)));
        if !wrap && extent(&b).0 > room.0 + 0.5 {
            // A little smaller is better than cut short. In both places, so that a heading stays one.
            b = self.layout(&mut f.system, text, size * TIGHT, k * TIGHT, weight, false, None);
            if extent(&b).0 > room.0 + 0.5 {
                b = self.layout(&mut f.system, text, size, k, weight, false, Some((room.0, size * LINE)));
            }
        }
        let l = Rc::new(Laid::new(&b));
        if f.laid.len() >= TEXTS {
            f.laid.clear();
        }
        f.laid.insert(wish, l.clone());
        l
    }
    /// Small figures stay in the other face, where all are of equal width. So does what the serif could only write in part.
    fn is_heading(&self, text: &str, size: f32, weight: u16) -> bool {
        let known = |c: char| matches!(c, ' '..='~' | '\u{a0}'..='\u{ff}' | 'ı' | 'Œ' | 'œ' | '–' | '—' | '‘'..='‚' | '“'..='„' | '…' | '‹' | '›' | '€' | '™');
        let begins = |c: char| c.is_alphabetic() || size >= DISPLAY - 0.01 && (c.is_ascii_digit() || c == '-');
        self.serif.get() && size >= HEADING - 0.01 && weight >= 600 && text.starts_with(begins) && text.chars().all(known)
    }
    /// Lines of text; with a room, broken or cut to fit it.
    /// `k`: how many pixels a unit has here. A heading is one by its size in units.
    #[allow(clippy::too_many_arguments)]
    fn layout(&self, f: &mut ct::FontSystem, text: &str, size: f32, k: f32, weight: u16, wrap: bool, room: Option<(f32, f32)>) -> ct::Buffer {
        let mut b = ct::Buffer::new_empty(ct::Metrics::new(size, (size * LINE).round().max(1.0)));
        b.set_wrap(if wrap { ct::Wrap::WordOrGlyph } else { ct::Wrap::None });
        if let Some((w, h)) = room {
            b.set_size(Some(w), None);
            if h.is_finite() {
                b.set_ellipsize(ct::Ellipsize::End(ct::EllipsizeHeightLimit::Height(h.max(size * LINE))));
            }
        }
        // Figures of equal width, so clocks and percentages do not wobble.
        let mut features = ct::FontFeatures::new();
        features.enable(ct::FeatureTag::new(b"tnum"));
        let family = self.family.borrow();
        let (family, weight) = if self.is_heading(text, size / k, weight) { (SERIF_NAME, 500) } else { (family.as_str(), weight) };
        let attrs = ct::Attrs::new().family(ct::Family::Name(family)).weight(ct::Weight(weight)).font_features(features);
        if text.contains(COLOURED) {
            // Some typefaces have a sun or a cloud of their own, in black and white.
            let colour = ct::Attrs::new().family(ct::Family::Name("Noto Color Emoji"));
            b.set_rich_text(coloured(text).into_iter().map(|(s, on)| (s, if on { colour.clone() } else { attrs.clone() })), &attrs, ct::Shaping::Advanced, None);
        } else {
            b.set_text(text, &attrs, ct::Shaping::Advanced, None);
        }
        b.shape_until_scroll(f, false);
        b
    }
    /// Width and height of one line, or of a wrapped paragraph.
    pub fn measure(&self, text: &str, size: f32, weight: u16, wrap: Option<f32>) -> (f32, f32) {
        let size = step(size);
        let key = (text.to_string(), (size * 100.0) as u32, weight);
        if let Some(m) = self.widths.borrow().get(&key).filter(|_| wrap.is_none()) {
            return *m;
        }
        let b = self.layout(&mut self.fonts.borrow_mut().system, text, size, 1.0, weight, wrap.is_some(), wrap.map(|w| (w, f32::INFINITY)));
        let out = extent(&b);
        if wrap.is_none() {
            let mut w = self.widths.borrow_mut();
            if w.len() > 2000 {
                w.clear();
            }
            w.insert(key, out);
        }
        out
    }
    /// Which character is at `x`.
    pub fn char_at(&self, text: &str, size: f32, weight: u16, x: f32) -> usize {
        let b = self.layout(&mut self.fonts.borrow_mut().system, text, step(size), 1.0, weight, false, None);
        let at = b.hit(x, 1.0).map_or(0, |c| c.index);
        text.char_indices().take_while(|(i, _)| *i < at).count()
    }
}
/// Behind a sign that is to be drawn as a coloured picture.
const COLOURED: char = '\u{fe0f}';
/// The text in parts, and whether each is such a sign.
fn coloured(text: &str) -> Vec<(&str, bool)> {
    let (mut out, mut from) = (vec![], 0);
    let mut last = 0;
    for (i, c) in text.char_indices() {
        if c == COLOURED && i > from {
            if last > from {
                out.push((&text[from..last], false));
            }
            from = i + c.len_utf8();
            out.push((&text[last..from], true));
        }
        last = i;
    }
    if from < text.len() {
        out.push((&text[from..], false));
    }
    out
}
fn extent(b: &ct::Buffer) -> (f32, f32) {
    b.layout_runs().fold((0.0, 0.0), |(w, h): (f32, f32), r| (w.max(r.glyphs.iter().map(|g| g.x + g.w).fold(r.line_w, f32::max)), h + r.line_height))
}

/// An image in main memory.
pub struct Bitmap {
    pub w: u32,
    pub h: u32,
    /// Premultiplied BGRA.
    pub bgra: Vec<u8>,
    /// As large as it was last drawn.
    sized: RefCell<Option<Sized>>,
}

/// The size and the pixels.
type Sized = (u32, u32, Rc<Vec<u32>>);

impl Bitmap {
    pub fn new(w: u32, h: u32, bgra: Vec<u8>) -> Rc<Bitmap> {
        assert_eq!(bgra.len(), (w * h * 4) as usize);
        Rc::new(Bitmap { w, h, bgra, sized: RefCell::new(None) })
    }
    /// Blue, green, red and opacity in one number for each pixel.
    pub fn pixels(&self) -> Vec<u32> {
        self.bgra.as_chunks().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
    }
    fn at_size(&self, w: u32, h: u32) -> Rc<Vec<u32>> {
        let mut kept = self.sized.borrow_mut();
        match &*kept {
            Some((a, b, d)) if (*a, *b) == (w, h) => d.clone(),
            _ => {
                let d = Rc::new(if (w, h) == (self.w, self.h) { self.pixels() } else { resize(&self.bgra, self.w, self.h, w, h) });
                *kept = Some((w, h, d.clone()));
                d
            }
        }
    }
}

/// A picture as large as it has to be to cover `to`, without what sticks out.
pub fn cover(bgra: &[u8], (w, h): (u32, u32), to: (u32, u32)) -> Vec<u32> {
    // A photo has many times the pixels of the screen. Halving it first costs little and cannot be seen.
    if w >= to.0 * 2 && h >= to.1 * 2 && to.0 > 0 && to.1 > 0 {
        return cover(&halve(bgra, w as usize), (w / 2, h / 2), to);
    }
    let k = (to.0 as f32 / w as f32).max(to.1 as f32 / h as f32);
    let (cw, ch) = (((w as f32 * k).round() as u32).max(to.0), ((h as f32 * k).round() as u32).max(to.1));
    let all = if (cw, ch) == (w, h) { bgra.as_chunks().0.iter().map(|c| u32::from_le_bytes(*c)).collect() } else { resize(bgra, w, h, cw, ch) };
    let (x, y) = (((cw - to.0) / 2) as usize, ((ch - to.1) / 2) as usize);
    all.chunks(cw as usize).skip(y).take(to.1 as usize).flat_map(|r| &r[x..x + to.0 as usize]).copied().collect()
}

/// Every four pixels become one.
fn halve(d: &[u8], w: usize) -> Vec<u8> {
    let (to, line) = (w / 2 * 4, w * 4);
    let rows = d.len() / line / 2;
    let mut out = vec![0; to * rows];
    in_bands(&mut out, to, |first, band| {
        for (y, out) in band.chunks_exact_mut(to).enumerate() {
            let (a, b) = d[(first + y) * 2 * line..][..2 * line].split_at(line);
            for ((o, a), b) in out.as_chunks_mut::<4>().0.iter_mut().zip(a.as_chunks::<8>().0).zip(b.as_chunks::<8>().0) {
                for i in 0..4 {
                    o[i] = ((a[i] as u16 + a[i + 4] as u16 + b[i] as u16 + b[i + 4] as u16 + 2) / 4) as u8;
                }
            }
        }
    });
    out
}
/// Fill lines of `line` values, on several cores when there are many. `f` gets the number of its first line.
fn in_bands<T: Send>(out: &mut [T], line: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let cores = if out.len() < 1 << 20 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get().min(4)) };
    let rows = (out.len() / line.max(1)).div_ceil(cores).max(1);
    if cores == 1 {
        return f(0, out);
    }
    std::thread::scope(|s| {
        for (i, band) in out.chunks_mut(rows * line).enumerate() {
            let f = &f;
            s.spawn(move || f(i * rows, band));
        }
    });
}

/// How much of which pixels goes into each of `to` pixels.
fn weights(from: u32, to: u32) -> Vec<(usize, Vec<f32>)> {
    let k = from as f32 / to as f32;
    let wide = k.max(1.0);
    // Catmull-Rom: sharp, and exact where nothing changes.
    let cubic = |x: f32| {
        let x = x.abs();
        match x {
            _ if x < 1.0 => 1.5 * x * x * x - 2.5 * x * x + 1.0,
            _ if x < 2.0 => -0.5 * x * x * x + 2.5 * x * x - 4.0 * x + 2.0,
            _ => 0.0,
        }
    };
    let one = |i: u32| {
        let c = (i as f32 + 0.5) * k - 0.5;
        let (a, b) = ((c - 2.0 * wide).ceil().max(0.0) as usize, ((c + 2.0 * wide).floor() as usize).min(from as usize - 1));
        let w: Vec<f32> = (a..=b).map(|j| cubic((j as f32 - c) / wide)).collect();
        let sum: f32 = w.iter().sum();
        (a, w.into_iter().map(|v| v / sum).collect())
    };
    (0..to).map(one).collect()
}
fn resize(d: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u32> {
    if w == 0 || h == 0 {
        return vec![0; (nw * nh) as usize];
    }
    let (across, down) = (weights(w, nw), weights(h, nh));
    let (w, n) = (w as usize, nw as usize);
    let mut mid = vec![[0f32; 4]; n * h as usize];
    in_bands(&mut mid, n, |first, band| {
        for (row, out) in d[first * w * 4..].chunks_exact(w * 4).zip(band.chunks_exact_mut(n)) {
            for ((from, ws), o) in across.iter().zip(out) {
                for (p, k) in row[from * 4..].as_chunks::<4>().0.iter().zip(ws) {
                    (0..4).for_each(|i| o[i] += p[i] as f32 * k);
                }
            }
        }
    });
    let mut out = vec![0; n * nh as usize];
    in_bands(&mut out, n, |first, band| {
        let mut sum = vec![[0f32; 4]; n];
        for ((from, ws), out) in down[first..].iter().zip(band.chunks_exact_mut(n)) {
            sum.fill([0.0; 4]);
            for (j, k) in ws.iter().enumerate() {
                let row = &mid[(from + j) * n..][..n];
                sum.iter_mut().zip(row).for_each(|(s, p)| (0..4).for_each(|i| s[i] += p[i] * k));
            }
            for (o, s) in out.iter_mut().zip(&sum) {
                let a = s[3].clamp(0.0, 255.0);
                let q = |v: f32| (v.clamp(0.0, a) + 0.5) as u32;
                *o = q(s[3]) << 24 | q(s[2]) << 16 | q(s[1]) << 8 | q(s[0]);
            }
        }
    });
    out
}

/// The pixels that painters draw on.
pub(crate) struct Canvas<'a> {
    px: RefCell<&'a mut [u32]>,
    w: i32,
    h: i32,
}
impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u32], (w, h): (u32, u32)) -> Self {
        Canvas { px: RefCell::new(px), w: w as i32, h: h as i32 }
    }
}

pub struct Painter<'a> {
    canvas: &'a Canvas<'a>,
    shared: &'a Shared,
    /// Where it begins on the canvas, in pixels.
    origin: (f32, f32),
    pub scale: f32,
    pub size: (f32, f32),
    /// What can be seen of the area; anything outside is not worth drawing.
    seen: Rect,
    /// The same in pixels of the canvas.
    limit: Cell<IRect>,
    clips: Vec<(Rect, IRect)>,
}

fn pixel(c: Color) -> u32 {
    let a = c.a.clamp(0.0, 1.0);
    let q = |v: f32| (v.clamp(0.0, 1.0) * a * 255.0 + 0.5) as u32;
    q(1.0) << 24 | q(c.r) << 16 | q(c.g) << 8 | q(c.b)
}
fn lines(stops: &[(f32, Color)], t: f32) -> u32 {
    match stops.iter().position(|s| s.0 > t) {
        None => stops.last().map_or(0, |s| pixel(s.1)),
        Some(0) => pixel(stops[0].1),
        Some(i) => {
            let ((a, p), (b, q)) = (stops[i - 1], stops[i]);
            let k = (t - a) / (b - a);
            let m = |x: f32, y: f32| x + (y - x) * k;
            pixel(Color { r: m(p.r, q.r), g: m(p.g, q.g), b: m(p.b, q.b), a: m(p.a, q.a) })
        }
    }
}

impl<'a> Painter<'a> {
    pub(crate) fn new(canvas: &'a Canvas<'a>, shared: &'a Shared, origin: (f32, f32), scale: f32, size: (f32, f32)) -> Self {
        Self { canvas, shared, origin, scale, size, seen: rect(0.0, 0.0, size.0, size.1), limit: Cell::new(IRect::new(0, 0, canvas.w, canvas.h)), clips: vec![] }
    }
    pub fn shared(&self) -> &'a Shared {
        self.shared
    }
    pub fn area(&self) -> Rect {
        rect(0.0, 0.0, self.size.0, self.size.1)
    }
    /// Whether any of `a` shows.
    pub fn sees(&self, a: Rect) -> bool {
        a.x < self.seen.right() && a.right() > self.seen.x && a.y < self.seen.bottom() && a.bottom() > self.seen.y
    }
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.origin.0 + x * self.scale, self.origin.1 + y * self.scale)
    }
    fn round(&self, a: Rect, radius: f32) -> Round {
        let ((x0, y0), (x1, y1)) = (self.at(a.x, a.y), self.at(a.right(), a.bottom()));
        Round { x0, y0, x1, y1, r: radius.min(a.w / 2.0).min(a.h / 2.0).max(0.0) * self.scale }
    }
    /// Fill a shape row by row. `color` gives the colours of a row that begins at `x`.
    fn rows(&self, shape: Round, hole: Option<Round>, color: impl Fn(i32, i32, &mut [u32])) {
        let b = shape.bounds().and(self.limit.get());
        if b.empty() {
            return;
        }
        let mut px = self.canvas.px.borrow_mut();
        let mut line = vec![0; (b.x1 - b.x0) as usize];
        for y in b.y0..b.y1 {
            color(b.x0, y, &mut line);
            shape.cut(&mut line, b.x0, y, false);
            if let Some(h) = hole {
                h.cut(&mut line, b.x0, y, true);
            }
            let at = (y * self.canvas.w + b.x0) as usize;
            px[at..at + line.len()].iter_mut().zip(&line).for_each(|(d, s)| *d = over(*d, *s));
        }
    }
    pub fn fill(&self, a: Rect, radius: f32, col: Color) {
        if col.a <= 0.0 || a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let p = pixel(col);
        self.rows(self.round(a, radius), None, |_, _, l| l.fill(p));
    }
    pub fn fill_gradient(&self, a: Rect, radius: f32, stops: &[(f32, Color)], horizontal: bool) {
        if a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let r = self.round(a, radius);
        self.rows(r, None, |x, y, l| {
            if horizontal {
                l.iter_mut().enumerate().for_each(|(i, p)| *p = lines(stops, ((x + i as i32) as f32 + 0.5 - r.x0) / (r.x1 - r.x0)));
            } else {
                l.fill(lines(stops, (y as f32 + 0.5 - r.y0) / (r.y1 - r.y0)));
            }
        });
    }
    pub fn stroke(&self, a: Rect, radius: f32, width: f32, col: Color) {
        if a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let (p, shape) = (pixel(col), self.round(a, radius));
        let inner = shape.grow(-width * self.scale);
        self.rows(shape, (inner.x1 > inner.x0 && inner.y1 > inner.y0).then_some(inner), |_, _, l| l.fill(p));
    }
    pub fn circle(&self, x: f32, y: f32, radius: f32, col: Color) {
        self.fill(rect(x - radius, y - radius, radius * 2.0, radius * 2.0), radius, col);
    }
    /// Draw something of any shape: a path in pixels of the canvas, filled, or drawn as a round line.
    fn path(&self, p: &sk::Path, line: Option<f32>, colors: sk::Shader) {
        let b = p.bounds();
        let w = line.unwrap_or(0.0);
        let area = IRect::around(b.left() - w, b.top() - w, b.right() + w, b.bottom() + w).and(self.limit.get());
        if area.empty() {
            return;
        }
        let Some(mut m) = sk::Pixmap::new((area.x1 - area.x0) as u32, (area.y1 - area.y0) as u32) else { return };
        let paint = sk::Paint { shader: colors, anti_alias: true, ..Default::default() };
        let t = sk::Transform::from_translate(-area.x0 as f32, -area.y0 as f32);
        match line {
            Some(width) => m.stroke_path(p, &paint, &sk::Stroke { width, line_cap: sk::LineCap::Round, line_join: sk::LineJoin::Round, ..Default::default() }, t, None),
            None => m.fill_path(p, &paint, sk::FillRule::Winding, t, None),
        }
        let mut px = self.canvas.px.borrow_mut();
        for (y, row) in (area.y0..).zip(m.data().chunks_exact(m.width() as usize * 4)) {
            let at = (y * self.canvas.w + area.x0) as usize;
            for (d, s) in px[at..].iter_mut().zip(row.as_chunks().0) {
                *d = over(*d, u32::from_le_bytes(*s));
            }
        }
    }
    /// Red and blue change places, so that what is painted has the order of the canvas.
    fn ink(c: Color) -> sk::Color {
        let q = |v: f32| v.clamp(0.0, 1.0);
        sk::Color::from_rgba(q(c.b), q(c.g), q(c.r), q(c.a)).unwrap_or(sk::Color::TRANSPARENT)
    }
    /// An arc from twelve o'clock, clockwise; `from` and `to` in 0..=1.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&self, x: f32, y: f32, radius: f32, width: f32, from: f32, to: f32, col: Color) {
        let len = (to - from).clamp(0.0, 1.0);
        if len <= 0.002 {
            return;
        }
        if len >= 0.999 {
            let r = radius + width / 2.0;
            return self.stroke(rect(x - r, y - r, r * 2.0, r * 2.0), r, width, col);
        }
        let ((cx, cy), r) = (self.at(x, y), radius * self.scale);
        // Pieces short enough for a curve to be a circle.
        let n = (len * 12.0).ceil() as usize;
        let step = len / n as f32 * std::f32::consts::TAU;
        let bend = 4.0 / 3.0 * (step / 4.0).tan() * r;
        let mut p = sk::PathBuilder::new();
        for i in 0..=n {
            let (s, c) = (from * std::f32::consts::TAU + i as f32 * step).sin_cos();
            let (px, py) = (cx + r * s, cy - r * c);
            if i == 0 {
                p.move_to(px, py);
            } else {
                let (s0, c0) = (from * std::f32::consts::TAU + (i - 1) as f32 * step).sin_cos();
                p.cubic_to(cx + r * s0 + bend * c0, cy - r * c0 + bend * s0, px - bend * c, py - bend * s, px, py);
            }
        }
        if let Some(p) = p.finish() {
            self.path(&p, Some(width * self.scale), sk::Shader::SolidColor(Self::ink(col)));
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn ring(&self, x: f32, y: f32, radius: f32, width: f32, value: f32, col: Color, track: Color) {
        self.arc(x, y, radius, width, 0.0, 1.0, track);
        self.arc(x, y, radius, width, 0.0, value.clamp(0.0, 1.0), col);
    }
    /// A smooth line through `values` (0..=1, left to right), optionally with a soft fill below.
    pub fn chart(&self, a: Rect, values: &[f32], width: f32, col: Color, fill: bool) {
        if values.len() < 2 || !self.sees(a.inset(-width, -width)) {
            return;
        }
        let step = a.w / (values.len() - 1) as f32;
        let p = |i: usize| self.at(a.x + i as f32 * step, a.bottom() - values[i].clamp(0.0, 1.0) * a.h);
        let curve = |s: &mut sk::PathBuilder| {
            for i in 1..values.len() {
                let (p0, p1) = (p(i - 1), p(i));
                let mx = (p0.0 + p1.0) / 2.0;
                s.cubic_to(mx, p0.1, mx, p1.1, p1.0, p1.1);
            }
        };
        if fill {
            let ((l, t), (r, b)) = (self.at(a.x, a.y), self.at(a.right(), a.bottom()));
            let mut s = sk::PathBuilder::new();
            s.move_to(l, b);
            s.line_to(p(0).0, p(0).1);
            curve(&mut s);
            s.line_to(r, b);
            s.close();
            let stops = vec![sk::GradientStop::new(0.0, Self::ink(col.alpha(col.a * 0.35))), sk::GradientStop::new(1.0, Self::ink(col.alpha(0.0)))];
            let g = sk::LinearGradient::new(sk::Point::from_xy(l, t), sk::Point::from_xy(l, b), stops, sk::SpreadMode::Pad, sk::Transform::identity());
            if let (Some(p), Some(g)) = (s.finish(), g) {
                self.path(&p, None, g);
            }
        }
        let mut s = sk::PathBuilder::new();
        s.move_to(p(0).0, p(0).1);
        curve(&mut s);
        if let Some(p) = s.finish() {
            self.path(&p, Some(width * self.scale), sk::Shader::SolidColor(Self::ink(col)));
        }
    }
    /// One line, vertically centred in `a`, ending with an ellipsis when it does not fit.
    pub fn text(&self, s: &str, a: Rect, t: TextStyle) {
        let sh = self.shared;
        if let Some(cut) = sh.cut.borrow_mut().as_mut() {
            let (w, h) = sh.measure(s, t.size, t.weight, t.wrap.then_some(a.w));
            if a.w > 0.0 && if t.wrap { h > a.h + 0.5 } else { w * TIGHT > a.w + 0.5 } {
                cut.insert(s.to_string());
            }
        }
        if s.is_empty() || a.w <= 0.0 || t.color.a <= 0.0 || !self.sees(a) {
            return;
        }
        let k = self.scale;
        let (room, size) = ((a.w * k, a.h * k), step(t.size) * k);
        let mut fonts = sh.fonts.borrow_mut();
        let laid = sh.laid(&mut fonts, s, (size, k), t.weight, t.wrap, room);
        let (x, y) = self.at(a.x, a.y);
        let top = if t.wrap { y } else { y + (room.1 - laid.h) / 2.0 };
        let limit = self.limit.get().and(if t.wrap { IRect::around(x - size, y, x + room.0 + size, y + room.1 + size * 0.3) } else { IRect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX) });
        let ink = pixel(t.color);
        let mut px = self.canvas.px.borrow_mut();
        let Fonts { system, glyphs, emoji, .. } = &mut *fonts;
        // The pictures of letters are kept, but not for ever.
        if glyphs.image_cache.len() > LETTERS {
            *glyphs = ct::SwashCache::new();
            emoji.clear();
        }
        for Line { w, y, gap, glyphs: letters } in &laid.lines {
            let left = match t.align {
                Align::Left => 0.0,
                Align::Center => (room.0 - w + gap) / 2.0,
                Align::Right => room.0 - w + gap,
            } - gap;
            let base = (top + y).round();
            for g in letters {
                let p = g.physical((x + left, base), 1.0);
                match glyphs.get_image(system, p.cache_key) {
                    Some(i) if !i.data.is_empty() => blit(&mut px, self.canvas.w, limit, i, (p.x, p.y), ink),
                    _ => {
                        let c = p.cache_key;
                        let draw = || system.db().with_face_data(c.font_id, |d, n| crate::emoji::draw(d, n, c.glyph_id, f32::from_bits(c.font_size_bits))).flatten();
                        if let Some(i) = emoji.entry((c.font_id, c.glyph_id, c.font_size_bits)).or_insert_with(draw) {
                            blit(&mut px, self.canvas.w, limit, i, (p.x, p.y), ink);
                        }
                    }
                }
            }
        }
    }
    pub fn measure(&self, s: &str, size: f32, weight: u16) -> f32 {
        self.shared.measure(s, size, weight, None).0
    }
    /// How high the text gets when it is broken into lines of this width.
    pub fn height(&self, s: &str, size: f32, weight: u16, w: f32) -> f32 {
        self.shared.measure(s, size, weight, Some(w)).1
    }
    /// A shape that begins at `from` and goes on in curves of two handles and an end each: filled, or as a round line.
    pub fn curves(&self, from: (f32, f32), all: &[[f32; 6]], line: Option<f32>, col: Color) {
        let mut p = sk::PathBuilder::new();
        let (x, y) = self.at(from.0, from.1);
        p.move_to(x, y);
        for c in all {
            let [(a, b), (c, d), (x, y)] = [(c[0], c[1]), (c[2], c[3]), (c[4], c[5])].map(|(x, y)| self.at(x, y));
            p.cubic_to(a, b, c, d, x, y);
        }
        if let Some(p) = p.finish() {
            self.path(&p, line.map(|w| w * self.scale), sk::Shader::SolidColor(Self::ink(col)));
        }
    }
    /// A glyph from the system icon font, centred in `a`.
    pub fn icon(&self, glyph: char, a: Rect, size: f32, col: Color) {
        if !self.sees(a) || col.a <= 0.0 {
            return;
        }
        thread_local!(static FACE: Option<ttf_parser::Face<'static>> = ttf_parser::Face::parse(ICONS, 0).ok());
        struct Pen(sk::PathBuilder, f32, f32, f32);
        impl ttf_parser::OutlineBuilder for Pen {
            fn move_to(&mut self, x: f32, y: f32) {
                self.0.move_to(self.1 + x * self.3, self.2 - y * self.3);
            }
            fn line_to(&mut self, x: f32, y: f32) {
                self.0.line_to(self.1 + x * self.3, self.2 - y * self.3);
            }
            fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
                self.0.quad_to(self.1 + a * self.3, self.2 - b * self.3, self.1 + x * self.3, self.2 - y * self.3);
            }
            fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
                self.0.cubic_to(self.1 + a * self.3, self.2 - b * self.3, self.1 + c * self.3, self.2 - d * self.3, self.1 + x * self.3, self.2 - y * self.3);
            }
            fn close(&mut self) {
                self.0.close();
            }
        }
        FACE.with(|f| {
            let Some((f, id)) = f.as_ref().and_then(|f| Some((f, f.glyph_index(glyph)?))) else { return };
            let ((cx, cy), k) = (self.at(a.cx(), a.cy()), size * self.scale);
            let mut pen = Pen(sk::PathBuilder::new(), (cx - k / 2.0).round(), (cy - k / 2.0).round() + k, k / f.units_per_em() as f32);
            f.outline_glyph(id, &mut pen);
            if let Some(p) = pen.0.finish() {
                self.path(&p, None, sk::Shader::SolidColor(Self::ink(col)));
            }
        });
    }
    fn picture(&self, b: &Bitmap, k: f32, shape: Round, opacity: f32) {
        let (w, h) = ((b.w as f32 * k).round().max(1.0), (b.h as f32 * k).round().max(1.0));
        if w * h > 8e7 {
            return;
        }
        let d = b.at_size(w as u32, h as u32);
        let (x0, y0) = (((shape.x0 + shape.x1 - w) / 2.0).round() as i32, ((shape.y0 + shape.y1 - h) / 2.0).round() as i32);
        let (w, h, dimmed) = (w as i32, h as i32, (opacity.clamp(0.0, 1.0) * 256.0) as u32);
        self.rows(shape, None, |x, y, l| {
            let row = &d[((y - y0).clamp(0, h - 1) * w) as usize..][..w as usize];
            l.iter_mut().enumerate().for_each(|(i, p)| *p = dim(row[(x + i as i32 - x0).clamp(0, w - 1) as usize], dimmed));
        });
    }
    /// The image covering `a` (cropped, never stretched), with rounded corners.
    pub fn image(&self, b: &Bitmap, a: Rect, radius: f32, opacity: f32) {
        if self.sees(a) && b.w > 0 && b.h > 0 {
            self.picture(b, (a.w / b.w as f32).max(a.h / b.h as f32) * self.scale, self.round(a, radius), opacity);
        }
    }
    /// The whole image inside `a`, keeping its shape.
    pub fn image_fit(&self, b: &Bitmap, a: Rect, opacity: f32) {
        if self.sees(a) && b.w > 0 && b.h > 0 {
            let k = (a.w / b.w as f32).min(a.h / b.h as f32);
            let r = self.round(a.center(b.w as f32 * k, b.h as f32 * k), 0.0);
            // Whole pixels keep its edges sharp.
            let (x0, y0) = (r.x0.round(), r.y0.round());
            let whole = Round { x0, y0, x1: x0 + (r.x1 - r.x0).round(), y1: y0 + (r.y1 - r.y0).round(), r: 0.0 };
            self.picture(b, k * self.scale, whole, opacity);
        }
    }
    /// Draw inside `r` as if it were a painter of its own.
    pub fn inner(&mut self, r: Rect, draw: impl FnOnce(&mut Painter)) {
        let mut p = Painter::new(self.canvas, self.shared, self.at(r.x, r.y), self.scale, (r.w, r.h));
        // Things may stick out of `r`, so only the outer limits count.
        p.seen = self.seen.offset(-r.x, -r.y);
        p.limit.set(self.limit.get());
        draw(&mut p);
    }
    pub fn clip(&mut self, a: Rect) {
        self.clips.push((self.seen, self.limit.get()));
        let s = self.seen;
        let (x, y) = (s.x.max(a.x), s.y.max(a.y));
        self.seen = rect(x, y, (s.right().min(a.right()) - x).max(0.0), (s.bottom().min(a.bottom()) - y).max(0.0));
        let ((x0, y0), (x1, y1)) = (self.at(a.x, a.y), self.at(a.right(), a.bottom()));
        self.limit.set(self.limit.get().and(IRect::new(x0.round() as i32, y0.round() as i32, x1.round() as i32, y1.round() as i32)));
    }
    pub fn unclip(&mut self) {
        if let Some((seen, limit)) = self.clips.pop() {
            self.seen = seen;
            self.limit.set(limit);
        }
    }
    /// Black pixels of a rounded, blurred box: the shadow texture.
    pub(crate) fn raw(&self, w: u32, h: u32, bgra: &[u8]) {
        let b = Bitmap { w, h, bgra: bgra.to_vec(), sized: RefCell::new(None) };
        let (x0, y0) = self.origin;
        self.picture(&b, 1.0, Round { x0, y0, x1: x0 + w as f32, y1: y0 + h as f32, r: 0.0 }, 1.0);
    }
}

/// Put the picture of one letter on the canvas.
fn blit(px: &mut [u32], stride: i32, limit: IRect, i: &ct::SwashImage, (x, y): (i32, i32), ink: u32) {
    let p = &i.placement;
    let (x0, y0, w, h) = (x + p.left, y - p.top, p.width as i32, p.height as i32);
    let a = IRect::new(x0, y0, x0 + w, y0 + h).and(limit);
    for v in a.y0..a.y1 {
        for u in a.x0..a.x1 {
            let from = ((v - y0) * w + u - x0) as usize;
            let d = &mut px[(v * stride + u) as usize];
            match i.content {
                ct::SwashContent::Mask => {
                    let m = i.data[from] as u32;
                    if m > 0 {
                        *d = over(*d, dim(ink, m + (m >> 7)));
                    }
                }
                ct::SwashContent::Color => {
                    let c = &i.data[from * 4..from * 4 + 4];
                    let k = |v: u8| v as u32 * c[3] as u32 / 255;
                    let s = (c[3] as u32) << 24 | k(c[0]) << 16 | k(c[1]) << 8 | k(c[2]);
                    let m = ink >> 24;
                    *d = over(*d, dim(s, m + (m >> 7)));
                }
                ct::SwashContent::SubpixelMask => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn draw(w: u32, h: u32, f: impl FnOnce(&mut Painter)) -> Vec<u32> {
        let sh = Shared::new();
        let mut px = vec![0; (w * h) as usize];
        {
            let c = Canvas::new(&mut px, (w, h));
            f(&mut Painter::new(&c, &sh, (0.0, 0.0), 1.0, (w as f32, h as f32)));
        }
        px
    }
    #[test]
    fn signs_of_the_weather_have_colours() {
        // Where there is no such font there is nothing to see.
        if !Shared::new().has_family("Noto Color Emoji") {
            return;
        }
        let signs = ["☀️", "🌙", "⛅", "☁️", "🌫️", "🌧️", "🌨️", "⛈️"];
        for s in signs {
            let t = TextStyle { size: 40.0, weight: 400, align: Align::Center, color: Color::WHITE, wrap: false };
            let px = draw(64, 64, |p| p.text(s, rect(0.0, 0.0, 64.0, 64.0), t));
            let seen = px.iter().filter(|p| *p >> 24 > 128).count();
            assert!(seen > 300, "{s}: {seen}");
            // In the middle, not above or below.
            let rows: Vec<usize> = (0..64).filter(|y| px[y * 64..y * 64 + 64].iter().any(|p| p >> 24 > 128)).collect();
            assert!(rows[0] >= 4 && rows[rows.len() - 1] < 62, "{s}: {rows:?}");
        }
        let t = TextStyle { size: 40.0, weight: 400, align: Align::Center, color: Color::WHITE, wrap: false };
        let sun = draw(64, 64, |p| p.text("☀️", rect(0.0, 0.0, 64.0, 64.0), t))[32 * 64 + 32];
        assert!(sun >> 16 & 255 > 200 && sun & 255 < 140, "{sun:x}");
    }
    #[test]
    fn big_pictures_are_halved_first() {
        let d: Vec<u8> = (0..16u8).flat_map(|i| [i * 10, 0, 0, 255]).collect();
        assert_eq!(halve(&d, 4), [25, 0, 0, 255, 45, 0, 0, 255, 105, 0, 0, 255, 125, 0, 0, 255]);
        // One colour stays that colour, whatever the way there and on however many cores.
        let one = cover(&[9, 8, 7, 255].repeat(2501 * 1801), (2501, 1801), (1100, 1000));
        assert!(one.len() == 1_100_000 && one.iter().all(|p| *p == 0xff07_0809));
    }
    #[test]
    fn a_line_gets_smaller_before_it_is_cut() {
        let sh = Shared::new();
        let text = "Weather and accounts";
        let w = sh.measure(text, 13.0, 400, None).0;
        let letters = |room: f32| {
            let l = sh.laid(&mut sh.fonts.borrow_mut(), text, (13.0, 1.0), 400, false, (room, 20.0));
            assert!(l.lines[0].w <= room + 0.5);
            l.lines[0].glyphs.len()
        };
        assert_eq!(letters(w * 0.93), letters(w));
        assert!(letters(w * 0.7) < letters(w));
    }
    #[test]
    fn text_has_a_few_sizes() {
        for (asked, given) in [(10.5, 11.0), (11.5, 12.0), (12.5, 13.0), (13.5, 13.0), (14.0, 15.0), (17.0, 15.0), (19.0, 20.0), (24.0, 28.0), (30.0, 28.0), (38.0, 40.0)] {
            assert_eq!(step(asked), given, "{asked}");
        }
        // Letters in place of small and large icons are as large as those.
        assert_eq!((step(8.5), step(55.0)), (8.5, 55.0));
    }
    #[test]
    fn colours_have_their_places() {
        let red = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
        let px = draw(40, 40, |p| {
            p.fill(rect(0.0, 0.0, 10.0, 10.0), 0.0, red);
            p.arc(25.0, 25.0, 10.0, 4.0, 0.0, 0.25, red);
            p.icon('\u{E71A}', rect(0.0, 20.0, 12.0, 12.0), 12.0, red);
        });
        assert_eq!((px[0], px[10]), (0xffff0000, 0));
        assert_eq!(px[25 * 40 - 40 + 35] & 0x00ffffff, 0x00ff0000);
        assert!(px.iter().all(|p| p & 0xffff == 0));
    }
    #[test]
    fn a_text_looks_the_same_the_second_time() {
        let sh = Shared::new();
        let t = |align, wrap| TextStyle { size: 13.0, weight: 400, align, color: Color::WHITE, wrap };
        let once = || {
            let mut px = vec![0; 300 * 100];
            {
                let c = Canvas::new(&mut px, (300, 100));
                let p = Painter::new(&c, &sh, (0.0, 0.0), 1.25, (240.0, 80.0));
                p.text("Too long for its place", rect(0.0, 0.0, 60.0, 20.0), t(Align::Left, false));
                p.text("Broken into several lines of text", rect(100.0, 0.0, 90.0, 60.0), t(Align::Center, true));
            }
            px
        };
        let first = once();
        assert_eq!(sh.fonts.borrow().laid.len(), 2);
        assert!(once() == first && first.iter().any(|p| *p != 0));
        assert_eq!(sh.fonts.borrow().laid.len(), 2);
        // Another typeface puts the letters elsewhere.
        sh.set_family("");
        assert!(sh.fonts.borrow().laid.is_empty());
    }
    #[test]
    fn what_is_clipped_stays_inside() {
        let px = draw(20, 20, |p| {
            p.clip(rect(5.0, 5.0, 5.0, 5.0));
            p.inner(rect(4.0, 4.0, 10.0, 10.0), |p| p.fill(rect(-9.0, -9.0, 40.0, 40.0), 0.0, Color::WHITE));
            p.unclip();
        });
        assert_eq!(px.iter().filter(|p| **p != 0).count(), 25);
        assert_eq!(px[5 * 20 + 5], 0xffffffff);
    }
    #[test]
    fn pictures_keep_their_colour_at_any_size() {
        let b = Bitmap::new(7, 7, [10u8, 20, 30, 255].repeat(49));
        for (w, h) in [(3, 3), (7, 7), (20, 11)] {
            assert!(b.at_size(w, h).iter().all(|p| *p == 0xff1e140a), "{w}x{h}");
        }
    }
    #[test]
    fn coloured_signs_stand_apart() {
        assert_eq!(coloured("☀️"), [("☀️", true)]);
        assert_eq!(coloured("Sun ☀️ and ☁️!"), [("Sun ", false), ("☀️", true), (" and ", false), ("☁️", true), ("!", false)]);
        assert_eq!(coloured("\u{fe0f}a"), [("\u{fe0f}a", false)]);
    }
    #[test]
    fn only_what_is_large_and_known_is_a_heading() {
        let sh = Shared::new();
        for (text, size, weight, serif) in [
            ("Good morning, Caleb", 15.0, 600, true),
            ("Übersicht – März", 19.0, 600, true),
            // Figures only where they are large enough to be looked at from afar.
            ("16:29", 28.0, 600, true),
            ("-4°", 40.0, 600, true),
            ("24:59", 20.0, 600, false),
            ("482 913", 15.0, 600, false),
            // Small, thin, and letters it does not have.
            ("Stash", 13.0, 600, false),
            ("Sunday", 19.0, 400, false),
            ("Доброе утро", 19.0, 600, false),
            ("Dzień dobry", 19.0, 600, false),
        ] {
            assert_eq!(sh.is_heading(text, size, weight), serif, "{text}");
        }
        // The same words are as wide on every screen.
        for (text, size) in [("Stash", 13.0), ("Good morning", 15.0)] {
            let at = |k: f32| extent(&sh.layout(&mut sh.fonts.borrow_mut().system, text, size * k, k, 600, false, None)).0 / k;
            assert!((at(1.0) - at(1.25)).abs() < 0.5, "{text}");
        }
        // Somebody who wants another typeface gets it everywhere.
        sh.set_family("Inter");
        assert!(!sh.has_family("Inter") || !sh.is_heading("Good morning", 19.0, 600));
    }
    #[test]
    fn a_picture_covers_all_of_the_screen() {
        // Two halves side by side: the middle of them is what is seen.
        let p: Vec<u8> = (0..32).flat_map(|i| [if i % 8 < 4 { 0 } else { 255 }, 0, 0, 255]).collect();
        assert_eq!(cover(&p, (8, 4), (8, 4)).len(), 32);
        let v = cover(&p, (8, 4), (4, 4));
        assert_eq!((v.len(), v[0], v[3]), (16, 0xff00_0000, 0xff00_00ff));
        assert_eq!(cover(&p, (8, 4), (3, 9)).len(), 27);
    }
}
