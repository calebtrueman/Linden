//! Pictures of letters made of coloured gradients (version 1 of the table `COLR`). The emoji of Fedora come as these
//! alone, and the library that draws all other letters does not know them.
use cosmic_text::{Placement, SwashContent, SwashImage};
use tiny_skia as sk;
use ttf_parser::colr::{self, CompositeMode, GradientExtend, GradientStopsIter};
use ttf_parser::{Face, GlyphId, OutlineBuilder, RgbaColor};

/// `None` when this font does not paint the letter this way.
pub fn draw(font: &[u8], index: u32, glyph: u16, size: f32) -> Option<SwashImage> {
    let face = Face::parse(font, index).ok()?;
    face.tables().colr?;
    // Room around the letter, which may reach over its square.
    let pad = (size * 0.3).ceil();
    let side = (size + 2.0 * pad).ceil();
    if !(1.0..=2000.0).contains(&side) {
        return None;
    }
    let k = size / face.units_per_em() as f32;
    let at = sk::Transform::from_row(k, 0.0, 0.0, -k, pad, pad + size.ceil());
    let mut p = Pen { layers: vec![(sk::Pixmap::new(side as u32, side as u32)?, sk::BlendMode::SourceOver)], at: vec![at], clips: vec![], shape: None, face: &face };
    face.paint_color_glyph(GlyphId(glyph), 0, RgbaColor::new(0, 0, 0, 255), &mut p)?;
    while p.layers.len() > 1 {
        colr::Painter::pop_layer(&mut p);
    }
    let data = p.layers.pop()?.0.pixels().iter().flat_map(|c| [c.demultiply()].map(|c| [c.red(), c.green(), c.blue(), c.alpha()])).flatten().collect();
    let placement = Placement { left: -(pad as i32), top: (pad + size.ceil()) as i32, width: side as u32, height: side as u32 };
    Some(SwashImage { content: SwashContent::Color, placement, data, ..Default::default() })
}

