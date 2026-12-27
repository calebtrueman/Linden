//! Our windows on Wayland, and what happens to them. Every screen has one surface of the layer shell over
//! all of it. Only where there is glass does it take the pointer; everywhere else clicks go through.
//!
//! The rest of the program knows two windows for each screen, one that shows and one that is touched. Here
//! they are two names of the same thing. All of this belongs to the thread of the interface.
use smooth_compose::gpu::{Gpu, Window};
use smooth_compose::Bitmap;
use smooth_core::{rect, Rect};
use smooth_platform::util::{data_dir, thread, Monitor};
use smooth_platform::{bus, clipboard, desk, keys, wallpaper};
use smooth_scene::core::{Error, Result};
use smooth_scene::{stage, IRect};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_client::protocol::*;
use wayland_client::{delegate_noop, event_created_child, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1 as shape, wp_cursor_shape_manager_v1 as shapes};
use wayland_protocols::wp::text_input::zv3::client::{zwp_text_input_manager_v3 as inputs, zwp_text_input_v3 as input_method};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_plasma::blur::client::{org_kde_kwin_blur as blur, org_kde_kwin_blur_manager as blurs};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1 as layers, zwlr_layer_surface_v1 as layer};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use xkbcommon::xkb;

pub use crate::ev::{Button, Call, Ev, Ime};

/// Nothing has to be told about the strips here.
pub const STRIP: u32 = 0;
const HOST: isize = 1;

thread_local! {
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static CAPTURED: Cell<bool> = const { Cell::new(false) };
    static TEXT_CURSOR: Cell<bool> = const { Cell::new(false) };
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}
/// Things that happened on other threads.
static LATER: Mutex<Vec<Ev>> = Mutex::new(vec![]);
/// Written to in order to end the waiting.
static BELL: AtomicI32 = AtomicI32::new(-1);
static TERM: AtomicBool = AtomicBool::new(false);
static OVER: AtomicBool = AtomicBool::new(false);
static BROKEN: AtomicBool = AtomicBool::new(false);

pub fn push(e: Ev) {
    QUEUE.with_borrow_mut(|q| {
        if let (Ev::Move(a, ..), Some(Ev::Move(b, ..))) = (&e, q.back()) {
            if a == b {
                q.pop_back();
            }
        }
        q.push_back(e);
    });
}
pub fn next() -> Option<Ev> {
    QUEUE.with_borrow_mut(|q| q.pop_front())
}
/// The same from any thread.
fn later(e: Ev) {
    LATER.lock().unwrap().push(e);
    wake(HOST);
}
/// End the waiting, from any thread.
pub fn wake(_: isize) {
    let one = 1u64;
    unsafe {
        libc::write(BELL.load(SeqCst), &one as *const u64 as _, 8);
    }
}
/// The compositor has gone away, and with it all windows.
pub fn broken() -> bool {
    BROKEN.load(SeqCst)
}

// Numbers for the windows: even ones show, odd ones are touched.
fn shows(n: usize) -> isize {
    16 + 2 * n as isize
}
fn touched(n: usize) -> isize {
    shows(n) + 1
}
fn number(h: isize) -> usize {
    ((h - 16) / 2).max(0) as usize
}

/// The first and the longest pause between two looks at movements that change nothing on the screen: the soft end of a
/// fade, or a text that passes by on an island that is hidden. Only what is painted is paced by the compositor.
const QUIET: (Duration, Duration) = (Duration::from_millis(4), Duration::from_millis(16));

/// The part of the screen a surface takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    All,
    /// Only the thread at the edge that calls the bar back: left, top, width, height in pixels.
    Part(i32, i32, i32, i32),
}
pub struct Buffer {
    pub buf: wl_buffer::WlBuffer,
    pub px: *mut u32,
    pub len: usize,
    pub free: bool,
    /// What has changed since it was painted.
    pub stale: Vec<IRect>,
}
impl Drop for Buffer {
    fn drop(&mut self) {
        self.buf.destroy();
        unsafe { libc::munmap(self.px as _, self.len * 4) };
    }
}
struct Face {
    kind: Kind,
    surface: wl_surface::WlSurface,
    layer: layer::ZwlrLayerSurfaceV1,
    view: wp_viewport::WpViewport,
    blur: Option<blur::OrgKdeKwinBlur>,
    /// What the graphics card paints on.
    window: Option<Window>,
    /// The compositor has said how large it is; before that nothing may be shown.
    ready: bool,
    size: (i32, i32),
    /// The last picture is not on the screen yet.
    pending: bool,
    fresh: bool,
    next: Option<Instant>,
    /// How long to wait with the next look at something that moves where nobody sees it.
    idle: Duration,
}
impl Drop for Face {
    fn drop(&mut self) {
        self.window = None;
        if let Some(b) = self.blur.take() {
            b.release();
        }
        self.view.destroy();
        self.layer.destroy();
        self.surface.destroy();
    }
}
struct Pane {
    n: usize,
    m: Monitor,
    out: wl_output::WlOutput,
    show: bool,
    input: bool,
    region: Vec<(i32, i32, i32, i32, i32)>,
    face: Option<Face>,
    turn: u32,
    buffers: Vec<Buffer>,
    /// It may have the keyboard.
    keys: bool,
}

/// The thing, the pane it is over, the kind we would take, and where.
type Over = (wl_data_offer::WlDataOffer, usize, Option<String>, (i32, i32));

#[derive(Default)]
struct Pointer {
    pane: Option<usize>,
    at: (i32, i32),
    serial: u32,
    /// Of the last press, which is what a drag starts from.
    pressed: u32,
    /// Steps of a wheel that came with the current frame.
    steps: f64,
    smooth: f64,
}
struct Repeat {
    code: u32,
    at: Instant,
}
struct Keyboard {
    pane: Option<usize>,
    state: Option<xkb::State>,
    compose: Option<xkb::compose::State>,
    rate: (i32, i32),
    repeat: Option<Repeat>,
    /// What the keys that were pressed write by themselves.
    letters: HashMap<u16, char>,
}
#[derive(Default)]
struct Typing {
    it: Option<input_method::ZwpTextInputV3>,
    entered: bool,
    on: bool,
    at: (i32, i32, i32, i32),
    commit: Option<String>,
    preedit: Option<(String, usize)>,
    composing: bool,
}
#[derive(Default)]
struct Globals {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layers: Option<layers::ZwlrLayerShellV1>,
    view: Option<wp_viewporter::WpViewporter>,
    blur: Option<blurs::OrgKdeKwinBlurManager>,
    /// Its number, since it comes and goes with the effect.
    blur_name: u32,
    seat: Option<wl_seat::WlSeat>,
    drags: Option<wl_data_device_manager::WlDataDeviceManager>,
    shapes: Option<shapes::WpCursorShapeManagerV1>,
    inputs: Option<inputs::ZwpTextInputManagerV3>,
    /// Without one the processor paints.
    gpu: RefCell<Option<Gpu>>,
}
struct St {
    g: Globals,
    outputs: HashMap<u32, (wl_output::WlOutput, String)>,
    panes: Vec<Option<Pane>>,
    pointer: Pointer,
    mouse: Option<wl_pointer::WlPointer>,
    shape: Option<shape::WpCursorShapeDeviceV1>,
    touch: Option<i32>,
    keyboard: Keyboard,
    has_keyboard: bool,
    typing: Typing,
    device: Option<wl_data_device::WlDataDevice>,
    /// What is being dragged over us.
    over: Option<Over>,
    /// Kept as long as our own drag goes on.
    own: Option<wl_surface::WlSurface>,
    /// When to stop believing that the keyboard is coming.
    hope: Option<Instant>,
}
struct Win {
    conn: Connection,
    queue: EventQueue<St>,
    qh: QueueHandle<St>,
    st: St,
    bell: OwnedFd,
}
impl Drop for Win {
    fn drop(&mut self) {
        // The driver of the graphics card still speaks through the connection when it is let go.
        self.st.panes.clear();
        self.st.g.gpu.take();
    }
}
fn with<T>(f: impl FnOnce(&mut Win) -> T) -> Option<T> {
    WIN.with_borrow_mut(|w| w.as_mut().map(f))
}
fn pane<T>(h: isize, f: impl FnOnce(&mut Pane, &Globals, &QueueHandle<St>) -> T) -> Option<T> {
    with(|w| w.st.panes.get_mut(number(h)).and_then(|p| p.as_mut()).map(|p| f(p, &w.st.g, &w.qh))).flatten()
}

