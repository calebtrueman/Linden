//! The desktop as KWin tells about it: screens, windows, whether anybody is there. One connection of its
//! own, read by one thread, that sleeps while nothing happens.
//!
//! Smooth counts in pixels everywhere. Wayland places screens in units that are the same on all of them,
//! so here each screen gets a place in one big area of pixels, far enough apart that none overlap.
use crate::bus::Peer;
use crate::wins::Change;
use crate::Post;
use smooth_core::{rect, Rect};
use std::collections::HashMap;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use wayland_client::protocol::{wl_buffer, wl_compositor, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1 as idled, ext_idle_notifier_v1 as idler};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1 as tokens, xdg_activation_v1 as activation};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1 as xdg_outputs, zxdg_output_v1 as xdg_output};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input as fake;
use wayland_protocols_plasma::keystate::client::org_kde_kwin_keystate as keystate;
use wayland_protocols_plasma::output_order::v1::client::kde_output_order_v1 as output_order;
use wayland_protocols_plasma::plasma_virtual_desktop::client::{org_kde_plasma_virtual_desktop as desktop, org_kde_plasma_virtual_desktop_management as desktops};
use wayland_protocols_plasma::plasma_window_management::client::{org_kde_plasma_stacking_order as stacking, org_kde_plasma_window as window, org_kde_plasma_window_management as windows_of};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1 as layers, zwlr_layer_surface_v1 as layer};

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub id: isize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    pub primary: bool,
}

struct Output {
    global: u32,
    out: wl_output::WlOutput,
    name: String,
    /// In the units of Wayland.
    place: (i32, i32, i32, i32),
    mode: (i32, i32),
    turned: bool,
}
impl Output {
    fn scale(&self) -> f32 {
        let w = if self.turned { self.mode.1 } else { self.mode.0 };
        if self.place.2 > 0 && w > 0 {
            w as f32 / self.place.2 as f32
        } else {
            1.0
        }
    }
}

/// A window as KWin describes it.
#[derive(Clone, Debug, Default)]
pub struct Window {
    pub id: isize,
    pub uuid: String,
    pub title: String,
    pub app_id: String,
    pub class: String,
    pub icon: String,
    pub pid: u32,
    pub state: u32,
    pub place: (i32, i32, i32, i32),
    pub parent: isize,
    pub desktops: Vec<String>,
    /// All of the above has arrived.
    pub ready: bool,
    pub(crate) proxy: Option<window::OrgKdePlasmaWindow>,
}
pub const ACTIVE: u32 = 0x1;
pub const MINIMIZED: u32 = 0x2;
pub const MAXIMIZED: u32 = 0x4;
pub const FULLSCREEN: u32 = 0x8;
pub const ATTENTION: u32 = 0x80;
pub const SKIP_TASKBAR: u32 = 0x1000;

/// A virtual desktop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space {
    pub id: String,
    pub name: String,
    /// It is the one on the screen.
    pub here: bool,
    /// There are windows on it.
    pub used: bool,
}
enum Awaited {
    Go,
    /// These windows go there, the user stays.
    Take(Vec<isize>),
}
/// Where windows can be sent.
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    Space(String),
    /// One that has yet to be made.
    New,
    Everywhere,
}

#[derive(Default)]
pub struct World {
    outputs: Vec<Output>,
    first: String,
    order_coming: Vec<String>,
    windows: HashMap<isize, Window>,
    /// Bottom to top.
    order: Vec<String>,
    order_next: Vec<String>,
    desktop: Vec<String>,
    spaces: Vec<Space>,
    handles: HashMap<String, desktop::OrgKdePlasmaVirtualDesktop>,
    /// What to do with the desktop that was asked for, once it is there.
    awaited: Option<Awaited>,
    front: isize,
    last_id: isize,
    showing_desktop: bool,
    /// Since when nobody has touched anything.
    idle: Option<Instant>,
    mods: HashMap<u32, bool>,
    mods_at: Option<Instant>,
}

#[derive(Default)]
struct St {
    seat: Option<wl_seat::WlSeat>,
    idler: Option<idler::ExtIdleNotifierV1>,
    idling: bool,
    xdg: Option<xdg_outputs::ZxdgOutputManagerV1>,
    ready: bool,
}
/// What is asked of the compositor from other threads.
#[derive(Default)]
struct Tools {
    desktops: Option<desktops::OrgKdePlasmaVirtualDesktopManagement>,
    windows: Option<windows_of::OrgKdePlasmaWindowManagement>,
    activation: Option<activation::XdgActivationV1>,
    fake: Option<fake::OrgKdeKwinFakeInput>,
    keystate: Option<keystate::OrgKdeKwinKeystate>,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layers: Option<layers::ZwlrLayerShellV1>,
}
pub struct Desk {
    conn: Connection,
    qh: QueueHandle<St>,
    world: &'static Mutex<World>,
}

