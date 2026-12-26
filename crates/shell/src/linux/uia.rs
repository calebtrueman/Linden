//! What screen readers see. There is nothing here yet for the way they ask on Linux.
use crate::app::App;
use crate::overlay::Slot;
use crate::surface::Place;

/// What somebody wants from a place.
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum Ask {
    Press,
    Focus,
    Value(f32),
    Text(String),
}
pub fn decode(_: usize) -> Option<(Slot, Place)> {
    None
}
pub fn publish(_: &App) {}
pub fn announce(_: &App, _: &str) {}
pub fn focused(_: &App) {}
pub fn forget(_: isize) {}