impl Pane {
    fn units(&self, px: f32) -> f32 {
        px / self.m.scale
    }
    /// Put on the screen what is wanted there: all of it, the thread at the edge, or nothing.
    fn settle(&mut self, g: &Globals, qh: &QueueHandle<St>) {
        let kind = if self.show {
            Some(Kind::All)
        } else if self.input && !self.region.is_empty() {
            let b = self.region.iter().fold((i32::MAX, i32::MAX, 0, 0), |a, r| (a.0.min(r.0), a.1.min(r.1), a.2.max(r.2), a.3.max(r.3)));
            Some(Kind::Part(b.0, b.1, b.2 - b.0, b.3 - b.1))
        } else {
            None
        };
        if self.face.as_ref().map(|f| f.kind) != kind {
            self.face = None;
            self.buffers.clear();
            self.face = kind.and_then(|k| self.make(k, g, qh));
        }
        self.clicks(g, qh);
    }
    fn make(&mut self, kind: Kind, g: &Globals, qh: &QueueHandle<St>) -> Option<Face> {
        self.turn += 1;
        let who = (self.n, self.turn);
        let surface = g.compositor.as_ref()?.create_surface(qh, who);
        // As a dock it stays when the desktop is shown, and does not slide along with the windows.
        let layer = g.layers.as_ref()?.get_layer_surface(&surface, Some(&self.out), layers::Layer::Overlay, "dock".into(), qh, who);
        use layer::Anchor;
        match kind {
            Kind::All => layer.set_anchor(Anchor::all()),
            Kind::Part(x, y, w, h) => {
                layer.set_anchor(Anchor::Top | Anchor::Left);
                layer.set_margin(self.units(y as f32).floor() as i32, 0, 0, self.units(x as f32).floor() as i32);
                layer.set_size(self.units(w as f32).ceil().max(1.0) as u32, self.units(h as f32).ceil().max(1.0) as u32);
            }
        }
        if self.keys && kind == Kind::All {
            layer.set_keyboard_interactivity(layer::KeyboardInteractivity::OnDemand);
        }
        // Over all of the screen, also where others keep something free.
        layer.set_exclusive_zone(-1);
        let view = g.view.as_ref()?.get_viewport(&surface, qh, ());
        surface.commit();
        Some(Face { kind, surface, layer, view, blur: None, window: None, ready: false, size: (0, 0), pending: false, fresh: true, next: None, idle: QUIET.0 })
    }
    /// A click on the bar must not take the keyboard by itself.
    fn let_go(&mut self) {
        if let (true, Some(f)) = (std::mem::take(&mut self.keys), &self.face) {
            f.layer.set_keyboard_interactivity(layer::KeyboardInteractivity::None);
            f.surface.commit();
        }
    }
    /// Tell where the pointer is ours.
    fn clicks(&mut self, g: &Globals, qh: &QueueHandle<St>) {
        let (Some(f), Some(c)) = (&mut self.face, &g.compositor) else { return };
        let r = c.create_region(qh, ());
        let k = self.m.scale;
        if self.input {
            let (ox, oy) = if let Kind::Part(x, y, ..) = f.kind { (x, y) } else { (0, 0) };
            for (l, t, right, b, q) in &self.region {
                for s in rows(rect((l - ox) as f32 / k, (t - oy) as f32 / k, (right - l) as f32 / k, (b - t) as f32 / k), *q as f32 / k) {
                    r.add(s.0, s.1, s.2, s.3);
                }
            }
        }
        f.surface.set_input_region(Some(&r));
        r.destroy();
        if f.ready {
            f.surface.commit();
        }
    }
    fn draw(&mut self, now: Instant, g: &Globals, qh: &QueueHandle<St>) {
        let who = (self.n, self.turn);
        let Some(f) = self.face.as_mut().filter(|f| f.ready && !f.pending) else { return };
        if let Kind::Part(..) = f.kind {
            if std::mem::take(&mut f.fresh) {
                if let Some(b) = g.shm.as_ref().and_then(|s| buffer(s, 1, 1, qh, who)) {
                    f.surface.attach(Some(&b.buf), 0, 0);
                    f.surface.damage_buffer(0, 0, 1, 1);
                    f.view.set_destination(f.size.0, f.size.1);
                    f.surface.commit();
                    self.buffers = vec![b];
                }
            }
            return;
        }
        let s = stage(shows(self.n));
        if !(f.fresh || s.changed() || f.next.is_some_and(|t| t <= now)) {
            return;
        }
        let (w, h) = (self.m.w, self.m.h);
        let frame = s.compose(now, w, h);
        f.next = frame.next;
        let mut damage = frame.damage;
        if f.fresh {
            damage = vec![IRect::new(0, 0, w, h)];
        }
        let blurs = frame.blur.is_some();
        if let Some(parts) = frame.blur.or_else(|| f.fresh.then(|| s.blurred())) {
            if let (Some(m), Some(c)) = (&g.blur, &g.compositor) {
                if parts.is_empty() {
                    m.unset(&f.surface);
                    if let Some(b) = f.blur.take() {
                        b.release();
                    }
                } else {
                    let b = f.blur.get_or_insert_with(|| m.create(&f.surface, qh, ()));
                    let r = c.create_region(qh, ());
                    let k = self.m.scale;
                    for p in &parts {
                        // Rather a little less than blur that sticks out.
                        let (x, y) = ((p.x0 as f32 / k).ceil() as i32, (p.y0 as f32 / k).ceil() as i32);
                        r.add(x, y, (p.x1 as f32 / k).floor() as i32 - x, (p.y1 as f32 / k).floor() as i32 - y);
                    }
                    b.set_region(Some(&r));
                    b.commit();
                    r.destroy();
                }
            }
        }
        if damage.is_empty() {
            if blurs {
                f.surface.commit();
            }
            f.next = f.next.map(|t| t.max(now + f.idle));
            f.idle = (f.idle * 2).min(QUIET.1);
            return;
        }
        f.idle = QUIET.0;
        let mut gpu = g.gpu.borrow_mut();
        if let Some(card) = &mut *gpu {
            f.view.set_destination(f.size.0, f.size.1);
            // It belongs to the picture that is handed over below.
            f.surface.frame(qh, who);
            f.pending = true;
            f.fresh = false;
            let done = match &mut f.window {
                Some(_) => Ok(()),
                None => unsafe { card.window(f.surface.id().as_ptr() as _, w, h) }.map(|v| f.window = Some(v)),
            };
            let done = done.and_then(|_| f.window.as_mut().map_or(Ok(()), |v| card.show(v, &s, (w, h), &damage)));
            let Err(why) = done else { return };
            eprintln!("smooth: the processor paints from now on: {why}");
            // This surface belongs to the card. The next one is for the processor.
            *gpu = None;
            drop(gpu);
            self.face = None;
            self.settle(g, qh);
            return;
        }
        drop(gpu);
        for b in &mut self.buffers {
            join(&mut b.stale, &damage);
        }
        let at = match self.buffers.iter().position(|b| b.free) {
            Some(i) => i,
            None if self.buffers.len() < 3 => {
                let Some(mut b) = g.shm.as_ref().and_then(|s| buffer(s, w, h, qh, who)) else { return };
                b.stale = vec![IRect::new(0, 0, w, h)];
                self.buffers.push(b);
                self.buffers.len() - 1
            }
            None => {
                // The compositor still reads all of them. What has changed must not be forgotten until one is free.
                (f.fresh, f.next) = (true, Some(now + f.idle));
                return;
            }
        };
        let b = &mut self.buffers[at];
        let px = unsafe { std::slice::from_raw_parts_mut(b.px, b.len) };
        s.paint(px, w as usize, &std::mem::take(&mut b.stale));
        b.free = false;
        f.surface.attach(Some(&b.buf), 0, 0);
        for d in &damage {
            f.surface.damage_buffer(d.x0, d.y0, d.x1 - d.x0, d.y1 - d.y0);
        }
        f.view.set_destination(f.size.0, f.size.1);
        f.fresh = false;
        f.surface.frame(qh, who);
        f.pending = true;
        f.surface.commit();
    }
}
/// Add to what has to be painted anew, and keep the list short.
pub fn join(to: &mut Vec<IRect>, more: &[IRect]) {
    for m in more {
        if !to.iter().any(|t| t.x0 <= m.x0 && t.y0 <= m.y0 && t.x1 >= m.x1 && t.y1 >= m.y1) {
            to.retain(|t| !(m.x0 <= t.x0 && m.y0 <= t.y0 && m.x1 >= t.x1 && m.y1 >= t.y1));
            to.push(*m);
        }
    }
    if to.len() > 24 {
        let all = to.iter().skip(1).fold(to[0], |a, b| IRect::new(a.x0.min(b.x0), a.y0.min(b.y0), a.x1.max(b.x1), a.y1.max(b.y1)));
        *to = vec![all];
    }
}
/// A rounded box as boxes without round corners: x, y, width, height.
fn rows(r: Rect, q: f32) -> Vec<(i32, i32, i32, i32)> {
    const STEP: i32 = 2;
    let (l, t, right, b) = (r.x.floor() as i32, r.y.floor() as i32, r.right().ceil() as i32, r.bottom().ceil() as i32);
    let q = (q.min(r.w / 2.0).min(r.h / 2.0)).max(0.0);
    let n = (q as i32) / STEP;
    let mut out = vec![(l, t + n * STEP, right - l, b - t - 2 * n * STEP)];
    for i in 0..n {
        let up = q - (i * STEP) as f32 - STEP as f32 / 2.0;
        let cut = (q - (q * q - up * up).max(0.0).sqrt()).floor() as i32;
        let w = right - l - 2 * cut;
        out.push((l + cut, t + i * STEP, w, STEP));
        out.push((l + cut, b - (i + 1) * STEP, w, STEP));
    }
    out.retain(|r| r.2 > 0 && r.3 > 0);
    out
}
/// Memory shared with the compositor, empty at first.
pub fn buffer<S>(shm: &wl_shm::WlShm, w: i32, h: i32, qh: &QueueHandle<S>, who: (usize, u32)) -> Option<Buffer>
where
    S: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, (usize, u32)> + 'static,
{
    let len = (w * h) as usize;
    unsafe {
        let fd = libc::memfd_create(c"smooth".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return None;
        }
        let fd = OwnedFd::from_raw_fd(fd);
        if libc::ftruncate(fd.as_raw_fd(), len as i64 * 4) != 0 {
            return None;
        }
        let px = libc::mmap(std::ptr::null_mut(), len * 4, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
        if px == libc::MAP_FAILED {
            return None;
        }
        let pool = shm.create_pool(fd.as_fd(), len as i32 * 4, qh, ());
        let buf = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, who);
        pool.destroy();
        Some(Buffer { buf, px: px as _, len, free: true, stale: vec![] })
    }
}

