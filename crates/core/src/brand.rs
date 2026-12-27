//! The name on show. On Windows that is the name of the project, on Linux the desktop has its own. Files, folders and packages
//! keep the one of the project on both.
use crate::APP;
use std::collections::HashMap;
use std::sync::Mutex;

/// The name to show.
pub const NAME: &str = if cfg!(windows) { APP } else { "Linden" };

/// A text with the name on show in place of that of the project.
pub(crate) fn named(text: &'static str) -> &'static str {
    named_as(text, NAME)
}
fn named_as(text: &'static str, name: &'static str) -> &'static str {
    // There are few such texts, so each is kept for good.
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
        assert_eq!(named_as("Smooth is still running", APP), "Smooth is still running");
        assert_eq!(named_as("Settings", "Linden"), "Settings");
        let (a, b) = (named_as("Update Smooth", "Linden"), named_as("Update Smooth", "Linden"));
        assert!(std::ptr::eq(a, b), "made once only");
    }
}
