//! The settings of the system, for the pages of ours: screens, pointers, keyboard, sleep and default apps. KWin and the
//! services of Plasma do the work and keep the values; this only asks and tells.
use crate::bus::{self, flag, num, text, Peer};
use crate::entries::{self, Entry};
use crate::util::{config_home, data_dirs, kde, value};
use crate::Post;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use zbus::zvariant::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mode {
    pub id: String,
    pub size: (u32, u32),
    pub hertz: f64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub name: String,
    pub on: bool,
    pub first: bool,
    /// The best first.
    pub modes: Vec<Mode>,
    pub mode: String,
    pub scale: f64,
    /// Quarter turns.
    pub turn: u8,
}
impl Output {
    pub fn now(&self) -> Option<&Mode> {
        self.modes.iter().find(|m| m.id == self.mode)
    }
    /// Every size once, with the mode that suits it best.
    pub fn sizes(&self) -> Vec<&Mode> {
        let hertz = self.now().map_or(60.0, |m| m.hertz);
        let mut out: Vec<&Mode> = vec![];
        for m in &self.modes {
            match out.iter_mut().find(|o| o.size == m.size) {
                Some(o) if (m.hertz - hertz).abs() < (o.hertz - hertz).abs() => *o = m,
                Some(_) => {}
                None => out.push(m),
            }
        }
        out
    }
    /// The rates of the size in use, each once.
    pub fn rates(&self) -> Vec<&Mode> {
        let mut out: Vec<&Mode> = vec![];
        for m in self.modes.iter().filter(|m| self.now().is_some_and(|n| n.size == m.size)) {
            if !out.iter().any(|o| o.hertz.round() == m.hertz.round()) || m.id == self.mode {
                out.retain(|o| o.hertz.round() != m.hertz.round());
                out.push(m);
            }
        }
        out
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pointer {
    pub id: String,
    pub name: String,
    pub touchpad: bool,
    /// −1 to 1.
    pub speed: f32,
    /// 0.1 to 3, 1 is usual.
    pub scroll: f32,
    pub natural: bool,
    /// Faster hands move it further. `None`: it cannot do otherwise.
    pub adaptive: Option<bool>,
    pub tap: Option<bool>,
    pub typing: Option<bool>,
    pub left: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Natural,
    Adaptive,
    Tap,
    Typing,
    Left,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// `us`, `us(intl)`
    pub id: String,
    pub name: String,
}
/// Minutes until something happens; 0 is never.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Idle {
    pub screen: u32,
    pub sleep: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Browser,
    Mail,
    Files,
    Text,
    Pictures,
    Video,
    Music,
    Pdf,
}
impl Kind {
    pub const ALL: [Kind; 8] = [Kind::Browser, Kind::Mail, Kind::Files, Kind::Text, Kind::Pictures, Kind::Video, Kind::Music, Kind::Pdf];
    /// The first one decides which app it is; the others go with it where the app can open them.
    fn mimes(self) -> &'static [&'static str] {
        match self {
            Kind::Browser => &["x-scheme-handler/https", "x-scheme-handler/http", "text/html", "application/xhtml+xml"],
            Kind::Mail => &["x-scheme-handler/mailto"],
            Kind::Files => &["inode/directory"],
            Kind::Text => &["text/plain", "text/markdown", "application/x-shellscript"],
            Kind::Pictures => &["image/png", "image/jpeg", "image/webp", "image/gif", "image/avif", "image/heif", "image/bmp", "image/tiff", "image/svg+xml"],
            Kind::Video => &["video/mp4", "video/x-matroska", "video/webm", "video/quicktime", "video/x-msvideo", "video/mpeg", "video/ogg"],
            Kind::Music => &["audio/mpeg", "audio/flac", "audio/ogg", "audio/x-vorbis+ogg", "audio/mp4", "audio/x-wav", "audio/aac"],
            Kind::Pdf => &["application/pdf"],
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opens {
    pub kind: Kind,
    /// Id of the entry in use, empty when nothing opens it.
    pub app: String,
    pub apps: Vec<(String, String)>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setup {
    pub outputs: Vec<Output>,
    /// The picture has just been changed, and goes back by itself unless somebody can see it.
    pub trial: bool,
    pub night: bool,
    /// All day, not only when it is dark.
    pub night_always: bool,
    /// In kelvin.
    pub warmth: u32,
    pub pointers: Vec<Pointer>,
    pub layouts: Vec<Layout>,
    /// Milliseconds, and times a second.
    pub delay: u32,
    pub rate: f32,
    pub plugged: Idle,
    pub battery: Idle,
    pub lid: Option<u32>,
    pub button: u32,
    pub defaults: Vec<Opens>,
}
/// What the lid and the button can do, in the numbers of Plasma.
pub mod act {
    pub const NOTHING: u32 = 0;
    pub const SLEEP: u32 = 1;
    pub const ASK: u32 = 16;
    pub const LOCK: u32 = 32;
    pub const SCREEN: u32 = 64;
}
pub const WARMTH: std::ops::RangeInclusive<u32> = 2500..=6000;

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Refresh,
    /// The screen, and what comes after its name for `kscreen-doctor`: `scale.1.25`.
    Output(String, String),
    /// The same, but it goes back unless it is kept.
    Try(String, String),
    Keep,
    Back,
    Night(bool),
    NightAlways(bool),
    Warmth(u32),
    Speed(String, f32),
    Scroll(String, f32),
    Knob(String, Knob, bool),
    Layouts(Vec<String>),
    Delay(u32),
    Rate(f32),
    /// On the charger or not, and the times.
    Idle(bool, Idle),
    Lid(u32),
    Button(u32),
    App(Kind, String),
    /// Connect a device that is paired, or let it go.
    Bluetooth(String, bool),
}
impl Cmd {
    /// A dragged slider sends many of these, and only the last one matters.
    fn replaces(&self, o: &Cmd) -> bool {
        match (self, o) {
            (Cmd::Speed(a, _), Cmd::Speed(b, _)) | (Cmd::Scroll(a, _), Cmd::Scroll(b, _)) => a == b,
            (Cmd::Warmth(_), Cmd::Warmth(_)) | (Cmd::Delay(_), Cmd::Delay(_)) | (Cmd::Rate(_), Cmd::Rate(_)) | (Cmd::Refresh, Cmd::Refresh) => true,
            _ => false,
        }
    }
}

// Asking.

fn run(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}
fn outputs_from(json: &str) -> Vec<Output> {
    let Ok(all) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let mut v: Vec<Output> = all["outputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["connected"].as_bool() == Some(true))
        .map(|o| {
            let mut modes: Vec<Mode> = o["modes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| Mode {
                    id: m["id"].as_str().unwrap_or("").into(),
                    size: (m["size"]["width"].as_u64().unwrap_or(0) as u32, m["size"]["height"].as_u64().unwrap_or(0) as u32),
                    hertz: m["refreshRate"].as_f64().unwrap_or(0.0),
                })
                .filter(|m| !m.id.is_empty() && m.size.0 > 0)
                .collect();
            modes.sort_by(|a, b| (b.size.0 * b.size.1).cmp(&(a.size.0 * a.size.1)).then(b.size.cmp(&a.size)).then(b.hertz.total_cmp(&a.hertz)));
            Output {
                name: o["name"].as_str().unwrap_or("").into(),
                on: o["enabled"].as_bool().unwrap_or(false),
                first: o["priority"].as_u64() == Some(1),
                modes,
                mode: o["currentModeId"].as_str().unwrap_or("").into(),
                scale: o["scale"].as_f64().unwrap_or(1.0),
                turn: match o["rotation"].as_u64() {
                    Some(2) => 1,
                    Some(4) => 2,
                    Some(8) => 3,
                    _ => 0,
                },
            }
        })
        .collect();
    v.sort_by_key(|o| (!o.first, o.name.clone()));
    v
}
fn outputs() -> Vec<Output> {
    run("kscreen-doctor", &["-j"]).map(|t| outputs_from(&t)).unwrap_or_default()
}
fn device(id: &str) -> Option<Peer> {
    Peer::session("org.kde.KWin", &format!("/org/kde/KWin/InputDevice/{id}"), "org.kde.KWin.InputDevice")
}
fn pointers() -> Vec<Pointer> {
    let all = Peer::session("org.kde.KWin", "/org/kde/KWin/InputDevice", "org.kde.KWin.InputDeviceManager").and_then(|p| p.prop("devicesSysNames"));
    let mut v: Vec<Pointer> = all
        .map(|v| bus::strings(&v))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| {
            let d = device(&id)?.all();
            // Some keyboards say they are mice as well; those have nothing to press.
            if !flag(&d, "pointer") || num(&d, "supportedButtons").unwrap_or(0.0) == 0.0 || flag(&d, "isVirtual") {
                return None;
            }
            let can = |k: &str, v: &str| flag(&d, k).then(|| flag(&d, v));
            Some(Pointer {
                name: text(&d, "name"),
                touchpad: flag(&d, "touchpad"),
                speed: num(&d, "pointerAcceleration").unwrap_or(0.0) as f32,
                scroll: num(&d, "scrollFactor").unwrap_or(1.0) as f32,
                natural: flag(&d, "naturalScroll"),
                adaptive: can("supportsPointerAccelerationProfileFlat", "pointerAccelerationProfileAdaptive"),
                tap: num(&d, "tapFingerCount").filter(|n| *n > 0.0).map(|_| flag(&d, "tapToClick")),
                typing: can("supportsDisableWhileTyping", "disableWhileTyping"),
                left: flag(&d, "leftHanded"),
                id,
            })
        })
        .collect();
    v.sort_by(|a, b| b.touchpad.cmp(&a.touchpad).then(a.name.cmp(&b.name)));
    v
}

/// Layouts and their variants out of the list of X: id and English name.
fn layouts_from(list: &str) -> Vec<Layout> {
    let mut part = "";
    let mut v = vec![];
    for l in list.lines() {
        if let Some(p) = l.strip_prefix("! ") {
            part = p.trim();
            continue;
        }
        let Some((id, rest)) = l.trim().split_once(char::is_whitespace) else { continue };
        let rest = rest.trim();
        match part {
            "layout" if id != "custom" => v.push(Layout { id: id.into(), name: rest.into() }),
            "variant" => {
                if let Some((of, name)) = rest.split_once(": ") {
                    v.push(Layout { id: format!("{of}({id})"), name: name.into() });
                }
            }
            _ => {}
        }
    }
    v
}
/// All there are, read once.
pub fn all_layouts() -> &'static [Layout] {
    static ALL: std::sync::OnceLock<Vec<Layout>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let text = data_dirs().iter().find_map(|d| std::fs::read_to_string(d.join("X11/xkb/rules/evdev.lst")).ok());
        layouts_from(&text.unwrap_or_default())
    })
}
fn halves(id: &str) -> (&str, &str) {
    id.strip_suffix(')').and_then(|s| s.split_once('(')).unwrap_or((id, ""))
}
fn layouts() -> Vec<Layout> {
    let (mut ids, mut kinds) = (kde("kxkbrc", "Layout", "LayoutList").unwrap_or_default(), kde("kxkbrc", "Layout", "VariantList").unwrap_or_default());
    if ids.is_empty() || kde("kxkbrc", "Layout", "Use").as_deref() != Some("true") {
        // Then the one of the computer counts.
        let d = Peer::system("org.freedesktop.locale1", "/org/freedesktop/locale1", "org.freedesktop.locale1").map(|p| p.all()).unwrap_or_default();
        (ids, kinds) = (text(&d, "X11Layout"), text(&d, "X11Variant"));
    }
    if ids.is_empty() {
        ids = "us".into();
    }
    let kinds: Vec<&str> = kinds.split(',').collect();
    ids.split(',')
        .enumerate()
        .filter(|(_, l)| !l.is_empty())
        .map(|(i, l)| {
            let id = kinds.get(i).filter(|k| !k.is_empty()).map_or(l.to_string(), |k| format!("{l}({k})"));
            let name = all_layouts().iter().find(|x| x.id == id).map_or(id.clone(), |x| x.name.clone());
            Layout { id, name }
        })
        .collect()
}