/// Connect to the compositor.
pub fn register() -> Result<()> {
    let conn = Connection::connect_to_env().map_err(|_| Error::new("Smooth needs a Wayland session of KDE Plasma"))?;
    let mut queue = conn.new_event_queue::<St>();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let bell = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if bell < 0 {
        return Err(Error::new("no eventfd"));
    }
    BELL.store(bell, SeqCst);
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(std::env::var_os).find(|v| !v.is_empty()).unwrap_or("C".into());
    let compose = xkb::compose::Table::new_from_locale(&ctx, &locale, xkb::compose::COMPILE_NO_FLAGS).ok().map(|t| xkb::compose::State::new(&t, xkb::compose::STATE_NO_FLAGS));
    let mut st = St {
        g: Globals::default(),
        outputs: HashMap::new(),
        panes: vec![],
        pointer: Pointer::default(),
        mouse: None,
        shape: None,
        touch: None,
        keyboard: Keyboard { pane: None, state: None, compose, rate: (25, 600), repeat: None, letters: HashMap::new() },
        has_keyboard: false,
        typing: Typing::default(),
        device: None,
        over: None,
        own: None,
        hope: None,
    };
    for _ in 0..2 {
        queue.roundtrip(&mut st).map_err(|e| Error::new(e.to_string()))?;
    }
    if st.g.layers.is_none() || st.g.view.is_none() || st.g.shm.is_none() {
        return Err(Error::new("This desktop has no place for a bar. Smooth needs KDE Plasma 6 on Wayland."));
    }
    if std::env::var_os("SMOOTH_SOFTWARE").is_none() {
        // The connection is kept until the program ends.
        match unsafe { Gpu::wayland(conn.backend().display_ptr() as _) } {
            Ok(gpu) => st.g.gpu = RefCell::new(Some(gpu)),
            Err(why) => eprintln!("smooth: the processor paints: {why}"),
        }
    }
    smooth_platform::util::set_blurs(st.g.blur.is_some());
    if let Some(s) = &st.g.seat {
        st.device = st.g.drags.as_ref().map(|d| d.get_data_device(s, &qh, ()));
        st.typing.it = st.g.inputs.as_ref().map(|i| i.get_text_input(s, &qh, ()));
    }
    WIN.set(Some(Win { conn, queue, qh, st, bell: unsafe { OwnedFd::from_raw_fd(bell) } }));
    Ok(())
}

/// Whether we were told to end together with the session, and not by the user.
pub fn session_ends() -> bool {
    OVER.load(SeqCst)
}
extern "C" fn ended(s: libc::c_int) {
    OVER.store(s != libc::SIGINT, SeqCst);
    TERM.store(true, SeqCst);
    wake(HOST);
}
/// Listen to the system. The number stands for the program as a whole.
pub fn host() -> Result<isize> {
    unsafe {
        let f = ended as extern "C" fn(libc::c_int) as libc::sighandler_t;
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(s, f);
        }
    }
    desk::on_screens(Arc::new(|()| later(Ev::Display)));
    // The number the shell hook of Windows gives it.
    desk::on_flash(Arc::new(|w| later(Ev::Shell(0x8006, w))));
    clipboard::watch(Arc::new(|()| later(Ev::Clipboard)));
    wallpaper::watch(|| later(Ev::Settings(0x14)));
    let hear = |system: bool, rule: &str, f: fn(&zbus::Message) -> Option<Ev>| {
        bus::on(system, rule, move |m| {
            if let Some(e) = f(&m) {
                later(e);
            }
            true
        });
    };
    // Colours, fonts and the like.
    hear(false, "type='signal',interface='org.kde.KGlobalSettings',member='notifyChange'", |_| Some(Ev::Settings(0)));
    hear(false, "type='signal',interface='org.freedesktop.portal.Settings',member='SettingChanged'", |_| Some(Ev::Settings(0)));
    hear(false, "type='signal',interface='org.freedesktop.ScreenSaver',member='ActiveChanged',path='/ScreenSaver'", |m| m.body().deserialize::<bool>().ok().map(|b| Ev::Visible(!b)));
    hear(true, "type='signal',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'", |m| m.body().deserialize::<bool>().ok().filter(|b| !b).map(|_| Ev::Resumed));
    hear(true, "type='signal',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',path='/org/freedesktop/UPower/devices/DisplayDevice'", |_| Some(Ev::Power));
    hear(true, "type='signal',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',path='/org/freedesktop/UPower/PowerProfiles'", |_| Some(Ev::Power));
    hear(false, "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.kde.plasmashell'", |m| {
        let (_, _, new) = m.body().deserialize::<(String, String, String)>().ok()?;
        (!new.is_empty() && !smooth_platform::host::shell()).then_some(Ev::Explorer)
    });
    answer();
    Ok(HOST)
}

