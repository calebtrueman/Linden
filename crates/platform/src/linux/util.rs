//! Small helpers around the system.
use crate::bus::Peer;
pub use crate::desk::{cursor, idle_seconds, monitor_at, monitors, Monitor};
use sha2::Digest;
use std::ffi::{c_int, CStr, CString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

pub fn hwnd(h: isize) -> HWND {
    HWND(h)
}
pub fn id(h: HWND) -> isize {
    h.0
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}
fn xdg(var: &str, or: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(or))
}
pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}
pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}
/// Where programs put what belongs to all users, one's own folder first.
pub fn data_dirs() -> Vec<PathBuf> {
    let mut v = vec![data_home()];
    let all = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    v.extend(all.split(':').filter(|s| s.starts_with('/')).map(PathBuf::from));
    // Present in every session with Flatpak, but not in one that was started before it was installed.
    v.extend([data_home().join("flatpak/exports/share"), "/var/lib/flatpak/exports/share".into()]);
    let mut out: Vec<PathBuf> = vec![];
    for d in v {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}
/// `~/.local/share/smooth`, or `SMOOTH_HOME` for tests and portable use.
pub fn data_dir() -> PathBuf {
    std::env::var_os("SMOOTH_HOME").map(PathBuf::from).unwrap_or_else(|| data_home().join("smooth"))
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
/// Seconds of local time for a moment in UTC, daylight saving included.
pub fn to_local(utc: i64) -> i64 {
    unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&(utc as libc::time_t), &mut t).is_null() {
            return utc;
        }
        utc + t.tm_gmtoff
    }
}
pub fn local_now() -> i64 {
    to_local(now())
}
static BLURS: AtomicBool = AtomicBool::new(true);
/// Can what is behind a window be blurred live? KWin can, unless somebody switched that off or the graphics are too
/// weak for it.
pub fn win11() -> bool {
    BLURS.load(Relaxed)
}
pub fn set_blurs(yes: bool) {
    BLURS.store(yes, Relaxed);
}

// The settings of KDE: files with groups, one's own over those of the system.

fn group<'a>(text: &'a str, group: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let head = group.to_string();
    let mut inside = false;
    text.lines().filter_map(move |l| {
        let l = l.trim();
        if l.starts_with('[') {
            inside = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')).is_some_and(|g| g == head);
            return None;
        }
        // `Key[$e]=…`: the mark in brackets says how to read it, not what it is called.
        let (k, v) = l.split_once('=')?;
        inside.then(|| (k.split("[$").next().unwrap_or(k).trim(), v.trim()))
    })
}
pub(crate) fn value(text: &str, g: &str, key: &str) -> Option<String> {
    group(text, g).find(|(k, _)| *k == key).map(|(_, v)| v.to_string())
}
fn config_dirs() -> Vec<PathBuf> {
    let mut v = vec![config_home()];
    // Where Plasma writes down what the chosen look brings along.
    v.push(config_home().join("kdedefaults"));
    let all = std::env::var("XDG_CONFIG_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    v.extend(all.split(':').filter(|s| s.starts_with('/')).map(PathBuf::from));
    // Fedora keeps its own defaults here.
    v.push("/usr/share/kde-settings/kde-profile/default/xdg".into());
    v
}
/// One setting of KDE. The group is written without the outer brackets: `General`, `a][b`.
pub fn kde(file: &str, g: &str, key: &str) -> Option<String> {
    let mut dirs = config_dirs();
    // Where the session wears our look, the user's own was put aside.
    if let Some(own) = crate::clothes::own(file, g, key) {
        if own.is_some() {
            return own;
        }
        dirs.remove(0);
    }
    dirs.iter().filter_map(|d| std::fs::read_to_string(d.join(file)).ok()).find_map(|t| value(&t, g, key)).filter(|v| !v.is_empty())
}
fn colour(s: &str) -> Option<u32> {
    if let Some(h) = s.strip_prefix('#') {
        let h = if h.len() == 8 { &h[2..] } else { h };
        return u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6);
    }
    let v: Vec<u32> = s.split(',').map_while(|p| p.trim().parse().ok()).filter(|n| *n < 256).collect();
    (v.len() >= 3).then(|| v[0] << 16 | v[1] << 8 | v[2])
}
/// A colour of the scheme in use, which may be written into the settings or only be named there.
fn scheme(g: &str, key: &str) -> Option<u32> {
    if let Some(c) = kde("kdeglobals", g, key) {
        return colour(&c);
    }
    let name = kde("kdeglobals", "General", "ColorScheme").or_else(|| {
        let look = kde("kdeglobals", "KDE", "LookAndFeelPackage")?;
        let file = data_dirs().iter().map(|d| d.join("plasma/look-and-feel").join(&look).join("contents/defaults")).find(|p| p.is_file())?;
        value(&std::fs::read_to_string(file).ok()?, "kdeglobals][General", "ColorScheme")
    })?;
    let file = data_dirs().iter().map(|d| d.join("color-schemes").join(format!("{name}.colors"))).find(|p| p.is_file())?;
    value(&std::fs::read_to_string(file).ok()?, g, key).and_then(|c| colour(&c))
}

