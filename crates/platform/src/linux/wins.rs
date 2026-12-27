//! The windows of other programs.
use crate::desk::{self, ACTIVE, FULLSCREEN, MAXIMIZED, MINIMIZED, SKIP_TASKBAR};
use crate::image::{self, Pixels};
use crate::util::process_path;
use crate::{entries, Post};
use smooth_core::layout::land;
use smooth_core::{rect, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use windows::Win32::Foundation::HWND;

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    /// The app it belongs to, as in the list of apps, or whatever it calls itself.
    pub aumid: String,
    pub exe: String,
    pub pid: u32,
    pub minimized: bool,
    pub monitor: isize,
}

#[derive(Clone)]
struct Owner {
    app_id: String,
    class: String,
    aumid: String,
    exe: String,
}
/// Remembers who owns which window, so listing them is cheap.
#[derive(Default)]
pub struct Lister {
    owners: RefCell<HashMap<isize, Owner>>,
}
fn owner_of(w: &desk::Window) -> Owner {
    let exe = process_path(w.pid).unwrap_or_default();
    // Games of Steam have an entry only if the user wanted one.
    let steam = [&w.app_id, &w.class].into_iter().find_map(|n| n.strip_prefix("steam_app_")).filter(|n| *n != "0" && *n != "default").map(|n| format!("steam://rungameid/{n}"));
    let aumid = steam.or_else(|| entries::with(|e| entries::owner(e, &w.app_id, &w.class, &exe))).unwrap_or_else(|| w.app_id.clone());
    Owner { app_id: w.app_id.clone(), class: w.class.clone(), aumid, exe }
}

/// The id of the entry this window belongs to.
pub fn app_id(h: isize) -> String {
    desk::window(h).map(|w| owner_of(&w).aumid).unwrap_or_default()
}
pub fn title(h: isize) -> String {
    desk::window(h).map(|w| w.title).unwrap_or_default()
}
impl Lister {
    /// Front to back.
    pub fn list(&self) -> Vec<Win> {
        let mut owners = self.owners.borrow_mut();
        let out: Vec<Win> = desk::windows()
            .into_iter()
            .rev()
            .filter(|w| w.state & SKIP_TASKBAR == 0 && !w.title.is_empty())
            .map(|w| {
                // Some windows find out who they are only after they have appeared.
                let known = owners.get(&w.id).filter(|o| o.app_id == w.app_id && o.class == w.class).cloned();
                let o = known.unwrap_or_else(|| {
                    let o = owner_of(&w);
                    owners.insert(w.id, o.clone());
                    o
                });
                let monitor = desk::place(w.id).map_or(0, |p| p.0);
                Win { hwnd: w.id, title: w.title, aumid: o.aumid, exe: o.exe, pid: w.pid, minimized: w.state & MINIMIZED != 0, monitor }
            })
            .collect();
        owners.retain(|h, _| out.iter().any(|w| w.hwnd == *h));
        out
    }
}

/// Whose windows are open, on whatever desktop: what the program is called, and where it is.
pub fn everybody() -> Vec<(String, String)> {
    desk::all_windows().iter().map(owner_of).map(|o| (o.aumid, o.exe)).collect()
}

/// The icon a window shows for itself.
pub fn icon(h: isize) -> Option<Pixels> {
    let w = desk::window(h)?;
    if let Some(p) = entries::icon(&w.icon, 256, None) {
        return Some(image::trim(p));
    }
    biggest(&desk::icon(h)?).map(image::trim)
}
/// The biggest of the PNG files that are somewhere in there.
fn biggest(b: &[u8]) -> Option<Pixels> {
    const HEAD: &[u8] = b"\x89PNG\r\n\x1a\n";
    let starts = b.windows(HEAD.len()).enumerate().filter(|(_, w)| *w == HEAD).map(|(i, _)| i);
    starts.filter_map(|i| image::decode(&b[i..], 256).ok()).max_by_key(|p| p.w)
}

