//! The clipboard. Programs without a window in front may only look at it through a protocol for clipboard
//! managers, so this has a connection of its own.
use crate::image::Pixels;
use crate::util::{file_uri, uri_path};
use crate::{desk, Post};
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as device, ext_data_control_manager_v1 as manager, ext_data_control_offer_v1 as offer, ext_data_control_source_v1 as source,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Text(String),
    Files(Vec<String>),
    Image(Pixels),
    /// A picture as a PNG file has it, with whatever is transparent in it.
    Png(Vec<u8>),
}
#[derive(Default)]
struct St {
    seat: Option<wl_seat::WlSeat>,
    manager: Option<manager::ExtDataControlManagerV1>,
    device: Option<device::ExtDataControlDeviceV1>,
    kinds: HashMap<u32, Vec<String>>,
}
struct Board {
    conn: Connection,
    qh: QueueHandle<St>,
    manager: manager::ExtDataControlManagerV1,
    device: device::ExtDataControlDeviceV1,
}
/// What is in there now, and the kinds it comes in.
static NOW: Mutex<Option<(offer::ExtDataControlOfferV1, Vec<String>)>> = Mutex::new(None);
/// Counts the changes; zero stands for "unknown".
static TURN: AtomicU32 = AtomicU32::new(0);
/// Our window, if it was us.
static OWNER: AtomicIsize = AtomicIsize::new(0);
/// The program in front when something was copied. Nobody tells more than that.
static FROM: Mutex<String> = Mutex::new(String::new());
static CHANGED: Mutex<Option<Post<()>>> = Mutex::new(None);

fn board() -> Option<&'static Board> {
    static B: OnceLock<Option<Board>> = OnceLock::new();
    B.get_or_init(|| {
        let conn = Connection::connect_to_env().ok()?;
        let mut q = conn.new_event_queue::<St>();
        let qh = q.handle();
        conn.display().get_registry(&qh, ());
        let mut st = St::default();
        q.roundtrip(&mut st).ok()?;
        let manager = st.manager.clone()?;
        let device = manager.get_data_device(st.seat.as_ref()?, &qh, ());
        st.device = Some(device.clone());
        q.roundtrip(&mut st).ok()?;
        crate::util::thread("clipboard", move || while q.blocking_dispatch(&mut st).is_ok() {});
        Some(Board { conn, qh, manager, device })
    })
    .as_ref()
}

/// The window that last put something in; only known when it is ours.
pub fn owner() -> isize {
    OWNER.load(SeqCst)
}
/// The program it came from, as far as that can be told.
pub fn owner_program() -> Option<String> {
    Some(FROM.lock().unwrap().clone()).filter(|s| !s.is_empty())
}
/// Ask to be told when the clipboard changes.
pub fn watch(changed: Post<()>) {
    *CHANGED.lock().unwrap() = Some(changed);
    board();
}

fn receive(kind: &str, limit: usize) -> Option<Vec<u8>> {
    let b = board()?;
    let mut ends = [0; 2];
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    let (from, to) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    NOW.lock().unwrap().as_ref()?.0.receive(kind.into(), to.as_fd());
    b.conn.flush().ok()?;
    drop(to);
    desk::read_all(from, limit)
}
const TEXTS: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];
/// Password managers mark what nobody should keep.
const SECRET: &str = "x-kde-passwordManagerHint";
const BIG: usize = 256 << 20;