const POWER: &str = "powerdevilrc";
fn number(file: &str, group: &str, key: &str) -> Option<i64> {
    kde(file, group, key)?.parse().ok()
}
fn idle(profile: &str) -> Idle {
    // What Plasma does as long as nothing is written down.
    let (screen, sleep) = if profile == "AC" { (600, 900) } else { (300, 600) };
    let show = format!("{profile}][Display");
    let rest = format!("{profile}][SuspendAndShutdown");
    let on = kde(POWER, &show, "TurnOffDisplayWhenIdle").as_deref() != Some("false");
    let time = |g: &str, k: &str, or: i64| number(POWER, g, k).unwrap_or(or).max(0) as u32 / 60;
    Idle {
        screen: if on { time(&show, "TurnOffDisplayIdleTimeoutSec", screen) } else { 0 },
        sleep: if number(POWER, &rest, "AutoSuspendAction") == Some(0) { 0 } else { time(&rest, "AutoSuspendIdleTimeoutSec", sleep) },
    }
}
fn lid() -> Option<u32> {
    let there: bool = Peer::session("org.kde.Solid.PowerManagement", "/org/kde/Solid/PowerManagement", "org.kde.Solid.PowerManagement")?.get("isLidPresent", &())?;
    there.then(|| number(POWER, "AC][SuspendAndShutdown", "LidAction").unwrap_or(act::SLEEP as i64) as u32)
}

