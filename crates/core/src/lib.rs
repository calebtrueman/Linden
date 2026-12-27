//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod agents;
pub mod bubble;
pub mod calc;
#[cfg(not(windows))]
pub mod clothes;
pub mod codes;
pub mod config;
pub mod date;
pub mod edit;
pub mod feeds;
pub mod i18n;
pub mod ics;
pub mod layout;
pub mod looks;
#[cfg(not(windows))]
mod plasma;
pub mod quickadd;
pub mod release;
pub mod removal;
pub mod search;
pub mod shelf;
pub mod stash;
pub mod store;
pub mod tasks;
pub mod toast;
pub mod tray_menu;
pub mod usage;

pub use smooth_shapes::{color, geom, rect, Rect};

/// What the program is called in files, folders and versions, whatever name the user sees.
pub const APP: &str = "Smooth";
pub mod brand;
