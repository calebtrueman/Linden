//! What lies under all windows when we are the shell: the wallpaper, and on the first screen what is in the folder
//! of the desktop. It has a thread and a connection to the compositor of its own, so that a slow picture or a full
//! folder never holds up the bar.
use crate::jobs::{Link, Msg};
use crate::win::{buffer, by_place, join, named, Buffer};
use smooth_compose::gfx::onto;
use smooth_compose::painter::{cover, Shared};
use smooth_compose::{Align, Bitmap, Gfx, Painter, TextStyle};
use smooth_core::color::{rgb, Color};
use smooth_core::i18n::tr;
use smooth_core::shelf::{arrange, shift, Cell};
use smooth_core::{rect, store, Rect};
use smooth_platform::folder::{self, Item};
use smooth_platform::image::Pixels;
use smooth_platform::util::{file_uri, give_back, thread, uri_path, Monitor};
use smooth_platform::{clipboard, desk, wallpaper};
use smooth_scene::core::{Error, Result};
use smooth_scene::IRect;
use std::collections::{BTreeSet, HashMap};
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_client::protocol::*;
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1 as shape, wp_cursor_shape_manager_v1 as shapes};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1 as layers, zwlr_layer_surface_v1 as layer};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use xkbcommon::xkb;

/// What the menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Open,
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    Folder,
    All,
    Properties,
    Terminal,
    /// Put them in order again.
    Sort,
}
pub enum Cmd {
    Do(Do),
    /// Screens came, went, or changed their size.
    Screens,
    Wallpaper,
    /// The wallpaper of a screen, in its size.
    Paper(String, Vec<u32>),
    /// The colour of what is chosen, and how much the bar takes at the top and at the bottom.
    Look(Color, f32, f32),
    /// Something in the folder has changed.
    Files,
    Icon(String, u64, Option<Pixels>),
    /// Files were dropped: into which folder, and whether they are to be moved.
    Dropped(Vec<String>, String, bool),
}
/// What the right button was pressed on: how many files are chosen, and whether something can be pasted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct On {
    pub chosen: usize,
    pub paste: bool,
}

static TO: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);
static BELL: AtomicI32 = AtomicI32::new(-1);
/// Tell the desktop something. Nothing happens when there is none of ours.
pub fn tell(c: Cmd) {
    if let Some(t) = TO.lock().unwrap().as_ref() {
        let _ = t.send(c);
        let one = 1u64;
        unsafe { libc::write(BELL.load(SeqCst), &one as *const u64 as _, 8) };
    }
}

// Sizes, in units of the screen.
const CELL: (f32, f32) = (102.0, 104.0);
const EDGE: f32 = 10.0;
const ICON: f32 = 48.0;
const TWICE: Duration = Duration::from_millis(400);
/// How far the pointer goes before a click is a drag.
const SLIP: f32 = 5.0;

struct Screen {
    m: Monitor,
    surface: wl_surface::WlSurface,
    layer: layer::ZwlrLayerSurfaceV1,
    view: wp_viewport::WpViewport,
    ready: bool,
    size: (i32, i32),
    /// The wallpaper in the size of the screen.
    back: Vec<u32>,
    buffers: Vec<Buffer>,
    /// What has to be drawn, in pixels.
    damage: Vec<IRect>,
    /// The last picture is not on the screen yet.
    pending: bool,
    /// This one has the icons.
    first: bool,
}
impl Drop for Screen {
    fn drop(&mut self) {
        self.view.destroy();
        self.layer.destroy();
        self.surface.destroy();
    }
}
struct Press {
    at: (f32, f32),
    item: Option<usize>,
    /// It was chosen before, together with others.
    before: bool,
    serial: u32,
    left: bool,
}
type Band = ((f32, f32), (f32, f32), BTreeSet<String>);
struct Edit {
    path: String,
    text: Vec<char>,
    caret: usize,
    /// The other end of what is marked.
    mark: usize,
}
type Over = (wl_data_offer::WlDataOffer, bool, bool);
#[derive(Default)]
struct Globals {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layers: Option<layers::ZwlrLayerShellV1>,
    view: Option<wp_viewporter::WpViewporter>,
    seat: Option<wl_seat::WlSeat>,
    drags: Option<wl_data_device_manager::WlDataDeviceManager>,
    shapes: Option<shapes::WpCursorShapeManagerV1>,
}
struct Desk {
    g: Globals,
    qh: QueueHandle<Desk>,
    outputs: HashMap<u32, (wl_output::WlOutput, String)>,
    screens: Vec<Screen>,
    turn: usize,
    shared: Rc<Shared>,
    link: Link,
    load: Sender<(Item, u32)>,
    accent: Color,
    /// What the bar takes at the top and at the bottom.
    bar: (f32, f32),

    items: Vec<Item>,
    at: Vec<Cell>,
    kept: HashMap<String, Cell>,
    icons: HashMap<String, (u64, Option<Rc<Bitmap>>)>,
    chosen: BTreeSet<String>,
    /// Where the keys go on from.
    lead: Option<String>,
    hover: Option<usize>,
    edit: Option<Edit>,
    /// A frame drawn with the mouse: from, to, and what was chosen before.
    band: Option<Band>,
    press: Option<Press>,
    last: Option<(Instant, usize)>,

    /// The screen under the pointer, and where on it.
    pointer: Option<usize>,
    here: (f32, f32),
    mouse: Option<wl_pointer::WlPointer>,
    shape: Option<shape::WpCursorShapeDeviceV1>,
    touch: Option<i32>,
    has_keyboard: bool,
    keys: Option<xkb::State>,
    repeat: Option<(u32, Instant)>,
    rate: (i32, i32),
    device: Option<wl_data_device::WlDataDevice>,
    /// What is dragged over us, whether we want it, and whether it would be moved.
    over: Option<Over>,
    /// Ours are being dragged, from here.
    own: Option<(f32, f32)>,
    icon: Option<wl_surface::WlSurface>,
    /// Drop what is only there for speed.
    rest: Option<Instant>,
    /// The keyboard is ours.
    keyed: bool,
    /// Ask for it again at the first of these, and not after the second.
    hope: Option<(Instant, Instant)>,
}

fn file() -> std::path::PathBuf {
    smooth_platform::util::data_dir().join("desktop.json")
}
/// Start it. It ends with the program.
pub fn start(link: &Link) -> Result<()> {
    let (tx, rx) = channel();
    let bell = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    BELL.store(bell, SeqCst);
    *TO.lock().unwrap() = Some(tx);
    let (done, began) = channel();
    let link = link.clone();
    thread("desktop", move || {
        // Without a wallpaper there is no session to speak of. Whoever started us starts us again.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match Desk::new(link) {
            Ok((c, mut q, mut d)) => {
                let _ = done.send(Ok(()));
                d.run(&c, &mut q, &rx, bell);
            }
            Err(e) => {
                let _ = done.send(Err(e.message().to_string()));
            }
        }));
        if r.is_err() {
            std::process::exit(crate::guard::PANIC as i32);
        }
    });
    folder::watch(Arc::new(|()| tell(Cmd::Files)));
    began.recv().map_err(|_| Error::empty())?.map_err(Error::new)
}

