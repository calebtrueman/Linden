//! What typing in Start finds.
use crate::state::*;
use crate::ui::g;
use smooth_core::i18n::tr;
use smooth_core::removal::Remove;
use smooth_core::{calc, quickadd, search};

/// Pages of Windows settings people look for, with words they might type.
const PAGES: &[(&str, &str, char)] = &[
    ("Display", "ms-settings:display", g::SCREEN),
    ("Sound", "ms-settings:sound", g::SPEAKER),
    ("Bluetooth and devices", "ms-settings:bluetooth", g::BLUETOOTH),
    ("Wi-Fi", "ms-settings:network-wifi", g::WIFI[4]),
    ("Network and internet", "ms-settings:network", g::NETWORK),
    ("Wallpaper", "ms-settings:personalization-background", g::PICTURE),
    ("Colours", "ms-settings:personalization-colors", g::BRUSH),
    ("Installed apps", "ms-settings:appsfeatures", g::APPS),
    ("Default apps", "ms-settings:defaultapps", g::APPS),
    ("Startup apps", "ms-settings:startupapps", g::APPS),
    ("Windows Update", "ms-settings:windowsupdate", g::RESTART),
    ("Power and sleep", "ms-settings:powersleep", g::POWER),
    ("Storage", "ms-settings:storagesense", g::DISK),
    ("Mouse", "ms-settings:mousetouchpad", g::SETTINGS),
    ("Keyboard", "ms-settings:easeofaccess-keyboard", g::KEYBOARD),
    ("Language and region", "ms-settings:regionlanguage", g::GLOBE),
    ("Date and time", "ms-settings:dateandtime", g::CLOCK),
    ("Printers and scanners", "ms-settings:printers", g::FILE),
    ("Accounts", "ms-settings:yourinfo", g::PERSON),
    ("Privacy and security", "ms-settings:privacy", g::SHIELD),
    ("Windows Security", "windowsdefender:", g::SHIELD),
    ("Night light", "ms-settings:nightlight", g::NIGHT),
    ("Taskbar", "ms-settings:taskbar", g::APPS),
    ("About this PC", "ms-settings:about", g::INFO),
];

/// What people type who know a command by another name. The same in every language, as in a terminal.
#[cfg(not(windows))]
const ALSO: &[(&str, &[&str])] = &[
    ("Restart", &["reboot"]),
    ("Shut down", &["power off", "poweroff", "shutdown"]),
    ("Sign out", &["log out", "logout", "log off"]),
    ("Sleep", &["suspend"]),
    ("Screenshot", &["print screen", "snip"]),
    ("Task Manager", &["system monitor", "processes"]),
    ("Colour picker", &["color picker"]),
    ("Clipboard", &["paste history"]),
    ("Focus", &["pomodoro"]),
    ("Display", &["resolution", "monitor", "brightness"]),
    ("Sound", &["audio", "volume", "microphone"]),
    ("Wallpaper", &["background"]),
    ("Colours", &["theme", "colors", "dark mode"]),
    ("Power and sleep", &["battery"]),
    ("Wi-Fi", &["wifi", "wireless"]),
    ("Printers and scanners", &["printing"]),
];
#[cfg(not(windows))]
fn also(q: &str, name: &str) -> Option<i32> {
    let (_, words) = ALSO.iter().find(|a| a.0 == name)?;
    search::by_words(q, words).map(|f| f.0)
}
#[cfg(windows)]
fn also(_: &str, _: &str) -> Option<i32> {
    None
}

fn hit(title: &str, sub: &str, icon: IconRef, kind: &'static str, act: Act, score: i32) -> Hit {
    Hit { title: title.into(), sub: sub.into(), icon, act, kind, more: vec![], score }
}

