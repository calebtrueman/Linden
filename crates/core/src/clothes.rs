//! What the programs of KDE wear in a session of Smooth: colours out of our palette, written the way KDE keeps its
//! settings, and how to take one's own settings out of such a file and put them back.
use crate::color::{Color, Palette};

/// Some lines of a file with groups, such as `[Colors:View]` and `BackgroundNormal=1,2,3` below it.
pub type Lines = Vec<(String, Vec<(String, String)>)>;

/// The groups and keys of `kdeglobals` that say how programs look.
pub fn looks(group: &str, key: &str) -> bool {
    match group {
        "[General]" => matches!(key, "ColorScheme" | "ColorSchemeHash" | "AccentColor" | "LastUsedCustomAccentColor"),
        "[Icons]" => key == "Theme",
        "[KDE]" => matches!(key, "widgetStyle" | "contrast" | "frameContrast"),
        g => g == "[WM]" || g.starts_with("[Colors:") || g.starts_with("[ColorEffects:"),
    }
}
/// The same for `kwinrc`: only what draws the frames of windows.
pub fn frames(group: &str, key: &str) -> bool {
    group == "[org.kde.kdecoration2]" && matches!(key, "library" | "theme")
}

/// Divides a file into what stays and what `ours` picks out. Without what was picked, a group that is empty is gone.
pub fn take(text: &str, ours: impl Fn(&str, &str) -> bool) -> (String, String) {
    let (mut stays, mut taken) = (String::new(), String::new());
    let mut group = String::new();
    let mut body: (Vec<&str>, Vec<&str>) = Default::default();
    let mut end = |group: &str, body: &mut (Vec<&str>, Vec<&str>)| {
        let empty = body.0.iter().all(|l| l.trim().is_empty());
        for (to, lines, write) in [(&mut stays, &body.0, !(empty && !body.1.is_empty())), (&mut taken, &body.1, !body.1.is_empty())] {
            if write {
                if !group.is_empty() {
                    *to += group;
                    *to += "\n";
                }
                lines.iter().for_each(|l| {
                    *to += l;
                    *to += "\n";
                });
            }
        }
        *body = Default::default();
    };
    for l in text.lines() {
        if l.trim_start().starts_with('[') {
            end(&group, &mut body);
            group = l.trim().to_string();
            continue;
        }
        let key = l.split_once('=').map(|(k, _)| k.split('[').next().unwrap_or(k).trim());
        if key.is_some_and(|k| !k.starts_with('#') && ours(&group, k)) {
            body.1.push(l);
        } else {
            body.0.push(l);
        }
    }
    end(&group, &mut body);
    (stays, taken)
}
/// Puts lines into a file that does not have them, each into its group.
pub fn put(text: &str, add: &str) -> String {
    let mut out: Vec<String> = text.lines().map(str::to_string).collect();
    let mut group = String::new();
    for l in add.lines().filter(|l| !l.trim().is_empty()) {
        if l.starts_with('[') {
            group = l.trim().to_string();
            continue;
        }
        let start = out.iter().position(|x| x.trim() == group);
        let at = match start {
            Some(s) => {
                let end = out[s + 1..].iter().position(|x| x.trim_start().starts_with('[')).map_or(out.len(), |n| s + 1 + n);
                out[s..end].iter().rposition(|x| !x.trim().is_empty()).map_or(end, |n| s + n + 1)
            }
            None => {
                if out.last().is_some_and(|x| !x.trim().is_empty()) {
                    out.push(String::new());
                }
                out.push(group.clone());
                out.len()
            }
        };
        out.insert(at, l.to_string());
    }
    let mut s = out.join("\n");
    if !s.is_empty() {
        s += "\n";
    }
    s
}
/// Do both say the same, in whatever order?
pub fn same(a: &str, b: &str) -> bool {
    let all = |s: &str| {
        let mut group = String::new();
        let mut v = std::collections::BTreeSet::new();
        for l in s.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if l.starts_with('[') {
                group = l.into();
            } else {
                v.insert((group.clone(), l.to_string()));
            }
        }
        v
    };
    all(a) == all(b)
}
pub fn write(l: &Lines) -> String {
    l.iter().map(|(g, v)| format!("{g}\n{}", v.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>())).collect::<Vec<_>>().join("\n")
}

