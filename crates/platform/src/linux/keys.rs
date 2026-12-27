//! The keys the shell takes over. Plasma has one place that hands out shortcuts, and it is asked nicely: who had
//! a key before is written down first, and gets it back when the shell ends, or at the latest at its next start.
use crate::bus::{self, Peer};
use crate::{desk, Post};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    /// The Windows key on its own.
    Win,
    /// Win+1…9, counted from 0; with Shift: a new window.
    App(usize, bool),
    Quick,
    /// Win+N: the notifications in the home panel.
    Notifications,
    Tray,
    Search,
    /// Win+V: what was copied.
    Clips,
    /// Ctrl+Win+V: the volume of each app, and where the sound goes.
    Sound,
    /// Alt+Tab pressed; true goes backwards.
    Switch(bool),
    /// Alt released: go to the chosen window.
    SwitchDone,
    /// A key pressed while the switcher is open.
    SwitchKey(u16),
    VolumeUp,
    VolumeDown,
    Mute,
    /// Win+Tab: all windows and desktops.
    Overview,
    /// Ctrl+Win+D: another desktop.
    NewDesktop,
    /// Ctrl+Alt+Del: lock, sleep, sign out, restart, shut down.
    Leave,
    /// Only on Windows.
    Native(u16, bool),
}
/// Only the Windows key on its own, while a game is running.
pub static WIN_ONLY: AtomicBool = AtomicBool::new(false);
pub static WIN: AtomicBool = AtomicBool::new(false);
pub static ALT_TAB: AtomicBool = AtomicBool::new(false);
pub static VOLUME: AtomicBool = AtomicBool::new(false);
pub static CLIPS: AtomicBool = AtomicBool::new(false);
pub static NOTES: AtomicBool = AtomicBool::new(false);
/// Set by the shell while the window switcher is open.
pub static SWITCHING: AtomicBool = AtomicBool::new(false);

/// Spectacle says itself that a picture is from it.
pub fn since_snip() -> Option<u64> {
    None
}
/// Press Ctrl+V for the user, or what does the same in a terminal.
pub fn paste() {
    // As the kernel numbers them.
    const CTRL: u32 = 29;
    const SHIFT: u32 = 42;
    const V: u32 = 47;
    let id = crate::wins::app_id(desk::front());
    if crate::entries::by_id(&id).is_some_and(|e| e.shell) {
        desk::press(&[(CTRL, true), (SHIFT, true), (V, true), (V, false), (SHIFT, false), (CTRL, false)]);
    } else {
        desk::press(&[(CTRL, true), (V, true), (V, false), (CTRL, false)]);
    }
}
/// Is something held down that would turn Ctrl+V into something else?
pub fn busy() -> bool {
    desk::modifiers_held().unwrap_or(false)
}

// Keys as Qt numbers them.
const META: i32 = 0x1000_0000;
const CTRL: i32 = 0x0400_0000;
const ALT: i32 = 0x0800_0000;
const SHIFT: i32 = 0x0200_0000;
const TAB: i32 = 0x0100_0001;
const BACKTAB: i32 = 0x0100_0002;
const META_ALONE: i32 = 0x0100_0022;

const ME: &str = "smooth";
struct Action {
    id: String,
    about: &'static str,
    keys: Vec<i32>,
    key: Key,
    wanted: bool,
}
fn actions() -> Vec<Action> {
    let on = |f: &AtomicBool| f.load(Relaxed);
    let (win, all) = (on(&WIN), on(&WIN) || on(&WIN_ONLY));
    let a = |id: &str, about, keys: &[i32], key, wanted| Action { id: id.into(), about, keys: keys.to_vec(), key, wanted };
    let mut v = vec![
        a("start", "Start", &[META_ALONE], Key::Win, all),
        a("quick", "Quick settings", &[META | 0x41], Key::Quick, win),
        a("tray", "Tray icons", &[META | 0x42], Key::Tray, win),
        // The other one is the key for searching that some keyboards have.
        a("search", "Search", &[META | 0x53, 0x0100_0092], Key::Search, win),
        a("notifications", "Notifications", &[META | 0x4e], Key::Notifications, win && on(&NOTES)),
        a("sound", "Sound", &[CTRL | META | 0x56], Key::Sound, win),
        // Next to Plasma's own shell these belong to it.
        a("overview", "All windows", &[META | TAB], Key::Overview, win && crate::host::shell()),
        a("new desktop", "New desktop", &[CTRL | META | 0x44], Key::NewDesktop, win && crate::host::shell()),
        a("leave", "Power", &[CTRL | ALT | 0x0100_0007], Key::Leave, win && crate::host::shell()),
        a("clipboard", "Clipboard", &[META | 0x56], Key::Clips, on(&CLIPS)),
        a("switch", "Switch windows", &[ALT | TAB], Key::Switch(false), on(&ALT_TAB)),
        a("switch back", "Switch windows backwards", &[ALT | SHIFT | TAB, ALT | SHIFT | BACKTAB], Key::Switch(true), on(&ALT_TAB)),
        a("volume up", "Volume up", &[0x0100_0072], Key::VolumeUp, on(&VOLUME)),
        a("volume down", "Volume down", &[0x0100_0070], Key::VolumeDown, on(&VOLUME)),
        a("mute", "Mute", &[0x0100_0071], Key::Mute, on(&VOLUME)),
    ];
    for (n, shifted) in "!@#$%^&*(".chars().enumerate() {
        let digit = 0x31 + n as i32;
        v.push(a(&format!("app {}", n + 1), "App", &[META | digit], Key::App(n, false), win));
        // With Shift the key is another one, which one depends on the keyboard. KWin counts Shift as used up then.
        v.push(a(&format!("new window {}", n + 1), "New window", &[META | shifted as i32, META | SHIFT | digit, META | SHIFT | shifted as i32], Key::App(n, true), win));
    }
    v
}

