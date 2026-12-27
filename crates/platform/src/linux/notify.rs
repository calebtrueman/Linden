//! Notifications of other programs. Plasma keeps receiving and keeping them; it lets others look on.
use crate::bus::{self, Dict, Peer};
use crate::image::Pixels;
use crate::{entries, Post};
pub use smooth_core::toast::Face;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;
use zbus::blocking::connection::Builder;
use zbus::zvariant::Value;

#[path = "server.rs"]
mod server;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// Seconds since 1970, UTC.
    pub at: i64,
    pub face: Option<Face>,
    /// Where a click leads, when the notification says so itself.
    pub link: Option<String>,
    /// Further things to choose: what the program calls it, and what the user reads.
    pub actions: Vec<(String, String)>,
    /// Stays until somebody has seen it.
    pub urgent: bool,
}
impl Note {
    /// It takes the place of another one.
    fn renumber(&mut self, id: u32) {
        self.id = id;
        if self.link.is_some() {
            self.link = Some(format!("{CLICK}{id}"));
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// They cannot be read.
    Denied,
    /// Everything there is, and which of it is new.
    All(Vec<Note>, Vec<u32>),
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Look,
    Remove(u32),
    Clear,
}
/// We show them ourselves, so Plasma need not. It still keeps them.
pub static INSTEAD: AtomicBool = AtomicBool::new(false);
/// Somebody, like a program that shows a presentation, has asked for silence. Only known when we are the shell.
pub static INHIBITED: AtomicBool = AtomicBool::new(false);
/// Links that mean "what a click on that notification does".
pub const CLICK: &str = "notification:";

enum In {
    New(Box<Note>, u32),
    Gone(u32),
    Do(Cmd),
}
struct Watcher(Mutex<Sender<In>>);
#[zbus::interface(name = "org.kde.NotificationWatcher")]
impl Watcher {
    #[allow(clippy::too_many_arguments)]
    fn notify(&self, id: u32, app_name: String, replaces_id: u32, app_icon: String, summary: String, body: String, actions: Vec<String>, hints: Dict, _timeout: i32) {
        let n = note(id, app_name, &app_icon, summary, &body, &actions, &hints);
        let _ = self.0.lock().unwrap().send(In::New(Box::new(n), replaces_id));
    }
    fn close_notification(&self, id: u32) {
        let _ = self.0.lock().unwrap().send(In::Gone(id));
    }
}

fn note(id: u32, app_name: String, app_icon: &str, title: String, body: &str, actions: &[String], hints: &Dict) -> Note {
    let entry = bus::text(hints, "desktop-entry");
    let own = entries::with(|v| {
        let e = entries::owner(v, &entry, &app_name, "").and_then(|id| v.iter().find(|e| e.id == id))?;
        Some((e.id.clone(), e.name.clone()))
    });
    let (aumid, name) = own.unwrap_or_else(|| (if app_icon.is_empty() { app_name.clone() } else { app_icon.to_string() }, app_name.clone()));
    // Something like `KDE Connect` for a phone says more than the name of the program.
    let origin = bus::text(hints, "x-kde-display-appname");
    let app = [origin, name, app_name].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
    let link = actions.chunks(2).any(|a| a[0] == "default").then(|| format!("{CLICK}{id}"));
    // The others are only offered by whoever receives them.
    let others =
        if crate::host::shell() || cfg!(test) { actions.as_chunks::<2>().0.iter().filter(|a| a[0] != "default" && !a[1].is_empty()).map(|a| (a[0].clone(), a[1].clone())).collect() } else { vec![] };
    let urgent = bus::num(hints, "urgency") == Some(2.0);
    Note { id, app, aumid, title, body: plain(body), at: crate::util::now(), face: face(id, hints), link, actions: others, urgent }
}
/// Bodies may be written in a little HTML.
fn plain(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find(['<', '&']) {
        out += &rest[..i];
        rest = &rest[i..];
        if rest.starts_with('<') {
            // `a < b` is no tag.
            let tag = rest[1..].find('>').map(|e| &rest[1..e + 1]).filter(|t| t.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/'));
            match tag {
                Some(t) => {
                    if t.trim_end_matches(['/', ' ']).eq_ignore_ascii_case("br") || t.eq_ignore_ascii_case("/p") {
                        out.push('\n');
                    }
                    rest = &rest[t.len() + 2..];
                }
                None => {
                    out.push('<');
                    rest = &rest[1..];
                }
            }
        } else {
            let known = [("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&nbsp;", " ")];
            match known.iter().find(|k| rest.starts_with(k.0)) {
                Some((k, v)) => {
                    out += v;
                    rest = &rest[k.len()..];
                }
                None => {
                    out.push('&');
                    rest = &rest[1..];
                }
            }
        }
    }
    out += rest;
    out.trim().to_string()
}
fn faces() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("smooth-faces")
}
/// The picture that comes along, usually whoever wrote.
fn face(id: u32, hints: &Dict) -> Option<Face> {
    let path = ["image-path", "image_path"].iter().map(|k| bus::text(hints, k)).find(|p| !p.is_empty());
    if let Some(p) = path.map(|p| crate::util::uri_path(&p).unwrap_or(p)).filter(|p| p.starts_with('/')) {
        return Some(Face { path: p, round: false });
    }
    let p = ["image-data", "image_data", "icon_data"].iter().find_map(|k| raw(hints.get(*k)?))?;
    // Kept as a file as long as the session, where the rest of the program expects pictures.
    let _ = std::fs::create_dir_all(faces());
    let file = faces().join(format!("{id}-{}.png", crate::util::now()));
    crate::image::save_png(&file, &p).ok()?;
    Some(Face { path: file.to_string_lossy().into_owned(), round: false })
}
/// Width, height, bytes in a row, transparency, bits, channels, and then the pixels.
fn raw(v: &Value) -> Option<Pixels> {
    let s = match v {
        Value::Value(v) => return raw(v),
        Value::Structure(s) => s.fields(),
        _ => return None,
    };
    let n = |i: usize| s.get(i).and_then(bus::number).map(|n| n as usize);
    let (w, h, row, channels) = (n(0)?, n(1)?, n(2)?, n(5)?);
    let Value::Array(a) = s.get(6)? else { return None };
    let b: Vec<u8> = a.iter().filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect();
    if w == 0 || h == 0 || w > 2048 || h > 2048 || !(3..=4).contains(&channels) || row < w * channels || b.len() < row * (h - 1) + w * channels {
        return None;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let p = &b[y * row + x * channels..][..channels];
            rgba.extend_from_slice(&[p[0], p[1], p[2], *p.get(3).unwrap_or(&255)]);
        }
    }
    Some(crate::image::from_rgba(w as u32, h as u32, &rgba))
}

const SERVER: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// Do what a click on it would do.
pub fn click(id: u32) -> bool {
    choose(id, "default")
}
static TO: Mutex<Option<Sender<server::In>>> = Mutex::new(None);
/// Do one of the things a notification offers.
pub fn choose(id: u32, key: &str) -> bool {
    if crate::host::shell() {
        return TO.lock().unwrap().as_ref().is_some_and(|t| t.send(server::In::Act(id, key.into())).is_ok());
    }
    Peer::session(SERVER, PATH, "org.kde.NotificationManager").is_some_and(|p| p.ask("InvokeAction", &(id, key)).is_ok())
}

pub fn start(post: Post<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    if crate::host::shell() {
        let (to, inbox) = channel();
        *TO.lock().unwrap() = Some(to.clone());
        let more = to.clone();
        crate::util::thread("notification commands", move || {
            for c in rx {
                if more.send(server::In::Do(c)).is_err() {
                    return;
                }
            }
            let _ = more.send(server::In::End);
        });
        crate::util::thread("notifications", move || {
            let _ = std::fs::remove_dir_all(faces());
            server::run(to, inbox, post);
        });
        return tx;
    }
    let (all, inbox) = channel::<In>();
    let from = all.clone();
    crate::util::thread("notification commands", move || {
        for c in rx {
            if from.send(In::Do(c)).is_err() {
                return;
            }
        }
        // Nobody wants to hear of them any more: the other end sees that nothing is left to come.
        let _ = from.send(In::Do(Cmd::Clear));
        let _ = from.send(In::Gone(u32::MAX));
    });
    crate::util::thread("notifications", move || {
        let _ = std::fs::remove_dir_all(faces());
        let c = Builder::session().and_then(|b| b.serve_at("/NotificationWatcher", Watcher(Mutex::new(all)))).and_then(|b| b.build());
        let Ok(c) = c else { return post(Event::Denied) };
        // Has to come from the connection that listens.
        let register = || c.call_method(Some(SERVER), PATH, Some("org.kde.NotificationManager"), "RegisterWatcher", &()).is_ok();
        let owner =
            || c.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetNameOwner", &(SERVER,)).ok().and_then(|m| m.body().deserialize::<String>().ok());
        let mut server = None;
        let mut quiet: Option<u32> = None;
        let mut list: Vec<Note> = vec![];
        let mut told = false;
        loop {
            // Plasma may have been started again, or is only just starting.
            let now = owner();
            if now != server {
                quiet = None;
                let ok = now.is_some() && register();
                server = if ok { now } else { None };
                if ok != told || !told {
                    told = ok;
                    post(if ok { Event::All(list.clone(), vec![]) } else { Event::Denied });
                }
            }
            let want = INSTEAD.load(Relaxed) && server.is_some();
            if want && quiet.is_none() {
                let none: std::collections::HashMap<&str, Value> = Default::default();
                let r = c.call_method(Some(SERVER), PATH, Some(SERVER), "Inhibit", &(crate::APP_ID, format!("Shown by {}", smooth_core::brand::name()), none));
                quiet = r.ok().and_then(|m| m.body().deserialize().ok());
            } else if let (false, Some(k)) = (want, quiet) {
                let _ = c.call_method(Some(SERVER), PATH, Some(SERVER), "UnInhibit", &(k,));
                quiet = None;
            }
            let wait = if server.is_some() { Duration::from_secs(20) } else { Duration::from_secs(3) };
            let close = |id: u32| drop(c.call_method(Some(SERVER), PATH, Some(SERVER), "CloseNotification", &(id,)));
            let mut new = vec![];
            match inbox.recv_timeout(wait) {
                Ok(In::New(n, replaces)) => {
                    list.retain(|o| o.id != n.id && (replaces == 0 || o.id != replaces));
                    new.push(n.id);
                    list.insert(0, *n);
                    list.truncate(100);
                }
                Ok(In::Gone(u32::MAX)) => return,
                // Programs take back what is over. What only has expired stays, and Plasma does not tell of that.
                Ok(In::Gone(id)) => list.retain(|o| o.id != id),
                Ok(In::Do(Cmd::Remove(id))) => {
                    close(id);
                    list.retain(|o| o.id != id);
                }
                Ok(In::Do(Cmd::Clear)) => list.drain(..).for_each(|n| close(n.id)),
                Ok(In::Do(Cmd::Look)) => {}
                Err(RecvTimeoutError::Timeout) => continue,
                Err(_) => return,
            }
            if told {
                post(Event::All(list.clone(), new));
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bodies_lose_their_marks() {
        assert_eq!(plain("<b>Hi</b> &amp; <a href=\"x\">you</a><br/>there"), "Hi & you\nthere");
        assert_eq!(plain("1 < 2 && 3 > 2"), "1 < 2 && 3 > 2");
        assert_eq!(plain("a <"), "a <");
    }
    #[test]
    fn a_click_is_only_offered_where_it_does_something() {
        let d = Dict::new();
        let n = |a: &[&str]| note(7, "x".into(), "", "t".into(), "b", &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &d).link;
        assert_eq!(n(&["default", "Open"]).unwrap(), "notification:7");
        assert_eq!(n(&["reply", "Reply"]), None);
    }
}