struct Pen<'a> {
    layers: Vec<(sk::Pixmap, sk::BlendMode)>,
    at: Vec<sk::Transform>,
    clips: Vec<sk::Mask>,
    /// In pixels already.
    shape: Option<sk::Path>,
    face: &'a Face<'a>,
}
struct Outline(sk::PathBuilder);
impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}
fn color(c: RgbaColor) -> sk::Color {
    sk::Color::from_rgba8(c.red, c.green, c.blue, c.alpha)
}
fn stops(all: GradientStopsIter) -> Vec<sk::GradientStop> {
    let mut v: Vec<_> = all.map(|s| (s.stop_offset, color(s.color))).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|(t, c)| sk::GradientStop::new(t, c)).collect()
}
fn spread(e: GradientExtend) -> sk::SpreadMode {
    match e {
        GradientExtend::Pad => sk::SpreadMode::Pad,
        GradientExtend::Repeat => sk::SpreadMode::Repeat,
        GradientExtend::Reflect => sk::SpreadMode::Reflect,
    }
}
impl Pen<'_> {
    fn now(&self) -> sk::Transform {
        self.at.last().copied().unwrap_or_default()
    }
    fn cut(&mut self, p: Option<sk::Path>) {
        let (w, h) = (self.layers[0].0.width(), self.layers[0].0.height());
        let Some(whole) = sk::Mask::new(w, h) else { return };
        let mut m = self.clips.last().cloned();
        if let Some(p) = p {
            match &mut m {
                Some(m) => m.intersect_path(&p, sk::FillRule::Winding, true, sk::Transform::identity()),
                None => {
                    let mut new = whole.clone();
                    new.fill_path(&p, sk::FillRule::Winding, true, sk::Transform::identity());
                    m = Some(new);
                }
            }
        }
        // Without a shape there is nothing inside.
        self.clips.push(m.unwrap_or(whole));
    }
}
impl<'a> colr::Painter<'a> for Pen<'_> {
    fn outline_glyph(&mut self, id: GlyphId) {
        let mut o = Outline(sk::PathBuilder::new());
        self.face.outline_glyph(id, &mut o);
        self.shape = o.0.finish().and_then(|p| p.transform(self.now()));
    }
    fn paint(&mut self, paint: colr::Paint<'a>) {
        let at = self.now();
        let p = sk::Point::from_xy;
        let shader = match paint {
            colr::Paint::Solid(c) => Some(sk::Shader::SolidColor(color(c))),
            colr::Paint::LinearGradient(g) => {
                // The third point turns the lines of the same colour. What counts is the way across them.
                let ((x, y), (tx, ty)) = ((g.x1 - g.x0, g.y1 - g.y0), (g.x2 - g.x0, g.y2 - g.y0));
                let long = tx * tx + ty * ty;
                let part = if long > 0.0 { (x * tx + y * ty) / long } else { 0.0 };
                sk::LinearGradient::new(p(g.x0, g.y0), p(g.x1 - part * tx, g.y1 - part * ty), stops(g.stops(0, &[])), spread(g.extend), at)
            }
            colr::Paint::RadialGradient(g) => sk::RadialGradient::new(p(g.x0, g.y0), g.r0, p(g.x1, g.y1), g.r1, stops(g.stops(0, &[])), spread(g.extend), at),
            colr::Paint::SweepGradient(g) => sk::SweepGradient::new(p(g.center_x, g.center_y), g.start_angle * 180.0, g.end_angle * 180.0, stops(g.stops(0, &[])), spread(g.extend), at),
        };
        let (Some(shape), Some(shader), Some((to, _))) = (&self.shape, shader, self.layers.last_mut()) else { return };
        let paint = sk::Paint { shader, anti_alias: true, ..Default::default() };
        to.fill_path(shape, &paint, sk::FillRule::Winding, sk::Transform::identity(), self.clips.last());
    }
    fn push_clip(&mut self) {
        self.cut(self.shape.clone());
    }
    fn push_clip_box(&mut self, b: colr::ClipBox) {
        let r = sk::Rect::from_ltrb(b.x_min, b.y_min, b.x_max, b.y_max);
        self.cut(r.and_then(|r| sk::PathBuilder::from_rect(r).transform(self.now())));
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn push_layer(&mut self, mode: CompositeMode) {
        use sk::BlendMode as B;
        use CompositeMode::*;
        let mode = match mode {
            Clear => B::Clear,
            Source => B::Source,
            Destination => B::Destination,
            SourceOver => B::SourceOver,
            DestinationOver => B::DestinationOver,
            SourceIn => B::SourceIn,
            DestinationIn => B::DestinationIn,
            SourceOut => B::SourceOut,
            DestinationOut => B::DestinationOut,
            SourceAtop => B::SourceAtop,
            DestinationAtop => B::DestinationAtop,
            Xor => B::Xor,
            Plus => B::Plus,
            Screen => B::Screen,
            Overlay => B::Overlay,
            Darken => B::Darken,
            Lighten => B::Lighten,
            ColorDodge => B::ColorDodge,
            ColorBurn => B::ColorBurn,
            HardLight => B::HardLight,
            SoftLight => B::SoftLight,
            Difference => B::Difference,
            Exclusion => B::Exclusion,
            Multiply => B::Multiply,
            Hue => B::Hue,
            Saturation => B::Saturation,
            Color => B::Color,
            Luminosity => B::Luminosity,
        };
        let (w, h) = (self.layers[0].0.width(), self.layers[0].0.height());
        if let Some(p) = sk::Pixmap::new(w, h) {
            self.layers.push((p, mode));
        }
    }
    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        if let (Some((top, blend_mode)), Some((to, _))) = (self.layers.pop(), self.layers.last_mut()) {
            let how = sk::PixmapPaint { blend_mode, ..Default::default() };
            to.draw_pixmap(0, 0, top.as_ref(), &how, sk::Transform::identity(), None);
        }
    }
    fn push_transform(&mut self, t: ttf_parser::Transform) {
        self.at.push(self.now().pre_concat(sk::Transform::from_row(t.a, t.b, t.c, t.d, t.e, t.f)));
    }
    fn pop_transform(&mut self) {
        if self.at.len() > 1 {
            self.at.pop();
        }
    }
}