pub fn foreground() -> isize {
    match desk::ours() {
        0 => desk::front(),
        h => h,
    }
}
/// Menus of icons in the tray are drawn by us, so no other program has one open.
pub fn menu_of(_: u32, _: impl Fn(isize) -> bool) -> bool {
    false
}
/// The window itself, or the main one if it is a dialog of it.
pub fn root_owner(h: isize) -> isize {
    let mut at = h;
    for _ in 0..8 {
        match desk::window(at) {
            Some(w) if w.parent != 0 => at = w.parent,
            _ => break,
        }
    }
    at
}
pub fn pid(h: HWND) -> u32 {
    if h.0 != 0 && h.0 == desk::ours() {
        return std::process::id();
    }
    desk::window(h.0).map_or(0, |w| w.pid)
}
pub fn exists(h: isize) -> bool {
    h != 0 && (h == desk::ours() || desk::window(h).is_some())
}
pub fn activate(h: isize) {
    if desk::window(h).is_none() {
        return;
    }
    desk::set_ours(0);
    desk::expect(h);
    desk::set_state(h, MINIMIZED, 0);
    desk::set_state(h, ACTIVE, ACTIVE);
}
/// Give it the keyboard, whatever state it is in.
pub fn front(h: isize) {
    activate(h);
}
/// Programs get a ticket for this when they are started.
pub fn let_forward() {}

/// Where a window ends up when it is dropped somewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    pub monitor: isize,
    /// What will be seen of it, on the desktop.
    pub seen: Rect,
    /// It fills the screen there as it did before.
    whole: bool,
}
/// Where window `h` goes when it is dropped at that point of the desktop. A maximised one stays
/// maximised and a full-screen one full-screen, so on the screen they are on they go nowhere.
/// Others keep their size.
pub fn landing(h: isize, x: i32, y: i32) -> Option<Landing> {
    let w = desk::window(h)?;
    let (was, place) = desk::place(h)?;
    let all = desk::monitors();
    let to = desk::monitor_at(x, y);
    let (old, new) = (all.iter().find(|m| m.id == was)?, all.iter().find(|m| m.id == to)?);
    let work = rect(new.x as f32, new.y as f32, new.w as f32, new.h as f32);
    let whole = w.state & (MAXIMIZED | FULLSCREEN) != 0;
    if whole {
        return (was != to).then_some(Landing { monitor: to, seen: work, whole });
    }
    let k = new.scale / old.scale;
    Some(Landing { monitor: to, seen: land((place.w * k, place.h * k), (x as f32, y as f32), work), whole })
}
/// Move it there.
pub fn move_to(h: isize, l: &Landing) -> bool {
    if l.whole {
        return desk::send_to(h, l.monitor);
    }
    let (Some(w), Some(r)) = (desk::window(h), desk::units(l.monitor, l.seen)) else { return false };
    let js = format!(
        "const w = workspace.windowList().find(w => String(w.internalId).replace(/[{{}}]/g, '') === '{}'); if (w) w.frameGeometry = {{ x: {}, y: {}, width: {}, height: {} }};",
        w.uuid.trim_matches(['{', '}']).replace(|c: char| !c.is_ascii_hexdigit() && c != '-', ""),
        r.x.round(),
        r.y.round(),
        r.w.round(),
        r.h.round()
    );
    crate::util::thread("move", move || {
        crate::kwin::run(&js);
    });
    true
}
pub fn minimize(h: isize) {
    desk::set_state(h, MINIMIZED, MINIMIZED);
}
/// Win+Up and Win+Down.
pub fn resize(h: isize, up: bool) {
    let Some(w) = desk::window(h) else { return };
    let big = w.state & MAXIMIZED != 0;
    match (up, big) {
        (true, false) => desk::set_state(h, MAXIMIZED, MAXIMIZED),
        (false, true) => desk::set_state(h, MAXIMIZED, 0),
        (false, false) => minimize(h),
        _ => {}
    }
}
pub fn close(h: isize) {
    desk::close(h);
}
/// KWin asks by itself what to do about a program that does not answer.
pub fn hung(_: isize) -> bool {
    false
}