static WORLD: OnceLock<Mutex<World>> = OnceLock::new();
static TOOLS: OnceLock<Mutex<Tools>> = OnceLock::new();
fn world() -> MutexGuard<'static, World> {
    WORLD.get_or_init(Default::default).lock().unwrap()
}
fn tools() -> MutexGuard<'static, Tools> {
    TOOLS.get_or_init(Default::default).lock().unwrap()
}

/// Which of our own windows has the keyboard; the shell says so.
static OURS: AtomicIsize = AtomicIsize::new(0);
/// Where the pointer is, as long as it is over something of ours.
static POINTER: Mutex<Option<(i32, i32)>> = Mutex::new(None);
static CHANGES: Mutex<Vec<Post<Change>>> = Mutex::new(vec![]);
static SCREENS: Mutex<Option<Post<()>>> = Mutex::new(None);
static FLASHES: Mutex<Option<Post<isize>>> = Mutex::new(None);

pub fn set_ours(h: isize) {
    OURS.store(h, SeqCst);
}
pub fn ours() -> isize {
    OURS.load(SeqCst)
}
pub fn set_pointer(p: Option<(i32, i32)>) {
    *POINTER.lock().unwrap() = p;
}
pub fn on_change(p: Post<Change>) {
    desk();
    CHANGES.lock().unwrap().push(p);
}
/// Called when a screen comes, goes or changes.
pub fn on_screens(p: Post<()>) {
    *SCREENS.lock().unwrap() = Some(p);
}
/// Called when a window wants attention.
pub fn on_flash(p: Post<isize>) {
    *FLASHES.lock().unwrap() = Some(p);
}
fn tell(c: Change) {
    for p in CHANGES.lock().unwrap().iter() {
        p(c);
    }
}

pub fn desk() -> Option<&'static Desk> {
    static D: OnceLock<Option<Desk>> = OnceLock::new();
    D.get_or_init(|| {
        let conn = Connection::connect_to_env().ok()?;
        let mut q = conn.new_event_queue::<St>();
        let qh = q.handle();
        conn.display().get_registry(&qh, ());
        let mut st = St::default();
        // First what there is, then what it says, then what follows from that.
        for _ in 0..4 {
            q.roundtrip(&mut st).ok()?;
        }
        st.ready = true;
        crate::util::thread("desktop", move || while q.blocking_dispatch(&mut st).is_ok() {});
        Some(Desk { conn, qh, world: WORLD.get_or_init(Default::default) })
    })
    .as_ref()
}
impl Desk {
    fn flush(&self) {
        let _ = self.conn.flush();
    }
    fn lock(&self) -> MutexGuard<'static, World> {
        self.world.lock().unwrap()
    }
}

// Screens.

