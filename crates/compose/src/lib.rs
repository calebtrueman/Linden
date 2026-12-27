//! The drawing side of the shell. Containers live in the system compositor, which animates
//! them on its own; what is inside them is painted with Direct2D only when it changes.
//!
//! Linux has no such compositor within reach, so there `smooth-scene` stands in for it under the same names, and
//! the files in `linux` for those that speak to Windows directly.
#[cfg(not(windows))]
extern crate smooth_scene as windows;
#[cfg(not(windows))]
extern crate smooth_scene as windows_numerics;

#[cfg_attr(not(windows), path = "linux/effect.rs")]
pub mod effect;
#[cfg(not(windows))]
#[path = "linux/emoji.rs"]
mod emoji;
#[cfg_attr(not(windows), path = "linux/gfx.rs")]
pub mod gfx;
pub mod glass;
#[cfg(not(windows))]
#[path = "linux/gpu.rs"]
pub mod gpu;
#[cfg_attr(not(windows), path = "linux/painter.rs")]
pub mod painter;
pub mod parts;
pub mod play;
#[cfg_attr(not(windows), path = "linux/thumbs.rs")]
pub mod thumbs;

pub use gfx::{Gfx, Layer};
pub use glass::{Backdrop, Glass, GlassStyle, Shape};
pub use painter::{Align, Bitmap, Painter, TextStyle};
pub use thumbs::Thumbs;
