//! How long the frames of an animation take: a panel of glass grows out of the bar, with a shadow, a rim and pictures.
//! Once with the graphics card and once with the processor, and how much the two differ.
//! `cargo run --release -p smooth-compose --example frames`
use smooth_compose::gpu::Gpu;
use smooth_scene::core::{Error, Result};
use smooth_scene::Foundation::Numerics::{Vector2, Vector3};
use smooth_scene::Graphics::Effects::{IGraphicsEffect, IGraphicsEffectSource};
use smooth_scene::Win32::Foundation::HWND;
use smooth_scene::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use smooth_scene::UI::Color;
use smooth_scene::UI::Composition::*;
use smooth_scene::{stage, IRect, Surface};
use std::time::Instant;

const W: i32 = 1920;
const H: i32 = 1080;

fn at(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}
fn size(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn main() -> Result<()> {
    let c = Compositor::new()?;
    let root = c.CreateContainerVisual()?;
    let target = unsafe { ICompositorDesktopInterop::from(c.clone()).CreateDesktopWindowTarget(HWND(1), true)? };
    target.SetRoot(&root)?;
    let color = |a, v| c.CreateColorBrushWithColor(Color { A: a, R: v, G: v, B: v });
    let picture = |w: u32, h: u32| -> Result<CompositionSurfaceBrush> {
        let b = c.CreateSurfaceBrush()?;
        // Partly empty and partly see-through, like letters and icons.
        b.SetSurface(&Surface::new(w, h, (0..w * h).map(|i| if i % 7 < 3 { 0 } else { (i % 256) << 24 }).collect()))?;
        b.SetStretch(CompositionStretch::Fill)?;
        Ok(b)
    };
    let (pw, ph) = (720.0, 860.0);
    let (x, y) = ((W as f32 - pw) / 2.0, H as f32 - ph - 70.0);

    let soft = c.CreateSpriteVisual()?;
    soft.SetBrush(&picture(200, 220)?)?;
    root.Children()?.InsertAtTop(&soft)?;
    let body = c.CreateContainerVisual()?;
    let shape = c.CreateRoundedRectangleGeometry()?;
    shape.SetCornerRadius(size(28.0, 28.0))?;
    body.SetClip(&c.CreateGeometricClipWithGeometry(&shape)?)?;
    root.Children()?.InsertAtTop(&body)?;
    for b in 0..3 {
        let v = c.CreateSpriteVisual()?;
        v.SetOffset(at(x, y))?;
        v.SetSize(size(pw, ph))?;
        match b {
            0 => v.SetBrush(&c.CreateHostBackdropBrush()?)?,
            1 => v.SetBrush(&color(150, 24)?)?,
            _ => {
                let g = c.CreateLinearGradientBrush()?;
                g.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, Color { A: 60, R: 255, G: 255, B: 255 })?)?;
                g.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, Color { A: 5, R: 255, G: 255, B: 255 })?)?;
                g.SetEndPoint(size(1.0, 1.0))?;
                v.SetBrush(&g)?;
            }
        }
        body.Children()?.InsertAtTop(&v)?;
    }
    let inner = c.CreateContainerVisual()?;
    inner.SetSize(size(pw, ph))?;
    inner.SetCenterPoint(at(pw / 2.0, ph))?;
    inner.SetOffset(at(x, y))?;
    body.Children()?.InsertAtTop(&inner)?;
    for i in 0..48 {
        let (cx, cy) = (24.0 + (i % 6) as f32 * 113.0, 90.0 + (i / 6) as f32 * 94.0);
        for (dx, dy, w, h) in [(28.0, 6.0, 48.0, 48.0), (4.0, 62.0, 96.0, 20.0)] {
            let v = c.CreateSpriteVisual()?;
            v.SetOffset(at(cx + dx, cy + dy))?;
            v.SetSize(size(w, h))?;
            v.SetBrush(&picture(w as u32, h as u32)?)?;
            inner.Children()?.InsertAtTop(&v)?;
        }
    }
    let rim = c.CreateShapeVisual()?;
    rim.SetSize(size(W as f32, H as f32))?;
    let line = c.CreateSpriteShapeWithGeometry(&shape)?;
    line.SetStrokeThickness(1.5)?;
    line.SetStrokeBrush(&color(90, 255)?)?;
    rim.Shapes()?.Append(&line)?;
    root.Children()?.InsertAtTop(&rim)?;

    // Above it all a piece of frosted glass, a round light, and an icon that lies in the light of another.
    let frost = c.CreateSpriteVisual()?;
    frost.SetOffset(at(x + 200.0, y + 500.0))?;
    frost.SetSize(size(300.0, 120.0))?;
    let e = c.CreateEffectFactory(&IGraphicsEffect::Blur(12.0))?.CreateBrush()?;
    let _ = IGraphicsEffectSource;
    e.SetSourceParameter(smooth_scene::h!("below"), &c.CreateBackdropBrush()?)?;
    frost.SetBrush(&e)?;
    let light = c.CreateSpriteVisual()?;
    light.SetOffset(at(x + 100.0, y + 200.0))?;
    light.SetSize(size(260.0, 260.0))?;
    let g = c.CreateRadialGradientBrush()?;
    g.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, Color { A: 200, R: 255, G: 160, B: 60 })?)?;
    g.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, Color { A: 0, R: 255, G: 160, B: 60 })?)?;
    let mask = c.CreateMaskBrush()?;
    mask.SetSource(&g)?;
    mask.SetMask(&picture(260, 260)?)?;
    light.SetBrush(&mask)?;
    root.Children()?.InsertAtTop(&light)?;
    root.Children()?.InsertAtTop(&frost)?;

    let s = stage(1);
    let whole = [IRect::new(0, 0, W, H)];
    let mut gpu = Gpu::alone().map_err(Error::new)?;
    println!("{}", gpu.name());
    let mut run = |card: bool| -> Result<()> {
        let mut px = vec![0u32; (W * H) as usize];
        let (mut took, mut furthest, mut apart) = (vec![], 0, 0f64);
        let mut last: Vec<IRect> = whole.to_vec();
        for round in 0..3 {
            for i in 0..60 {
                let t = 1.0 - (1.0 - i as f32 / 59.0).powi(3);
                let (w, h) = (200.0 + (pw - 200.0) * t, 48.0 + (ph - 48.0) * t);
                let (l, u) = (x + (pw - w) / 2.0, y + ph - h);
                shape.SetOffset(size(l, u))?;
                shape.SetSize(size(w, h))?;
                soft.SetOffset(at(l - 40.0, u - 40.0))?;
                soft.SetSize(size(w + 80.0, h + 80.0))?;
                inner.SetScale(at(0.9 + 0.1 * t, 0.9 + 0.1 * t))?;
                inner.SetOpacity(t)?;
                let a = Instant::now();
                let f = s.compose(a, W, H);
                // The memory painted into was last shown two pictures ago.
                let mut parts = f.damage.clone();
                parts.extend(last.iter().filter(|l| !f.damage.iter().any(|d| d.with(**l) == *d)));
                last = f.damage;
                if card {
                    gpu.picture(&s, (W, H), &parts, None).map_err(Error::new)?;
                } else {
                    s.paint(&mut px, W as usize, &parts);
                }
                if round > 0 {
                    took.push(a.elapsed().as_secs_f64() * 1e3);
                }
                if card && round == 0 && i % 20 == 19 {
                    let mut other = px.clone();
                    gpu.picture(&s, (W, H), &whole, Some(&mut px)).map_err(Error::new)?;
                    s.paint(&mut other, W as usize, &whole);
                    let far = |a: u32, b: u32| (0..4).map(|n| (a >> (n * 8) & 255).abs_diff(b >> (n * 8) & 255)).max().unwrap_or(0);
                    furthest = furthest.max(px.iter().zip(&other).map(|(a, b)| far(*a, *b)).max().unwrap_or(0));
                    apart = apart.max(px.iter().zip(&other).filter(|(a, b)| far(**a, **b) > 6).count() as f64 / px.len() as f64);
                }
            }
        }
        took.sort_by(f64::total_cmp);
        let n = took.len();
        let mean = took.iter().sum::<f64>() / n as f64;
        println!("{}: {mean:.2} ms a frame, slowest tenth {:.2} ms", if card { "graphics card" } else { "processor" }, took[n * 9 / 10]);
        if card {
            println!("differs by {furthest} of 255 at most, and by more than 6 in {:.3} % of the pixels", apart * 100.0);
        }
        Ok(())
    };
    run(true)?;
    run(false)
}