/// The two windows of the screen at this place.
pub fn pair(x: i32, y: i32, _: i32, _: i32) -> Result<(isize, isize)> {
    let m = desk::monitors().into_iter().find(|m| (m.x, m.y) == (x, y)).ok_or_else(|| Error::new("this screen is gone"))?;
    with(|w| {
        let find = |st: &St| st.outputs.values().find(|o| o.1 == m.name).map(|o| o.0.clone());
        if find(&w.st).is_none() {
            for _ in 0..2 {
                let _ = w.queue.roundtrip(&mut w.st);
            }
        }
        let out = find(&w.st).ok_or_else(|| Error::new("this screen is gone"))?;
        let n = w.st.panes.iter().position(|p| p.is_none()).unwrap_or(w.st.panes.len());
        let p = Pane { n, m, out, show: false, input: false, region: vec![], face: None, turn: 0, buffers: vec![], keys: false };
        if n == w.st.panes.len() {
            w.st.panes.push(Some(p));
        } else {
            w.st.panes[n] = Some(p);
        }
        Ok((shows(n), touched(n)))
    })
    .unwrap_or_else(|| Err(Error::empty()))
}
/// The surface covers the screen anyway.
pub fn place(_: isize, _: i32, _: i32, _: i32, _: i32) {}
/// Take clicks in these rounded boxes (`left, top, right, bottom, radius`) only.
pub fn region(input: isize, _: (i32, i32), boxes: &[(i32, i32, i32, i32, i32)]) {
    pane(input, |p, g, qh| {
        p.region = boxes.to_vec();
        p.settle(g, qh);
    });
}
pub fn visible(h: isize, on: bool) {
    pane(h, |p, g, qh| {
        let which = if h == shows(p.n) { &mut p.show } else { &mut p.input };
        if std::mem::replace(which, on) != on {
            p.settle(g, qh);
        }
    });
}
/// It lies above everything as it is.
pub fn raise(_: isize) {}
pub fn destroy(h: isize) {
    with(|w| {
        let n = number(h);
        if let Some(p) = w.st.panes.get_mut(n) {
            *p = None;
        }
        if w.st.pointer.pane == Some(n) {
            w.st.pointer.pane = None;
            desk::set_pointer(None);
        }
        if w.st.keyboard.pane == Some(n) {
            w.st.keyboard.pane = None;
            w.st.keyboard.repeat = None;
            desk::set_ours(0);
        }
        let _ = w.conn.flush();
    });
}
pub fn captured() -> bool {
    CAPTURED.get()
}
/// While a button is down the pointer stays with us by itself.
pub fn capture(h: Option<isize>) {
    CAPTURED.set(h.is_some());
}
/// Whoever holds the pointer lets it go when another window gets the keyboard.
pub fn cursor_confined() -> bool {
    false
}
pub fn release_cursor() {}
/// The pointer over text: a text cursor.
pub fn text_cursor(on: bool) {
    if TEXT_CURSOR.replace(on) != on {
        with(|w| w.st.cursor());
    }
}
/// Take the keyboard.
pub fn focus(h: isize) {
    let asked = pane(h, |p, _, _| {
        // It may be about to appear, and gets the keyboard then.
        let before = std::mem::replace(&mut p.keys, true);
        let Some(f) = p.face.as_ref() else { return true };
        if !before {
            // KWin hands it over at the moment this changes.
            f.layer.set_keyboard_interactivity(layer::KeyboardInteractivity::OnDemand);
            f.surface.commit();
        }
        true
    });
    if asked == Some(true) {
        desk::set_ours(h);
        with(|w| {
            if w.st.keyboard.pane != Some(number(h)) {
                w.st.hope = Some(Instant::now() + Duration::from_millis(700));
            }
            let _ = w.conn.flush();
        });
    }
}
pub fn held(k: VIRTUAL_KEY) -> bool {
    let name = match k {
        VK_SHIFT => xkb::MOD_NAME_SHIFT,
        VK_CONTROL => xkb::MOD_NAME_CTRL,
        VK_MENU => xkb::MOD_NAME_ALT,
        _ => return false,
    };
    with(|w| w.st.keyboard.state.as_ref().is_some_and(|s| s.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE))).unwrap_or(false)
}
/// What a key writes when nothing else is held down.
pub fn letter(k: VIRTUAL_KEY) -> Option<char> {
    with(|w| w.st.keyboard.letters.get(&k.0).copied()).flatten()
}
/// Tell the input method where the caret is, so its list opens next to it. Only a field has one, so this
/// also says that somebody is writing.
pub fn caret(h: isize, x: i32, y: i32, height: i32) {
    with(|w| {
        let Some(k) = w.st.panes.get(number(h)).and_then(|p| p.as_ref()).map(|p| p.m.scale) else { return };
        let u = |v: i32| (v as f32 / k).round() as i32;
        let at = (u(x), u(y), 1, u(height).max(1));
        let t = &mut w.st.typing;
        if t.at != at || !t.on {
            t.at = at;
            t.tell(true);
        }
    });
}
/// Nobody is writing any more.
pub fn cancel_ime(_: isize) {
    with(|w| {
        if w.st.typing.on {
            w.st.typing.tell(false);
        }
    });
}
impl Typing {
    fn tell(&mut self, on: bool) {
        let Some(i) = self.it.as_ref().filter(|_| self.entered) else { return };
        if on {
            if !self.on {
                i.enable();
                i.set_content_type(input_method::ContentHint::None, input_method::ContentPurpose::Normal);
            }
            i.set_cursor_rectangle(self.at.0, self.at.1, self.at.2, self.at.3);
        } else {
            i.disable();
            self.composing = false;
        }
        self.on = on;
        i.commit();
    }
}
/// The sound of something that is over.
pub fn chime() {
    thread("chime", || {
        let file = "/usr/share/sounds/ocean/stereo/alarm-clock-elapsed.oga";
        let other = "/usr/share/sounds/freedesktop/stereo/complete.oga";
        let f = if std::path::Path::new(file).exists() { file } else { other };
        // One of them is there wherever PipeWire is.
        for p in ["pw-play", "paplay"] {
            if std::process::Command::new(p).arg(f).status().is_ok_and(|s| s.success()) {
                return;
            }
        }
    });
}