fn number(c: Color) -> String {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("{},{},{}", q(c.r), q(c.g), q(c.b))
}
/// A see-through colour as it looks on `below`.
fn on(below: Color, c: Color) -> Color {
    below.mix(c.alpha(1.0), c.a).alpha(1.0)
}
/// All colours for the programs around.
pub fn colours(p: &Palette) -> Lines {
    let (h, _, _) = p.accent.hsl();
    // The surfaces go from the bottom of a list up to a button.
    let level = |d: f32, l: f32| if p.dark { Color::from_hsl(h, 0.11, d) } else { Color::from_hsl(h, 0.20, l) };
    let window = level(0.09, 0.95);
    let (view, second, button, tip) = (level(0.065, 0.99), level(0.085, 0.97), level(0.155, 0.995), level(0.13, 0.99));
    let set = |name: &str, back: Color, other: Color, text: Color| {
        let dim = |a: f32| text.mix(back, a);
        let v = [
            ("BackgroundNormal", back),
            ("BackgroundAlternate", other),
            ("DecorationFocus", p.accent),
            ("DecorationHover", p.accent),
            ("ForegroundNormal", text),
            ("ForegroundInactive", dim(0.36)),
            ("ForegroundActive", p.accent),
            ("ForegroundLink", p.accent),
            ("ForegroundVisited", p.accent.mix(text, 0.35)),
            ("ForegroundNegative", p.bad),
            ("ForegroundNeutral", p.warn),
            ("ForegroundPositive", p.good),
        ];
        (name.to_string(), v.iter().map(|(k, c)| (k.to_string(), number(*c))).collect::<Vec<_>>())
    };
    let mut all = vec![
        set("[Colors:Window]", window, second, p.text),
        set("[Colors:View]", view, second, p.text),
        set("[Colors:Button]", button, window, p.text),
        set("[Colors:Header]", window, window, p.text),
        set("[Colors:Header][Inactive]", window, window, on(window, p.dim)),
        set("[Colors:Tooltip]", tip, window, p.text),
        set("[Colors:Complementary]", level(0.05, 0.93), window, p.text),
        set("[Colors:Selection]", p.accent, p.accent.mix(window, 0.25), p.on_accent),
    ];
    // On the accent itself nothing in the accent can be read.
    if let Some((_, v)) = all.last_mut() {
        v.iter_mut().filter(|(k, _)| matches!(k.as_str(), "ForegroundActive" | "ForegroundLink" | "ForegroundVisited")).for_each(|(_, c)| *c = number(p.on_accent));
    }
    let row = |v: &[(&str, String)]| v.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<Vec<_>>();
    all.push((
        "[WM]".into(),
        row(&[
            ("activeBackground", number(window)),
            ("activeForeground", number(p.text)),
            ("activeBlend", number(window)),
            ("inactiveBackground", number(window)),
            ("inactiveForeground", number(on(window, p.faint))),
            ("inactiveBlend", number(window)),
        ]),
    ));
    let s = |v: &str| v.to_string();
    all.push(("[ColorEffects:Disabled]".into(), row(&[("ColorEffect", s("0")), ("ContrastEffect", s("1")), ("ContrastAmount", s("0.6")), ("IntensityEffect", s("0"))])));
    all.push(("[ColorEffects:Inactive]".into(), row(&[("Enable", s("false"))])));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::rgb;
    const OWN: &str = "[$Version]\nupdate_info=a,b\n\n[Colors:View]\nBackgroundNormal=1,2,3\n\n[Colors:Header][Inactive]\nForegroundNormal=9,9,9\n\n[General]\nBrowserApplication=firefox.desktop\nColorScheme=BreezeLight\nColorScheme[$i]=x\n\n[KDE]\nSingleClick=true\nwidgetStyle=Oxygen\n";

    #[test]
    fn own_settings_come_back() {
        let (stays, taken) = take(OWN, looks);
        assert!(!stays.contains("Colors:") && !stays.contains("ColorScheme") && !stays.contains("Oxygen"));
        assert!(stays.contains("BrowserApplication=firefox.desktop") && stays.contains("SingleClick=true") && stays.contains("update_info=a,b"));
        let ours = write(&colours(&Palette::new(true, rgb(0x7aa2f7), 0.6)));
        let worn = put(&stays, &ours);
        // Something else is changed meanwhile.
        let worn = worn.replace("SingleClick=true", "SingleClick=false");
        let back = put(&take(&worn, looks).0, &taken);
        assert!(same(&back, &OWN.replace("SingleClick=true", "SingleClick=false")), "{back}");
        assert!(!same(&back, OWN));
    }
    #[test]
    fn files_that_say_nothing() {
        assert_eq!(take("", looks), (String::new(), String::new()));
        assert_eq!(put("", ""), "");
        assert_eq!(put("", "[KDE]\nwidgetStyle=Breeze\n"), "[KDE]\nwidgetStyle=Breeze\n");
        // Our lines alone leave nothing behind.
        let ours = write(&colours(&Palette::new(false, rgb(0x7aa2f7), 0.6)));
        assert_eq!(take(&ours, looks).0.trim(), "");
        assert_eq!(put("[A]\nx=1\n\n[B]\ny=2\n", "[A]\nz=3\n"), "[A]\nx=1\nz=3\n\n[B]\ny=2\n");
    }
    #[test]
    fn everything_can_be_read() {
        for dark in [true, false] {
            for h in (0..360).step_by(30) {
                let p = Palette::new(dark, crate::color::vivid(Color::from_hsl(h as f32, 0.8, 0.5)), 0.6);
                for (g, v) in colours(&p).iter().filter(|(g, _)| g.starts_with("[Colors:")) {
                    let c = |k: &str| {
                        let v: Vec<f32> = v.iter().find(|x| x.0 == k).unwrap().1.split(',').map(|n| n.parse::<f32>().unwrap() / 255.0).collect();
                        Color { r: v[0], g: v[1], b: v[2], a: 1.0 }
                    };
                    let k = c("BackgroundNormal").contrast(c("ForegroundNormal"));
                    assert!(k >= 4.5, "{g} {dark} {h}: {k}");
                }
            }
        }
    }
}