/// Programs the desktop cannot do without.
pub fn is_shell(pid: u32) -> bool {
    let name = process_path(pid).map(|p| crate::util::file_stem(&p)).unwrap_or_default();
    pid <= 1 || pid == std::process::id() || ["plasmashell", "kwin_wayland", "kwin_wayland_wrapper", "ksmserver", "startplasma-wayland", "systemd", "kded6"].contains(&name.as_str())
}
/// End a program, but never the desktop.
pub fn end_task(pid: u32) -> bool {
    !is_shell(pid) && end(pid)
}
pub fn end(pid: u32) -> bool {
    pid > 1 && unsafe { libc::kill(pid as i32, libc::SIGKILL) } == 0
}
/// Windows of other users take our keys as well, so nobody is out of reach.
pub fn elevated(_: u32) -> bool {
    false
}
/// The monitor a window covers completely, panels included.
pub fn fullscreen(h: isize) -> Option<isize> {
    let w = desk::window(h)?;
    if w.state & MINIMIZED != 0 {
        return None;
    }
    let (m, r) = desk::place(h)?;
    let all = desk::monitors();
    let s = all.iter().find(|x| x.id == m)?;
    let covers = r.x <= s.x as f32 + 1.0 && r.y <= s.y as f32 + 1.0 && r.x + r.w >= (s.x + s.w) as f32 - 1.0 && r.y + r.h >= (s.y + s.h) as f32 - 1.0;
    // A maximised one covers everything too while nothing is reserved for the bar.
    (w.state & FULLSCREEN != 0 || covers && w.state & MAXIMIZED == 0).then_some(m)
}
/// Does what is visible of a window reach into this part of a monitor (`left, top, right, bottom`)?
pub fn reaches(h: isize, monitor: isize, (l, t, r, b): (i32, i32, i32, i32)) -> bool {
    desk::place(h).is_some_and(|(m, p)| m == monitor && p.x < r as f32 && p.x + p.w > l as f32 && p.y < b as f32 && p.y + p.h > t as f32)
}
/// Plasma opens nothing over a game by itself.
pub fn shell_overlay(_: isize) -> bool {
    false
}
/// Is what is in front a game of Steam? Those for Windows run in a program that says nothing, but their windows do.
pub fn game_running() -> bool {
    desk::window(desk::front()).is_some_and(|w| w.app_id.starts_with("steam_app_") || w.class.starts_with("steam_app_") || w.app_id == "gamescope")
}
/// `exe` is a full path in small letters.
pub fn listed_game(exe: &str) -> bool {
    exe.contains("/steamapps/common/")
}
/// Plasma shows no volume of its own while the keys are ours.
pub fn hide_bubble(_: isize) {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Something appeared, disappeared, moved between desktops, was dropped somewhere or minimised.
    List,
    /// Another process took the foreground.
    Foreground,
    /// The window in front moved or changed size; only with `FOLLOW`.
    Moved,
    /// Only on Windows.
    Taskbar,
    /// Only on Windows.
    Bubble(isize),
}
/// Report `Change::Moved` as well.
pub static FOLLOW: AtomicBool = AtomicBool::new(false);
pub fn watch(post: Post<Change>) {
    desk::on_change(post);
}
/// A readable name for a program without one.
pub fn describe(exe: &str) -> String {
    if let Some(n) = entries::with(|e| entries::owner(e, "", "", exe).and_then(|id| e.iter().find(|x| x.id == id).map(|x| x.name.clone()))) {
        return n;
    }
    crate::util::file_stem(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_biggest_picture_is_taken() {
        let p = |n: u32| image::png(&Pixels { w: n, h: n, bgra: vec![255; (n * n * 4) as usize] }).unwrap();
        let all = [b"QIcon".to_vec(), p(2), vec![1, 2, 3], p(8), p(4)].concat();
        assert_eq!(biggest(&all).unwrap().w, 8);
        assert!(biggest(b"nothing").is_none());
    }
}