fn locale(item: libc::nl_item) -> String {
    unsafe {
        let l = libc::newlocale(libc::LC_ALL_MASK, c"".as_ptr(), std::ptr::null_mut());
        if l.is_null() {
            return String::new();
        }
        let s = CStr::from_ptr(libc::nl_langinfo_l(item, l)).to_string_lossy().into_owned();
        libc::freelocale(l);
        s
    }
}
/// Whether decimals are written with a comma, as the region settings have it.
pub fn decimal_comma() -> bool {
    locale(libc::RADIXCHAR) == ","
}
/// Choices the user made in the system settings that the shell follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemLook {
    pub dark: bool,
    pub transparency: bool,
    pub animations: bool,
    pub h24: bool,
    /// The language of the desktop, one of `i18n::locales`.
    pub language: &'static str,
    /// The accent colour of Plasma as `0xrrggbb`.
    pub accent: Option<u32>,
}
/// The languages of the keyboards the user can switch between.
pub fn typed_languages() -> Vec<String> {
    let layouts = kde("kxkbrc", "Layout", "LayoutList").unwrap_or_default();
    layouts.split(',').filter(|l| !l.is_empty()).map(|l| spoken(l).to_string()).collect()
}
/// Layouts are named after countries.
fn spoken(layout: &str) -> &str {
    match layout {
        "us" | "gb" | "au" | "ca" => "en",
        "br" => "pt-BR",
        "cn" => "zh-CN",
        "tw" => "zh-TW",
        "jp" => "ja",
        "kr" => "ko",
        "ua" => "uk",
        "cz" => "cs",
        "at" | "ch" => "de",
        "latam" => "es",
        "dk" => "da",
        "se" => "sv",
        "gr" => "el",
        "by" => "be",
        "rs" => "sr",
        "si" => "sl",
        "vn" => "vi",
        "ir" => "fa",
        "il" => "he",
        l => l,
    }
}
fn language() -> String {
    // `LANGUAGE` is a list, and counts only when there is a language at all.
    let v = |k: &str| std::env::var(k).ok().filter(|s| !s.is_empty());
    let set = v("LC_ALL").or_else(|| v("LC_MESSAGES")).or_else(|| v("LANG")).unwrap_or_default();
    let plain = |s: &str| s.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    if matches!(plain(&set).as_str(), "" | "C" | "POSIX") {
        return "en".into();
    }
    v("LANGUAGE").and_then(|l| l.split(':').next().map(plain)).filter(|l| !l.is_empty()).unwrap_or_else(|| plain(&set))
}
pub fn system_look() -> SystemLook {
    let light = |c: u32| (c >> 16 & 255) * 299 + (c >> 8 & 255) * 587 + (c & 255) * 114 > 128_000;
    let time = locale(libc::T_FMT);
    SystemLook {
        dark: !scheme("Colors:Window", "BackgroundNormal").is_some_and(light),
        transparency: kde("kwinrc", "Plugins", "blurEnabled").as_deref() != Some("false"),
        animations: kde("kdeglobals", "KDE", "AnimationDurationFactor").and_then(|f| f.parse::<f32>().ok()) != Some(0.0),
        h24: !["%I", "%l", "%p", "%P", "%r"].iter().any(|f| time.contains(f)),
        language: smooth_core::i18n::detect(&language()),
        accent: kde("kdeglobals", "General", "AccentColor").and_then(|c| colour(&c)).or_else(|| scheme("Colors:Selection", "BackgroundNormal")),
    }
}
/// The font of the desktop: `Noto Sans,10,-1,5,…`.
pub fn font() -> String {
    kde("kdeglobals", "General", "font").and_then(|f| f.split(',').next().map(|s| s.trim().to_string())).filter(|f| !f.is_empty()).unwrap_or_else(|| "Noto Sans".into())
}

