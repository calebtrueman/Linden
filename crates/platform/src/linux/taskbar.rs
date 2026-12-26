//! The panels of Plasma: hiding them and bringing them back, and reserving room for the bar.
//!
//! None of Plasma's own settings are touched. A small script inside KWin keeps the panels out of sight, and
//! when it is gone they are where they were. It does not outlive the session, whatever happens to us.
use crate::bus::Peer;
use crate::{desk, kwin};
use std::cell::RefCell;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT};

const NAME: &str = "smooth-panels";
/// Panels are moved far below the screen, and moved again whenever KWin puts them back.
const HIDE: &str = r#"
const AWAY = 100000;
function panel(w) { return w && w.dock && String(w.resourceClass) === "plasmashell"; }
function away(w) {
    const g = w.frameGeometry;
    if (g.y < AWAY / 2) w.frameGeometry = { x: g.x, y: g.y + AWAY, width: g.width, height: g.height };
}
function take(w) {
    if (!panel(w)) return;
    away(w);
    w.frameGeometryChanged.connect(() => away(w));
}
workspace.windowList().forEach(take);
workspace.windowAdded.connect(w => {
    if (!panel(w)) return;
    take(w);
    callDBus("SMOOTH", "/Panels", "io.github.fursonek.smooth.Panels", "Came");
});
"#;
/// Told by the script when Plasma has made a panel.
struct Ear;
#[zbus::interface(name = "io.github.fursonek.smooth.Panels")]
impl Ear {
    fn came(&self) {
        ask(Job::Again);
    }
}
/// The script, knowing whom to tell.
fn script() -> String {
    let bus = crate::bus::session();
    if let Some(b) = bus {
        let _ = b.object_server().at("/Panels", Ear);
    }
    HIDE.replace("SMOOTH", bus.and_then(|b| b.unique_name()).map_or("none.at.all", |n| n.as_str()))
}
const SHOW: &str = r#"
workspace.windowList().forEach(w => {
    const g = w.frameGeometry;
    if (w.dock && String(w.resourceClass) === "plasmashell" && g.y >= 50000)
        w.frameGeometry = { x: g.x, y: g.y - 100000, width: g.width, height: g.height };
});
"#;

/// There are no windows of Explorer here.
pub fn explorer_bars() -> Vec<HWND> {
    vec![]
}
/// Hide all windows, or bring back those that were hidden.
pub fn toggle_desktop() -> bool {
    desk::toggle_desktop()
}
/// Open KRunner, the window that runs a command.
pub fn run_dialog() -> bool {
    Peer::session("org.kde.krunner", "/App", "org.kde.krunner.App").is_some_and(|p| p.ask("display", &()).is_ok())
}
/// Start Plasma's own part of the desktop again.
pub fn restart_plasma() {
    let done = std::process::Command::new("systemctl").args(["--user", "try-restart", "plasma-plasmashell.service"]).status().is_ok_and(|s| s.success());
    if !done || !crate::bus::session().is_some_and(|c| crate::bus::there(c, "org.kde.plasmashell")) {
        let _ = std::process::Command::new("systemctl").args(["--user", "start", "plasma-plasmashell.service"]).status();
    }
}

pub fn hidden() -> bool {
    kwin::loaded(NAME)
}

enum Job {
    Hide,
    /// Count the room again.
    Again,
    Show,
    Done(Sender<()>),
}
/// What is asked is done in turn, away from the interface.
fn ask(j: Job) {
    static WORKER: Mutex<Option<Sender<Job>>> = Mutex::new(None);
    let mut w = WORKER.lock().unwrap();
    let tx = w.get_or_insert_with(|| {
        let (tx, rx) = channel::<Job>();
        crate::util::thread("panels", move || {
            for j in rx {
                match j {
                    Job::Hide if !hidden() => {
                        kwin::load(NAME, &script());
                        // The room the panels took is only given back when KWin counts again.
                        desk::rearrange();
                    }
                    Job::Again => {
                        // KWin finishes placing it first.
                        std::thread::sleep(Duration::from_millis(100));
                        desk::rearrange();
                    }
                    Job::Show if hidden() => restore(),
                    Job::Done(tx) => drop(tx.send(())),
                    _ => {}
                }
            }
        });
        tx
    });
    let _ = tx.send(j);
}
/// Wait until all that was asked so far is done, but not for longer than that.
pub fn finish(time: Duration) -> bool {
    let (tx, rx) = channel();
    ask(Job::Done(tx));
    rx.recv_timeout(time).is_ok()
}
pub fn hide() {
    ask(Job::Hide);
}
/// The script sees to it by itself.
pub fn cover() {}
/// After KWin was started again it has forgotten the script.
pub fn cover_again() {
    ask(Job::Hide);
}
/// Put everything back, without waiting longer than that. The guard does what is not done by then.
pub fn give_back(time: Duration) {
    ask(Job::Show);
    finish(time);
}
/// Put everything back. Safe to call at any time, from any process.
pub fn restore() {
    crate::keys::restore();
    if !hidden() {
        return;
    }
    kwin::unload(NAME);
    std::thread::sleep(Duration::from_millis(50));
    kwin::run(SHOW);
    desk::rearrange();
}
pub fn settle() {}

/// The screen-edge rectangle a strip reserves on `m`.
pub fn strip_rect(m: &crate::util::Monitor, top: bool, height: i32) -> RECT {
    let y = if top { m.y } else { m.y + m.h - height };
    RECT { left: m.x, top: y, right: m.x + m.w, bottom: y + height }
}
/// KWin keeps windows out of a strip by itself, so there is never anything to mend.
pub fn strip_uncovered(_: (i32, i32, i32, i32), _: &crate::util::Monitor, _: bool, _: i32) -> bool {
    false
}
/// Nobody tells which part of a screen is free.
pub fn work_area(_: isize) -> Option<(i32, i32, i32, i32)> {
    None
}
/// Reserves a strip along the screen edge, so maximised windows do not go under the bar.
#[derive(Default)]
pub struct Strip(RefCell<Option<(Place, desk::Strip)>>);
/// The screen, whether it is at the top, and how high.
type Place = (isize, bool, i32);
impl Strip {
    pub fn new(_: isize, _: u32) -> Strip {
        Strip::default()
    }
    pub fn set(&self, m: &crate::util::Monitor, top: bool, height: i32) {
        let want = (m.id, top, (height as f32 / m.scale).round() as i32);
        let mut s = self.0.borrow_mut();
        if s.as_ref().is_some_and(|s| s.0 == want) {
            return;
        }
        *s = None;
        *s = desk::Strip::new(want.0, want.1, want.2).map(|n| (want, n));
    }
}