fn id_of(name: &str) -> isize {
    let h = name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    (h >> 1 | 1) as isize
}
impl World {
    fn monitors(&self) -> Vec<Monitor> {
        let known = |o: &&Output| !o.name.is_empty() && o.place.2 > 0;
        let k = self.outputs.iter().filter(known).map(Output::scale).fold(1.0, f32::max);
        let first = self.outputs.iter().filter(known).find(|o| o.name == self.first).or_else(|| self.outputs.iter().find(known)).map(|o| o.name.clone()).unwrap_or_default();
        self.outputs
            .iter()
            .filter(known)
            .map(|o| {
                let (s, (x, y, w, h)) = (o.scale(), o.place);
                let px = |v: i32, k: f32| (v as f32 * k).round() as i32;
                Monitor { id: id_of(&o.name), name: o.name.clone(), x: px(x, k), y: px(y, k), w: px(w, s), h: px(h, s), scale: s, primary: o.name == first }
            })
            .collect()
    }
    /// From the units of Wayland to pixels, for the screen the middle is on.
    fn pixels(&self, (x, y, w, h): (i32, i32, i32, i32)) -> Option<(isize, Rect)> {
        let (cx, cy) = (x + w / 2, y + h / 2);
        let far = |o: &Output| {
            let (l, t, w, h) = o.place;
            let d = |v: i32, a: i32, n: i32| (a - v).max(v - (a + n - 1)).max(0) as i64;
            d(cx, l, w).pow(2) + d(cy, t, h).pow(2)
        };
        let o = self.outputs.iter().filter(|o| o.place.2 > 0).min_by_key(|o| far(o))?;
        let m = self.monitors().into_iter().find(|m| m.name == o.name)?;
        let k = m.scale;
        Some((m.id, rect(m.x as f32 + (x - o.place.0) as f32 * k, m.y as f32 + (y - o.place.1) as f32 * k, w as f32 * k, h as f32 * k)))
    }
}
pub fn monitors() -> Vec<Monitor> {
    desk().map(|d| d.lock().monitors()).unwrap_or_default()
}
pub fn monitor_at(x: i32, y: i32) -> isize {
    let far = |m: &Monitor| {
        let d = |v: i32, a: i32, n: i32| (a - v).max(v - (a + n - 1)).max(0) as i64;
        d(x, m.x, m.w).pow(2) + d(y, m.y, m.h).pow(2)
    };
    monitors().iter().min_by_key(|m| far(m)).map_or(0, |m| m.id)
}
/// The pointer, as far as it is known: over other windows nobody is told where it is. Then it is somewhere
/// on the screen that KWin takes for the one in use.
pub fn cursor() -> (i32, i32) {
    if let Some(p) = *POINTER.lock().unwrap() {
        return p;
    }
    static SEEN: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap();
    if seen.as_ref().is_none_or(|s| s.0.elapsed() > Duration::from_millis(150)) {
        let name = Peer::session("org.kde.KWin", "/KWin", "org.kde.KWin").and_then(|p| p.get("activeOutputName", &())).unwrap_or_default();
        *seen = Some((Instant::now(), name));
    }
    let name = seen.as_ref().map(|s| s.1.clone()).unwrap_or_default();
    let all = monitors();
    all.iter().find(|m| m.name == name).or(all.iter().find(|m| m.primary)).map_or((0, 0), |m| (m.x + m.w / 2, m.y + m.h / 2))
}
/// Seconds since the last key press or mouse move, counted from the first minute on.
pub fn idle_seconds() -> u32 {
    desk().and_then(|d| d.lock().idle).map_or(0, |t| t.elapsed().as_secs() as u32 + IDLE / 1000)
}
const IDLE: u32 = 60_000;

// Windows.

/// Bottom to top; those of other desktops left out.
pub fn windows() -> Vec<Window> {
    let Some(d) = desk() else { return vec![] };
    let w = d.lock();
    let here = |x: &&Window| x.ready && (x.desktops.is_empty() || w.desktop.is_empty() || x.desktops.iter().any(|d| w.desktop.contains(d)));
    let mut v: Vec<Window> = w.windows.values().filter(here).cloned().collect();
    v.sort_by_key(|x| (w.order.iter().position(|u| *u == x.uuid).unwrap_or(usize::MAX), x.id));
    v
}
pub fn window(id: isize) -> Option<Window> {
    desk()?.lock().windows.get(&id).cloned()
}
pub fn front() -> isize {
    desk().map_or(0, |d| d.lock().front)
}
/// Say already now who will be in front, as others ask before the compositor has answered.
pub(crate) fn expect(id: isize) {
    if let Some(d) = desk() {
        d.lock().front = id;
    }
}
/// The screen a window is on, and its place there in pixels.
pub fn place(id: isize) -> Option<(isize, Rect)> {
    let w = desk()?.lock();
    let p = w.windows.get(&id)?.place;
    if p.2 <= 0 {
        return None;
    }
    w.pixels(p)
}
/// From pixels to the units KWin counts in.
pub(crate) fn units(monitor: isize, r: Rect) -> Option<Rect> {
    let w = desk()?.lock();
    let o = w.outputs.iter().find(|o| id_of(&o.name) == monitor)?;
    let m = w.monitors().into_iter().find(|m| m.id == monitor)?;
    let k = m.scale;
    Some(rect(o.place.0 as f32 + (r.x - m.x as f32) / k, o.place.1 as f32 + (r.y - m.y as f32) / k, r.w / k, r.h / k))
}
pub fn set_state(id: isize, which: u32, to: u32) {
    if let (Some(d), Some(w)) = (desk(), window(id)) {
        if let Some(p) = w.proxy {
            p.set_state(which, to);
        }
        d.flush();
    }
}
pub fn close(id: isize) {
    if let (Some(d), Some(p)) = (desk(), window(id).and_then(|w| w.proxy)) {
        p.close();
        d.flush();
    }
}
pub fn send_to(id: isize, monitor: isize) -> bool {
    let Some(d) = desk() else { return false };
    let w = d.lock();
    let (Some(p), Some(o)) = (w.windows.get(&id).and_then(|w| w.proxy.clone()), w.outputs.iter().find(|o| id_of(&o.name) == monitor)) else { return false };
    if p.version() < 15 {
        return false;
    }
    p.send_to_output(&o.out);
    drop(w);
    d.flush();
    true
}
/// What a program sent along as its icon: pictures as PNG, wrapped in a format of Qt.
pub fn icon(id: isize) -> Option<Vec<u8>> {
    let (d, p) = (desk()?, window(id)?.proxy?);
    let mut ends = [0; 2];
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    let (from, to) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    p.get_icon(to.as_fd());
    d.flush();
    drop(to);
    read_all(from, 4 << 20)
}
/// Read what another program writes, but wait for it no longer than a second or two.
pub fn read_all(from: OwnedFd, limit: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let mut f = std::fs::File::from(from);
    let (mut out, mut b) = (vec![], vec![0u8; 65536]);
    loop {
        let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut p, 1, 2000) } <= 0 {
            return None;
        }
        match f.read(&mut b) {
            Ok(0) => return Some(out),
            Ok(n) => out.extend_from_slice(&b[..n]),
            Err(_) => return None,
        }
        if out.len() > limit {
            return None;
        }
    }
}

