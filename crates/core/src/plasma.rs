//! What the texts say on Linux. They were written for Windows, and most of them are true of Plasma as well once
//! its name is in them.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Text, language, and what is said instead.
const OTHER: &[(&str, &[(&str, &str)])] = &[(
    "Restart Explorer",
    &[
        ("en", "Restart Plasma"),
        ("cs", "Restartovat Plasmu"),
        ("de", "Plasma neu starten"),
        ("es", "Reiniciar Plasma"),
        ("fr", "Redémarrer Plasma"),
        ("it", "Riavvia Plasma"),
        ("hu", "A Plasma újraindítása"),
        ("pl", "Uruchom ponownie Plasmę"),
        ("pt", "Reiniciar o Plasma"),
        ("vi", "Khởi động lại Plasma"),
        ("tr", "Plasma’yı yeniden başlat"),
        ("ru", "Перезапустить Plasma"),
        ("ja", "Plasma を再起動"),
        ("zh-cn", "重启 Plasma"),
        ("zh-tw", "重新啟動 Plasma"),
        ("ko", "Plasma 다시 시작"),
    ],
)];
/// Endings that depend on the name before them, in Hungarian and Turkish.
const ENDINGS: &[(&str, &str)] = &[
    ("Windows-tól", "Plasmától"),
    ("Windowstól", "Plasmától"),
    ("Windowsban", "Plasmában"),
    ("Windows-szal", "Plasmával"),
    ("Windows’un", "Plasma’nın"),
    ("Windows’tan", "Plasma’dan"),
    ("Windows’ta", "Plasma’da"),
    ("Windows 11", "KDE Plasma"),
    ("Windows Update", "Discover"),
    ("Windows", "Plasma"),
];

/// The text for `en` in the language `code`, where it is `said` elsewhere.
pub fn instead(code: &'static str, en: &'static str, said: &'static str) -> &'static str {
    // The key is called that on most keyboards, whatever system runs.
    if !(en.contains("Windows") || en == "Restart Explorer") || en.contains("Windows key") {
        return said;
    }
    static DONE: OnceLock<Mutex<HashMap<(&str, &str), &'static str>>> = OnceLock::new();
    let mut done = DONE.get_or_init(Default::default).lock().unwrap();
    // Every text is made once, so nothing piles up.
    done.entry((code, en)).or_insert_with(|| {
        if let Some(t) = OTHER.iter().find(|o| o.0 == en).and_then(|o| o.1.iter().find(|t| t.0 == code)) {
            return t.1;
        }
        ENDINGS.iter().fold(said.to_string(), |s, (a, b)| s.replace(a, b)).leak()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plasma_takes_the_place_of_windows() {
        assert_eq!(instead("en", "Like Windows", "Like Windows"), "Like Plasma");
        assert_eq!(instead("hu", "x Windows", "a Windowsban"), "a Plasmában");
        assert_eq!(instead("de", "Restart Explorer", "Explorer neu starten"), "Plasma neu starten");
        assert_eq!(instead("de", "Windows key", "Windows-Taste"), "Windows-Taste");
        assert_eq!(OTHER[0].1.len(), crate::i18n::locales().len());
    }
}
