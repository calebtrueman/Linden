//! The icons programs put next to the clock: https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem.
//! They bring their menus as lists, which we draw ourselves.
use crate::bus::{self, flag, text, Dict, Peer};
use crate::image::Pixels;
use crate::{entries, Post};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::RECT;
use zbus::zvariant::{OwnedValue, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Icon {
    pub hwnd: isize,
    pub uid: u32,
    /// Stays the same from one start of the program to the next.
    pub pin_key: String,
    pub tip: String,
    pub image: Option<Arc<Pixels>>,
    pub hidden: bool,
    service: String,
    path: String,
    menu: String,
    /// A click opens the menu, whichever button it is.
    only_menu: bool,
    pid: u32,
}
impl Icon {
    pub fn available(&self) -> bool {
        !self.hidden && self.image.is_some()
    }
    pub fn of_windows(&self) -> bool {
        false
    }
    pub fn has_menu(&self) -> bool {
        self.menu.len() > 1
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Icons(Vec<Icon>),
    /// Only on Windows.
    Balloon {
        hwnd: isize,
        title: String,
        body: String,
    },
}

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
/// Ends the thread that collects them.
static STOP: Mutex<Option<Sender<bool>>> = Mutex::new(None);

/// Start collecting icons.
pub fn start(post: Post<Event>) {
    let mut stop = STOP.lock().unwrap();
    if stop.is_some() {
        return;
    }
    let (tx, rx) = channel::<bool>();
    *stop = Some(tx.clone());
    drop(stop);
    let changed = |rule: &str| {
        let tx = Mutex::new(tx.clone());
        bus::on(false, rule, move |_| tx.lock().unwrap().send(true).is_ok());
    };
    changed("type='signal',interface='org.kde.StatusNotifierWatcher'");
    changed("type='signal',interface='org.kde.StatusNotifierItem'");
    changed("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.StatusNotifierWatcher'");
    crate::util::thread("tray", move || collect(rx, post));
}
pub fn stop() {
    if let Some(s) = STOP.lock().unwrap().take() {
        let _ = s.send(false);
    }
}
fn collect(rx: Receiver<bool>, post: Post<Event>) {
    let Some(w) = Peer::session(WATCHER, "/StatusNotifierWatcher", WATCHER) else { return };
    // Programs show nothing as long as nobody is there to draw it.
    let host = format!("org.kde.StatusNotifierHost-{}-smooth", std::process::id());
    let _ = w.conn.request_name(host.as_str());
    let _ = w.ask("RegisterStatusNotifierHost", &(host.as_str(),));
    let mut last: Option<Vec<Icon>> = None;
    loop {
        let all = w.prop("RegisteredStatusNotifierItems").map(|v| bus::strings(&v)).unwrap_or_default();
        let mut v: Vec<Icon> = all.iter().filter_map(|a| read(a)).collect();
        // Two icons of one program need two names.
        let mut seen: HashMap<String, u32> = HashMap::new();
        for i in &mut v {
            let n = seen.entry(i.pin_key.clone()).or_default();
            *n += 1;
            if *n > 1 {
                i.pin_key += &format!(":{n}");
            }
        }
        if last.as_ref() != Some(&v) {
            last = Some(v.clone());
            post(Event::Icons(v));
        }
        if rx.recv() != Ok(true) {
            let _ = w.conn.release_name(host.as_str());
            return;
        }
        // Some change picture, words and state one after the other.
        std::thread::sleep(Duration::from_millis(60));
        while let Ok(go) = rx.try_recv() {
            if !go {
                return;
            }
        }
    }
}
/// `:1.52/StatusNotifierItem`, or only the first half.
fn read(address: &str) -> Option<Icon> {
    let (service, path) = address.split_once('/').map_or((address, "/StatusNotifierItem".to_string()), |(s, p)| (s, format!("/{p}")));
    let p = Peer::session(service, &path, ITEM)?;
    let d = p.all();
    if d.is_empty() {
        return None;
    }
    let pid = bus::pid(p.conn, service);
    let (id, title) = (text(&d, "Id"), text(&d, "Title"));
    let state = text(&d, "Status");
    let theme = text(&d, "IconThemePath");
    let named = |k: &str| entries::icon(&text(&d, k), 48, Some(&theme)).or_else(|| d.get(&format!("{}Pixmap", k.trim_end_matches("Name"))).and_then(|v| pixmap(v)));
    let image = if state == "NeedsAttention" { named("AttentionIconName") } else { None }.or_else(|| named("IconName"));
    let (tip, more) = tip(&d);
    let tip = [tip, title, id.clone()].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
    let number = address.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    Some(Icon {
        hwnd: number as isize | 1 << 33,
        uid: number,
        pin_key: format!("sni:{id}"),
        tip: if more.is_empty() || more == tip { tip } else { format!("{tip}\n{more}") },
        image: image.map(Arc::new),
        hidden: state == "Passive",
        service: service.into(),
        path,
        menu: text(&d, "Menu"),
        only_menu: flag(&d, "ItemIsMenu"),
        pid,
    })
}
fn fields<'a>(v: &'a Value<'a>) -> &'a [Value<'a>] {
    match v {
        Value::Structure(s) => s.fields(),
        Value::Value(v) => fields(v),
        _ => &[],
    }
}
fn tip(d: &Dict) -> (String, String) {
    let Some(v) = d.get("ToolTip") else { return Default::default() };
    let f = fields(v);
    let get = |i: usize| f.get(i).and_then(bus::string).unwrap_or_default();
    // The second one may be written in HTML.
    let plain = |s: String| {
        let mut out = String::new();
        let mut tag = false;
        for c in s.replace("<br/>", "\n").replace("<br>", "\n").chars() {
            match c {
                '<' => tag = true,
                '>' if tag => tag = false,
                c if !tag => out.push(c),
                _ => {}
            }
        }
        out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").trim().to_string()
    };
    (get(2), plain(get(3)))
}
/// The biggest of several pictures, each with width, height, and transparency, red, green and blue in that order.
fn pixmap(v: &Value) -> Option<Pixels> {
    let v = if let Value::Value(v) = v { v } else { v };
    let Value::Array(a) = v else { return None };
    let best = a.iter().max_by_key(|p| fields(p).first().and_then(bus::number).unwrap_or(0.0) as i64)?;
    let f = fields(best);
    let (w, h) = (bus::number(f.first()?)? as u32, bus::number(f.get(1)?)? as u32);
    let Value::Array(b) = f.get(2)? else { return None };
    let b: Vec<u8> = b.iter().filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect();
    if w == 0 || h == 0 || w > 1024 || h > 1024 || b.len() < (w * h * 4) as usize {
        return None;
    }
    let rgba: Vec<u8> = b[..(w * h * 4) as usize].as_chunks::<4>().0.iter().flat_map(|p| [p[1], p[2], p[3], p[0]]).collect();
    Some(crate::image::from_rgba(w, h, &rgba))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    /// The second click; the first was already sent.
    Double,
    Right,
    Middle,
}
/// Tell the icon's owner it was clicked at a point on screen.
pub fn click(i: &Icon, c: Click, x: i32, y: i32, _place: RECT) {
    let i = i.clone();
    crate::util::thread("tray click", move || {
        let Some(p) = Peer::session(&i.service, &i.path, ITEM) else { return };
        // So that its window may come to the front.
        if let Some(t) = crate::desk::token() {
            let _ = p.ask("ProvideXdgActivationToken", &(t,));
        }
        let _ = match c {
            Click::Left => p.ask("Activate", &(x, y)),
            Click::Middle => p.ask("SecondaryActivate", &(x, y)),
            Click::Right => p.ask("ContextMenu", &(x, y)),
            Click::Double => return,
        };
    });
}
/// Should this click open the menu that `menu` reads?
pub fn opens_menu(i: &Icon, c: Click) -> bool {
    i.has_menu() && (c == Click::Right || c == Click::Left && i.only_menu)
}
pub fn owner_pid(i: &Icon) -> u32 {
    i.pid
}
pub fn double_click_time() -> std::time::Duration {
    Duration::from_millis(crate::util::kde("kdeglobals", "KDE", "DoubleClickInterval").and_then(|v| v.parse().ok()).unwrap_or(400))
}

/// One line of a menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    /// Has a tick, and whether it is set.
    pub ticked: Option<bool>,
    pub line: bool,
    pub items: Vec<Item>,
}
const MENU: &str = "com.canonical.dbusmenu";
/// What the menu of an icon has to offer. Asks its program, so not for the thread of the interface.
pub fn menu(i: &Icon) -> Vec<Item> {
    let Some(p) = Peer::session(&i.service, &i.menu, MENU) else { return vec![] };
    // Many only fill it when it is about to be seen.
    let _ = p.ask("AboutToShow", &(0i32,));
    let names: Vec<&str> = vec![];
    type Layout = (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>));
    let Some((_, (_, _, all))) = p.get::<_, Layout>("GetLayout", &(0i32, 4i32, names)) else { return vec![] };
    tidy(all.iter().filter_map(|v| item(v)).collect())
}
fn item(v: &Value) -> Option<Item> {
    let f = fields(v);
    let id = bus::number(f.first()?)? as i32;
    let d: HashMap<String, Value> = match f.get(1)? {
        Value::Dict(d) => d.iter().filter_map(|(k, v)| Some((bus::string(k)?, v.try_clone().ok()?))).collect(),
        _ => return None,
    };
    let is = |k: &str, or: bool| d.get(k).and_then(bus::number).map_or(or, |n| n != 0.0);
    let get = |k: &str| d.get(k).and_then(bus::string).unwrap_or_default();
    if !is("visible", true) {
        return None;
    }
    let items = match f.get(2) {
        Some(Value::Array(a)) => tidy(a.iter().filter_map(item).collect()),
        _ => vec![],
    };
    let ticked = (!get("toggle-type").is_empty()).then(|| is("toggle-state", false));
    Some(Item { id, label: label(&get("label")), enabled: is("enabled", true), ticked, line: get("type") == "separator", items })
}
/// `_Open` has a mark for the keyboard, `a__b` a real one.
fn label(s: &str) -> String {
    let (mut out, mut c) = (String::new(), s.chars());
    while let Some(x) = c.next() {
        if x == '_' {
            out.extend(c.next());
        } else {
            out.push(x);
        }
    }
    out
}
/// No lines at the ends, and never two in a row.
fn tidy(v: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    for i in v {
        if i.line && out.last().is_none_or(|o| o.line) || !i.line && i.label.is_empty() {
            continue;
        }
        out.push(i);
    }
    if out.last().is_some_and(|o| o.line) {
        out.pop();
    }
    out
}
/// A line of the menu was chosen.
pub fn choose(i: &Icon, id: i32) {
    let i = i.clone();
    crate::util::thread("tray menu", move || {
        if let (Some(t), Some(p)) = (crate::desk::token(), Peer::session(&i.service, &i.path, ITEM)) {
            let _ = p.ask("ProvideXdgActivationToken", &(t,));
        }
        if let Some(p) = Peer::session(&i.service, &i.menu, MENU) {
            let _ = p.ask("Event", &(id, "clicked", Value::from(0i32), 0u32));
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_lose_their_marks() {
        assert_eq!(label("_Open"), "Open");
        assert_eq!(label("my__file"), "my_file");
        assert_eq!(label("end_"), "end");
    }
    #[test]
    fn menus_are_tidied() {
        let i = |l: &str| Item { label: l.into(), enabled: true, line: l == "-", ..Default::default() };
        let v = tidy(["-", "a", "-", "-", "b", "", "-"].map(i).to_vec());
        assert_eq!(v.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["a", "-", "b"]);
    }
}