// Virtual desktops.

/// All of them, in their order.
pub fn spaces() -> Vec<Space> {
    let Some(d) = desk() else { return vec![] };
    let w = d.lock();
    let used = |id: &String| w.windows.values().any(|x| x.ready && x.state & SKIP_TASKBAR == 0 && x.desktops.contains(id));
    w.spaces.iter().map(|s| Space { here: w.desktop.contains(&s.id), used: used(&s.id), ..s.clone() }).collect()
}
/// Show this one.
pub fn go_to(id: &str) {
    let Some(d) = desk() else { return };
    if let Some(one) = d.lock().handles.get(id) {
        one.request_activate();
    }
    d.flush();
}
/// Add one at the end and go there.
pub fn add_space() {
    ask_for_space(Awaited::Go);
}
fn ask_for_space(then: Awaited) {
    let (Some(d), Some(m)) = (desk(), tools().desktops.clone()) else { return };
    let n = {
        let mut w = d.lock();
        w.awaited = Some(then);
        w.spaces.len()
    };
    m.request_create_virtual_desktop(String::new(), n as u32);
    d.flush();
}
/// Its windows move to the one next to it.
pub fn remove_space(id: &str) {
    if let (Some(d), Some(m)) = (desk(), tools().desktops.clone()) {
        m.request_remove_virtual_desktop(id.into());
        d.flush();
    }
}
/// Take windows to another desktop, away from where they are.
pub fn send(windows: &[isize], to: &To) {
    match to {
        To::New => ask_for_space(Awaited::Take(windows.to_vec())),
        To::Space(id) => take(windows, Some(id)),
        To::Everywhere => take(windows, None),
    }
}
/// `None`: a window that is on no desktop in particular is on all of them.
fn take(windows: &[isize], to: Option<&str>) {
    let Some(d) = desk() else { return };
    for w in windows.iter().filter_map(|h| window(*h)) {
        let Some(p) = w.proxy.filter(|p| p.version() >= 8) else { continue };
        if let Some(id) = to.filter(|id| !w.desktops.iter().any(|d| d == id)) {
            p.request_enter_virtual_desktop(id.into());
        }
        for old in w.desktops.iter().filter(|d| Some(d.as_str()) != to) {
            p.request_leave_virtual_desktop(old.clone());
        }
    }
    d.flush();
}
/// Every window somebody may be working in, on whatever desktop.
pub fn all_windows() -> Vec<Window> {
    let Some(d) = desk() else { return vec![] };
    let mut v: Vec<Window> = d.lock().windows.values().filter(|w| w.ready && w.state & SKIP_TASKBAR == 0 && !w.title.is_empty()).cloned().collect();
    v.sort_by_key(|w| w.id);
    v
}

/// Hide all windows, or bring them back.
pub fn toggle_desktop() -> bool {
    let Some(d) = desk() else { return false };
    let on = !d.lock().showing_desktop;
    let Some(m) = tools().windows.clone() else { return false };
    m.show_desktop(on as u32);
    d.flush();
    true
}

// Things done for the user.