/// Nobody may ask for keys that others get, so the answer is always no.
pub fn pressed(_: VIRTUAL_KEY) -> bool {
    false
}

// Starting things.

/// Start a program that outlives this one, and does not belong to it. `token` lets its window come to the front.
pub(crate) fn spawn(name: &str, argv: &[String], dir: Option<&Path>, token: Option<String>) -> bool {
    let Some(program) = argv.first() else { return false };
    let mut c;
    if which(program).is_none() {
        return false;
    }
    // Without a place of its own, systemd would end it together with the bar.
    if std::path::Path::new("/run/systemd/system").is_dir() && which("systemd-run").is_some() && crate::bus::session().is_some_and(|b| crate::bus::there(b, "org.freedesktop.systemd1")) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let plain: String = name.trim_end_matches(".desktop").chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' { c } else { '_' }).collect();
        c = Command::new("systemd-run");
        c.args(["--user", "--scope", "--quiet", "--collect", "--slice=app.slice"]).arg(format!("--unit=app-{plain}-{}{n}.scope", std::process::id())).arg("--").args(argv);
    } else {
        c = Command::new(program);
        c.args(&argv[1..]);
    }
    if let Some(d) = dir.filter(|d| d.is_dir()) {
        c.current_dir(d);
    } else {
        c.current_dir(home());
    }
    if let Some(t) = token {
        c.env("XDG_ACTIVATION_TOKEN", &t).env("DESKTOP_STARTUP_ID", t);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let Ok(mut child) = c.spawn() else { return false };
    // Somebody has to take note of its end.
    thread("child", move || {
        let _ = child.wait();
    });
    true
}
pub(crate) fn which(program: &str) -> Option<PathBuf> {
    let there = |p: &Path| CString::new(p.as_os_str().as_encoded_bytes()).is_ok_and(|c| p.is_file() && unsafe { libc::access(c.as_ptr(), libc::X_OK) } == 0);
    if program.contains('/') {
        return Some(PathBuf::from(program)).filter(|p| there(p));
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(program)).find(|p| there(p))
}
/// What says the same as a page of the settings of Windows: the first of these that is installed.
fn page(uri: &str) -> &'static [&'static [&'static str]] {
    let p = uri.trim_start_matches("ms-settings:").split('?').next().unwrap_or("");
    match p {
        "all" => &[&["systemsettings"]],
        "display" | "display-advanced" | "display-arrange" => &[&["systemsettings", "kcm_kscreen"]],
        "nightlight" => &[&["systemsettings", "kcm_nightlight"]],
        "sound" | "sound-more" => &[&["systemsettings", "kcm_pulseaudio"]],
        "notifications" | "quiethours" | "privacy-notifications" => &[&["systemsettings", "kcm_notifications"]],
        "powersleep" | "batterysaver" | "power" => &[&["systemsettings", "kcm_powerdevilprofilesconfig"]],
        "network" | "network-status" | "network-wifi" | "network-ethernet" | "network-vpn" | "privacy-location" => &[&["systemsettings", "kcm_networkmanagement"]],
        "bluetooth" | "connecteddevices" => &[&["systemsettings", "kcm_bluetooth"]],
        "printers" => &[&["systemsettings", "kcm_printer_manager"], &["system-config-printer"]],
        "mousetouchpad" | "mouse" => &[&["systemsettings", "kcm_mouse"]],
        "devices-touchpad" => &[&["systemsettings", "kcm_touchpad"]],
        "typing" | "keyboard" | "easeofaccess-keyboard" => &[&["systemsettings", "kcm_keyboard"]],
        "personalization" => &[&["systemsettings", "kcm_lookandfeel"]],
        "personalization-background" | "background" => &[&["systemsettings", "kcm_wallpaper"]],
        "colors" | "personalization-colors" => &[&["systemsettings", "kcm_colors"]],
        "fonts" => &[&["systemsettings", "kcm_fonts"]],
        "lockscreen" => &[&["systemsettings", "kcm_screenlocker"]],
        "taskbar" => &[&["systemsettings", "kcm_keys"]],
        "defaultapps" => &[&["systemsettings", "kcm_componentchooser"]],
        "startupapps" => &[&["systemsettings", "kcm_autostart"]],
        "dateandtime" => &[&["systemsettings", "kcm_clock"]],
        "regionlanguage" | "regionformatting" => &[&["systemsettings", "kcm_regionandlang"]],
        "yourinfo" | "emailandaccounts" | "otherusers" => &[&["systemsettings", "kcm_users"]],
        "easeofaccess" | "easeofaccess-display" => &[&["systemsettings", "kcm_access"]],
        "appsfeatures" => &[&["plasma-discover", "--mode", "installed"], &["gnome-software", "--mode", "installed"]],
        "windowsupdate" => &[&["plasma-discover", "--mode", "update"], &["gnome-software", "--mode", "updates"]],
        "storagesense" => &[&["filelight"], &["baobab"]],
        "about" => &[&["kinfocenter"]],
        _ => &[],
    }
}
/// The settings of Plasma show nothing at all for a page that is not installed.
fn there(v: &[&str]) -> bool {
    which(v[0]).is_some()
        && v.get(1).filter(|m| m.starts_with("kcm_")).is_none_or(|m| {
            let own = std::env::var("QT_PLUGIN_PATH").unwrap_or_default();
            let dirs: Vec<PathBuf> = own
                .split(':')
                .filter(|d| !d.is_empty())
                .chain(["/usr/lib64/qt6/plugins", "/usr/lib/qt6/plugins", "/usr/lib/x86_64-linux-gnu/qt6/plugins", "/usr/lib/aarch64-linux-gnu/qt6/plugins"])
                .map(|d| Path::new(d).join("plasma/kcms"))
                .filter(|d| d.is_dir())
                .collect();
            // Somewhere else altogether: nobody can tell.
            dirs.is_empty() || dirs.iter().any(|d| ["systemsettings", "systemsettings_qwidgets"].iter().any(|k| d.join(k).join(format!("{m}.so")).is_file()))
        })
}
/// Whether there is something to open for a page of the settings.
pub fn has_page(uri: &str) -> bool {
    page(uri).iter().any(|v| there(v))
}
/// The program that does what one of Windows does.
fn program(target: &str) -> Option<&'static [&'static str]> {
    Some(match target {
        "taskmgr.exe" => &["plasma-systemmonitor"],
        // It lets the user choose a part of the screen, like the one of Windows.
        "ms-screenclip:" => &["spectacle", "--region"],
        "explorer.exe" => &["dolphin"],
        "bluedevil-wizard" => &["bluedevil-wizard"],
        "DisplaySwitch.exe" => &["systemsettings", "kcm_kscreen"],
        _ => return None,
    })
}
/// Open anything the desktop can open: a path, a link, or a page of the settings.
pub fn open(target: &str) -> bool {
    if let Some(id) = target.strip_prefix(crate::notify::CLICK).and_then(|n| n.parse().ok()) {
        return crate::notify::click(id);
    }
    let token = crate::desk::token();
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    if let Some(v) = program(target) {
        return spawn(v[0], &s(v), None, token);
    }
    if target.starts_with("ms-settings:") {
        let v = page(target).iter().find(|v| there(v)).copied().unwrap_or(&["systemsettings"]);
        return spawn(v[0], &s(v), None, token);
    }
    ["kde-open", "xdg-open", "gio"].into_iter().any(|p| spawn(p, &if p == "gio" { s(&["gio", "open", target]) } else { s(&[p, target]) }, None, token.clone()))
}
pub fn run(target: &str, args: &str, _admin: bool) -> bool {
    if target.starts_with("ms-") || program(target).is_some() {
        return open(target);
    }
    let mut v = vec![target.to_string()];
    v.extend(crate::entries::split(args));
    spawn(&file_stem(target), &v, None, crate::desk::token())
}
/// Open a file with the program that changes such files.
pub fn edit(path: &str) -> bool {
    open(path)
}
/// Show a file selected in its folder.
pub fn reveal(path: &str) {
    let uri = file_uri(path);
    let done = Peer::session("org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1")
        .is_some_and(|p| p.ask("ShowItems", &(vec![uri], crate::desk::token().unwrap_or_default())).is_ok());
    if !done {
        if let Some(d) = Path::new(path).parent() {
            open(&d.to_string_lossy());
        }
    }
}
/// Whether this says where a file is, and is not the name of an app.
pub fn is_path(s: &str) -> bool {
    s.starts_with('/')
}
pub fn file_uri(path: &str) -> String {
    let mut s = String::from("file://");
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => s.push(b as char),
            b => s += &format!("%{b:02X}"),
        }
    }
    s
}
/// `file:///a%20b` → `/a b`.
pub fn uri_path(uri: &str) -> Option<String> {
    let rest = uri.trim().strip_prefix("file://")?;
    let rest = &rest[rest.find('/')?..];
    let (b, mut out, mut i) = (rest.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok()
}

pub fn foreground(w: HWND) {
    crate::wins::activate(w.0);
}
pub fn thread(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(f);
}
pub fn process_path(pid: u32) -> Option<String> {
    let p = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    // After an update the old file is gone, but still running.
    Some(p.to_string_lossy().trim_end_matches(" (deleted)").to_string())
}
/// SHA-256 in small hexadecimal letters.
pub fn sha256(b: &[u8]) -> String {
    sha2::Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}
pub fn file_stem(path: &str) -> String {
    Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}
pub fn user_name() -> String {
    unsafe {
        let p = libc::getpwuid(libc::getuid());
        if p.is_null() {
            return String::new();
        }
        let s = |p: *const std::ffi::c_char| if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
        // The full name comes first in a list of an address and telephone numbers.
        let full = s((*p).pw_gecos).split(',').next().unwrap_or("").trim().to_string();
        if full.is_empty() {
            s((*p).pw_name)
        } else {
            full
        }
    }
}

pub mod session {
    use crate::bus::Peer;
    fn end(how: &str) {
        if let Some(p) = Peer::session("org.kde.Shutdown", "/Shutdown", "org.kde.Shutdown") {
            let _ = p.ask(how, &());
        }
    }
    pub fn lock() {
        if let Some(p) = Peer::session("org.freedesktop.ScreenSaver", "/ScreenSaver", "org.freedesktop.ScreenSaver") {
            let _ = p.ask("Lock", &());
        }
    }
    pub fn sign_out() {
        end("logout");
    }
    pub fn sleep() {
        if let Some(p) = Peer::system("org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager") {
            let _ = p.ask("Suspend", &(true,));
        }
    }
    pub fn restart() {
        end("logoutAndReboot");
    }
    pub fn shut_down() {
        end("logoutAndShutdown");
    }
}

/// Hand memory that was freed, but kept at hand by the heap, back to the system.
pub fn give_back() {
    let _: c_int = unsafe { libc::malloc_trim(0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_are_read_from_their_group() {
        let t = "[A]\nx=1\n[KDE][B]\nx=2\nPath[$e]=$HOME\n[C]\nx = 3\n";
        assert_eq!(value(t, "A", "x").unwrap(), "1");
        assert_eq!(value(t, "KDE][B", "x").unwrap(), "2");
        assert_eq!(value(t, "KDE][B", "Path").unwrap(), "$HOME");
        assert_eq!(value(t, "C", "x").unwrap(), "3");
        assert!(value(t, "B", "x").is_none());
    }
    #[test]
    fn colours_come_in_two_spellings() {
        assert_eq!(colour("61,174,233"), Some(0x3daee9));
        assert_eq!(colour("#ff3daee9"), Some(0x3daee9));
        assert_eq!(colour("#3daee9"), Some(0x3daee9));
        assert_eq!(colour("blue"), None);
    }
    #[test]
    fn paths_and_links() {
        assert_eq!(file_uri("/a b/ż"), "file:///a%20b/%C5%BC");
        assert_eq!(uri_path("file:///a%20b/%C5%BC").unwrap(), "/a b/ż");
        assert_eq!(uri_path("file://host/x%").unwrap(), "/x%");
        assert!(uri_path("https://a/b").is_none());
    }
}