/// Wait for something to happen, or until it is time, and paint what moves meanwhile. `true`: the program is to
/// end.
pub fn wait(_: isize, due: Option<Instant>) -> bool {
    let mut first = true;
    loop {
        for (id, p) in super::eyes::seen(smooth_compose::thumbs::wanted()) {
            smooth_compose::thumbs::give(id, &p);
        }
        let now = Instant::now();
        let mut next = due;
        let more = with(|w| {
            w.st.repeat(now);
            if w.st.hope.is_some_and(|t| t <= now) {
                // It did not come. Whoever has it keeps it.
                w.st.hope = None;
                let has = w.st.keyboard.pane;
                desk::set_ours(has.map_or(0, touched));
                w.st.panes.iter_mut().flatten().filter(|p| Some(p.n) != has).for_each(Pane::let_go);
            }
            for p in w.st.panes.iter_mut().flatten() {
                p.draw(now, &w.st.g, &w.qh);
            }
            let faces = w.st.panes.iter().flatten().filter_map(|p| p.face.as_ref()).filter(|f| f.ready && !f.pending);
            let own = faces.filter_map(|f| f.next).chain(w.st.keyboard.repeat.as_ref().map(|r| r.at)).chain(w.st.hope);
            next = own.chain(next).min();
            let _ = w.conn.flush();
            w.queue.dispatch_pending(&mut w.st).is_ok_and(|n| n > 0)
        })
        .unwrap_or(false);
        LATER.lock().unwrap().drain(..).for_each(push);
        if TERM.swap(false, SeqCst) {
            push(Ev::Ending);
            push(Ev::Call(Call::Quit));
        }
        let something = QUEUE.with_borrow(|q| !q.is_empty());
        let over = something || due.is_some_and(|t| t <= Instant::now());
        // Even in a hurry the compositor is heard at least once.
        if over && !first {
            return false;
        }
        first = false;
        let ms = if more || over { 0 } else { next.map_or(60_000, |t| t.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000).min(60_000) as i32) };
        let (rung, ok) = with(|w| w.listen(ms)).unwrap_or((false, false));
        if !ok {
            BROKEN.store(true, SeqCst);
            return true;
        }
        if rung {
            LATER.lock().unwrap().drain(..).for_each(push);
            // Somebody has sent a message, which is read outside. The signals are seen in the next turn.
            if !TERM.load(SeqCst) {
                return false;
            }
        }
    }
}
impl Win {
    /// Whether the bell has rung, and whether the compositor is still there.
    fn listen(&mut self, ms: i32) -> (bool, bool) {
        let Some(guard) = self.conn.prepare_read() else { return (false, self.queue.dispatch_pending(&mut self.st).is_ok()) };
        let one = |fd, events| libc::pollfd { fd, events, revents: 0 };
        let mut fds = [one(guard.connection_fd().as_raw_fd(), libc::POLLIN), one(self.bell.as_raw_fd(), libc::POLLIN)];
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
        ok &= self.queue.dispatch_pending(&mut self.st).is_ok();
        let rung = fds[1].revents != 0;
        if rung {
            let mut n = 0u64;
            unsafe { libc::read(self.bell.as_raw_fd(), &mut n as *mut u64 as _, 8) };
        }
        (rung, ok)
    }
}

// What the compositor tells.

impl St {
    fn find(&self, s: &wl_surface::WlSurface) -> Option<usize> {
        self.panes.iter().flatten().find(|p| p.face.as_ref().is_some_and(|f| f.surface == *s)).map(|p| p.n)
    }
    /// From a point of a surface to one of the desktop.
    fn point(&self, n: usize, x: f64, y: f64) -> (i32, i32) {
        let Some(p) = self.panes.get(n).and_then(|p| p.as_ref()) else { return (0, 0) };
        let (ox, oy) = match p.face.as_ref().map(|f| f.kind) {
            Some(Kind::Part(x, y, ..)) => (x, y),
            _ => (0, 0),
        };
        let k = p.m.scale as f64;
        // The last pixel is still on the screen.
        let on = |v: f64, o: i32, n: i32| ((v * k).floor() as i32 + o).clamp(0, n - 1);
        if CAPTURED.get() {
            return (p.m.x + ox + (x * k).floor() as i32, p.m.y + oy + (y * k).floor() as i32);
        }
        (p.m.x + on(x, ox, p.m.w), p.m.y + on(y, oy, p.m.h))
    }
    fn cursor(&self) {
        if let (Some(d), Some(_)) = (&self.shape, self.pointer.pane) {
            d.set_shape(self.pointer.serial, if TEXT_CURSOR.get() { shape::Shape::Text } else { shape::Shape::Default });
        }
    }
    fn moved(&mut self, n: usize, x: f64, y: f64) {
        self.pointer.at = self.point(n, x, y);
        self.pointer.pane = Some(n);
        desk::set_pointer(Some(self.pointer.at));
        push(Ev::Move(touched(n), self.pointer.at.0, self.pointer.at.1));
    }
    fn left(&mut self) {
        let Some(n) = self.pointer.pane.take() else { return };
        desk::set_pointer(None);
        if CAPTURED.replace(false) {
            push(Ev::Lost);
        }
        push(Ev::Leave(touched(n)));
    }
    fn button(&mut self, b: Button, down: bool) {
        let (Some(n), (x, y)) = (self.pointer.pane, self.pointer.at) else { return };
        push(if down { Ev::Press(touched(n), b, x, y) } else { Ev::Release(touched(n), b, x, y) });
    }
    fn wheel(&mut self) {
        // One step of a wheel is fifteen units of a smooth one; Windows counts 120 for it, and up is more.
        let all = if self.pointer.steps != 0.0 { self.pointer.steps } else { self.pointer.smooth * 8.0 };
        (self.pointer.steps, self.pointer.smooth) = (0.0, 0.0);
        if let (Some(n), true) = (self.pointer.pane, all != 0.0) {
            let (x, y) = self.pointer.at;
            push(Ev::Wheel(touched(n), -all.round() as i32, x, y));
        }
    }
    fn repeat(&mut self, now: Instant) {
        let every = 1000 / self.keyboard.rate.0.max(1) as u64;
        let Some(r) = self.keyboard.repeat.as_mut().filter(|r| r.at <= now) else { return };
        r.at = now + Duration::from_millis(every);
        let code = r.code;
        self.key(code);
    }
    /// A key went down, by its number in the kernel.
    fn key(&mut self, code: u32) {
        let k = &mut self.keyboard;
        let Some(s) = &k.state else { return };
        let key = xkb::Keycode::new(code + 8);
        let sym = s.key_get_one_sym(key);
        // Letters keep their key whatever is held down with them.
        let map = s.get_keymap();
        let plain = map.key_get_syms_by_level(key, s.key_get_layout(key), 0).first().copied().unwrap_or(sym);
        let pad = (0xff80..=0xffbd).contains(&sym.raw());
        let vk = named(if pad { sym.raw() } else { plain.raw() }).unwrap_or_else(|| by_place(code));
        if let Some(c) = char::from_u32(xkb::keysym_to_utf32(plain)).filter(|c| !c.is_control()) {
            k.letters.insert(vk, c);
        }
        if keys::in_switcher(vk) {
            return;
        }
        if vk != 0 {
            push(Ev::Key(vk));
        }
        // An accent waits for the letter it belongs to.
        let text = match &mut k.compose {
            Some(c) => {
                c.feed(sym);
                match c.status() {
                    xkb::compose::Status::Composing => return,
                    xkb::compose::Status::Composed => {
                        let t = c.utf8();
                        c.reset();
                        t.unwrap_or_default()
                    }
                    xkb::compose::Status::Cancelled => {
                        c.reset();
                        return;
                    }
                    xkb::compose::Status::Nothing => s.key_get_utf8(key),
                }
            }
            None => s.key_get_utf8(key),
        };
        text.chars().for_each(|c| push(Ev::Char(c)));
    }
    /// Which kind of what is dragged would we take?
    fn wanted(kinds: &[String]) -> Option<String> {
        ["text/uri-list", "text/plain;charset=utf-8", "UTF8_STRING", "text/plain"].iter().find(|k| kinds.iter().any(|x| x == *k)).map(|k| k.to_string())
    }
}
/// The keyboard as the compositor describes it.
pub fn keymap(fd: OwnedFd, size: u32) -> Option<xkb::State> {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let mut b = vec![0; size as usize];
    // Everybody shares the file, so its position means nothing.
    std::os::unix::fs::FileExt::read_exact_at(&std::fs::File::from(fd), &mut b, 0).ok()?;
    let text = String::from_utf8_lossy(&b).trim_end_matches('\0').to_string();
    let map = xkb::Keymap::new_from_string(&ctx, text, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS);
    map.map(|m| xkb::State::new(&m))
}
/// Keys of X11 by the numbers of Windows.
pub fn named(sym: u32) -> Option<u16> {
    let v = match sym {
        0x61..=0x7a => return Some(sym as u16 - 0x20),
        0x41..=0x5a | 0x30..=0x39 => return Some(sym as u16),
        0xffbe..=0xffc9 => return Some(VK_F1.0 + (sym - 0xffbe) as u16),
        0xffb0..=0xffb9 => return Some(VK_NUMPAD0.0 + (sym - 0xffb0) as u16),
        0xff08 => VK_BACK,
        0xff09 | 0xfe20 => VK_TAB,
        0xff0d | 0xff8d => VK_RETURN,
        0xff13 => VK_PAUSE,
        0xff1b => VK_ESCAPE,
        0x20 | 0xff80 => VK_SPACE,
        0xff50 | 0xff95 => VK_HOME,
        0xff51 | 0xff96 => VK_LEFT,
        0xff52 | 0xff97 => VK_UP,
        0xff53 | 0xff98 => VK_RIGHT,
        0xff54 | 0xff99 => VK_DOWN,
        0xff55 | 0xff9a => VK_PRIOR,
        0xff56 | 0xff9b => VK_NEXT,
        0xff57 | 0xff9c => VK_END,
        0xff61 => VK_SNAPSHOT,
        0xff63 | 0xff9e => VK_INSERT,
        0xffff | 0xff9f => VK_DELETE,
        0xff67 => VK_APPS,
        0xffe1 | 0xffe2 => VK_SHIFT,
        0xffe3 | 0xffe4 => VK_CONTROL,
        0xffe9 | 0xffea => VK_MENU,
        0xffeb => VK_LWIN,
        0xffec => VK_RWIN,
        0xffe5 => VK_CAPITAL,
        0x3b => VK_OEM_1,
        0x3d => VK_OEM_PLUS,
        0x2c => VK_OEM_COMMA,
        0x2d => VK_OEM_MINUS,
        0x2e => VK_OEM_PERIOD,
        0x2f => VK_OEM_2,
        0x60 => VK_OEM_3,
        0x5b => VK_OEM_4,
        0x5c => VK_OEM_5,
        0x5d => VK_OEM_6,
        0x27 => VK_OEM_7,
        _ => return None,
    };
    Some(v.0)
}
/// The letters and digits of a keyboard that writes something else, by where they are.
pub fn by_place(code: u32) -> u16 {
    let row = |from: u32, s: &str| code.checked_sub(from).and_then(|i| s.as_bytes().get(i as usize).copied()).map(|b| b as u16);
    row(2, "1234567890").or_else(|| row(16, "QWERTYUIOP")).or_else(|| row(30, "ASDFGHJKL")).or_else(|| row(44, "ZXCVBNM")).unwrap_or(0)
}