struct Wanted(Mutex<Option<Sender<String>>>);
/// A ticket that lets the next program come to the front.
pub fn token() -> Option<String> {
    let d = desk()?;
    let (tx, rx) = channel();
    let t = tools().activation.as_ref()?.get_activation_token(&d.qh, Wanted(Mutex::new(Some(tx))));
    t.set_app_id(crate::APP_ID.into());
    t.commit();
    d.flush();
    let s = rx.recv_timeout(Duration::from_millis(400)).ok();
    t.destroy();
    d.flush();
    s.filter(|s| !s.is_empty())
}
/// Press and release keys, by the numbers of the kernel.
pub fn press(keys: &[(u32, bool)]) -> bool {
    let Some(d) = desk() else { return false };
    let Some(f) = tools().fake.clone() else { return false };
    if f.version() < 4 {
        return false;
    }
    for (k, down) in keys {
        f.keyboard_key(*k, *down as u32);
    }
    d.flush();
    true
}
/// Is Alt, Ctrl, Shift or the Windows key held down? `None`: nobody says.
pub fn modifiers_held() -> Option<bool> {
    let d = desk()?;
    let k = tools().keystate.clone().filter(|k| k.version() >= 5)?;
    let asked = Instant::now();
    k.fetchStates();
    d.flush();
    while asked.elapsed() < Duration::from_millis(100) {
        std::thread::sleep(Duration::from_millis(2));
        let w = d.lock();
        if w.mods_at.is_some_and(|t| t > asked) {
            return Some(w.mods.values().any(|v| *v));
        }
    }
    None
}

// A strip along an edge that windows keep clear of.

pub struct Strip {
    surface: wl_surface::WlSurface,
    layer: layer::ZwlrLayerSurfaceV1,
}
impl Strip {
    pub fn new(monitor: isize, top: bool, height: i32) -> Option<Strip> {
        let d = desk()?;
        let t = tools();
        let (c, l, shm) = (t.compositor.clone()?, t.layers.clone()?, t.shm.clone()?);
        drop(t);
        let out = d.lock().outputs.iter().find(|o| id_of(&o.name) == monitor)?.out.clone();
        let surface = c.create_surface(&d.qh, ());
        let none = c.create_region(&d.qh, ());
        surface.set_input_region(Some(&none));
        none.destroy();
        let layer = l.get_layer_surface(&surface, Some(&out), layers::Layer::Overlay, "smooth-strip".into(), &d.qh, (surface.clone(), shm));
        layer.set_anchor(if top { layer::Anchor::Top } else { layer::Anchor::Bottom } | layer::Anchor::Left | layer::Anchor::Right);
        layer.set_size(0, 1);
        layer.set_exclusive_zone(height);
        surface.commit();
        d.flush();
        Some(Strip { surface, layer })
    }
}
impl Drop for Strip {
    fn drop(&mut self) {
        self.layer.destroy();
        self.surface.destroy();
        if let Some(d) = desk() {
            d.flush();
        }
    }
}
/// Have KWin arrange everything along the edges anew: it does whenever something comes or goes there.
pub fn rearrange() {
    for m in monitors() {
        if let Some(s) = Strip::new(m.id, true, 0) {
            std::thread::sleep(Duration::from_millis(60));
            drop(s);
        }
    }
    if let Some(d) = desk() {
        let _ = d.conn.roundtrip();
    }
}
/// One pixel nobody sees.
fn nothing(shm: &wl_shm::WlShm, qh: &QueueHandle<St>) -> Option<wl_buffer::WlBuffer> {
    let fd = unsafe {
        let fd = libc::memfd_create(c"smooth".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 || libc::ftruncate(fd, 4) != 0 {
            return None;
        }
        OwnedFd::from_raw_fd(fd)
    };
    let pool = shm.create_pool(fd.as_fd(), 4, qh, ());
    let b = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, qh, ());
    pool.destroy();
    Some(b)
}

// What arrives.