/// Alt+Space opens KRunner, a second search next to ours. Nobody gets it, so programs can use it. Alt+F2 stays with
/// KRunner: it runs any command, which our search does not.
fn unused() -> Option<i32> {
    WIN.load(Relaxed).then_some(ALT | 0x20)
}

fn service() -> Option<Peer> {
    Peer::session("org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel")
}
/// Keys of one shortcut: up to four, pressed one after the other.
type Seq = (Vec<i32>,);
fn seq(k: i32) -> Seq {
    (vec![k, 0, 0, 0],)
}
/// Component, action, and both again in words.
type Name = Vec<String>;

/// Whose key was taken, and all the keys that shortcut had.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Taken {
    name: Name,
    keys: Vec<Vec<i32>>,
}
fn file() -> std::path::PathBuf {
    crate::util::data_dir().join("shortcuts.json")
}
fn taken() -> Vec<Taken> {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn write_down(v: &[Taken]) -> bool {
    if v.is_empty() {
        let _ = std::fs::remove_file(file());
        return true;
    }
    let _ = std::fs::create_dir_all(crate::util::data_dir());
    serde_json::to_vec_pretty(v).is_ok_and(|b| smooth_core::store::write_atomic(&file(), &b).is_ok())
}
/// Unique and spoken name of action, component and context, then its keys and its usual ones.
type Info = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);
fn owners(p: &Peer, k: i32) -> Vec<Name> {
    let v: Vec<Info> = p.get("globalShortcutsByKey", &(seq(k), (0i32,))).unwrap_or_default();
    v.into_iter().filter(|i| i.2 != ME).map(|i| vec![i.2, i.0, i.3, i.1]).collect()
}
/// Free a key. Nothing is taken that is not written down first.
fn free(p: &Peer, k: i32) {
    for name in owners(p, k) {
        let had: Vec<Seq> = p.get("shortcutKeys", &(&name,)).unwrap_or_default();
        let mut list = taken();
        if !list.iter().any(|t| t.name[..2] == name[..2]) {
            list.push(Taken { name: name.clone(), keys: had.iter().map(|s| s.0.clone()).collect() });
            if !write_down(&list) {
                return;
            }
        }
        let left: Vec<Seq> = had.into_iter().filter(|s| s.0.first() != Some(&k)).collect();
        let _ = p.ask("setForeignShortcutKeys", &(&name, left));
    }
}
/// Whether somebody still waits for a key.
pub fn taken_over() -> bool {
    file().exists()
}
/// Everybody gets back what they had. Safe to call at any time, from any process.
pub fn restore() {
    let list = taken();
    if list.is_empty() {
        return;
    }
    let Some(p) = service() else { return };
    release(&p);
    let mut left = vec![];
    for t in list {
        let keys: Vec<Seq> = t.keys.iter().map(|k| (k.clone(),)).collect();
        if p.ask("setForeignShortcutKeys", &(&t.name, keys)).is_err() {
            left.push(t);
        }
    }
    write_down(&left);
}
/// Let go of all of ours. They leave no trace among the user's shortcuts.
fn release(p: &Peer) {
    for a in actions() {
        let _ = p.ask("unregister", &(ME, a.id));
    }
}
fn take(p: &Peer) {
    if let Some(k) = unused() {
        free(p, k);
    }
    for a in actions() {
        let name: Name = vec![ME.into(), a.id.clone(), smooth_core::brand::NAME.into(), a.about.into()];
        if !a.wanted {
            let _ = p.ask("unregister", &(ME, &a.id));
            continue;
        }
        for k in &a.keys {
            free(p, *k);
        }
        let _ = p.ask("doRegister", &(&name,));
        // Set them now, whatever was remembered from before.
        let keys: Vec<Seq> = a.keys.iter().map(|k| seq(*k)).collect();
        let _ = p.ask("setShortcutKeys", &(&name, keys, 6u32));
    }
}
/// Shortcuts that are no longer ours go back at once, not only at the end.
fn give_back_some(p: &Peer) {
    let wanted: Vec<i32> = actions().into_iter().filter(|a| a.wanted).flat_map(|a| a.keys).chain(unused()).collect();
    let list = taken();
    let (keep, back): (Vec<Taken>, Vec<Taken>) = list.into_iter().partition(|t| t.keys.iter().any(|k| k.first().is_some_and(|k| wanted.contains(k))));
    for t in &back {
        let keys: Vec<Seq> = t.keys.iter().map(|k| (k.clone(),)).collect();
        let _ = p.ask("setForeignShortcutKeys", &(&t.name, keys));
    }
    if !back.is_empty() {
        write_down(&keep);
    }
}

