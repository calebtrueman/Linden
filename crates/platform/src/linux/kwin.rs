//! Small scripts for KWin. They are loaded while it runs and are written down nowhere, so whatever they
//! do is over at the latest when the session ends.
use crate::bus::Peer;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

fn scripting() -> Option<Peer> {
    Peer::session("org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")
}
pub fn loaded(name: &str) -> bool {
    scripting().and_then(|p| p.get("isScriptLoaded", &(name,))).unwrap_or(false)
}
fn file(name: &str) -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join(format!("{name}.js"))
}
/// Load a script that stays.
pub fn load(name: &str, js: &str) -> bool {
    let (Some(p), f) = (scripting(), file(name)) else { return false };
    if std::fs::write(&f, js).is_err() {
        return false;
    }
    let ok = p.get::<_, i32>("loadScript", &(f.to_string_lossy().as_ref(), name)).is_some_and(|n| n >= 0) && p.ask("start", &()).is_ok();
    // KWin reads the file a moment later.
    std::thread::sleep(Duration::from_millis(120));
    let _ = std::fs::remove_file(f);
    ok
}
pub fn unload(name: &str) -> bool {
    scripting().and_then(|p| p.get("unloadScript", &(name,))).unwrap_or(false)
}
/// Have something done once. Takes a moment, so not for the thread of the interface.
pub fn run(js: &str) -> bool {
    static N: AtomicU32 = AtomicU32::new(0);
    let name = format!("smooth-once-{}-{}", std::process::id(), N.fetch_add(1, Relaxed));
    let ok = load(&name, js);
    unload(&name);
    ok
}
/// The overview of KWin: every window and every desktop, to choose from. A second time closes it. `false`: this computer
/// cannot show it. Takes a moment.
pub fn overview() -> bool {
    let there = Peer::session("org.kde.KWin", "/Effects", "org.kde.kwin.Effects").and_then(|p| p.get("isEffectLoaded", &("overview",))).unwrap_or(false);
    there && Peer::session("org.kde.kglobalaccel", "/component/kwin", "org.kde.kglobalaccel.Component").is_some_and(|p| p.ask("invokeShortcut", &("Overview",)).is_ok())
}