pub fn app_hit(st: &State, id: &str, score: i32) -> Hit {
    let key = st.cfg.bar.icons.get(id).cloned().unwrap_or(id.into());
    let game = id.starts_with("steam:");
    let mut h = hit(&st.app_name(id), "", IconRef::App(key), if game { tr("Game") } else { tr("App") }, Act::Launch(id.into()), score);
    h.more = with_app(st, id).concat();
    h
}
/// Where the program of an app is.
pub fn place(st: &State, id: &str) -> Option<(char, &'static str, Act)> {
    let a = st.app(id);
    let act = match a {
        // A pinned program goes by its path.
        None if smooth_platform::util::is_path(id) => Act::Reveal(id.into()),
        Some(a) if smooth_platform::util::is_path(&a.target) => Act::Reveal(a.target.clone()),
        Some(a) if !a.place.is_empty() => Act::Url(a.place.clone()),
        _ => return None,
    };
    Some((g::FOLDER, tr("Open file location"), act))
}
/// What else can be done with an app: to run it, to have it at hand, to be rid of it.
pub fn with_app(st: &State, id: &str) -> [Vec<(char, &'static str, Act)>; 3] {
    let mut run = vec![];
    if cfg!(windows) && !id.starts_with("steam:") {
        run.push((g::SHIELD, tr("Run as administrator"), Act::Admin(id.into())));
    }
    run.extend(place(st, id));
    if let Some((family, _)) = id.split_once('!') {
        run.push((g::SETTINGS, tr("App settings"), Act::Url(format!("ms-settings:appsfeatures-app?{family}"))));
    }
    let mut v = vec![];
    let start = crate::views::start::pinned(st).iter().any(|p| p == id);
    v.push(if start { (g::UNPIN, tr("Unpin from Start"), Act::StartPin(id.into(), false)) } else { (g::PIN, tr("Pin to Start"), Act::StartPin(id.into(), true)) });
    let bar = st.pins().iter().any(|p| p == id);
    v.push(if bar { (g::UNPIN, tr("Unpin from the bar"), Act::Unpin(id.into())) } else { (g::PIN, tr("Pin to the bar"), Act::Pin(id.into())) });
    let gone = match st.app(id).map_or(&Remove::No, |a| &a.remove) {
        Remove::No => vec![],
        // Steam asks by itself, and the list of Windows has a button of its own.
        Remove::Steam(_) => vec![(g::DELETE, tr("Uninstall…"), Act::Uninstall(id.into()))],
        #[cfg(not(windows))]
        Remove::List if !crate::views::system::opens("ms-settings:appsfeatures") => vec![],
        Remove::List => vec![(g::DELETE, tr("Uninstall…"), Act::Url("ms-settings:appsfeatures".into()))],
        Remove::Package(_) | Remove::Entry(_) => vec![(g::DELETE, tr("Uninstall…"), Act::Open(What::Menu(Menu::Uninstall(id.into()))))],
    };
    [run, v, gone]
}
/// After something was pinned or unpinned, with the results still on the screen.
pub fn pins_changed(st: &mut State) {
    let more: Vec<_> = st.results.iter().map(|h| if let Act::Launch(id) = &h.act { Some(with_app(st, id).concat()) } else { None }).collect();
    for (h, more) in st.results.iter_mut().zip(more) {
        h.more = more.unwrap_or(std::mem::take(&mut h.more));
    }
}
pub fn file_hit(f: &smooth_platform::files::Hit) -> Hit {
    let dir = std::path::Path::new(&f.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut h = hit(&f.name, &dir, IconRef::File(f.path.clone()), if f.folder { tr("Folder") } else { tr("File") }, Act::Url(f.path.clone()), 60);
    h.more = vec![(g::FOLDER, tr("Show in folder"), Act::Reveal(f.path.clone())), (g::COPY, tr("Copy the path"), Act::Copy(f.path.clone()))];
    h
}

/// Everything that can be answered at once. Files arrive later, from `file_hit`.
pub fn results(st: &State, query: &str) -> Vec<Hit> {
    let q = query.trim();
    if q.is_empty() {
        return vec![];
    }
    let mut v = vec![];
    if let Some(x) = calc::eval(q, smooth_platform::util::decimal_comma()) {
        let s = calc::show(x);
        v.push(hit(&s, q, IconRef::Glyph(g::CALC), tr("Result"), Act::Copy(s.replace(' ', "")), 1000));
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    if let Some(s) = quickadd::timer(q) {
        v.push(hit(&format!("{} {}", tr("Timer"), smooth_core::i18n::exact(s)), "", IconRef::Glyph(g::TIMER), tr("Command"), Act::Timer(s), 990));
    }
    if let Some((name, url)) = search::shortcut(q) {
        v.push(hit(&format!("{}: {}", name, words[1..].join(" ")), "", IconRef::Glyph(g::GLOBE), tr("Web"), Act::Url(url), 950));
    }
    for a in &st.apps {
        // Something already open or pinned is more likely to be meant.
        let known = st.tasks.iter().any(|t| t.id == a.id) as i32 * 25;
        let named = search::score(q, &a.name);
        #[cfg(not(windows))]
        if let Some((s, word)) = search::by_words(q, &a.words).filter(|w| named.is_none_or(|n| n < w.0)) {
            let mut h = app_hit(st, &a.id, s + known);
            // So that it is clear why it is there.
            h.sub = word.into();
            v.push(h);
            continue;
        }
        if let Some(s) = named {
            v.push(app_hit(st, &a.id, s + known));
        }
    }
    let commands: [(&'static str, char, Act); 14] = [
        ("Settings", g::SETTINGS, Act::Open(What::Settings(Page::General))),
        ("Lock", g::LOCK, Act::Session(Session::Lock)),
        ("Sleep", g::MOON, Act::Session(Session::Sleep)),
        ("Restart", g::RESTART, Act::Session(Session::Restart)),
        ("Shut down", g::POWER, Act::Session(Session::ShutDown)),
        ("Sign out", g::SIGN_OUT, Act::Session(Session::SignOut)),
        ("Focus", g::FOCUS, Act::Focus),
        ("Quick settings", g::SETTINGS, Act::Open(What::Quick(Quick::Main))),
        ("Screenshot", g::PICTURE, Act::Url("ms-screenclip:".into())),
        ("Clipboard", g::STASH, Act::Open(What::Clips)),
        ("Colour picker", g::PICKER, Act::ColorPicker),
        ("Task Manager", g::SPEED, Act::Url("taskmgr.exe".into())),
        ("Weather", g::SUN, Act::Open(What::Weather)),
        ("Calendar", g::CALENDAR, Act::Open(What::Calendar)),
    ];
    for (name, glyph, act) in commands {
        if name == "Weather" && st.weather.is_none() || name == "Calendar" && cfg!(windows) {
            continue;
        }
        if let Some(s) = search::score(q, tr(name)).max(search::score(q, name)).max(also(q, name)) {
            v.push(hit(tr(name), smooth_core::brand::NAME, IconRef::Glyph(glyph), tr("Command"), act, s - 30));
        }
    }
    #[cfg(not(windows))]
    {
        let mut more = vec![(tr("All windows").to_string(), "All windows", g::APPS, Act::Overview), (tr("New desktop").to_string(), "New desktop", g::ADD, Act::NewSpace)];
        if st.spaces.len() > 1 {
            more.extend(st.spaces.iter().filter(|s| !s.here).map(|s| (crate::views::spaces::name(st, s), "", g::SCREEN, Act::Space(s.id.clone()))));
        }
        for (name, english, glyph, act) in more {
            if let Some(s) = search::score(q, &name).max(search::score(q, english)) {
                v.push(hit(&name, smooth_core::brand::NAME, IconRef::Glyph(glyph), tr("Command"), act, s - 30));
            }
        }
    }
    for (name, url, glyph) in PAGES {
        if let Some(s) = search::score(q, tr(name)).max(search::score(q, name)).max(also(q, name)) {
            // Some are only on Windows, and some come with programs that may not be installed.
            #[cfg(not(windows))]
            if !crate::views::system::opens(url) {
                continue;
            }
            v.push(hit(tr(name), tr("Windows settings"), IconRef::Glyph(*glyph), tr("Settings"), Act::Url(url.to_string()), s - 45));
        }
    }
    for w in &st.wins {
        if q.chars().count() >= 3 {
            if let Some(s) = search::score(q, &w.title).filter(|s| *s > 100) {
                let id = st.owner.get(&w.hwnd).cloned().unwrap_or_default();
                v.push(hit(&w.title, &st.app_name(&id), IconRef::App(id), tr("Open window"), Act::Window(w.hwnd), s - 70));
            }
        }
    }
    if let Some(u) = search::as_url(q) {
        v.push(hit(q, tr("Open in the browser"), IconRef::Glyph(g::GLOBE), tr("Web"), Act::Url(u), 940));
    }
    let e = st.cfg.search.engine;
    v.push(hit(q, &tr("Search with {}").replace("{}", e.name()), IconRef::Glyph(g::GLOBE), tr("Web"), Act::Url(e.url(q)), 40));
    sort(&mut v);
    v
}
pub fn sort(v: &mut [Hit]) {
    v.sort_by(|a, b| b.score.cmp(&a.score).then(a.title.len().cmp(&b.title.len())));
}
/// Results that come late do not move the one that was chosen, or Enter would open another. It keeps its row; at the
/// top nothing has been chosen yet, and the best one goes there.
pub fn hold(before: &[Hit], at: usize, now: &mut Vec<Hit>) {
    let Some(h) = before.get(at).filter(|_| at > 0 && cfg!(not(windows))) else { return };
    if let Some(i) = now.iter().position(|n| (n.kind, &n.title, &n.sub) == (h.kind, &h.title, &h.sub)) {
        let h = now.remove(i);
        now.insert(at.min(now.len()), h);
    }
}
/// Recompute search results after the app list changed, keeping file hits that arrived earlier.
pub fn refresh(st: &State, query: &str, previous: &[Hit]) -> Vec<Hit> {
    let mut v = results(st, query);
    if !v.is_empty() {
        v.extend(previous.iter().filter(|h| matches!(h.icon, IconRef::File(_))).cloned());
        sort(&mut v);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state() -> State {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.apps = ["Notepad", "Notion", "Steam", "Calculator"].iter().map(|n| smooth_platform::apps::App { id: n.to_lowercase(), name: n.to_string(), ..Default::default() }).collect();
        st
    }
    #[test]
    fn the_obvious_answer_comes_first() {
        let st = state();
        let first = |q: &str| results(&st, q)[0].title.clone();
        assert_eq!(first("notep"), "Notepad");
        assert_eq!(first("2+2*3"), "8");
        assert_eq!(first("timer 10"), "Timer 10m");
        assert_eq!(first("таймер 10"), "Timer 10m");
        assert_eq!(first("таймер 1ч 30м"), "Timer 1h 30m");
        assert_eq!(first("yt lofi beats"), "YouTube: lofi beats");
        assert_eq!(first("rust-lang.org"), "rust-lang.org");
        assert_eq!(first("shut"), "Shut down");
        assert_eq!(first("how tall is the eiffel tower"), "how tall is the eiffel tower");
        assert!(results(&st, "  ").is_empty());
    }
    #[test]
    fn pinning_from_the_results_can_be_taken_back() {
        let mut st = state();
        st.results = results(&st, "notep");
        let can = |st: &State, on: bool| st.results[0].more.iter().any(|m| matches!(&m.2, Act::StartPin(id, x) if id == "notepad" && *x == on));
        assert!(can(&st, true) && !can(&st, false));
        st.cfg.bar.start_pins = Some(vec!["notepad".into()]);
        pins_changed(&mut st);
        assert!(can(&st, false) && !can(&st, true));
        assert!(st.results.iter().filter(|h| !matches!(h.act, Act::Launch(_))).all(|h| h.more.is_empty()));
    }
    #[test]
    fn an_app_can_be_found_and_removed() {
        let mut st = state();
        let what = |st: &State, id: &str| with_app(st, id).concat().iter().map(|m| m.1).collect::<Vec<_>>();
        let (at, off) = ("Open file location", "Uninstall…");
        assert!(![at, off].iter().any(|t| what(&st, "notepad").contains(t)));
        let path = |p: &str| if cfg!(windows) { format!("C:{}", p.replace('/', "\\")) } else { p.to_string() };
        (st.apps[0].target, st.apps[0].remove) = (path("/Notes/n.exe"), Remove::Entry(Default::default()));
        assert!([at, off].iter().all(|t| what(&st, "notepad").contains(t)));
        // Nothing goes without a question.
        assert!(with_app(&st, "notepad")[2].iter().all(|m| matches!(&m.2, Act::Open(What::Menu(Menu::Uninstall(id))) if id == "notepad")));
        (st.apps[1].id, st.apps[1].place) = ("Notion_x!App".into(), path("/Apps/Notion"));
        assert!([at, "App settings"].iter().all(|t| what(&st, "Notion_x!App").contains(t)));
        assert!(what(&st, &path("/tool.exe")).contains(&at));
    }
    /// Reads the sources, so that no text of the interface is forgotten.
    #[test]
    fn everything_has_a_translation() {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for f in std::fs::read_dir(dir).unwrap().flatten() {
                if f.path().is_dir() {
                    walk(&f.path(), out);
                } else if f.path().extension().is_some_and(|e| e == "rs") {
                    let s = std::fs::read_to_string(f.path()).unwrap();
                    out.extend(s.split("tr(\"").skip(1).filter_map(|t| Some(t[..t.find("\")")?].to_string())));
                }
            }
        }
        let mut all: Vec<String> = PAGES.iter().map(|p| p.0.to_string()).collect();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
        all.retain(|t| !t.contains("\").skip"));
        assert!(all.len() > 300);
        let missing: Vec<_> = all.iter().filter(|t| !smooth_core::i18n::known(t)).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
    #[cfg(not(windows))]
    #[test]
    fn things_are_found_by_what_they_are() {
        let mut st = state();
        let app = |name: &str, words: &[&str]| smooth_platform::apps::App { id: name.to_lowercase(), name: name.into(), words: words.iter().map(|w| w.to_string()).collect(), ..Default::default() };
        st.apps.extend([app("Konsole", &["Terminal", "command line"]), app("Firefox", &["Web Browser", "internet"])]);
        let first = |q: &str| results(&st, q)[0].clone();
        assert_eq!((first("terminal").title.as_str(), first("terminal").sub.as_str()), ("Konsole", "Terminal"));
        assert_eq!(first("browser").title, "Firefox");
        // Its own name says enough.
        assert_eq!((first("konsole").title.as_str(), first("konsole").sub.as_str()), ("Konsole", ""));
        assert_eq!(first("reboot").title, "Restart");
        assert_eq!(first("logout").title, "Sign out");
        assert_eq!(first("calendar").title, "Calendar");
        // One word must not be enough to turn the computer off when it can mean something else.
        assert!(!matches!(first("power").act, Act::Session(_)));
    }
    #[cfg(not(windows))]
    #[test]
    fn late_results_leave_the_chosen_one_alone() {
        let named = |t: &str, score| hit(t, "", IconRef::Glyph(g::GLOBE), "App", Act::None, score);
        let titles = |v: &[Hit]| v.iter().map(|h| h.title.clone()).collect::<Vec<_>>();
        let before = vec![named("a", 900), named("b", 50), named("c", 40)];
        let late = vec![named("a", 900), named("x", 60), named("y", 60), named("b", 50), named("c", 40)];
        let mut now = late.clone();
        hold(&before, 1, &mut now);
        assert_eq!(titles(&now), ["a", "b", "x", "y", "c"]);
        // Nothing was chosen yet.
        now = late.clone();
        hold(&before, 0, &mut now);
        assert_eq!(titles(&now), titles(&late));
        // It is gone.
        now = vec![named("a", 900)];
        hold(&before, 2, &mut now);
        assert_eq!(titles(&now), ["a"]);
    }
    #[test]
    fn the_web_is_always_an_option() {
        assert!(results(&state(), "zzzz").iter().any(|h| matches!(&h.act, Act::Url(u) if u.contains("zzzz"))));
    }
    #[test]
    fn refresh_drops_uninstalled_apps_and_keeps_files() {
        let mut st = state();
        let mut prev = results(&st, "notep");
        prev.push(file_hit(&smooth_platform::files::Hit { name: "notes.txt".into(), path: r"C:\notes.txt".into(), folder: false }));
        st.apps.retain(|a| a.id != "notepad");
        let after = refresh(&st, "notep", &prev);
        assert!(!after.iter().any(|h| matches!(&h.act, Act::Launch(id) if id == "notepad")));
        assert!(after.iter().any(|h| matches!(&h.icon, IconRef::File(p) if p == r"C:\notes.txt")));
    }
}