impl Dispatch<wl_registry::WlRegistry, ()> for St {
    fn event(st: &mut St, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<St>) {
        match e {
            wl_registry::Event::Global { name, interface, version } => {
                let v = |max: u32| version.min(max);
                macro_rules! tool {
                    ($field:ident, $max:literal) => {
                        tools().$field = Some(r.bind(name, v($max), qh, ()))
                    };
                }
                match interface.as_str() {
                    "wl_output" => {
                        let out: wl_output::WlOutput = r.bind(name, v(4), qh, name);
                        if let Some(x) = &st.xdg {
                            x.get_xdg_output(&out, qh, name);
                        }
                        world().outputs.push(Output { global: name, out, name: String::new(), place: Default::default(), mode: Default::default(), turned: false });
                    }
                    "zxdg_output_manager_v1" => {
                        let x: xdg_outputs::ZxdgOutputManagerV1 = r.bind(name, v(3), qh, ());
                        for o in &world().outputs {
                            x.get_xdg_output(&o.out, qh, o.global);
                        }
                        st.xdg = Some(x);
                    }
                    "wl_seat" if st.seat.is_none() => st.seat = Some(r.bind(name, v(2), qh, ())),
                    "ext_idle_notifier_v1" => st.idler = Some(r.bind(name, v(2), qh, ())),
                    "kde_output_order_v1" => {
                        r.bind::<output_order::KdeOutputOrderV1, _, _>(name, 1, qh, ());
                    }
                    "org_kde_plasma_virtual_desktop_management" => {
                        tools().desktops = Some(r.bind(name, v(2), qh, ()));
                    }
                    "org_kde_plasma_window_management" => {
                        let w: windows_of::OrgKdePlasmaWindowManagement = r.bind(name, v(18), qh, ());
                        // Older ones tell the order without being asked.
                        if w.version() >= 17 {
                            w.get_stacking_order(qh, ());
                        }
                        tools().windows = Some(w);
                    }
                    "xdg_activation_v1" => tool!(activation, 1),
                    "org_kde_kwin_fake_input" => {
                        let f: fake::OrgKdeKwinFakeInput = r.bind(name, v(4), qh, ());
                        f.authenticate("Smooth".into(), "Pasting what was chosen from the clipboard".into());
                        tools().fake = Some(f);
                    }
                    "org_kde_kwin_keystate" => tool!(keystate, 5),
                    "wl_compositor" => tool!(compositor, 4),
                    "wl_shm" => tool!(shm, 1),
                    "zwlr_layer_shell_v1" => tool!(layers, 4),
                    _ => {}
                }
                if let (Some(s), Some(i), false) = (&st.seat, &st.idler, st.idling) {
                    st.idling = true;
                    // A film keeps the screen on, but nobody is touching anything.
                    if i.version() >= 2 {
                        i.get_input_idle_notification(IDLE, s, qh, ());
                    } else {
                        i.get_idle_notification(IDLE, s, qh, ());
                    }
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                let mut w = world();
                let n = w.outputs.len();
                w.outputs.retain(|o| o.global != name);
                let gone = w.outputs.len() != n;
                drop(w);
                if gone {
                    screens_changed(st);
                }
            }
            _ => {}
        }
    }
}
fn screens_changed(st: &St) {
    if st.ready {
        if let Some(p) = SCREENS.lock().unwrap().as_ref() {
            p(());
        }
    }
}
fn output(name: u32, f: impl FnOnce(&mut Output)) {
    if let Some(o) = world().outputs.iter_mut().find(|o| o.global == name) {
        f(o);
    }
}
impl Dispatch<wl_output::WlOutput, u32> for St {
    fn event(st: &mut St, _: &wl_output::WlOutput, e: wl_output::Event, name: &u32, _: &Connection, _: &QueueHandle<St>) {
        match e {
            wl_output::Event::Geometry { transform: WEnum::Value(t), .. } => {
                use wl_output::Transform as T;
                output(*name, |o| o.turned = matches!(t, T::_90 | T::_270 | T::Flipped90 | T::Flipped270));
            }
            wl_output::Event::Mode { flags: WEnum::Value(f), width, height, .. } if f.contains(wl_output::Mode::Current) => output(*name, |o| o.mode = (width, height)),
            wl_output::Event::Name { name: n } => output(*name, |o| o.name = n),
            wl_output::Event::Done => screens_changed(st),
            _ => {}
        }
    }
}
impl Dispatch<xdg_output::ZxdgOutputV1, u32> for St {
    fn event(_: &mut St, _: &xdg_output::ZxdgOutputV1, e: xdg_output::Event, name: &u32, _: &Connection, _: &QueueHandle<St>) {
        match e {
            xdg_output::Event::LogicalPosition { x, y } => output(*name, |o| (o.place.0, o.place.1) = (x, y)),
            xdg_output::Event::LogicalSize { width, height } => output(*name, |o| (o.place.2, o.place.3) = (width, height)),
            xdg_output::Event::Name { name: n } => output(*name, |o| o.name = n),
            _ => {}
        }
    }
}
impl Dispatch<output_order::KdeOutputOrderV1, ()> for St {
    fn event(st: &mut St, _: &output_order::KdeOutputOrderV1, e: output_order::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        match e {
            output_order::Event::Output { output_name } => world().order_coming.push(output_name),
            output_order::Event::Done => {
                let mut w = world();
                w.first = std::mem::take(&mut w.order_coming).into_iter().next().unwrap_or_default();
                drop(w);
                screens_changed(st);
            }
            _ => {}
        }
    }
}
impl Dispatch<idled::ExtIdleNotificationV1, ()> for St {
    fn event(_: &mut St, _: &idled::ExtIdleNotificationV1, e: idled::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        let idle = matches!(e, idled::Event::Idled);
        world().idle = idle.then(Instant::now);
        if !idle {
            // Whoever took it easy in the meantime has a look right away.
            tell(Change::List);
        }
    }
}
impl Dispatch<desktops::OrgKdePlasmaVirtualDesktopManagement, ()> for St {
    fn event(_: &mut St, m: &desktops::OrgKdePlasmaVirtualDesktopManagement, e: desktops::Event, _: &(), _: &Connection, qh: &QueueHandle<St>) {
        match e {
            desktops::Event::DesktopCreated { desktop_id, position } => {
                let one = m.get_virtual_desktop(desktop_id.clone(), qh, desktop_id.clone());
                let mut w = world();
                w.spaces.retain(|s| s.id != desktop_id);
                let at = (position as usize).min(w.spaces.len());
                w.spaces.insert(at, Space { id: desktop_id.clone(), ..Default::default() });
                w.handles.insert(desktop_id.clone(), one.clone());
                let then = w.awaited.take();
                drop(w);
                match then {
                    Some(Awaited::Go) => one.request_activate(),
                    // A thread of its own: this one has to read on meanwhile.
                    Some(Awaited::Take(v)) => crate::util::thread("take along", move || take(&v, Some(&desktop_id))),
                    None => {}
                }
                tell(Change::List);
            }
            desktops::Event::DesktopRemoved { desktop_id } => {
                let mut w = world();
                w.desktop.retain(|d| *d != desktop_id);
                w.spaces.retain(|s| s.id != desktop_id);
                w.handles.remove(&desktop_id);
                drop(w);
                tell(Change::List);
            }
            _ => {}
        }
    }
}
impl Dispatch<desktop::OrgKdePlasmaVirtualDesktop, String> for St {
    fn event(_: &mut St, _: &desktop::OrgKdePlasmaVirtualDesktop, e: desktop::Event, id: &String, _: &Connection, _: &QueueHandle<St>) {
        match e {
            desktop::Event::Name { name } => {
                if let Some(s) = world().spaces.iter_mut().find(|s| s.id == *id) {
                    s.name = name;
                }
                tell(Change::List);
            }
            desktop::Event::Activated => {
                let mut w = world();
                if !w.desktop.contains(id) {
                    w.desktop.push(id.clone());
                }
                drop(w);
                tell(Change::List);
            }
            desktop::Event::Deactivated => {
                world().desktop.retain(|d| d != id);
                tell(Change::List);
            }
            _ => {}
        }
    }
}
impl Dispatch<windows_of::OrgKdePlasmaWindowManagement, ()> for St {
    fn event(_: &mut St, m: &windows_of::OrgKdePlasmaWindowManagement, e: windows_of::Event, _: &(), _: &Connection, qh: &QueueHandle<St>) {
        use windows_of::Event::{StackingOrderUuidChanged, WindowWithUuid};
        match e {
            WindowWithUuid { uuid, .. } => {
                let mut w = world();
                w.last_id += 1;
                let id = 0x10000 + w.last_id;
                let proxy = m.get_window_by_uuid(uuid.clone(), qh, id);
                w.windows.insert(id, Window { id, uuid, proxy: Some(proxy), ..Default::default() });
            }
            StackingOrderUuidChanged { uuids } => {
                world().order = uuids.split(';').map(String::from).collect();
                tell(Change::List);
            }
            windows_of::Event::StackingOrderChanged2 => {
                m.get_stacking_order(qh, ());
            }
            windows_of::Event::ShowDesktopChanged { state } => world().showing_desktop = state != 0,
            _ => {}
        }
    }
}
impl Dispatch<stacking::OrgKdePlasmaStackingOrder, ()> for St {
    fn event(_: &mut St, _: &stacking::OrgKdePlasmaStackingOrder, e: stacking::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        match e {
            stacking::Event::Window { uuid } => world().order_next.push(uuid),
            stacking::Event::Done => {
                let mut w = world();
                w.order = std::mem::take(&mut w.order_next);
                drop(w);
                tell(Change::List);
            }
            _ => {}
        }
    }
}
impl Dispatch<window::OrgKdePlasmaWindow, isize> for St {
    fn event(_: &mut St, p: &window::OrgKdePlasmaWindow, e: window::Event, id: &isize, _: &Connection, _: &QueueHandle<St>) {
        use window::Event::*;
        let mut all = world();
        let front = all.front;
        let Some(w) = all.windows.get_mut(id) else { return };
        let mut change = w.ready.then_some(Change::List);
        match e {
            TitleChanged { title } => w.title = title,
            AppIdChanged { app_id } => w.app_id = app_id,
            ResourceNameChanged { resource_name } => w.class = resource_name,
            ThemedIconNameChanged { name } => w.icon = name,
            PidChanged { pid } => w.pid = pid,
            ParentWindow { parent } => w.parent = parent.and_then(|p| p.data::<isize>().copied()).unwrap_or(0),
            VirtualDesktopEntered { id } => w.desktops.push(id),
            VirtualDesktopLeft { is } => w.desktops.retain(|d| *d != is),
            InitialState => {
                w.ready = true;
                change = Some(Change::List);
            }
            Geometry { x, y, width, height } => {
                let new = (x, y, width as i32, height as i32);
                if w.place == new {
                    return;
                }
                w.place = new;
                change = (*id == front && crate::wins::FOLLOW.load(SeqCst)).then_some(Change::Moved).or(Some(Change::List));
            }
            StateChanged { flags } => {
                let new = flags & !w.state;
                w.state = flags;
                if new & ATTENTION != 0 {
                    if let Some(p) = FLASHES.lock().unwrap().as_ref() {
                        p(*id);
                    }
                }
                let active = flags & ACTIVE != 0;
                if active != (front == *id) {
                    all.front = if active { *id } else { 0 };
                    drop(all);
                    tell(Change::Foreground);
                    tell(Change::List);
                    return;
                }
            }
            Unmapped => {
                p.destroy();
                all.windows.remove(id);
                if front == *id {
                    all.front = 0;
                }
                change = Some(Change::List);
            }
            _ => return,
        }
        drop(all);
        if let Some(c) = change {
            tell(c);
        }
    }
}
impl Dispatch<tokens::XdgActivationTokenV1, Wanted> for St {
    fn event(_: &mut St, _: &tokens::XdgActivationTokenV1, e: tokens::Event, w: &Wanted, _: &Connection, _: &QueueHandle<St>) {
        if let tokens::Event::Done { token } = e {
            if let Some(tx) = w.0.lock().unwrap().take() {
                let _ = tx.send(token);
            }
        }
    }
}
impl Dispatch<keystate::OrgKdeKwinKeystate, ()> for St {
    fn event(_: &mut St, _: &keystate::OrgKdeKwinKeystate, e: keystate::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        if let keystate::Event::StateChanged { key, state } = e {
            // 3 to 7 are Alt, Ctrl, Shift, the Windows key and AltGr; state 3 is "pressed".
            if (3..=7).contains(&key) {
                let mut w = world();
                w.mods.insert(key, state == 3);
                w.mods_at = Some(Instant::now());
            }
        }
    }
}
impl Dispatch<layer::ZwlrLayerSurfaceV1, (wl_surface::WlSurface, wl_shm::WlShm)> for St {
    fn event(_: &mut St, l: &layer::ZwlrLayerSurfaceV1, e: layer::Event, (s, shm): &(wl_surface::WlSurface, wl_shm::WlShm), _: &Connection, qh: &QueueHandle<St>) {
        if let layer::Event::Configure { serial, .. } = e {
            l.ack_configure(serial);
            if let Some(b) = nothing(shm, qh) {
                s.attach(Some(&b), 0, 0);
            }
            s.commit();
        }
    }
}
impl Dispatch<wl_buffer::WlBuffer, ()> for St {
    fn event(_: &mut St, b: &wl_buffer::WlBuffer, e: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<St>) {
        if let wl_buffer::Event::Release = e {
            b.destroy();
        }
    }
}
delegate_noop!(St: ignore wl_seat::WlSeat);
delegate_noop!(St: ignore wl_shm::WlShm);
delegate_noop!(St: ignore wl_surface::WlSurface);
delegate_noop!(St: wl_shm_pool::WlShmPool);
delegate_noop!(St: wl_compositor::WlCompositor);
delegate_noop!(St: wayland_client::protocol::wl_region::WlRegion);
delegate_noop!(St: layers::ZwlrLayerShellV1);
delegate_noop!(St: idler::ExtIdleNotifierV1);
delegate_noop!(St: xdg_outputs::ZxdgOutputManagerV1);
delegate_noop!(St: activation::XdgActivationV1);
delegate_noop!(St: ignore fake::OrgKdeKwinFakeInput);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screens_keep_their_names_as_numbers() {
        assert_eq!(id_of("DP-1"), id_of("DP-1"));
        assert_ne!(id_of("DP-1"), id_of("DP-2"));
        assert!(id_of("DP-1") > 0);
    }
}
