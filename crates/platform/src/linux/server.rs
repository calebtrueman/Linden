//! Receiving notifications, for when there is no Plasma that does it: those of ordinary programs, and those
//! that programs in a sandbox send through the portal.
use super::{note, Cmd, Event, Note, INHIBITED};
use crate::bus::{self, Dict};
use crate::{desk, Post};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::blocking::connection::Builder;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedValue, Value};

pub(super) enum In {
    New {
        note: Box<Note>,
        expire: i32,
        transient: bool,
        resident: bool,
        from: From,
    },
    /// The program takes it back.
    Close(u32),
    CloseSandboxed(String, String),
    /// The user has chosen one of its actions.
    Act(u32, String),
    Do(Cmd),
    /// Nobody listens any more.
    End,
}
/// How to answer.
pub(super) enum From {
    Program,
    /// The app, what it calls the notification, and its actions with what belongs to each.
    Sandbox(String, String, Vec<(String, Option<OwnedValue>)>),
}
static NEXT: AtomicU32 = AtomicU32::new(1);
const PATH: &str = "/org/freedesktop/Notifications";
const SERVER: &str = "org.freedesktop.Notifications";
const PORTAL: &str = "org.freedesktop.impl.portal.Notification";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
/// Why it is gone, as the standard counts.
const EXPIRED: u32 = 1;
const DISMISSED: u32 = 2;
const CLOSED: u32 = 3;

/// Who wants silence.
type Quiet = Arc<Mutex<Vec<(u32, String)>>>;
struct Server(Mutex<Sender<In>>, Quiet);
#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(&self, app_name: String, replaces_id: u32, app_icon: String, summary: String, body: String, actions: Vec<String>, hints: Dict, timeout: i32) -> u32 {
        let id = if replaces_id != 0 { replaces_id } else { NEXT.fetch_add(1, Relaxed) };
        let n = note(id, app_name, &app_icon, summary, &body, &actions, &hints);
        let (transient, resident) = (bus::flag(&hints, "transient"), bus::flag(&hints, "resident"));
        let _ = self.0.lock().unwrap().send(In::New { note: Box::new(n), expire: timeout, transient, resident, from: From::Program });
        id
    }
    fn close_notification(&self, id: u32) {
        let _ = self.0.lock().unwrap().send(In::Close(id));
    }
    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "body-markup", "icon-static", "persistence", "inhibitions", "x-kde-display-appname"]
    }
    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("Smooth", "Smooth contributors", env!("CARGO_PKG_VERSION"), "1.2")
    }
    fn inhibit(&self, _entry: String, _reason: String, _hints: Dict, #[zbus(header)] h: zbus::message::Header<'_>) -> u32 {
        let id = NEXT.fetch_add(1, Relaxed);
        self.1.lock().unwrap().push((id, h.sender().map(|s| s.to_string()).unwrap_or_default()));
        INHIBITED.store(true, Relaxed);
        id
    }
    fn un_inhibit(&self, id: u32) {
        let mut q = self.1.lock().unwrap();
        q.retain(|x| x.0 != id);
        INHIBITED.store(!q.is_empty(), Relaxed);
    }
    #[zbus(property)]
    fn inhibited(&self) -> bool {
        INHIBITED.load(Relaxed)
    }
}