impl Dispatch<wl_registry::WlRegistry, ()> for St {
    fn event(st: &mut St, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<St>) {
        match e {
            wl_registry::Event::Global { name, interface, version } => {
                macro_rules! take {
                    ($($field:ident $what:literal $max:literal),* $(,)?) => {
                        match interface.as_str() {
                            $($what if st.g.$field.is_none() => st.g.$field = Some(r.bind(name, version.min($max), qh, ())),)*
                            "wl_output" => {
                                st.outputs.insert(name, (r.bind(name, version.min(4), qh, name), String::new()));
                            }
                            _ => {}
                        }
                    };
                }
                take!(
                    compositor "wl_compositor" 6,
                    shm "wl_shm" 1,
                    layers "zwlr_layer_shell_v1" 4,
                    view "wp_viewporter" 1,
                    blur "org_kde_kwin_blur_manager" 1,
                    seat "wl_seat" 8,
                    drags "wl_data_device_manager" 3,
                    shapes "wp_cursor_shape_manager_v1" 1,
                    inputs "zwp_text_input_manager_v3" 1,
                );
                if interface == "org_kde_kwin_blur_manager" {
                    st.g.blur_name = name;
                    st.panes.iter_mut().flatten().filter_map(|p| p.face.as_mut()).for_each(|f| f.fresh = true);
                    if !smooth_platform::util::win11() {
                        smooth_platform::util::set_blurs(true);
                        push(Ev::Settings(0x14));
                    }
                }
            }
            wl_registry::Event::GlobalRemove { name } if name == st.g.blur_name => {
                st.g.blur = None;
                st.panes.iter_mut().flatten().filter_map(|p| p.face.as_mut()).for_each(|f| f.blur = None);
                smooth_platform::util::set_blurs(false);
                push(Ev::Settings(0x14));
            }
            wl_registry::Event::GlobalRemove { name } => {
                st.outputs.remove(&name);
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_output::WlOutput, u32> for St {
    fn event(st: &mut St, _: &wl_output::WlOutput, e: wl_output::Event, id: &u32, _: &Connection, _: &QueueHandle<St>) {
        if let (wl_output::Event::Name { name }, Some(o)) = (e, st.outputs.get_mut(id)) {
            o.1 = name;
        }
    }
}
impl Dispatch<layer::ZwlrLayerSurfaceV1, (usize, u32)> for St {
    fn event(st: &mut St, l: &layer::ZwlrLayerSurfaceV1, e: layer::Event, who: &(usize, u32), _: &Connection, _: &QueueHandle<St>) {
        let Some(p) = st.panes.get_mut(who.0).and_then(|p| p.as_mut()).filter(|p| p.turn == who.1) else { return };
        match e {
            layer::Event::Configure { serial, width, height } => {
                l.ack_configure(serial);
                if let Some(f) = &mut p.face {
                    let size = (width as i32, height as i32);
                    f.fresh |= f.size != size || !f.ready;
                    (f.size, f.ready) = (size, true);
                }
            }
            // The screen is gone; that is told in another way, too.
            layer::Event::Closed => p.face = None,
            _ => {}
        }
    }
}
impl Dispatch<wl_callback::WlCallback, (usize, u32)> for St {
    fn event(st: &mut St, _: &wl_callback::WlCallback, _: wl_callback::Event, who: &(usize, u32), _: &Connection, _: &QueueHandle<St>) {
        if let Some(f) = st.panes.get_mut(who.0).and_then(|p| p.as_mut()).filter(|p| p.turn == who.1).and_then(|p| p.face.as_mut()) {
            f.pending = false;
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, (usize, u32)> for St {
    fn event(st: &mut St, b: &wl_buffer::WlBuffer, e: wl_buffer::Event, who: &(usize, u32), _: &Connection, _: &QueueHandle<St>) {
        if let (wl_buffer::Event::Release, Some(p)) = (e, st.panes.get_mut(who.0).and_then(|p| p.as_mut())) {
            if let Some(b) = p.buffers.iter_mut().find(|x| x.buf == *b) {
                b.free = true;
            }
        }
    }
}
impl Dispatch<wl_seat::WlSeat, ()> for St {
    fn event(st: &mut St, s: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<St>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e else { return };
        if c.contains(wl_seat::Capability::Pointer) && st.mouse.is_none() {
            let p = s.get_pointer(qh, ());
            st.shape = st.g.shapes.as_ref().map(|m| m.get_pointer(&p, qh, ()));
            st.mouse = Some(p);
        }
        if c.contains(wl_seat::Capability::Keyboard) && !std::mem::replace(&mut st.has_keyboard, true) {
            s.get_keyboard(qh, ());
        }
        if c.contains(wl_seat::Capability::Touch) {
            s.get_touch(qh, ());
        }
    }
}
impl Dispatch<wl_pointer::WlPointer, ()> for St {
    fn event(st: &mut St, _: &wl_pointer::WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        use wl_pointer::{Axis as Way, ButtonState, Event::*};
        match e {
            Enter { serial, surface, surface_x, surface_y } => {
                let Some(n) = st.find(&surface) else { return };
                st.pointer.serial = serial;
                st.moved(n, surface_x, surface_y);
                st.cursor();
            }
            Leave { .. } => st.left(),
            Motion { surface_x, surface_y, .. } => {
                if let Some(n) = st.pointer.pane {
                    st.moved(n, surface_x, surface_y);
                }
            }
            Button { serial, button, state: WEnum::Value(s), .. } => {
                let b = match button {
                    0x110 => self::Button::Left,
                    0x111 => self::Button::Right,
                    0x112 => self::Button::Middle,
                    _ => return,
                };
                let down = s == ButtonState::Pressed;
                if down {
                    st.pointer.pressed = serial;
                }
                st.button(b, down);
            }
            Axis { axis: WEnum::Value(Way::VerticalScroll), value, .. } => st.pointer.smooth += value,
            AxisValue120 { axis: WEnum::Value(Way::VerticalScroll), value120 } => st.pointer.steps += value120 as f64,
            AxisDiscrete { axis: WEnum::Value(Way::VerticalScroll), discrete } => st.pointer.steps += discrete as f64 * 120.0,
            Frame => st.wheel(),
            _ => {}
        }
    }
}
/// The first finger is a mouse with one button.
impl Dispatch<wl_touch::WlTouch, ()> for St {
    fn event(st: &mut St, _: &wl_touch::WlTouch, e: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        use wl_touch::Event::*;
        match e {
            Down { serial, surface, id, x, y, .. } if st.touch.is_none() => {
                let Some(n) = st.find(&surface) else { return };
                st.touch = Some(id);
                st.pointer.pressed = serial;
                st.moved(n, x, y);
                st.button(Button::Left, true);
            }
            Motion { id, x, y, .. } if st.touch == Some(id) => {
                if let Some(n) = st.pointer.pane {
                    st.moved(n, x, y);
                }
            }
            Up { id, .. } if st.touch == Some(id) => {
                st.touch = None;
                st.button(Button::Left, false);
                CAPTURED.set(false);
                st.left();
            }
            Cancel => {
                st.touch = None;
                st.left();
            }
            _ => {}
        }
    }
}
impl Dispatch<wl_keyboard::WlKeyboard, ()> for St {
    fn event(st: &mut St, _: &wl_keyboard::WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        use wl_keyboard::{Event::*, KeyState, KeymapFormat};
        match e {
            Keymap { format: WEnum::Value(KeymapFormat::XkbV1), fd, size } => {
                st.keyboard.state = keymap(fd, size);
                st.keyboard.letters.clear();
            }
            Enter { surface, .. } => {
                let Some(n) = st.find(&surface) else { return };
                st.hope = None;
                st.keyboard.pane = Some(n);
                desk::set_ours(touched(n));
                push(Ev::Active(touched(n), true));
            }
            Leave { .. } => {
                st.keyboard.repeat = None;
                let Some(n) = st.keyboard.pane.take() else { return };
                desk::set_ours(0);
                if let Some(p) = st.panes.get_mut(n).and_then(|p| p.as_mut()) {
                    p.let_go();
                }
                push(Ev::Active(touched(n), false));
            }
            Key { key, state: WEnum::Value(KeyState::Pressed), .. } => {
                let repeats = st.keyboard.state.as_ref().is_some_and(|s| s.get_keymap().key_repeats(xkb::Keycode::new(key + 8)));
                if repeats && st.keyboard.rate.0 > 0 {
                    st.keyboard.repeat = Some(Repeat { code: key, at: Instant::now() + Duration::from_millis(st.keyboard.rate.1 as u64) });
                }
                st.key(key);
            }
            Key { key, .. } => {
                if st.keyboard.repeat.as_ref().is_some_and(|r| r.code == key) {
                    st.keyboard.repeat = None;
                }
            }
            Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(s) = &mut st.keyboard.state {
                    s.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                    keys::alt(s.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE));
                }
            }
            RepeatInfo { rate, delay } => st.keyboard.rate = (rate, delay),
            _ => {}
        }
    }
}
impl Dispatch<input_method::ZwpTextInputV3, ()> for St {
    fn event(st: &mut St, _: &input_method::ZwpTextInputV3, e: input_method::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        use input_method::Event::*;
        let t = &mut st.typing;
        match e {
            Enter { .. } => {
                t.entered = true;
                // Somebody may have begun to write before.
                if t.at != (0, 0, 0, 0) && !t.on {
                    t.tell(true);
                }
            }
            Leave { .. } => {
                (t.entered, t.on, t.at) = (false, false, (0, 0, 0, 0));
                if std::mem::take(&mut t.composing) {
                    push(Ev::Ime(Ime::End));
                }
            }
            PreeditString { text, cursor_begin, .. } => {
                let s = text.unwrap_or_default();
                let at = s.char_indices().filter(|c| (c.0 as i32) < cursor_begin).count();
                t.preedit = Some((s, at));
            }
            CommitString { text } => t.commit = text,
            Done { .. } => {
                if let Some(s) = t.commit.take().filter(|s| !s.is_empty()) {
                    push(Ev::Ime(Ime::Commit(s)));
                }
                match t.preedit.take().filter(|p| !p.0.is_empty()) {
                    Some((s, at)) => {
                        t.composing = true;
                        push(Ev::Ime(Ime::Preedit(s, at)));
                    }
                    None => {
                        if std::mem::take(&mut t.composing) {
                            push(Ev::Ime(Ime::End));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

// Dragging things here, and from here.

struct Kinds(Mutex<Vec<String>>);
impl Dispatch<wl_data_device::WlDataDevice, ()> for St {
    fn event(st: &mut St, _: &wl_data_device::WlDataDevice, e: wl_data_device::Event, _: &(), conn: &Connection, _: &QueueHandle<St>) {
        use wl_data_device::Event::*;
        match e {
            Enter { serial, surface, x, y, id: Some(o) } => {
                let Some(n) = st.find(&surface) else { return };
                let kinds = o.data::<Kinds>().map(|k| k.0.lock().unwrap().clone()).unwrap_or_default();
                let kind = if super::take::OURS.load(SeqCst) { None } else { St::wanted(&kinds) };
                o.accept(serial, kind.clone());
                use wl_data_device_manager::DndAction;
                let copy = if kind.is_some() { DndAction::Copy } else { DndAction::None };
                o.set_actions(copy, copy);
                let at = st.point(n, x, y);
                desk::set_pointer(Some(at));
                if kind.is_some() {
                    push(Ev::Drag(touched(n), Some(at)));
                }
                st.over = Some((o, n, kind, at));
            }
            Motion { x, y, .. } => {
                let Some(n) = st.over.as_ref().map(|o| o.1) else { return };
                let at = st.point(n, x, y);
                desk::set_pointer(Some(at));
                if let Some(o) = &mut st.over {
                    o.3 = at;
                    if o.2.is_some() {
                        push(Ev::Drag(touched(n), Some(at)));
                    }
                }
            }
            Leave => {
                desk::set_pointer(None);
                if let Some((o, n, kind, _)) = st.over.take() {
                    if kind.is_some() {
                        push(Ev::Drag(touched(n), None));
                    }
                    o.destroy();
                }
            }
            Drop => {
                let Some((o, n, Some(kind), _)) = st.over.take() else { return };
                let mut ends = [0; 2];
                if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
                    return push(Ev::Drag(touched(n), None));
                }
                let (from, to) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
                o.receive(kind.clone(), to.as_fd());
                let conn = conn.clone();
                let _ = conn.flush();
                std::mem::drop(to);
                // The other program may take its time.
                thread("drop", move || {
                    let b = desk::read_all(from, 16 << 20).unwrap_or_default();
                    o.finish();
                    o.destroy();
                    let _ = conn.flush();
                    let t = String::from_utf8_lossy(&b).trim_end_matches('\0').to_string();
                    let files: Vec<String> = if kind == "text/uri-list" { t.lines().filter_map(smooth_platform::util::uri_path).collect() } else { vec![] };
                    let text = (files.is_empty() && !t.trim().is_empty()).then(|| t.trim_end().to_string());
                    later(Ev::Drop(touched(n), files, text));
                });
            }
            // The clipboard has a connection of its own.
            Selection { id: Some(o) } => o.destroy(),
            _ => {}
        }
    }
    event_created_child!(St, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Kinds(Mutex::new(vec![]))),
    ]);
}
impl Dispatch<wl_data_offer::WlDataOffer, Kinds> for St {
    fn event(_: &mut St, _: &wl_data_offer::WlDataOffer, e: wl_data_offer::Event, k: &Kinds, _: &Connection, _: &QueueHandle<St>) {
        if let wl_data_offer::Event::Offer { mime_type } = e {
            k.0.lock().unwrap().push(mime_type);
        }
    }
}
type Done = Box<dyn Fn(bool) + Send + Sync>;
struct Gives {
    data: Vec<(&'static str, Arc<Vec<u8>>)>,
    done: Done,
}
/// Drag these contents out of our window, with a picture hanging on the pointer. `done` is told whether somebody
/// took them.
pub fn drag(data: Vec<(&'static str, Arc<Vec<u8>>)>, look: &Bitmap, done: Done) -> bool {
    with(|w| {
        let st = &mut w.st;
        let n = st.pointer.pane?;
        let p = st.panes.get(n)?.as_ref()?;
        let (f, k) = (p.face.as_ref()?, p.m.scale);
        let (m, d, c) = (st.g.drags.as_ref()?, st.device.as_ref()?, st.g.compositor.as_ref()?);
        let kinds: Vec<&str> = data.iter().map(|d| d.0).collect();
        let s = m.create_data_source(&w.qh, Gives { data, done });
        kinds.iter().for_each(|k| s.offer(k.to_string()));
        s.set_actions(wl_data_device_manager::DndAction::Copy);
        let (pw, ph) = (look.w as i32, look.h as i32);
        let icon = c.create_surface(&w.qh, (usize::MAX, 0));
        d.start_drag(Some(&s), &f.surface, Some(&icon), st.pointer.pressed);
        // Shown at its real size, and held by its lower part, so that the place it goes to can be seen.
        let u = |v: i32| ((v as f32 / k).round() as i32).max(1);
        if let Some(b) = st.g.shm.as_ref().and_then(|s| buffer(s, pw, ph, &w.qh, (usize::MAX, 0))) {
            unsafe { std::slice::from_raw_parts_mut(b.px, b.len) }.iter_mut().zip(look.pixels()).for_each(|(a, b)| *a = b);
            if let Some(v) = &st.g.view {
                v.get_viewport(&icon, &w.qh, ()).set_destination(u(pw), u(ph));
            }
            if icon.version() >= 5 {
                icon.attach(Some(&b.buf), 0, 0);
                icon.offset(-u(pw) / 2, -(u(ph) as f32 * 0.86) as i32);
            } else {
                icon.attach(Some(&b.buf), -u(pw) / 2, -(u(ph) as f32 * 0.86) as i32);
            }
            icon.damage_buffer(0, 0, pw, ph);
            icon.commit();
            // The compositor needs the memory until the drag is over.
            std::mem::forget(b);
        }
        st.own = Some(icon);
        w.conn.flush().ok()
    })
    .flatten()
    .is_some()
}
impl Dispatch<wl_data_source::WlDataSource, Gives> for St {
    fn event(st: &mut St, s: &wl_data_source::WlDataSource, e: wl_data_source::Event, g: &Gives, _: &Connection, _: &QueueHandle<St>) {
        use wl_data_source::Event::*;
        let over = match e {
            Send { mime_type, fd } => {
                if let Some(b) = g.data.iter().find(|d| d.0 == mime_type).map(|d| d.1.clone()) {
                    thread("drag", move || drop(std::fs::File::from(fd).write_all(&b)));
                }
                return;
            }
            DndFinished => true,
            Cancelled => false,
            _ => return,
        };
        (g.done)(over);
        s.destroy();
        if let Some(i) = st.own.take() {
            i.destroy();
        }
    }
}
delegate_noop!(St: ignore wl_shm::WlShm);
delegate_noop!(St: ignore blurs::OrgKdeKwinBlurManager);
delegate_noop!(St: ignore blur::OrgKdeKwinBlur);
delegate_noop!(St: wl_compositor::WlCompositor);
delegate_noop!(St: wl_shm_pool::WlShmPool);
delegate_noop!(St: wl_region::WlRegion);
delegate_noop!(St: layers::ZwlrLayerShellV1);
delegate_noop!(St: wp_viewporter::WpViewporter);
delegate_noop!(St: wp_viewport::WpViewport);
delegate_noop!(St: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(St: shapes::WpCursorShapeManagerV1);
delegate_noop!(St: shape::WpCursorShapeDeviceV1);
delegate_noop!(St: inputs::ZwpTextInputManagerV3);
impl Dispatch<wl_surface::WlSurface, (usize, u32)> for St {
    fn event(_: &mut St, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(usize, u32), _: &Connection, _: &QueueHandle<St>) {}
}

// Other copies of the program. Those with different data are different programs.

/// A file of this copy, for as long as somebody is signed in.
pub(crate) fn runtime(end: &str) -> std::path::PathBuf {
    let id = data_dir().to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(data_dir);
    dir.join(format!("smooth-{id:016x}.{end}"))
}
/// Answer to copies started later.
fn answer() {
    let path = runtime("sock");
    // Only one copy gets this far, so whatever is there was left behind.
    let _ = std::fs::remove_file(&path);
    let Ok(l) = UnixListener::bind(&path) else { return };
    thread("calls", move || {
        for mut s in l.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
            let mut b = [0u8];
            if s.read_exact(&mut b).is_ok() {
                let _ = s.write_all(&std::process::id().to_le_bytes());
                match b[0] {
                    1 => later(Ev::Call(Call::Show)),
                    2 => later(Ev::Call(Call::Quit)),
                    _ => {}
                }
            }
        }
    });
}
fn say(b: u8) -> Option<u32> {
    let mut s = UnixStream::connect(runtime("sock")).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    s.write_all(&[b]).ok()?;
    let mut pid = [0; 4];
    s.read_exact(&mut pid).ok()?;
    Some(u32::from_le_bytes(pid))
}
/// Send a request to the instance that is already running.
pub fn call(c: Call) -> Option<u32> {
    say(c as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_rounded_box_in_rows() {
        let v = rows(rect(10.0, 10.0, 40.0, 20.0), 10.0);
        let area: i32 = v.iter().map(|r| r.2 * r.3).sum();
        // Less than the box, more than its middle.
        assert!((600..800).contains(&area), "{area}");
        assert!(v.iter().all(|r| r.0 >= 10 && r.1 >= 10 && r.0 + r.2 <= 50 && r.1 + r.3 <= 30));
        assert_eq!(rows(rect(0.0, 0.0, 5.0, 2.0), 0.0), [(0, 0, 5, 2)]);
    }
    #[test]
    fn what_is_stale_stays_a_short_list() {
        let mut v = vec![];
        join(&mut v, &[IRect::new(0, 0, 10, 10), IRect::new(2, 2, 5, 5)]);
        assert_eq!(v.len(), 1);
        join(&mut v, &[IRect::new(0, 0, 20, 20)]);
        assert_eq!(v, [IRect::new(0, 0, 20, 20)]);
        let many: Vec<_> = (0..40).map(|i| IRect::new(i * 30, 100, i * 30 + 10, 110)).collect();
        join(&mut v, &many);
        assert_eq!(v, [IRect::new(0, 0, 39 * 30 + 10, 110)]);
    }
    #[test]
    fn keys_have_the_numbers_of_windows() {
        assert_eq!(named(b'v' as u32), Some(VK_V.0));
        assert_eq!(named(0xffc1), Some(VK_F4.0));
        assert_eq!(named(0x6cb), None);
        // On a Cyrillic keyboard the key of V is still that of V.
        assert_eq!((by_place(47), by_place(30), by_place(2), by_place(200)), (VK_V.0, VK_A.0, VK_1.0, 0));
    }
}