/// The default apps as https://specifications.freedesktop.org/mime-apps-spec has it. The files come in the order in
/// which they count.
fn opener(files: &[String], mime: &str, there: &dyn Fn(&str) -> bool) -> Option<String> {
    let find = |f: &String, group: &str| value(f, group, mime)?.split(';').map(str::trim).find(|a| !a.is_empty() && there(a)).map(String::from);
    files.iter().find_map(|f| find(f, "Default Applications")).or_else(|| files.iter().find_map(|f| find(f, "Added Associations")))
}
fn defaults() -> Vec<Opens> {
    let mut dirs = vec![config_home()];
    dirs.extend(std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into()).split(':').map(Into::into));
    dirs.extend(data_dirs().into_iter().map(|d| d.join("applications")));
    let files: Vec<String> = dirs.iter().flat_map(|d| ["kde-mimeapps.list", "mimeapps.list"].map(|f| d.join(f))).filter_map(|f| std::fs::read_to_string(f).ok()).collect();
    entries::with(|all| {
        let can = |e: &Entry, m: &str| e.mimes.iter().any(|x| x == m);
        Kind::ALL
            .iter()
            .map(|k| {
                let mime = k.mimes()[0];
                let mut apps: Vec<(String, String)> = all.iter().filter(|e| !e.hidden && can(e, mime)).map(|e| (e.id.clone(), e.name.clone())).collect();
                apps.sort_by_key(|a| a.1.to_lowercase());
                apps.dedup_by(|a, b| a.0 == b.0);
                let there = |id: &str| all.iter().any(|e| e.id == id);
                // Where nobody has chosen, the desktop has rules of its own.
                let app = opener(&files, mime, &there).or_else(|| run("xdg-mime", &["query", "default", mime]).map(|s| s.trim().to_string()).filter(|a| there(a))).unwrap_or_default();
                // Whatever is in use belongs in the list, also when it does not say that it can.
                if let Some(e) = all.iter().find(|e| e.id == app).filter(|e| !apps.iter().any(|a| a.0 == e.id)) {
                    apps.insert(0, (e.id.clone(), e.name.clone()));
                }
                Opens { kind: *k, app, apps }
            })
            .collect()
    })
}

