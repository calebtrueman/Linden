//! The name on show. On Windows that is the name of the project. The desktop for Linux has several to choose from;
//! files, folders and packages keep the one of the project, so nothing moves when the choice changes.
use crate::APP;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Brand {
    #[default]
    Vellum,
    Linden,
    Halcyon,
    Hearth,
}
impl Brand {
    pub const ALL: [Brand; 4] = [Brand::Vellum, Brand::Linden, Brand::Halcyon, Brand::Hearth];
    pub fn name(self) -> &'static str {
        match self {
            Brand::Vellum => "Vellum",
            Brand::Linden => "Linden",
            Brand::Halcyon => "Halcyon",
            Brand::Hearth => "Hearth",
        }
    }
}

/// 0 is the name of the project, the others follow `Brand::ALL`.
static CHOSEN: AtomicU8 = AtomicU8::new(0);

pub fn choose(b: Brand) {
    CHOSEN.store(b as u8 + 1, Relaxed);
}
/// Which of `Brand::ALL`, the first without a choice.
pub fn index() -> usize {
    (CHOSEN.load(Relaxed) as usize).saturating_sub(1)
}
/// The name to show.
pub fn name() -> &'static str {
    match CHOSEN.load(Relaxed) {
        0 => APP,
        n => Brand::ALL[n as usize - 1].name(),
    }
}
/// Whether something has one of our names. What was said before a change still has the old one.
pub fn is_ours(s: &str) -> bool {
    s == APP || Brand::ALL.iter().any(|b| b.name() == s)
}

/// A text with the name on show in place of that of the project.
pub(crate) fn named(text: &'static str) -> &'static str {
    named_as(text, name())
}
fn named_as(text: &'static str, name: &'static str) -> &'static str {
    // There are few such texts and few names, so each is kept for good.
    static KEPT: Mutex<Option<HashMap<(&'static str, &'static str), &'static str>>> = Mutex::new(None);
    if name == APP || !text.contains(APP) {
        return text;
    }
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.get_or_insert_default().entry((text, name)).or_insert_with(|| text.replace(APP, name).leak())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn texts_carry_the_name_on_show() {
        assert_eq!(named_as("Smooth is still running", "Linden"), "Linden is still running");
        assert_eq!(named_as("Remove Smooth from this computer?", "Hearth"), "Remove Hearth from this computer?");
        assert_eq!(named_as("Smooth is still running", APP), "Smooth is still running");
        assert_eq!(named_as("Settings", "Linden"), "Settings");
        let (a, b) = (named_as("Update Smooth", "Vellum"), named_as("Update Smooth", "Vellum"));
        assert!(std::ptr::eq(a, b), "made once only");
        assert!(is_ours("Smooth") && is_ours("Halcyon") && !is_ours("Notes"));
    }
}