/// Which of the kinds says the most.
fn best(kinds: &[String]) -> Option<&str> {
    let has = |k: &str| kinds.iter().any(|x| x == k);
    if has(SECRET) {
        return None;
    }
    if has("text/uri-list") {
        return Some("text/uri-list");
    }
    let text = TEXTS.into_iter().find(|k| has(k));
    // A picture out of a browser brings its address along, a table a picture of itself.
    let picture = ["image/png", "image/jpeg", "image/webp", "image/bmp", "image/x-bmp"].into_iter().find(|k| has(k));
    match (text, picture) {
        (Some(t), _) => Some(t),
        (None, p) => p,
    }
}
pub fn read(_owner: isize) -> Option<Clip> {
    let kinds = NOW.lock().unwrap().as_ref()?.1.clone();
    let kind = best(&kinds)?;
    let text = |b: Vec<u8>| Some(String::from_utf8_lossy(&b).replace("\r\n", "\n").trim_end_matches('\0').to_string()).filter(|s| !s.is_empty());
    if kind == "text/uri-list" {
        let list = text(receive(kind, 1 << 20)?)?;
        let files: Vec<String> = list.lines().filter(|l| !l.starts_with('#')).filter_map(uri_path).collect();
        // Links to the web come this way, too.
        return if files.is_empty() || files.len() > 200 {
            TEXTS.into_iter().find(|k| kinds.iter().any(|x| x == k)).and_then(|k| receive(k, 8 << 20)).and_then(text).or(Some(list.trim().into())).map(Clip::Text)
        } else {
            Some(Clip::Files(files))
        };
    }
    let b = receive(kind, BIG)?;
    match kind {
        "image/png" => Some(Clip::Png(b)),
        k if k.starts_with("image/") => crate::image::decode(&b, 0).ok().map(Clip::Image),
        _ => text(b).map(Clip::Text),
    }
}
/// The clipboard is empty when the program that filled it ends. As the shell we hold on to the contents, as
/// Plasma does.
fn keep(turn: u32, empty: bool) {
    static LAST: Mutex<Option<Clip>> = Mutex::new(None);
    if empty {
        // Some empty it for a moment before they fill it.
        std::thread::sleep(std::time::Duration::from_millis(150));
        let last = LAST.lock().unwrap().clone();
        if let Some(c) = last.filter(|_| TURN.load(SeqCst) == turn) {
            write(0, &c);
        }
        return;
    }
    let c = read(0);
    if TURN.load(SeqCst) == turn {
        // What is secret is gone when it is gone.
        *LAST.lock().unwrap() = c;
    }
}
/// Several notifications may refer to the same contents. Zero is unknown.
pub fn read_changed(owner: isize, last: &mut u32) -> Option<Clip> {
    let now = TURN.load(SeqCst);
    if now != 0 && now == *last {
        return None;
    }
    let c = read(owner);
    *last = now;
    c
}

/// Marks files that are to be moved, not copied.
const CUT: &str = "application/x-kde-cutselection";
/// Whether there are files in there.
pub fn has_files() -> bool {
    NOW.lock().unwrap().as_ref().is_some_and(|n| n.1.iter().any(|k| k == "text/uri-list"))
}
/// Whether the files in there are to be moved.
pub fn cut() -> bool {
    let has = NOW.lock().unwrap().as_ref().is_some_and(|n| n.1.iter().any(|k| k == CUT));
    has && receive(CUT, 16).is_some_and(|b| b.starts_with(b"1"))
}
/// Put files in there, to be moved or copied by whoever takes them out.
pub fn write_files(files: &[String], cut: bool) -> bool {
    write_as(0, &Clip::Files(files.to_vec()), cut)
}
pub fn write(owner: isize, c: &Clip) -> bool {
    write_as(owner, c, false)
}
fn write_as(owner: isize, c: &Clip, cut: bool) -> bool {
    let Some(b) = board() else { return false };
    let mut all: Vec<(&str, Arc<Vec<u8>>)> = vec![];
    let texts = |all: &mut Vec<(&str, Arc<Vec<u8>>)>, s: String| {
        let s = Arc::new(s.into_bytes());
        all.extend(TEXTS.iter().map(|k| (*k, s.clone())));
    };
    match c {
        Clip::Text(s) => texts(&mut all, s.clone()),
        Clip::Files(v) => {
            let uris: String = v.iter().map(|p| file_uri(p) + "\r\n").collect();
            all.push(("x-special/gnome-copied-files", Arc::new(format!("{}\n{}", if cut { "cut" } else { "copy" }, uris.trim_end().replace("\r\n", "\n")).into_bytes())));
            all.push(("text/uri-list", Arc::new(uris.into_bytes())));
            if cut {
                all.push((CUT, Arc::new(b"1".to_vec())));
            }
            texts(&mut all, v.join("\n"));
        }
        Clip::Image(p) => match crate::image::png(p) {
            Ok(b) => all.push(("image/png", Arc::new(b))),
            Err(_) => return false,
        },
        Clip::Png(p) => all.push(("image/png", Arc::new(p.clone()))),
    }
    let kinds: Vec<String> = all.iter().map(|a| a.0.to_string()).collect();
    let s = b.manager.create_data_source(&b.qh, Gives(all.into_iter().map(|(k, v)| (k.to_string(), v)).collect()));
    for k in kinds {
        s.offer(k);
    }
    // Known before the news of it arrives.
    COMING.store(owner, SeqCst);
    b.device.set_selection(Some(&s));
    b.conn.flush().is_ok()
}
/// Who the next change will be from.
static COMING: AtomicIsize = AtomicIsize::new(0);
struct Gives(HashMap<String, Arc<Vec<u8>>>);