/// What takes a while to find out is only asked again when it may be different.
fn look(trial: bool, old: &Setup, screens: bool, apps: bool) -> Setup {
    let night = |k: &str| kde("kwinrc", "NightColor", k);
    Setup {
        outputs: if screens { outputs() } else { old.outputs.clone() },
        trial,
        night: night("Active").as_deref() == Some("true"),
        night_always: night("Mode").as_deref() == Some("Constant"),
        warmth: night("NightTemperature").and_then(|t| t.parse().ok()).unwrap_or(4500),
        pointers: pointers(),
        layouts: layouts(),
        delay: number("kcminputrc", "Keyboard", "RepeatDelay").unwrap_or(600) as u32,
        rate: kde("kcminputrc", "Keyboard", "RepeatRate").and_then(|r| r.parse().ok()).unwrap_or(25.0),
        plugged: idle("AC"),
        battery: idle("Battery"),
        lid: lid(),
        button: number(POWER, "AC][SuspendAndShutdown", "PowerButtonAction").unwrap_or(act::ASK as i64) as u32,
        defaults: if apps { defaults() } else { old.defaults.clone() },
    }
}

// Telling.

/// Plasma's own tool writes, so that nobody else's change to the same file is lost, and everybody hears of it.
fn write(file: &str, groups: &[&str], key: &str, value: &str) {
    let mut args = vec!["--notify", "--file", file];
    groups.iter().for_each(|g| args.extend(["--group", g]));
    args.extend(["--key", key, "--", value]);
    if run("kwriteconfig6", &args).is_none() {
        eprintln!("{file} could not be changed: {key}");
    }
}
fn signal(path: &str, iface: &str, name: &str) {
    if let Some(c) = bus::session() {
        let _ = c.emit_signal(None::<&str>, path, iface, name, &());
    }
}
fn power_changed() {
    if let Some(p) = Peer::session("org.kde.Solid.PowerManagement", "/org/kde/Solid/PowerManagement", "org.kde.Solid.PowerManagement") {
        let _ = p.ask("reparseConfiguration", &());
        let _ = p.ask("refreshStatus", &());
    }
}
fn screen(name: &str, what: &str) -> bool {
    run("kscreen-doctor", &[&format!("output.{name}.{what}")]).is_some()
}
fn tell(c: &Cmd) {
    let device = |id: &str, key: &str, v: Value| device(id).is_some_and(|d| d.set(key, v));
    match c {
        Cmd::Output(name, what) | Cmd::Try(name, what) => drop(screen(name, what)),
        Cmd::Night(on) => write("kwinrc", &["NightColor"], "Active", &on.to_string()),
        Cmd::NightAlways(on) => write("kwinrc", &["NightColor"], "Mode", if *on { "Constant" } else { "DarkLight" }),
        Cmd::Warmth(k) => write("kwinrc", &["NightColor"], "NightTemperature", &k.to_string()),
        Cmd::Speed(id, v) => drop(device(id, "pointerAcceleration", Value::from(v.clamp(-1.0, 1.0) as f64))),
        Cmd::Scroll(id, v) => drop(device(id, "scrollFactor", Value::from(v.clamp(0.1, 3.0) as f64))),
        Cmd::Knob(id, k, on) => {
            let (key, on) = match k {
                Knob::Natural => ("naturalScroll", *on),
                Knob::Adaptive if !on => ("pointerAccelerationProfileFlat", true),
                Knob::Adaptive => ("pointerAccelerationProfileAdaptive", true),
                Knob::Tap => ("tapToClick", *on),
                Knob::Typing => ("disableWhileTyping", *on),
                Knob::Left => ("leftHanded", *on),
            };
            device(id, key, Value::from(on));
        }
        Cmd::Layouts(ids) => {
            let (a, b): (Vec<_>, Vec<_>) = ids.iter().map(|i| halves(i)).unzip();
            write("kxkbrc", &["Layout"], "LayoutList", &a.join(","));
            write("kxkbrc", &["Layout"], "VariantList", &b.join(","));
            write("kxkbrc", &["Layout"], "Use", "true");
            signal("/Layouts", "org.kde.keyboard", "reloadConfig");
        }
        Cmd::Delay(ms) => write("kcminputrc", &["Keyboard"], "RepeatDelay", &ms.to_string()),
        Cmd::Rate(n) => write("kcminputrc", &["Keyboard"], "RepeatRate", &format!("{n:.0}")),
        Cmd::Idle(plugged, t) => {
            let p = if *plugged { "AC" } else { "Battery" };
            write(POWER, &[p, "Display"], "TurnOffDisplayWhenIdle", if t.screen > 0 { "true" } else { "false" });
            if t.screen > 0 {
                write(POWER, &[p, "Display"], "TurnOffDisplayIdleTimeoutSec", &(t.screen * 60).to_string());
            }
            write(POWER, &[p, "SuspendAndShutdown"], "AutoSuspendAction", if t.sleep > 0 { "1" } else { "0" });
            if t.sleep > 0 {
                write(POWER, &[p, "SuspendAndShutdown"], "AutoSuspendIdleTimeoutSec", &(t.sleep * 60).to_string());
            }
            power_changed();
        }
        Cmd::Lid(a) | Cmd::Button(a) => {
            let key = if matches!(c, Cmd::Lid(_)) { "LidAction" } else { "PowerButtonAction" };
            for p in ["AC", "Battery", "LowBattery"] {
                write(POWER, &[p, "SuspendAndShutdown"], key, &a.to_string());
            }
            power_changed();
        }
        Cmd::App(kind, id) => {
            let can = entries::by_id(id).map(|e| e.mimes).unwrap_or_default();
            for (n, m) in kind.mimes().iter().enumerate() {
                if n == 0 || can.iter().any(|c| c == m) {
                    write("mimeapps.list", &["Default Applications"], m, &format!("{id};"));
                }
            }
            if *kind == Kind::Browser {
                write("kdeglobals", &["General"], "BrowserApplication", id);
            }
        }
        Cmd::Bluetooth(name, on) => {
            // It may take the device a while to answer.
            let (name, on) = (name.clone(), *on);
            crate::util::thread("bluetooth", move || crate::net::link(&name, on));
        }
        Cmd::Refresh | Cmd::Keep | Cmd::Back => {}
    }
}

