//! Everything the shell asks of Windows, one module per feature. On Linux the files in `linux` stand in
//! for them and ask KDE Plasma instead.
//!
//! Slow or blocking calls run on worker threads and report back through a `Post` closure.
//! Nothing here knows about the interface.
// The names of Windows, for the few places that need them.
#[cfg(not(windows))]
extern crate smooth_scene as windows;

pub mod agents;
#[cfg_attr(not(windows), path = "linux/apps.rs")]
pub mod apps;
#[cfg_attr(not(windows), path = "linux/audio.rs")]
pub mod audio;
#[cfg_attr(not(windows), path = "linux/clipboard.rs")]
pub mod clipboard;
#[cfg_attr(not(windows), path = "linux/files.rs")]
pub mod files;
#[cfg_attr(not(windows), path = "linux/image.rs")]
pub mod image;
#[cfg_attr(not(windows), path = "linux/keys.rs")]
pub mod keys;
#[cfg_attr(not(windows), path = "linux/media.rs")]
pub mod media;
#[cfg_attr(not(windows), path = "linux/net.rs")]
pub mod net;
#[cfg_attr(not(windows), path = "linux/notify.rs")]
pub mod notify;
#[cfg_attr(not(windows), path = "linux/power.rs")]
pub mod power;
#[cfg_attr(not(windows), path = "linux/privacy.rs")]
pub mod privacy;
#[cfg_attr(not(windows), path = "linux/sqlite.rs")]
pub mod sqlite;
#[cfg_attr(not(windows), path = "linux/stats.rs")]
pub mod stats;
#[cfg_attr(not(windows), path = "linux/taskbar.rs")]
pub mod taskbar;
#[cfg_attr(not(windows), path = "linux/tray.rs")]
pub mod tray;
#[cfg_attr(not(windows), path = "linux/util.rs")]
pub mod util;
#[cfg_attr(not(windows), path = "linux/wallpaper.rs")]
pub mod wallpaper;
#[cfg_attr(not(windows), path = "linux/web.rs")]
pub mod web;
#[cfg_attr(not(windows), path = "linux/wins.rs")]
pub mod wins;

#[cfg(not(windows))]
#[path = "linux/bus.rs"]
pub mod bus;
#[cfg(not(windows))]
#[path = "linux/clothes.rs"]
pub mod clothes;
mod dance;
#[cfg(not(windows))]
#[path = "linux/desk.rs"]
pub mod desk;
#[cfg(not(windows))]
#[path = "linux/entries.rs"]
mod entries;
#[cfg(not(windows))]
#[path = "linux/folder.rs"]
pub mod folder;
#[cfg(not(windows))]
#[path = "linux/host.rs"]
pub mod host;
#[cfg(not(windows))]
#[path = "linux/jxl.rs"]
mod jxl;
#[cfg(not(windows))]
#[path = "linux/kwin.rs"]
pub mod kwin;
mod pixels;
#[cfg(not(windows))]
#[path = "linux/reduce.rs"]
mod reduce;
#[cfg(not(windows))]
#[path = "linux/setup.rs"]
pub mod setup;

use std::sync::Arc;

/// How a worker thread reports back.
pub type Post<T> = Arc<dyn Fn(T) + Send + Sync>;

/// What the program is called among the apps of a Linux desktop.
#[cfg(not(windows))]
pub const APP_ID: &str = "io.github.fursonek.smooth";

pub use windows::core::{Error, Result};