impl Dispatch<wl_registry::WlRegistry, ()> for St {
    fn event(st: &mut St, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<St>) {
        if let wl_registry::Event::Global { name, interface, .. } = e {
            match interface.as_str() {
                "wl_seat" if st.seat.is_none() => st.seat = Some(r.bind(name, 1, qh, ())),
                "ext_data_control_manager_v1" => st.manager = Some(r.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}
impl Dispatch<device::ExtDataControlDeviceV1, ()> for St {
    fn event(st: &mut St, _: &device::ExtDataControlDeviceV1, e: device::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        match e {
            device::Event::DataOffer { id } => {
                st.kinds.insert(id.id().protocol_id(), vec![]);
            }
            device::Event::Selection { id } => {
                let new = id.map(|o| {
                    let k = st.kinds.remove(&o.id().protocol_id()).unwrap_or_default();
                    (o, k)
                });
                let empty = new.is_none();
                if let Some((old, _)) = std::mem::replace(&mut *NOW.lock().unwrap(), new) {
                    old.destroy();
                }
                OWNER.store(COMING.swap(0, SeqCst), SeqCst);
                let front = desk::window(desk::front());
                *FROM.lock().unwrap() = front.and_then(|w| crate::util::process_path(w.pid)).unwrap_or_default();
                let turn = TURN.fetch_add(1, SeqCst) + 1;
                if crate::host::shell() {
                    crate::util::thread("clipboard keep", move || keep(turn, empty));
                }
                if !empty {
                    if let Some(p) = CHANGED.lock().unwrap().as_ref() {
                        p(());
                    }
                }
            }
            // What is only selected with the mouse is nobody's business.
            device::Event::PrimarySelection { id: Some(o) } => {
                st.kinds.remove(&o.id().protocol_id());
                o.destroy();
            }
            _ => {}
        }
    }
    event_created_child!(St, device::ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (offer::ExtDataControlOfferV1, ()),
    ]);
}
impl Dispatch<offer::ExtDataControlOfferV1, ()> for St {
    fn event(st: &mut St, o: &offer::ExtDataControlOfferV1, e: offer::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        if let offer::Event::Offer { mime_type } = e {
            st.kinds.entry(o.id().protocol_id()).or_default().push(mime_type);
        }
    }
}
impl Dispatch<source::ExtDataControlSourceV1, Gives> for St {
    fn event(_: &mut St, s: &source::ExtDataControlSourceV1, e: source::Event, g: &Gives, _: &Connection, _: &QueueHandle<St>) {
        match e {
            source::Event::Send { mime_type, fd } => {
                if let Some(b) = g.0.get(&mime_type).cloned() {
                    // Whoever asked may read slowly.
                    crate::util::thread("clipboard give", move || {
                        let _ = std::fs::File::from(fd).write_all(&b);
                    });
                }
            }
            source::Event::Cancelled => s.destroy(),
            _ => {}
        }
    }
}
delegate_noop!(St: ignore wl_seat::WlSeat);
delegate_noop!(St: manager::ExtDataControlManagerV1);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_kind_that_says_the_most() {
        let b = |v: &[&str]| best(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>()).map(String::from);
        assert_eq!(b(&["text/plain", "text/uri-list"]).unwrap(), "text/uri-list");
        assert_eq!(b(&["text/html", "image/png"]).unwrap(), "image/png");
        assert_eq!(b(&["image/png", "text/plain;charset=utf-8"]).unwrap(), "text/plain;charset=utf-8");
        assert_eq!(b(&["text/plain", SECRET]), None);
        assert_eq!(b(&["application/x-other"]), None);
    }
}
