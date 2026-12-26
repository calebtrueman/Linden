//! What the compositor can do to a picture.
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffectSource};

pub struct Effect;
impl Effect {
    pub fn saturation(_: IGraphicsEffectSource, amount: f32) -> IGraphicsEffect {
        IGraphicsEffect::Saturation(amount)
    }
    pub fn blur(_: IGraphicsEffectSource, sigma: f32) -> IGraphicsEffect {
        IGraphicsEffect::Blur(sigma)
    }
}