struct Portal(Mutex<Sender<In>>);
#[zbus::interface(name = "org.freedesktop.impl.portal.Notification")]
impl Portal {
    fn add_notification(&self, app: String, id: String, d: Dict) {
        let (n, actions) = sandboxed(&app, &d);
        let _ = self.0.lock().unwrap().send(In::New { note: Box::new(n), expire: -1, transient: false, resident: false, from: From::Sandbox(app, id, actions) });
    }
    fn remove_notification(&self, app: String, id: String) {
        let _ = self.0.lock().unwrap().send(In::CloseSandboxed(app, id));
    }
    #[zbus(property)]
    fn supported_options(&self) -> Dict {
        Dict::new()
    }
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}
/// The actions are numbered here: the portal has a name and a value for each.
fn sandboxed(app: &str, d: &Dict) -> (Note, Vec<(String, Option<OwnedValue>)>) {
    let mut names = vec![];
    let mut all = vec![];
    if let Some(a) = d.get("default-action").and_then(|v| bus::string(v)) {
        names.extend(["default".to_string(), String::new()]);
        all.push(("default".to_string(), a, d.get("default-action-target").and_then(|v| v.try_clone().ok())));
    }
    for (i, b) in d.get("buttons").map(|v| dicts(v)).unwrap_or_default().into_iter().enumerate() {
        let (label, action) = (bus::text(&b, "label"), bus::text(&b, "action"));
        if !label.is_empty() && !action.is_empty() {
            names.extend([i.to_string(), label]);
            all.push((i.to_string(), action, b.get("target").and_then(|v| v.try_clone().ok())));
        }
    }
    let mut hints = crate::host::dict(vec![("desktop-entry", Value::from(app))]);
    if bus::text(d, "priority") == "urgent" {
        hints.extend(crate::host::dict(vec![("urgency", Value::U8(2))]));
    }
    let id = NEXT.fetch_add(1, Relaxed);
    let n = note(id, app.to_string(), "", bus::text(d, "title"), &bus::text(d, "body"), &names, &hints);
    // The key goes in front, so that it can be found again.
    let actions = all.into_iter().map(|(key, action, target)| (format!("{key}\n{action}"), target)).collect();
    (n, actions)
}
/// A list of dictionaries.
fn dicts(v: &Value) -> Vec<Dict> {
    match v {
        Value::Value(v) => dicts(v),
        Value::Array(a) => a
            .iter()
            .filter_map(|v| {
                let Value::Dict(d) = v else { return None };
                Some(d.iter().filter_map(|(k, v)| Some((bus::string(k)?, inner(v).try_to_owned().ok()?))).collect())
            })
            .collect(),
        _ => vec![],
    }
}
fn inner<'a>(v: &'a Value<'a>) -> &'a Value<'a> {
    if let Value::Value(v) = v {
        v
    } else {
        v
    }
}

struct Live {
    until: Option<Instant>,
    transient: bool,
    resident: bool,
    from: From,
}
fn closed(c: &Connection, id: u32, l: Option<Live>, why: u32) {
    if let Some(Live { from: From::Program, .. }) = l {
        let _ = c.emit_signal(None::<&str>, PATH, SERVER, "NotificationClosed", &(id, why));
    }
}
fn answer(c: &Connection, id: u32, l: &Live, key: &str) {
    // With this the program may come to the front.
    let token = desk::token();
    match &l.from {
        From::Program => {
            if let Some(t) = &token {
                let _ = c.emit_signal(None::<&str>, PATH, SERVER, "ActivationToken", &(id, t));
            }
            let _ = c.emit_signal(None::<&str>, PATH, SERVER, "ActionInvoked", &(id, key));
        }
        From::Sandbox(app, name, actions) => {
            let Some((action, target)) = actions.iter().find_map(|(k, t)| k.split_once('\n').filter(|k| k.0 == key).map(|k| (k.1, t))) else { return };
            let mut with: Vec<Value> = target.iter().filter_map(|t| t.try_clone().ok()).map(Value::from).collect();
            if let Some(t) = &token {
                with.push(Value::from(HashMap::from([("activation-token", Value::from(t.as_str()))])));
            }
            let _ = c.emit_signal(None::<&str>, PORTAL_PATH, PORTAL, "ActionInvoked", &(app, name, action, with));
        }
    }
}