static POST: Mutex<Option<Post<Key>>> = Mutex::new(None);
static WORK: Mutex<Option<Sender<Option<Sender<()>>>>> = Mutex::new(None);

fn tell(k: Key) {
    if let Some(p) = POST.lock().unwrap().as_ref() {
        p(k);
    }
}
/// Take the keys that are wanted now. To be called again whenever that changes.
pub fn start(post: Post<Key>) {
    let first = POST.lock().unwrap().replace(post).is_none();
    let mut w = WORK.lock().unwrap();
    if let Some(w) = w.as_ref() {
        let _ = w.send(None);
        return;
    }
    let (tx, rx) = channel::<Option<Sender<()>>>();
    let _ = tx.send(None);
    if first {
        listen(tx.clone());
    }
    *w = Some(tx);
    crate::util::thread("keys", move || {
        for job in rx {
            let Some(p) = service() else { continue };
            match job {
                None => {
                    give_back_some(&p);
                    take(&p);
                }
                Some(done) => {
                    restore();
                    release(&p);
                    let _ = done.send(());
                }
            }
        }
    });
}
/// Whether a key does its work again while it is held down, this long after the last time. A panel would open and
/// close, and the windows need a moment each, or nobody could let go at the right one.
fn goes_on(k: Key, since: Duration) -> bool {
    match k {
        Key::VolumeUp | Key::VolumeDown => true,
        Key::Switch(_) => since >= Duration::from_millis(300),
        _ => false,
    }
}
fn listen(again: Sender<Option<Sender<()>>>) {
    let last = Arc::new(Mutex::new(Instant::now()));
    let hear = |rule: &str, held: bool| {
        let last = last.clone();
        bus::on(false, rule, move |m| {
            if let Ok((component, action, _)) = m.body().deserialize::<(String, String, i64)>() {
                if component == ME {
                    if let Some(a) = actions().into_iter().find(|a| a.id == action && (!held || goes_on(a.key, last.lock().unwrap().elapsed()))) {
                        *last.lock().unwrap() = Instant::now();
                        if let Key::Switch(_) = a.key {
                            SWITCHING.store(true, Relaxed);
                        }
                        tell(a.key);
                    }
                }
            }
            true
        });
    };
    hear("type='signal',interface='org.kde.kglobalaccel.Component',member='globalShortcutPressed'", false);
    // Plasma tells of a key that stays down in another way.
    hear("type='signal',interface='org.kde.kglobalaccel.Component',member='globalShortcutRepeated'", true);
    // KWin was started again, and with it whoever hands out the keys.
    let again = Mutex::new(again);
    bus::on(false, "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.kglobalaccel'", move |m| {
        if let Ok((_, _, new)) = m.body().deserialize::<(String, String, String)>() {
            if !new.is_empty() {
                std::thread::sleep(Duration::from_millis(500));
                let _ = again.lock().unwrap().send(None);
            }
        }
        true
    });
}
/// Give all keys back.
pub fn stop() {
    let (tx, rx) = channel();
    if let Some(w) = WORK.lock().unwrap().as_ref() {
        let _ = w.send(Some(tx));
    } else {
        return;
    }
    let _ = rx.recv_timeout(Duration::from_secs(3));
}

/// The shell has the keyboard and tells what happens to Alt. The first thing it hears may be that Alt is up
/// already, after a quick tap.
pub fn alt(down: bool) {
    if !down && SWITCHING.load(Relaxed) {
        tell(Key::SwitchDone);
    }
}
/// A key while the switcher is open. `true`: it was for the switcher.
pub fn in_switcher(vk: u16) -> bool {
    let on = SWITCHING.load(Relaxed);
    if on {
        tell(Key::SwitchKey(vk));
    }
    on
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_held_key_only_repeats_what_goes_on() {
        let (soon, later) = (Duration::from_millis(40), Duration::from_millis(400));
        assert!(goes_on(Key::VolumeUp, soon) && goes_on(Key::Switch(true), later));
        assert!(!goes_on(Key::Switch(true), soon));
        assert!(!goes_on(Key::Win, later) && !goes_on(Key::Mute, later) && !goes_on(Key::App(0, true), later));
    }
    #[test]
    fn nothing_is_registered_twice() {
        for f in [&WIN, &ALT_TAB, &VOLUME, &CLIPS, &NOTES] {
            f.store(true, Relaxed);
        }
        let v = actions();
        let shell = |a: &&Action| matches!(a.key, Key::Overview | Key::NewDesktop | Key::Leave);
        assert!(v.iter().filter(|a| !shell(a)).all(|a| a.wanted));
        let mut keys: Vec<i32> = v.iter().flat_map(|a| a.keys.clone()).collect();
        let n = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), n);
        for f in [&WIN, &ALT_TAB, &VOLUME, &CLIPS, &NOTES] {
            f.store(false, Relaxed);
        }
    }
}