/// How long a new picture has to be confirmed.
pub const TRIAL: Duration = Duration::from_secs(15);

/// The next thing to do. Of several in a row that replace each other only the last one.
fn next(rx: &Receiver<Cmd>, kept: &mut Option<Cmd>, until: Option<Instant>) -> Result<Cmd, RecvTimeoutError> {
    let mut c = match kept.take() {
        Some(c) => c,
        None => match until {
            Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now()))?,
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected)?,
        },
    };
    while let Ok(n) = rx.try_recv() {
        if n.replaces(&c) {
            c = n;
        } else {
            *kept = Some(n);
            break;
        }
    }
    Ok(c)
}
pub fn start(post: Post<Setup>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("setup", move || {
        let mut kept = None;
        // What to go back to, and when.
        let mut before: Option<(Cmd, Instant)> = None;
        let (mut last, mut screens, mut apps) = (Setup::default(), false, false);
        loop {
            let c = match next(&rx, &mut kept, before.as_ref().map(|b| b.1)) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => Cmd::Back,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match &c {
                Cmd::Try(name, _) => {
                    let was = outputs();
                    let mode = was.iter().find(|o| o.name == *name).map(|o| format!("mode.{}", o.mode));
                    tell(&c);
                    // Trying several in a row leads back to the one before all of them.
                    let old = before.take().map(|b| b.0).filter(|o| matches!(o, Cmd::Output(n, _) if n == name));
                    before = old.or(mode.map(|m| Cmd::Output(name.clone(), m))).map(|o| (o, Instant::now() + TRIAL));
                }
                Cmd::Keep => before = None,
                Cmd::Back => {
                    if let Some((o, _)) = before.take() {
                        tell(&o);
                    }
                }
                c => tell(c),
            }
            screens |= matches!(c, Cmd::Refresh | Cmd::Output(..) | Cmd::Try(..) | Cmd::Back);
            apps |= matches!(c, Cmd::Refresh | Cmd::App(..));
            if kept.is_none() {
                last = look(before.is_some(), &last, screens, apps);
                (screens, apps) = (false, false);
                post(last.clone());
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screens_are_understood() {
        let j = r#"{"outputs":[
            {"name":"HDMI-1","connected":true,"enabled":true,"priority":2,"scale":1,"rotation":2,"currentModeId":"3","modes":[{"id":"3","refreshRate":30.0,"size":{"width":3840,"height":2160}}]},
            {"name":"DP-9","connected":false},
            {"name":"eDP-1","connected":true,"enabled":true,"priority":1,"scale":1.25,"rotation":1,"currentModeId":"1","modes":[
                {"id":"5","refreshRate":59.95,"size":{"width":1600,"height":900}},{"id":"2","refreshRate":48.01,"size":{"width":1920,"height":1080}},
                {"id":"1","refreshRate":60.01,"size":{"width":1920,"height":1080}},{"id":"4","refreshRate":59.98,"size":{"width":1920,"height":1080}}]}]}"#;
        let v = outputs_from(j);
        assert_eq!(v.iter().map(|o| (o.name.as_str(), o.first, o.turn, o.scale)).collect::<Vec<_>>(), [("eDP-1", true, 0, 1.25), ("HDMI-1", false, 1, 1.0)]);
        assert_eq!(v[0].sizes().iter().map(|m| (m.id.as_str(), m.size.0)).collect::<Vec<_>>(), [("1", 1920), ("5", 1600)]);
        // Two that look the same are one, and it is the one in use.
        assert_eq!(v[0].rates().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert!(outputs_from("nonsense").is_empty());
    }
    #[test]
    fn layouts_are_found() {
        let v = layouts_from("! model\n  pc101  Generic\n\n! layout\n  us   English (US)\n  ca  French (Canada)\n  custom  A user-defined custom Layout\n\n! variant\n  intl   us: English (US, intl., with dead keys)\n! option\n  grp  x\n");
        assert_eq!(v.iter().map(|l| (l.id.as_str(), l.name.as_str())).collect::<Vec<_>>(), [("us", "English (US)"), ("ca", "French (Canada)"), ("us(intl)", "English (US, intl., with dead keys)")]);
        assert_eq!((halves("us(intl)"), halves("us")), (("us", "intl"), ("us", "")));
    }
    #[test]
    fn the_first_file_that_knows_an_installed_app_decides() {
        let f = |s: &str| s.to_string();
        let files =
            [f("[Added Associations]\ntext/plain=c.desktop;\n[Default Applications]\nimage/png=gone.desktop;b.desktop;\n"), f("[Default Applications]\ntext/plain=a.desktop\nimage/png=a.desktop\n")];
        let there = |id: &str| id != "gone.desktop";
        assert_eq!(opener(&files, "image/png", &there).as_deref(), Some("b.desktop"));
        assert_eq!(opener(&files, "text/plain", &there).as_deref(), Some("a.desktop"));
        assert_eq!(opener(&files, "video/mp4", &there), None);
    }
    #[test]
    fn only_the_last_of_a_drag_counts() {
        let (tx, rx) = channel();
        let s = |v| Cmd::Speed("event1".into(), v);
        for c in [s(0.1), s(0.2), s(0.3), Cmd::Night(true), Cmd::Night(false)] {
            tx.send(c).unwrap();
        }
        let mut kept = None;
        assert_eq!([0; 3].map(|_| next(&rx, &mut kept, None).unwrap()), [s(0.3), Cmd::Night(true), Cmd::Night(false)]);
        assert_eq!(next(&rx, &mut kept, Some(Instant::now())), Err(RecvTimeoutError::Timeout));
    }
}
