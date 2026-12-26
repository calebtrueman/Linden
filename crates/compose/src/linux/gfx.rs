//! Fonts and pictures shared by the whole process, and surfaces to paint on.
use crate::painter::{Canvas, Painter, Shared};
use smooth_scene::Surface;
use std::rc::Rc;
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::Vector2;

pub struct Gfx {
    pub compositor: Compositor,
    pub shared: Rc<Shared>,
}

impl Gfx {
    pub fn new() -> Result<Rc<Gfx>> {
        Ok(Rc::new(Gfx { compositor: Compositor::new()?, shared: Rc::new(Shared::new()) }))
    }
    /// Only what is needed to measure text.
    pub fn fonts() -> Result<Shared> {
        Ok(Shared::new())
    }
    /// Memory does not get lost the way a graphics card does.
    pub fn generation(&self) -> u64 {
        1
    }
    pub fn recover(&self) -> bool {
        false
    }
    /// Give back memory kept for speed; called when nothing is open.
    pub fn trim(&self) {
        self.shared.trim();
    }
    pub fn layer(self: &Rc<Self>) -> Result<Layer> {
        let (visual, brush) = (self.compositor.CreateSpriteVisual()?, self.compositor.CreateSurfaceBrush()?);
        let surface = Surface::new(0, 0, vec![]);
        brush.SetSurface(&surface)?;
        visual.SetBrush(&brush)?;
        Ok(Layer { visual, brush, gfx: self.clone(), surface })
    }
    /// Paint into memory instead of on screen. Pixels are premultiplied BGRA.
    pub fn offscreen(&self, w: u32, h: u32, scale: f32, draw: impl FnOnce(&mut Painter)) -> Result<Vec<u8>> {
        let mut px = vec![0; (w * h) as usize];
        paint(&self.shared, &mut px, (w, h), scale, (w as f32 / scale, h as f32 / scale), draw);
        Ok(px.iter().flat_map(|p| p.to_le_bytes()).collect())
    }
}

/// Paint on pixels that are there already.
pub fn onto(shared: &Shared, px: &mut [u32], size: (u32, u32), scale: f32, draw: impl FnOnce(&mut Painter)) {
    paint(shared, px, size, scale, (size.0 as f32 / scale, size.1 as f32 / scale), draw);
}
fn paint(shared: &Shared, px: &mut [u32], size: (u32, u32), scale: f32, dips: (f32, f32), draw: impl FnOnce(&mut Painter)) {
    let canvas = Canvas::new(px, size);
    draw(&mut Painter::new(&canvas, shared, (0.0, 0.0), scale, dips));
}

/// A piece of painted content: one visual, one surface.
pub struct Layer {
    pub visual: SpriteVisual,
    brush: CompositionSurfaceBrush,
    gfx: Rc<Gfx>,
    surface: Rc<Surface>,
}

impl Layer {
    /// Paint `w`×`h` DIPs at `scale`. The surface is reused while the size stays the same.
    pub fn paint(&self, w: f32, h: f32, scale: f32, draw: impl FnOnce(&mut Painter)) -> Result<()> {
        let px = ((w * scale).ceil().max(1.0) as u32, (h * scale).ceil().max(1.0) as u32);
        self.visual.SetSize(Vector2 { X: px.0 as f32, Y: px.1 as f32 })?;
        self.surface.repaint(px.0, px.1, |d| paint(&self.gfx.shared, d, px, scale, (w, h), draw));
        Ok(())
    }
    /// Pixels that scale with the visual, for things that get magnified.
    pub fn stretch(&self) -> Result<()> {
        self.brush.SetStretch(CompositionStretch::Fill)
    }
    /// The device was replaced since this was painted.
    pub fn stale(&self) -> bool {
        self.surface.size() == (0, 0)
    }
    pub fn brush(&self) -> &CompositionSurfaceBrush {
        &self.brush
    }
}