/// Pictures come from a thread of their own, one after the other.
fn loader() -> Sender<(Item, u32)> {
    let (tx, rx) = channel::<(Item, u32)>();
    thread("desktop icons", move || {
        for (i, px) in rx {
            let p = folder::picture(&i, px);
            tell(Cmd::Icon(i.path, i.stamp, p));
        }
    });
    tx
}

/// How many columns and rows there are on a screen of this size.
fn grid(size: (f32, f32), bar: (f32, f32)) -> (i32, i32) {
    let n = |room: f32, one: f32| ((room - 2.0 * EDGE) / one).floor().max(1.0) as i32;
    (n(size.0, CELL.0), n(size.1 - bar.0 - bar.1, CELL.1))
}
fn cell_at(p: (f32, f32), top: f32) -> Cell {
    (((p.0 - EDGE) / CELL.0).floor() as i32, ((p.1 - EDGE - top) / CELL.1).floor() as i32)
}
fn place(c: Cell, top: f32) -> Rect {
    rect(EDGE + c.0 as f32 * CELL.0, EDGE + top + c.1 as f32 * CELL.1, CELL.0, CELL.1)
}
fn meet(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}
fn span(a: (f32, f32), b: (f32, f32)) -> Rect {
    rect(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

impl Edit {
    fn new(path: &str) -> Edit {
        let name = path.rsplit('/').next().unwrap_or(path);
        let text: Vec<char> = name.chars().collect();
        // The ending says what it is, and mostly stays.
        let stem = if std::path::Path::new(path).is_dir() { None } else { text.iter().rposition(|c| *c == '.').filter(|i| *i > 0) };
        Edit { path: path.into(), caret: stem.unwrap_or(text.len()), mark: 0, text }
    }
    fn marked(&self) -> (usize, usize) {
        (self.caret.min(self.mark), self.caret.max(self.mark))
    }
    fn cut(&mut self) -> bool {
        let (a, b) = self.marked();
        self.text.drain(a..b);
        (self.caret, self.mark) = (a, a);
        a != b
    }
    fn write(&mut self, c: char) {
        self.cut();
        self.text.insert(self.caret, c);
        self.caret += 1;
        self.mark = self.caret;
    }
    fn key(&mut self, k: u16, shift: bool, ctrl: bool) {
        let to = match VIRTUAL_KEY(k) {
            VK_LEFT => self.caret.saturating_sub(1),
            VK_RIGHT => (self.caret + 1).min(self.text.len()),
            VK_HOME => 0,
            VK_END => self.text.len(),
            VK_BACK | VK_DELETE => {
                if !self.cut() {
                    let at = if k == VK_BACK.0 { self.caret.checked_sub(1) } else { Some(self.caret).filter(|c| *c < self.text.len()) };
                    if let Some(at) = at {
                        self.text.remove(at);
                        (self.caret, self.mark) = (at, at);
                    }
                }
                return;
            }
            VK_A if ctrl => {
                (self.mark, self.caret) = (0, self.text.len());
                return;
            }
            _ => return,
        };
        self.caret = to;
        if !shift {
            self.mark = to;
        }
    }
}

/// Starting something takes a moment.
fn open(i: Item) {
    thread("open", move || {
        folder::open(&i);
    });
}

type Began = (Connection, wayland_client::EventQueue<Desk>, Desk);
impl Desk {
    fn new(link: Link) -> Result<Began> {
        let conn = Connection::connect_to_env().map_err(|_| Error::new("Smooth needs a Wayland session of KDE Plasma"))?;
        let mut q = conn.new_event_queue::<Desk>();
        let qh = q.handle();
        conn.display().get_registry(&qh, ());
        let mut d = Desk {
            g: Globals::default(),
            qh: qh.clone(),
            outputs: HashMap::new(),
            screens: vec![],
            turn: 0,
            shared: Rc::new(Gfx::fonts()?),
            link,
            load: loader(),
            accent: rgb(0x3daee9),
            bar: (0.0, 0.0),
            items: folder::list(),
            at: vec![],
            kept: store::load(&file()),
            icons: HashMap::new(),
            chosen: BTreeSet::new(),
            lead: None,
            hover: None,
            edit: None,
            band: None,
            press: None,
            last: None,
            pointer: None,
            here: (0.0, 0.0),
            mouse: None,
            shape: None,
            touch: None,
            has_keyboard: false,
            keys: None,
            repeat: None,
            rate: (25, 600),
            device: None,
            over: None,
            own: None,
            icon: None,
            rest: None,
            keyed: false,
            hope: None,
        };
        for _ in 0..2 {
            q.roundtrip(&mut d).map_err(|e| Error::new(e.to_string()))?;
        }
        if d.g.layers.is_none() || d.g.view.is_none() || d.g.shm.is_none() {
            return Err(Error::new("This desktop has no place for a wallpaper. Smooth needs KDE Plasma 6 on Wayland."));
        }
        d.device = d.g.drags.as_ref().zip(d.g.seat.as_ref()).map(|(m, s)| m.get_data_device(s, &qh, ()));
        Ok((conn, q, d))
    }
    fn run(&mut self, c: &Connection, q: &mut wayland_client::EventQueue<Desk>, rx: &Receiver<Cmd>, bell: i32) {
        self.screens();
        loop {
            let now = Instant::now();
            if let Some((code, at)) = self.repeat.filter(|r| r.1 <= now) {
                self.repeat = Some((code, at.max(now) + Duration::from_millis(1000 / self.rate.0.max(1) as u64)));
                self.key(code);
            }
            if let Some((_, end)) = self.hope.filter(|h| h.0 <= now) {
                self.hope = (now < end && self.edit.is_some()).then(|| (now + Duration::from_millis(150), end));
                if self.hope.is_some() && !self.keyed {
                    self.ask_keys();
                }
            }
            self.draw();
            if self.rest.is_some_and(|t| t <= now) {
                self.rest = None;
                // One is on the screen; the others only make it quicker.
                self.screens.iter_mut().for_each(|s| s.buffers.retain(|b| !b.free));
                give_back();
            }
            let _ = c.flush();
            if q.dispatch_pending(self).is_ok_and(|n| n > 0) {
                continue;
            }
            let next = self.repeat.map(|r| r.1).into_iter().chain(self.rest).chain(self.hope.map(|h| h.0)).min();
            let ms = next.map_or(-1, |t| t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
            let Some(guard) = q.prepare_read() else { continue };
            let one = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            let mut fds = [one(guard.connection_fd().as_raw_fd()), one(bell)];
            unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
            let mut ok = true;
            if fds[0].revents != 0 {
                ok = match guard.read() {
                    Ok(_) => true,
                    Err(wayland_client::backend::WaylandError::Io(e)) => e.kind() == std::io::ErrorKind::WouldBlock,
                    Err(_) => false,
                };
            } else {
                drop(guard);
            }
            if !ok || q.dispatch_pending(self).is_err() {
                // The bar finds out by itself that the compositor is gone.
                return;
            }
            if fds[1].revents != 0 {
                let mut n = 0u64;
                unsafe { libc::read(bell, &mut n as *mut u64 as _, 8) };
                let mut screens = false;
                while let Ok(c) = rx.try_recv() {
                    match c {
                        Cmd::Screens => screens = true,
                        c => self.told(c),
                    }
                }
                if screens {
                    // A new one is announced here at its own time.
                    let _ = q.roundtrip(self);
                    self.screens();
                }
            }
        }
    }
    fn told(&mut self, c: Cmd) {
        match c {
            Cmd::Do(d) => self.act(d),
            Cmd::Screens => {}
            Cmd::Wallpaper => (0..self.screens.len()).for_each(|n| self.paper(n)),
            Cmd::Paper(name, px) => {
                if let Some(s) = self.screens.iter_mut().find(|s| s.m.name == name && px.len() == (s.m.w * s.m.h) as usize) {
                    s.back = px;
                    s.damage = vec![IRect::new(0, 0, s.m.w, s.m.h)];
                }
            }
            Cmd::Look(accent, top, bottom) => {
                if (self.accent, self.bar) != (accent, (top, bottom)) {
                    (self.accent, self.bar) = (accent, (top, bottom));
                    self.arrange();
                }
            }
            Cmd::Files => self.files(),
            Cmd::Icon(path, stamp, p) => {
                let Some(e) = self.icons.get_mut(&path).filter(|e| e.0 == stamp) else { return };
                e.1 = p.map(|p| Bitmap::new(p.w, p.h, p.bgra));
                if let Some(i) = self.items.iter().position(|i| i.path == path) {
                    self.stale(self.cell(i));
                }
            }
            Cmd::Dropped(files, to, cut) => {
                folder::bring(&files, std::path::Path::new(&to), cut);
            }
        }
    }

    // Screens.

    fn screens(&mut self) {
        let all = desk::monitors();
        let first = all.iter().find(|m| m.primary).or(all.first()).map(|m| m.id);
        let same = |s: &Screen| all.iter().any(|m| (&m.name, m.x, m.y, m.w, m.h, m.scale) == (&s.m.name, s.m.x, s.m.y, s.m.w, s.m.h, s.m.scale) && s.first == (Some(m.id) == first));
        self.screens.retain(same);
        (self.pointer, self.press, self.band, self.hover) = (None, None, None, None);
        for m in all {
            if self.screens.iter().any(|s| s.m.name == m.name) {
                continue;
            }
            let first = Some(m.id) == first;
            if let Some(s) = self.make(m, first) {
                self.screens.push(s);
                self.paper(self.screens.len() - 1);
            }
        }
        self.ask_icons();
        self.arrange();
        give_back();
    }
    fn make(&mut self, m: Monitor, first: bool) -> Option<Screen> {
        let out = self.outputs.values().find(|o| o.1 == m.name)?.0.clone();
        self.turn += 1;
        let (g, qh, who) = (&self.g, &self.qh, (self.turn, 0));
        let surface = g.compositor.as_ref()?.create_surface(qh, who);
        // By this name KWin knows what stays when the windows go.
        let layer = g.layers.as_ref()?.get_layer_surface(&surface, Some(&out), layers::Layer::Background, "desktop".into(), qh, ());
        layer.set_anchor(layer::Anchor::all());
        layer.set_exclusive_zone(-1);
        if first {
            layer.set_keyboard_interactivity(layer::KeyboardInteractivity::OnDemand);
        }
        let view = g.view.as_ref()?.get_viewport(&surface, qh, ());
        // Nothing is behind it, so nothing has to be mixed.
        let all = g.compositor.as_ref()?.create_region(qh, ());
        all.add(0, 0, i32::MAX, i32::MAX);
        surface.set_opaque_region(Some(&all));
        all.destroy();
        surface.commit();
        let back = vec![0xff14_161e; (m.w * m.h) as usize];
        Some(Screen { m, surface, layer, view, ready: false, size: (0, 0), back, buffers: vec![], damage: vec![], pending: false, first })
    }
    /// Fetch the wallpaper. Until it is there, the old one stays.
    fn paper(&self, n: usize) {
        let (m, first) = (self.screens[n].m.clone(), self.screens[n].first);
        thread("wallpaper", move || {
            let p = wallpaper::current(m.x + m.w / 2, m.y + m.h / 2);
            let (w, h) = (m.w as u32, m.h as u32);
            let px = match &p {
                wallpaper::Picture::Colour(r, g, b) => vec![0xff00_0000 | (*r as u32) << 16 | (*g as u32) << 8 | *b as u32; (w * h) as usize],
                _ => match wallpaper::kept_at(&p, w, h) {
                    Some(i) => i.bgra.as_chunks().0.iter().map(|c| u32::from_le_bytes(*c)).collect(),
                    None => {
                        let Some(i) = wallpaper::whole(&p) else { return };
                        let px = cover(&i.bgra, (i.w, i.h), (w, h));
                        drop(i);
                        tell(Cmd::Paper(m.name, px.clone()));
                        wallpaper::keep_at(&p, &Pixels { w, h, bgra: px.iter().flat_map(|p| p.to_le_bytes()).collect() });
                        if first {
                            wallpaper::leave(&p, w, h);
                        }
                        return;
                    }
                },
            };
            tell(Cmd::Paper(m.name, px));
            if first {
                wallpaper::leave(&p, w, h);
            }
        });
    }
    fn first(&self) -> Option<&Screen> {
        self.screens.iter().find(|s| s.first)
    }
    fn size(&self) -> (f32, f32) {
        self.first().map_or((1.0, 1.0), |s| (s.m.w as f32 / s.m.scale, s.m.h as f32 / s.m.scale))
    }
    fn room(&self) -> (i32, i32) {
        grid(self.size(), self.bar)
    }
    /// Draw this part of the screen with the icons again.
    fn stale(&mut self, r: Rect) {
        if let Some(s) = self.screens.iter_mut().find(|s| s.first) {
            let k = s.m.scale;
            let i = IRect::new(
                ((r.x * k).floor() as i32 - 1).max(0),
                ((r.y * k).floor() as i32 - 1).max(0),
                ((r.right() * k).ceil() as i32 + 1).min(s.m.w),
                ((r.bottom() * k).ceil() as i32 + 1).min(s.m.h),
            );
            if !i.empty() {
                join(&mut s.damage, &[i]);
            }
        }
    }
    fn everything(&mut self) {
        let (w, h) = self.size();
        self.stale(rect(0.0, 0.0, w, h));
    }

    // Icons.

    fn files(&mut self) {
        let v = folder::list();
        if v == self.items {
            return;
        }
        // What is there already stays where it is, whatever comes or goes.
        let before = self.kept.len();
        for (n, c) in self.names().into_iter().zip(self.at.iter().copied()) {
            self.kept.entry(n).or_insert(c);
        }
        if self.kept.len() != before {
            let _ = store::save(&file(), &self.kept);
        }
        self.items = v;
        let there: BTreeSet<&str> = self.items.iter().map(|i| i.path.as_str()).collect();
        self.chosen.retain(|p| there.contains(p.as_str()));
        self.icons.retain(|p, _| there.contains(p.as_str()));
        self.lead = self.lead.take().filter(|p| there.contains(p.as_str()));
        self.edit = self.edit.take().filter(|e| there.contains(e.path.as_str()));
        (self.press, self.band, self.hover, self.last) = (None, None, None, None);
        self.ask_icons();
        self.arrange();
    }
    fn ask_icons(&mut self) {
        let Some(px) = self.first().map(|s| (ICON * s.m.scale).round() as u32) else { return };
        for i in &self.items {
            if self.icons.get(&i.path).is_none_or(|e| e.0 != i.stamp) {
                // The old one stays until the new one is there.
                let old = self.icons.remove(&i.path).and_then(|e| e.1);
                self.icons.insert(i.path.clone(), (i.stamp, old));
                let _ = self.load.send((i.clone(), px));
            }
        }
    }
    fn names(&self) -> Vec<String> {
        self.items.iter().map(|i| i.path.rsplit('/').next().unwrap_or_default().to_string()).collect()
    }
    fn arrange(&mut self) {
        let (cols, rows) = self.room();
        self.at = arrange(&self.names(), &self.kept, cols, rows);
        self.everything();
    }
    fn keep(&mut self, kept: HashMap<String, Cell>) {
        self.kept = kept;
        let _ = store::save(&file(), &self.kept);
        self.arrange();
    }
    fn cell(&self, i: usize) -> Rect {
        self.at.get(i).map_or(rect(-1000.0, -1000.0, 0.0, 0.0), |c| place(*c, self.bar.0))
    }
    fn field(&self) -> Option<Rect> {
        let e = self.edit.as_ref()?;
        let c = self.cell(self.items.iter().position(|i| i.path == e.path)?);
        let text: String = e.text.iter().collect();
        let w = (self.shared.measure(&text, 12.5, 400, None).0 + 18.0).clamp(CELL.0 - 4.0, 300.0);
        let x = (c.cx() - w / 2.0).clamp(2.0, (self.size().0 - w - 2.0).max(2.0));
        Some(rect(x, c.y + ICON + 13.0, w, 26.0))
    }
    fn hit(&self, p: (f32, f32)) -> Option<usize> {
        (0..self.at.len()).find(|i| {
            let r = self.cell(*i).inset(4.0, 2.0);
            p.0 >= r.x && p.0 < r.right() && p.1 >= r.y && p.1 < r.bottom()
        })
    }
    fn picked(&self) -> Vec<String> {
        // In the order in which they are seen.
        self.items.iter().filter(|i| self.chosen.contains(&i.path)).map(|i| i.path.clone()).collect()
    }
    fn choose(&mut self, to: BTreeSet<String>) {
        for i in 0..self.items.len() {
            let p = &self.items[i].path;
            if self.chosen.contains(p) != to.contains(p) {
                self.stale(self.cell(i));
            }
        }
        self.chosen = to;
    }
    fn only(&mut self, i: usize) {
        let p = self.items[i].path.clone();
        self.lead = Some(p.clone());
        self.choose([p].into());
    }
    fn hover(&mut self, to: Option<usize>) {
        if self.hover != to {
            for i in self.hover.into_iter().chain(to) {
                self.stale(self.cell(i));
            }
            self.hover = to;
        }
    }
    fn begin_edit(&mut self, path: &str) {
        self.end_edit(true);
        self.edit = Some(Edit::new(path));
        self.redraw_edit();
    }
    fn redraw_edit(&mut self) {
        if let Some(i) = self.edit.as_ref().and_then(|e| self.items.iter().position(|i| i.path == e.path)) {
            let c = self.cell(i);
            self.stale(rect(c.cx() - 310.0, c.y, 620.0, c.h));
        }
    }
    fn end_edit(&mut self, keep: bool) {
        self.redraw_edit();
        let Some(e) = self.edit.take() else { return };
        let (text, old): (String, String) = (e.text.iter().collect(), e.path.rsplit('/').next().unwrap_or_default().into());
        if !keep || text.trim() == old || text.trim().is_empty() {
            return;
        }
        match folder::rename(&e.path, &text) {
            Some(p) => {
                // It stays where it is, and chosen.
                if let Some(c) = self.items.iter().position(|i| i.path == e.path).map(|i| self.at[i]) {
                    self.kept.remove(&old);
                    self.kept.insert(p.rsplit('/').next().unwrap_or_default().into(), c);
                    let _ = store::save(&file(), &self.kept);
                }
                self.files();
                if let Some(i) = self.items.iter().position(|i| i.path == p) {
                    self.only(i);
                }
            }
            None => self.link.send(Msg::Say(tr("That name is taken, or cannot be used").into())),
        }
    }
    fn act(&mut self, d: Do) {
        let v = self.picked();
        match d {
            Do::Open => {
                // Whoever has marked everything by mistake does not want to see all of it.
                for i in self.items.iter().filter(|i| self.chosen.contains(&i.path)).take(20) {
                    open(i.clone());
                }
            }
            Do::Cut | Do::Copy if !v.is_empty() => {
                clipboard::write_files(&v, d == Do::Cut);
            }
            Do::Paste => thread("paste", || {
                if let Some(clipboard::Clip::Files(f)) = clipboard::read(0) {
                    folder::bring(&f, &folder::place(), clipboard::cut());
                }
            }),
            Do::Rename => {
                if let Some(p) = self.lead.clone().filter(|p| self.chosen.contains(p)).or(v.first().cloned()) {
                    self.begin_edit(&p);
                    self.want_keys();
                }
            }
            Do::Trash => {
                folder::trash(&v);
            }
            Do::Folder => {
                if let Some(p) = folder::new_folder(tr("New folder")) {
                    self.files();
                    if let Some(i) = self.items.iter().position(|i| i.path == p) {
                        self.only(i);
                    }
                    self.begin_edit(&p);
                    self.want_keys();
                }
            }
            Do::All => self.choose(self.items.iter().map(|i| i.path.clone()).collect()),
            Do::Properties => thread("properties", move || {
                let v = if v.is_empty() { vec![folder::place().to_string_lossy().into_owned()] } else { v };
                folder::properties(&v);
            }),
            Do::Terminal => {
                folder::terminal();
            }
            Do::Sort => self.keep(HashMap::new()),
            _ => {}
        }
    }
    /// The menu had the keyboard, and may give it back to somebody else a moment after us.
    fn want_keys(&mut self) {
        let now = Instant::now();
        self.hope = Some((now + Duration::from_millis(150), now + Duration::from_millis(900)));
        self.ask_keys();
    }
    fn ask_keys(&mut self) {
        // KWin hands it over at the moment this changes, but only to something in the front. All of it arrives in one
        // go, so that nobody sees the desktop there.
        if let Some(s) = self.first() {
            use layer::KeyboardInteractivity::{None, OnDemand};
            for (l, k) in [(layers::Layer::Top, None), (layers::Layer::Top, OnDemand), (layers::Layer::Background, OnDemand)] {
                s.layer.set_layer(l);
                s.layer.set_keyboard_interactivity(k);
                s.surface.commit();
            }
        }
    }

    // The mouse.

    fn held(&self, name: &str) -> bool {
        self.keys.as_ref().is_some_and(|s| s.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE))
    }
    fn on_icons(&self) -> bool {
        self.pointer.and_then(|n| self.screens.get(n)).is_some_and(|s| s.first)
    }
    fn moved(&mut self, x: f64, y: f64) {
        self.here = (x as f32, y as f32);
        if !self.on_icons() {
            return;
        }
        let far = |p: &Press| (p.at.0 - self.here.0).abs().max((p.at.1 - self.here.1).abs()) > SLIP;
        if let Some((from, to, before)) = self.band.clone() {
            self.stale(span(from, to).inset(-2.0, -2.0));
            let r = span(from, self.here);
            self.stale(r.inset(-2.0, -2.0));
            let under = (0..self.items.len()).filter(|i| meet(self.cell(*i).inset(10.0, 6.0), r)).map(|i| self.items[i].path.clone());
            let to = under.chain(before.iter().cloned()).collect();
            self.choose(to);
            self.band = Some((from, self.here, before));
        } else if self.press.as_ref().is_some_and(|p| p.left && far(p)) {
            let p = self.press.take().unwrap();
            match p.item {
                Some(_) => self.drag(&p),
                None => self.band = Some((p.at, self.here, self.chosen.clone())),
            }
        } else if self.press.is_none() {
            self.hover(self.hit(self.here));
        }
    }
    fn button(&mut self, left: bool, down: bool, serial: u32) {
        if self.edit.is_some() && down {
            self.end_edit(true);
        }
        if !self.on_icons() {
            if !down && !left {
                self.menu(On { chosen: 0, paste: false });
            }
            return;
        }
        let ctrl = self.held(xkb::MOD_NAME_CTRL) || self.held(xkb::MOD_NAME_SHIFT);
        if down {
            let item = self.hit(self.here);
            let before = item.is_some_and(|i| self.chosen.contains(&self.items[i].path));
            match item {
                Some(i) if ctrl && left => {
                    let p = self.items[i].path.clone();
                    let mut to = self.chosen.clone();
                    if !to.remove(&p) {
                        to.insert(p.clone());
                    }
                    self.lead = Some(p);
                    self.choose(to);
                }
                Some(i) if !before => self.only(i),
                Some(i) => self.lead = Some(self.items[i].path.clone()),
                None if !ctrl => self.choose(BTreeSet::new()),
                None => {}
            }
            self.press = Some(Press { at: self.here, item, before, serial, left });
            return;
        }
        if let Some((a, b, _)) = self.band.take() {
            return self.stale(span(a, b).inset(-2.0, -2.0));
        }
        let Some(p) = self.press.take().filter(|p| p.left == left) else { return };
        if !left {
            let files = clipboard::has_files();
            return self.menu(On { chosen: self.chosen.len(), paste: files });
        }
        let Some(i) = p.item.filter(|i| Some(*i) == self.hit(self.here) && !ctrl) else { return };
        if p.before && self.chosen.len() > 1 {
            self.only(i);
        }
        let twice = self.last.take().is_some_and(|l| l.1 == i && l.0.elapsed() < TWICE);
        if twice || folder::one_click() {
            let it = self.items[i].clone();
            open(it);
        } else {
            self.last = Some((Instant::now(), i));
        }
    }
    fn menu(&self, on: On) {
        if let Some(s) = self.pointer.and_then(|n| self.screens.get(n)) {
            let k = s.m.scale;
            self.link.send(Msg::Desk(on, (s.m.id, (self.here.0 * k) as i32, (self.here.1 * k) as i32)));
        }
    }
    fn drag(&mut self, p: &Press) {
        let v = self.picked();
        let (Some(s), Some(m), Some(d), Some(c)) = (self.first(), &self.g.drags, &self.device, &self.g.compositor) else { return };
        if v.is_empty() {
            return;
        }
        use wl_data_device_manager::DndAction;
        let uris: String = v.iter().map(|p| file_uri(p) + "\r\n").collect();
        let it = m.create_data_source(&self.qh, Gives(vec![("text/uri-list", Arc::new(uris.into_bytes())), ("text/plain;charset=utf-8", Arc::new(v.join("\n").into_bytes()))]));
        ["text/uri-list", "text/plain;charset=utf-8"].iter().for_each(|k| it.offer(k.to_string()));
        it.set_actions(DndAction::Copy | DndAction::Move);
        let icon = c.create_surface(&self.qh, (0, 0));
        d.start_drag(Some(&it), &s.surface, Some(&icon), p.serial);
        // The icon that was taken, and how many come along.
        let k = s.m.scale;
        let (w, h) = (((ICON + 16.0) * k).round() as i32, ((ICON + 16.0) * k).round() as i32);
        if let Some(b) = self.g.shm.as_ref().and_then(|s| buffer(s, w, h, &self.qh, (0, 0))) {
            let px = unsafe { std::slice::from_raw_parts_mut(b.px, b.len) };
            let face = p.item.and_then(|i| self.icons.get(&self.items[i].path)?.1.clone());
            onto(&self.shared, px, (w as u32, h as u32), k, |q| {
                if let Some(f) = &face {
                    q.image_fit(f, rect(0.0, 8.0, ICON, ICON), 0.85);
                }
                if v.len() > 1 {
                    let r = rect(ICON - 10.0, 0.0, 24.0, 24.0);
                    q.fill(r, 12.0, self.accent);
                    q.text(&v.len().to_string(), r, TextStyle { size: 12.0, weight: 600, align: Align::Center, color: rgb(0xffffff), wrap: false });
                }
            });
            if let Some(v) = &self.g.view {
                v.get_viewport(&icon, &self.qh, ()).set_destination((w as f32 / k).round() as i32, (h as f32 / k).round() as i32);
            }
            let up = -(ICON / 2.0) as i32;
            if icon.version() >= 5 {
                icon.attach(Some(&b.buf), 0, 0);
                icon.offset(up, up);
            } else {
                icon.attach(Some(&b.buf), up, up);
            }
            icon.damage_buffer(0, 0, w, h);
            icon.commit();
            // The compositor needs the memory until the drag is over.
            std::mem::forget(b);
        }
        self.icon = Some(icon);
        self.own = Some(p.at);
        self.hover(None);
    }
    fn dropped(&mut self, o: wl_data_offer::WlDataOffer, cut: bool, conn: &Connection) {
        let under = self.on_icons().then(|| self.hit(self.here)).flatten().filter(|i| self.items[*i].folder && !(self.own.is_some() && self.chosen.contains(&self.items[*i].path)));
        self.hover(None);
        let done = |o: &wl_data_offer::WlDataOffer| {
            o.finish();
            o.destroy();
        };
        if let Some(from) = self.own {
            // Ours: into a folder, or to another place.
            if let Some(i) = under {
                folder::bring(&self.picked(), std::path::Path::new(&self.items[i].path), true);
            } else if self.on_icons() {
                let (a, b) = (cell_at(from, self.bar.0), cell_at(self.here, self.bar.0));
                let moved: Vec<usize> = (0..self.items.len()).filter(|i| self.chosen.contains(&self.items[*i].path)).collect();
                let (cols, rows) = self.room();
                if a != b {
                    self.keep(shift(&self.names(), &self.at, &moved, (b.0 - a.0, b.1 - a.1), cols, rows));
                }
            }
            return done(&o);
        }
        let to = under.map_or_else(|| folder::place().to_string_lossy().into_owned(), |i| self.items[i].path.clone());
        let mut ends = [0; 2];
        if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return o.destroy();
        }
        let (from, into) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
        o.receive("text/uri-list".into(), into.as_fd());
        let conn = conn.clone();
        let _ = conn.flush();
        drop(into);
        // The other program may take its time.
        thread("drop", move || {
            let b = desk::read_all(from, 16 << 20).unwrap_or_default();
            done(&o);
            let _ = conn.flush();
            let files: Vec<String> = String::from_utf8_lossy(&b).lines().filter_map(|l| uri_path(l.trim())).collect();
            tell(Cmd::Dropped(files, to, cut));
        });
    }

    // Keys.

    fn key(&mut self, code: u32) {
        let Some(s) = &self.keys else { return };
        let key = xkb::Keycode::new(code + 8);
        let sym = s.key_get_one_sym(key);
        let plain = s.get_keymap().key_get_syms_by_level(key, s.key_get_layout(key), 0).first().copied().unwrap_or(sym);
        let pad = (0xff80..=0xffbd).contains(&sym.raw());
        let vk = named(if pad { sym.raw() } else { plain.raw() }).unwrap_or_else(|| by_place(code));
        let text = s.key_get_utf8(key);
        let (ctrl, shift, alt) = (self.held(xkb::MOD_NAME_CTRL), self.held(xkb::MOD_NAME_SHIFT), self.held(xkb::MOD_NAME_ALT));
        if let Some(e) = &mut self.edit {
            match VIRTUAL_KEY(vk) {
                VK_RETURN => return self.end_edit(true),
                VK_ESCAPE => return self.end_edit(false),
                VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_BACK | VK_DELETE => e.key(vk, shift, ctrl),
                _ if ctrl => e.key(vk, shift, ctrl),
                _ => text.chars().filter(|c| !c.is_control() && *c != '/').for_each(|c| e.write(c)),
            }
            return self.redraw_edit();
        }
        match VIRTUAL_KEY(vk) {
            VK_RETURN if alt => self.act(Do::Properties),
            VK_RETURN => self.act(Do::Open),
            VK_DELETE => self.act(Do::Trash),
            VK_F2 => self.act(Do::Rename),
            VK_F5 => {
                self.icons.clear();
                self.items.clear();
                self.files();
            }
            VK_ESCAPE => self.choose(BTreeSet::new()),
            VK_A if ctrl => self.act(Do::All),
            VK_C if ctrl => self.act(Do::Copy),
            VK_X if ctrl => self.act(Do::Cut),
            VK_V if ctrl => self.act(Do::Paste),
            VK_N if ctrl && shift => self.act(Do::Folder),
            VK_LEFT => self.step((-1, 0), shift),
            VK_RIGHT => self.step((1, 0), shift),
            VK_UP => self.step((0, -1), shift),
            VK_DOWN => self.step((0, 1), shift),
            _ if !ctrl && !alt => {
                // A letter goes to the next name that begins with it.
                let Some(c) = text.chars().next().filter(|c| c.is_alphanumeric()) else { return };
                let begins = |i: &usize| self.items[*i].name.to_lowercase().starts_with(&c.to_lowercase().to_string());
                let from = self.lead.as_ref().and_then(|p| self.items.iter().position(|i| i.path == *p)).map_or(0, |i| i + 1);
                if let Some(i) = (from..self.items.len()).chain(0..from).find(begins) {
                    self.only(i);
                }
            }
            _ => {}
        }
    }
    /// To the nearest one in that direction.
    fn step(&mut self, d: Cell, more: bool) {
        let from = self.lead.as_ref().and_then(|p| self.items.iter().position(|i| i.path == *p)).map(|i| self.at[i]);
        let to = match from {
            None => (0..self.at.len()).min_by_key(|i| self.at[*i]),
            Some(a) => {
                let far = |c: Cell| {
                    let (along, off) = if d.0 != 0 { ((c.0 - a.0) * d.0, (c.1 - a.1).abs()) } else { ((c.1 - a.1) * d.1, (c.0 - a.0).abs()) };
                    (along > 0).then_some(along + off * 3)
                };
                (0..self.at.len()).filter_map(|i| Some((far(self.at[i])?, i))).min().map(|x| x.1)
            }
        };
        let Some(i) = to else { return };
        if more {
            let p = self.items[i].path.clone();
            self.lead = Some(p.clone());
            self.choose(self.chosen.iter().cloned().chain([p]).collect());
        } else {
            self.only(i);
        }
    }

    // Drawing.

    fn draw(&mut self) {
        for n in 0..self.screens.len() {
            let s = &self.screens[n];
            if !s.ready || s.pending || s.damage.is_empty() || s.back.is_empty() {
                continue;
            }
            let damage = std::mem::take(&mut self.screens[n].damage);
            let s = &mut self.screens[n];
            let (w, h) = (s.m.w, s.m.h);
            s.buffers.iter_mut().for_each(|b| join(&mut b.stale, &damage));
            let at = match s.buffers.iter().position(|b| b.free) {
                Some(i) => i,
                None if s.buffers.len() < 3 => {
                    let Some(mut b) = self.g.shm.as_ref().and_then(|m| buffer(m, w, h, &self.qh, (0, 0))) else { return };
                    b.stale = vec![IRect::new(0, 0, w, h)];
                    s.buffers.push(b);
                    s.buffers.len() - 1
                }
                None => {
                    // The compositor still reads all of them. It says when it is done with one.
                    s.damage = damage;
                    continue;
                }
            };
            let stale = std::mem::take(&mut s.buffers[at].stale);
            let (px, len) = (s.buffers[at].px, s.buffers[at].len);
            let px = unsafe { std::slice::from_raw_parts_mut(px, len) };
            let s = &self.screens[n];
            for r in &stale {
                for y in r.y0.max(0)..r.y1.min(h) {
                    let row = (y * w + r.x0) as usize..(y * w + r.x1) as usize;
                    px[row.clone()].copy_from_slice(&s.back[row]);
                }
                if s.first {
                    let k = s.m.scale;
                    onto(&self.shared, px, (w as u32, h as u32), k, |p| {
                        p.clip(rect(r.x0 as f32 / k, r.y0 as f32 / k, (r.x1 - r.x0) as f32 / k, (r.y1 - r.y0) as f32 / k));
                        self.paint(p);
                        p.unclip();
                    });
                }
            }
            let s = &mut self.screens[n];
            s.buffers[at].free = false;
            s.surface.attach(Some(&s.buffers[at].buf), 0, 0);
            damage.iter().for_each(|d| s.surface.damage_buffer(d.x0, d.y0, d.x1 - d.x0, d.y1 - d.y0));
            s.view.set_destination(s.size.0, s.size.1);
            s.surface.frame(&self.qh, s.surface.id().protocol_id());
            s.pending = true;
            s.surface.commit();
            if !s.first {
                // It does not change until there is another picture.
                s.back = vec![];
            }
            self.rest = Some(Instant::now() + Duration::from_secs(5));
        }
    }
    fn paint(&self, p: &mut Painter) {
        let white = rgb(0xffffff);
        for (i, it) in self.items.iter().enumerate() {
            let c = self.cell(i);
            if !p.sees(c) {
                continue;
            }
            let on = self.chosen.contains(&it.path);
            let back = c.inset(3.0, 1.0);
            if on || self.hover == Some(i) {
                p.fill(back, 10.0, if on { self.accent.alpha(0.42) } else { white.alpha(0.14) });
                p.stroke(back, 10.0, 1.0, if on { self.accent.alpha(0.85) } else { white.alpha(0.18) });
            }
            let face = rect(c.cx() - ICON / 2.0, c.y + 9.0, ICON, ICON);
            if let Some(b) = self.icons.get(&it.path).and_then(|e| e.1.as_ref()) {
                p.image_fit(b, face, 1.0);
            }
            if it.link && !it.starts {
                let r = rect(face.x - 2.0, face.bottom() - 14.0, 16.0, 16.0);
                p.fill(r, 4.0, white);
                p.icon(crate::ui::g::LINK, r, 10.0, rgb(0x202020));
            }
            if self.edit.as_ref().is_some_and(|e| e.path == it.path) {
                continue;
            }
            let t = rect(c.x + 6.0, c.y + ICON + 13.0, c.w - 12.0, 34.0);
            let style = |color| TextStyle { size: 12.0, weight: 500, align: Align::Center, color, wrap: true };
            // Can be read on every picture.
            for (x, y, a) in [(0.0, 1.0, 0.8), (1.0, 0.0, 0.35), (-1.0, 0.0, 0.35), (0.0, 2.0, 0.25)] {
                p.text(&it.name, t.offset(x, y), style(rgb(0).alpha(a)));
            }
            p.text(&it.name, t, style(white));
        }
        if let Some((a, b, _)) = &self.band {
            let r = span(*a, *b);
            p.fill(r, 3.0, self.accent.alpha(0.22));
            p.stroke(r, 3.0, 1.0, self.accent.alpha(0.9));
        }
        if let (Some(e), Some(r)) = (&self.edit, self.field()) {
            p.fill(r, 6.0, white);
            p.stroke(r, 6.0, 1.5, self.accent);
            let wide = |n: usize| p.measure(&e.text[..n].iter().collect::<String>(), 12.5, 400);
            let (a, b) = e.marked();
            let (all, caret) = (wide(e.text.len()), wide(e.caret));
            let (x0, x1) = (wide(a), wide(b));
            let inner = r.inset(8.0, 4.0);
            // In the middle, or with the caret in sight when there is no room.
            let x = inner.x + if all <= inner.w { (inner.w - all) / 2.0 } else { -(caret - inner.w).max(0.0) };
            p.clip(r.inset(4.0, 2.0));
            if a != b {
                p.fill(rect(x + x0, inner.y, x1 - x0, inner.h), 2.0, self.accent.alpha(0.45));
            }
            p.text(&e.text.iter().collect::<String>(), rect(x, inner.y, all + 20.0, inner.h), TextStyle { size: 12.5, weight: 400, align: Align::Left, color: rgb(0x1c1c1c), wrap: false });
            p.fill(rect(x + caret - 0.5, inner.y + 1.0, 1.2, inner.h - 2.0), 0.0, rgb(0x1c1c1c));
            p.unclip();
        }
    }
}

// What the compositor tells.

impl Dispatch<wl_registry::WlRegistry, ()> for Desk {
    fn event(d: &mut Desk, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Desk>) {
        match e {
            wl_registry::Event::Global { name, interface, version } => match interface.as_str() {
                "wl_compositor" => d.g.compositor = Some(r.bind(name, version.min(6), qh, ())),
                "wl_shm" => d.g.shm = Some(r.bind(name, 1, qh, ())),
                "zwlr_layer_shell_v1" => d.g.layers = Some(r.bind(name, version.min(4), qh, ())),
                "wp_viewporter" => d.g.view = Some(r.bind(name, 1, qh, ())),
                "wp_cursor_shape_manager_v1" => d.g.shapes = Some(r.bind(name, 1, qh, ())),
                "wl_seat" if d.g.seat.is_none() => d.g.seat = Some(r.bind(name, version.min(5), qh, ())),
                "wl_data_device_manager" => d.g.drags = Some(r.bind(name, version.min(3), qh, ())),
                "wl_output" => {
                    d.outputs.insert(name, (r.bind(name, version.min(4), qh, name), String::new()));
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                d.outputs.remove(&name);
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_output::WlOutput, u32> for Desk {
    fn event(d: &mut Desk, _: &wl_output::WlOutput, e: wl_output::Event, id: &u32, _: &Connection, _: &QueueHandle<Desk>) {
        if let (wl_output::Event::Name { name }, Some(o)) = (e, d.outputs.get_mut(id)) {
            o.1 = name;
        }
    }
}
impl Dispatch<layer::ZwlrLayerSurfaceV1, ()> for Desk {
    fn event(d: &mut Desk, l: &layer::ZwlrLayerSurfaceV1, e: layer::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        match e {
            layer::Event::Configure { serial, width, height } => {
                l.ack_configure(serial);
                if let Some(s) = d.screens.iter_mut().find(|s| s.layer == *l) {
                    (s.size, s.ready) = ((width as i32, height as i32), true);
                    if s.back.is_empty() {
                        // Drawn already; only its size on the screen is another one.
                        s.view.set_destination(s.size.0, s.size.1);
                        s.surface.commit();
                    } else {
                        s.damage = vec![IRect::new(0, 0, s.m.w, s.m.h)];
                    }
                }
            }
            layer::Event::Closed => {
                d.pointer = None;
                d.screens.retain(|s| s.layer != *l);
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_callback::WlCallback, u32> for Desk {
    fn event(d: &mut Desk, _: &wl_callback::WlCallback, _: wl_callback::Event, who: &u32, _: &Connection, _: &QueueHandle<Desk>) {
        if let Some(s) = d.screens.iter_mut().find(|s| s.surface.id().protocol_id() == *who) {
            s.pending = false;
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, (usize, u32)> for Desk {
    fn event(d: &mut Desk, b: &wl_buffer::WlBuffer, e: wl_buffer::Event, _: &(usize, u32), _: &Connection, _: &QueueHandle<Desk>) {
        if let wl_buffer::Event::Release = e {
            if let Some(b) = d.screens.iter_mut().flat_map(|s| &mut s.buffers).find(|x| x.buf == *b) {
                b.free = true;
            }
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for Desk {
    fn event(d: &mut Desk, s: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Desk>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e else { return };
        if c.contains(wl_seat::Capability::Pointer) && d.mouse.is_none() {
            let p = s.get_pointer(qh, ());
            d.shape = d.g.shapes.as_ref().map(|m| m.get_pointer(&p, qh, ()));
            d.mouse = Some(p);
        }
        if c.contains(wl_seat::Capability::Keyboard) && !std::mem::replace(&mut d.has_keyboard, true) {
            s.get_keyboard(qh, ());
        }
        if c.contains(wl_seat::Capability::Touch) {
            s.get_touch(qh, ());
        }
    }
}
impl Desk {
    fn find(&self, s: &wl_surface::WlSurface) -> Option<usize> {
        self.screens.iter().position(|x| x.surface == *s)
    }
    fn left(&mut self) {
        self.pointer = None;
        self.press = None;
        if let Some((a, b, _)) = self.band.take() {
            self.stale(span(a, b).inset(-2.0, -2.0));
        }
        self.hover(None);
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for Desk {
    fn event(d: &mut Desk, _: &wl_pointer::WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        use wl_pointer::{ButtonState, Event::*};
        match e {
            Enter { serial, surface, surface_x, surface_y } => {
                d.pointer = d.find(&surface);
                if let Some(c) = &d.shape {
                    c.set_shape(serial, shape::Shape::Default);
                }
                d.moved(surface_x, surface_y);
            }
            Leave { .. } => d.left(),
            Motion { surface_x, surface_y, .. } => d.moved(surface_x, surface_y),
            Button { serial, button: b @ (0x110 | 0x111), state: WEnum::Value(s), .. } => d.button(b == 0x110, s == ButtonState::Pressed, serial),
            _ => {}
        }
    }
}
/// The first finger is a mouse with one button.
impl Dispatch<wl_touch::WlTouch, ()> for Desk {
    fn event(d: &mut Desk, _: &wl_touch::WlTouch, e: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        use wl_touch::Event::*;
        match e {
            Down { serial, surface, id, x, y, .. } if d.touch.is_none() => {
                d.touch = Some(id);
                d.pointer = d.find(&surface);
                d.moved(x, y);
                d.button(true, true, serial);
            }
            Motion { id, x, y, .. } if d.touch == Some(id) => d.moved(x, y),
            Up { id, serial, .. } if d.touch == Some(id) => {
                d.touch = None;
                d.button(true, false, serial);
                d.left();
            }
            Cancel => {
                d.touch = None;
                d.left();
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for Desk {
    fn event(d: &mut Desk, _: &wl_keyboard::WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        use wl_keyboard::{Event::*, KeyState, KeymapFormat};
        match e {
            Keymap { format: WEnum::Value(KeymapFormat::XkbV1), fd, size } => d.keys = crate::win::keymap(fd, size),
            Enter { .. } => d.keyed = true,
            Leave { .. } => {
                (d.repeat, d.keyed) = (None, false);
                if d.hope.is_none() {
                    d.end_edit(true);
                }
            }
            Key { key, state: WEnum::Value(KeyState::Pressed), .. } => {
                let repeats = d.keys.as_ref().is_some_and(|s| s.get_keymap().key_repeats(xkb::Keycode::new(key + 8)));
                d.repeat = (repeats && d.rate.0 > 0).then(|| (key, Instant::now() + Duration::from_millis(d.rate.1 as u64)));
                d.key(key);
            }
            Key { key, .. } => d.repeat = d.repeat.filter(|r| r.0 != key),
            Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(s) = &mut d.keys {
                    s.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
            }
            RepeatInfo { rate, delay } => d.rate = (rate, delay),
            _ => {}
        }
    }
}

struct Kinds(Mutex<Vec<String>>);
impl Dispatch<wl_data_device::WlDataDevice, ()> for Desk {
    fn event(d: &mut Desk, _: &wl_data_device::WlDataDevice, e: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<Desk>) {
        use wl_data_device::Event::*;
        use wl_data_device_manager::DndAction;
        match e {
            Enter { serial, surface, x, y, id: Some(o) } => {
                d.pointer = d.find(&surface);
                let files = o.data::<Kinds>().is_some_and(|k| k.0.lock().unwrap().iter().any(|k| k == "text/uri-list"));
                o.accept(serial, files.then(|| "text/uri-list".into()));
                if files {
                    // Within the desktop they are moved, and from elsewhere copied unless the user says otherwise.
                    o.set_actions(DndAction::Copy | DndAction::Move, if d.own.is_some() { DndAction::Move } else { DndAction::Copy });
                } else {
                    o.set_actions(DndAction::None, DndAction::None);
                }
                d.over = Some((o, files, false));
                d.here = (x as f32, y as f32);
            }
            Motion { x, y, .. } => {
                d.here = (x as f32, y as f32);
                // Shows which folder it would go into.
                let to = if d.on_icons() && d.over.as_ref().is_some_and(|o| o.1) { d.hit(d.here).filter(|i| d.items[*i].folder) } else { None };
                d.hover(to);
            }
            Leave => {
                d.hover(None);
                if let Some((o, ..)) = d.over.take() {
                    o.destroy();
                }
            }
            Drop => {
                if let Some((o, files, cut)) = d.over.take() {
                    if files {
                        d.dropped(o, cut, conn);
                    } else {
                        o.destroy();
                    }
                }
            }
            Selection { id: Some(o) } => o.destroy(),
            _ => {}
        }
    }
    event_created_child!(Desk, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Kinds(Mutex::new(vec![]))),
    ]);
}
impl Dispatch<wl_data_offer::WlDataOffer, Kinds> for Desk {
    fn event(d: &mut Desk, _: &wl_data_offer::WlDataOffer, e: wl_data_offer::Event, k: &Kinds, _: &Connection, _: &QueueHandle<Desk>) {
        match e {
            wl_data_offer::Event::Offer { mime_type } => k.0.lock().unwrap().push(mime_type),
            wl_data_offer::Event::Action { dnd_action: WEnum::Value(a) } => {
                if let Some(o) = &mut d.over {
                    o.2 = a == wl_data_device_manager::DndAction::Move;
                }
            }
            _ => {}
        }
    }
}
struct Gives(Vec<(&'static str, Arc<Vec<u8>>)>);
impl Dispatch<wl_data_source::WlDataSource, Gives> for Desk {
    fn event(d: &mut Desk, s: &wl_data_source::WlDataSource, e: wl_data_source::Event, g: &Gives, _: &Connection, _: &QueueHandle<Desk>) {
        use wl_data_source::Event::*;
        match e {
            Send { mime_type, fd } => {
                if let Some(b) = g.0.iter().find(|d| d.0 == mime_type).map(|d| d.1.clone()) {
                    thread("drag", move || drop(std::fs::File::from(fd).write_all(&b)));
                }
            }
            DndFinished | Cancelled => {
                s.destroy();
                d.own = None;
                if let Some(i) = d.icon.take() {
                    i.destroy();
                }
            }
            _ => {}
        }
    }
}
delegate_noop!(Desk: ignore wl_shm::WlShm);
delegate_noop!(Desk: wl_compositor::WlCompositor);
delegate_noop!(Desk: wl_shm_pool::WlShmPool);
delegate_noop!(Desk: wl_region::WlRegion);
delegate_noop!(Desk: layers::ZwlrLayerShellV1);
delegate_noop!(Desk: wp_viewporter::WpViewporter);
delegate_noop!(Desk: wp_viewport::WpViewport);
delegate_noop!(Desk: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Desk: shapes::WpCursorShapeManagerV1);
delegate_noop!(Desk: shape::WpCursorShapeDeviceV1);
impl Dispatch<wl_surface::WlSurface, (usize, u32)> for Desk {
    fn event(_: &mut Desk, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(usize, u32), _: &Connection, _: &QueueHandle<Desk>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_grid_leaves_room_for_the_bar() {
        assert_eq!(grid((1920.0, 1080.0), (0.0, 0.0)), (18, 10));
        assert_eq!(grid((1920.0, 1080.0), (0.0, 80.0)), (18, 9));
        assert_eq!(grid((50.0, 50.0), (0.0, 80.0)), (1, 1));
        let r = place((3, 2), 40.0);
        assert_eq!(cell_at((r.cx(), r.cy()), 40.0), (3, 2));
    }
    #[test]
    fn a_name_is_changed_but_not_its_ending() {
        let mut e = Edit::new("/x/holiday.jpg");
        assert_eq!(e.marked(), (0, 7));
        "sea".chars().for_each(|c| e.write(c));
        assert_eq!(e.text.iter().collect::<String>(), "sea.jpg");
        e.key(VK_BACK.0, false, false);
        e.key(VK_HOME.0, true, false);
        assert_eq!(e.marked(), (0, 2));
        e.key(VK_DELETE.0, false, false);
        assert_eq!(e.text.iter().collect::<String>(), ".jpg");
        e.key(VK_A.0, false, true);
        assert_eq!(e.marked(), (0, 4));
    }
}