/// Receive them until nobody wants to hear of them any more.
pub(super) fn run(to: Sender<In>, rx: Receiver<In>, post: Post<Event>) {
    let quiet = Quiet::default();
    let make = || -> zbus::Result<Connection> {
        Builder::session()?.serve_at(PATH, Server(Mutex::new(to.clone()), quiet.clone()))?.serve_at(PORTAL_PATH, Portal(Mutex::new(to.clone())))?.name(SERVER)?.build()
    };
    let c = match make() {
        Ok(c) => c,
        Err(_) => return post(Event::Denied),
    };
    // Less important, so nothing fails without it.
    let _ = c.request_name("org.freedesktop.impl.portal.desktop.plasmanotify");
    let mut list: Vec<Note> = vec![];
    let mut live: HashMap<u32, Live> = HashMap::new();
    post(Event::All(vec![], vec![]));
    loop {
        let now = Instant::now();
        let next = live.values().filter_map(|l| l.until).min().map(|t| t.saturating_duration_since(now));
        let check = INHIBITED.load(Relaxed).then_some(Duration::from_secs(20));
        let wait = next.into_iter().chain(check).min();
        let got = match wait {
            Some(t) => rx.recv_timeout(t),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut new = vec![];
        match got {
            Ok(In::New { mut note, expire, transient, resident, from }) => {
                // The same one of a program in a sandbox takes the place of the last.
                if let From::Sandbox(a, b, _) = &from {
                    if let Some(id) = live.iter().find(|l| matches!(&l.1.from, From::Sandbox(x, y, _) if (x, y) == (a, b))).map(|l| *l.0) {
                        live.remove(&id);
                        list.retain(|n| n.id != id);
                        note.renumber(id);
                    }
                }
                let ms = if expire > 0 { Some(expire as u64) } else { (transient && expire != 0).then_some(10_000) };
                live.insert(note.id, Live { until: ms.map(|ms| now + Duration::from_millis(ms)), transient, resident, from });
                list.retain(|n| n.id != note.id);
                new.push(note.id);
                list.insert(0, *note);
                for n in list.drain(100.min(list.len())..) {
                    closed(&c, n.id, live.remove(&n.id), EXPIRED);
                }
            }
            Ok(In::Close(id)) => {
                closed(&c, id, live.remove(&id), CLOSED);
                list.retain(|n| n.id != id);
            }
            Ok(In::CloseSandboxed(a, b)) => {
                let gone: Vec<u32> = live.iter().filter(|l| matches!(&l.1.from, From::Sandbox(x, y, _) if *x == a && *y == b)).map(|l| *l.0).collect();
                live.retain(|id, _| !gone.contains(id));
                list.retain(|n| !gone.contains(&n.id));
            }
            Ok(In::Act(id, key)) => {
                if let Some(l) = live.get(&id) {
                    answer(&c, id, l, &key);
                    if !l.resident {
                        closed(&c, id, live.remove(&id), DISMISSED);
                        list.retain(|n| n.id != id);
                    }
                }
            }
            Ok(In::Do(Cmd::Remove(id))) => {
                closed(&c, id, live.remove(&id), DISMISSED);
                list.retain(|n| n.id != id);
            }
            Ok(In::Do(Cmd::Clear)) => list.drain(..).for_each(|n| closed(&c, n.id, live.remove(&n.id), DISMISSED)),
            Ok(In::Do(Cmd::Look)) => {}
            Err(RecvTimeoutError::Timeout) => {
                let mut q = quiet.lock().unwrap();
                // Some end without saying that it may be loud again.
                q.retain(|x| bus::session().is_none_or(|b| bus::there(b, &x.1)));
                INHIBITED.store(!q.is_empty(), Relaxed);
                drop(q);
                let now = Instant::now();
                let over: Vec<u32> = live.iter().filter(|l| l.1.until.is_some_and(|t| t <= now)).map(|l| *l.0).collect();
                if over.is_empty() {
                    continue;
                }
                for id in over {
                    let l = live.remove(&id);
                    if l.as_ref().is_some_and(|l| l.transient) {
                        list.retain(|n| n.id != id);
                    } else if let Some(n) = list.iter_mut().find(|n| n.id == id) {
                        // It can still be read, but nobody waits for an answer.
                        n.link = None;
                        n.actions.clear();
                    }
                    closed(&c, id, l, EXPIRED);
                }
            }
            Ok(In::End) | Err(_) => return,
        }
        post(Event::All(list.clone(), new));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_program_in_a_sandbox_keeps_its_actions() {
        let button = HashMap::from([("label", Value::from("Reply")), ("action", Value::from("app.reply")), ("target", Value::from(7u32))]);
        let d = crate::host::dict(vec![("title", Value::from("Hi")), ("body", Value::from("there")), ("default-action", Value::from("app.open")), ("buttons", Value::from(vec![button]))]);
        let (n, a) = sandboxed("org.example.Chat", &d);
        assert_eq!((n.title.as_str(), n.actions.len()), ("Hi", 1));
        assert!(n.link.is_some());
        assert_eq!(n.actions[0], ("0".into(), "Reply".into()));
        assert_eq!(a.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["default\napp.open", "0\napp.reply"]);
        assert!(a[0].1.is_none() && a[1].1.is_some());
    }
}
