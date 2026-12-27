//! Volume, outputs, per-app volume, and the live levels behind the music animation. PipeWire answers to
//! PulseAudio's name, so this works with both.
use crate::dance::{bands, Dance, N, SILENCE};
use crate::{entries, Error, Post, Result};
use libpulse_binding as pulse;
use pulse::callbacks::ListResult;
use pulse::context::introspect::{SinkInfo, SinkInputInfo, SourceOutputInfo};
use pulse::context::subscribe::InterestMaskSet;
use pulse::context::{Context, FlagSet, State};
use pulse::mainloop::threaded::Mainloop;
use pulse::proplist::{properties, Proplist};
use pulse::volume::{ChannelVolumes, Volume};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use crate::dance::BANDS;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub headphones: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// The app or its program, or empty for the sounds of the system.
    pub exe: String,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sound {
    pub volume: f32,
    pub muted: bool,
    /// Id of the output in use; empty when there is none.
    pub device: String,
    pub devices: Vec<Device>,
    pub sessions: Vec<Session>,
}
#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    Volume(f32),
    /// Change by hundredths.
    Step(i32),
    ToggleMute,
    Device(String),
    Session(String, f32),
    SessionMute(String, bool),
    /// Keep the per-app list fresh; only while someone is looking at it.
    Watch(bool),
}

/// A connection to the sound server. Its own thread does the work; whoever touches it here holds its lock.
struct Pulse {
    ctx: Context,
    ml: Mainloop,
}
impl Pulse {
    fn open() -> Option<Pulse> {
        let mut props = Proplist::new()?;
        let _ = props.set_str(properties::APPLICATION_NAME, smooth_core::brand::name());
        let _ = props.set_str(properties::APPLICATION_ID, crate::APP_ID);
        let mut ml = Mainloop::new()?;
        let mut ctx = Context::new_with_proplist(&ml, smooth_core::brand::name(), &props)?;
        ctx.connect(None, FlagSet::NOAUTOSPAWN, None).ok()?;
        ml.start().ok()?;
        let mut p = Pulse { ctx, ml };
        let since = Instant::now();
        loop {
            match p.with(|p| p.ctx.get_state()) {
                State::Ready => return Some(p),
                State::Failed | State::Terminated => return None,
                _ if since.elapsed() > Duration::from_secs(3) => return None,
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }
    fn with<T>(&mut self, f: impl FnOnce(&mut Pulse) -> T) -> T {
        self.ml.lock();
        let r = f(self);
        self.ml.unlock();
        r
    }
    fn alive(&mut self) -> bool {
        self.with(|p| p.ctx.get_state() == State::Ready)
    }
    /// Ask for a list and wait until it is complete.
    fn list<T: Send + 'static>(&mut self, ask: impl FnOnce(&Context, Box<dyn FnMut(Option<T>)>)) -> Vec<T> {
        let got: Arc<Mutex<(Vec<T>, bool)>> = Arc::new(Mutex::new((vec![], false)));
        let to = got.clone();
        self.with(|p| {
            ask(
                &p.ctx,
                Box::new(move |v| {
                    let mut g = to.lock().unwrap();
                    match v {
                        Some(v) => g.0.push(v),
                        None => g.1 = true,
                    }
                }),
            )
        });
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(2) {
            if got.lock().unwrap().1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let v = std::mem::take(&mut got.lock().unwrap().0);
        v
    }
    fn usual(&mut self) -> String {
        self.list(|c, mut f| {
            c.introspect().get_server_info(move |i| {
                f(i.default_sink_name.as_ref().map(|n| n.to_string()).or(Some(String::new())));
                f(None);
            });
        })
        .pop()
        .unwrap_or_default()
    }
    fn sinks(&mut self) -> Vec<Sink> {
        self.list(|c, mut f| {
            c.introspect().get_sink_info_list(move |r| match r {
                ListResult::Item(i) => f(Some(Sink::new(i))),
                _ => f(None),
            });
        })
    }
    fn inputs(&mut self) -> Vec<Input> {
        let raw: Vec<(Input, Who)> = self.list(|c, mut f| {
            c.introspect().get_sink_input_info_list(move |r| match r {
                ListResult::Item(i) => f(Some((Input::new(i), Who::new(&i.proplist)))),
                _ => f(None),
            });
        });
        // Finding out whose it is may take a while, so not while the server waits.
        raw.into_iter().map(|(i, w)| Input { app: w.app(), ..i }).collect()
    }
    /// Report whatever changes among these.
    fn listen(&mut self, what: InterestMaskSet, f: impl FnMut() + 'static) {
        let mut f = f;
        self.with(|p| {
            p.ctx.set_subscribe_callback(Some(Box::new(move |_, _, _| f())));
            p.ctx.subscribe(what, |_| {});
        });
    }
}
impl Drop for Pulse {
    fn drop(&mut self) {
        self.with(|p| p.ctx.disconnect());
        self.ml.stop();
    }
}

struct Sink {
    name: String,
    about: String,
    volume: ChannelVolumes,
    muted: bool,
    headphones: bool,
}
impl Sink {
    fn new(i: &SinkInfo) -> Sink {
        let get = |k: &str| i.proplist.get_str(k).unwrap_or_default().to_lowercase();
        let port = i.active_port.as_ref().and_then(|p| p.name.as_ref()).map(|n| n.to_lowercase()).unwrap_or_default();
        let about = i.description.as_ref().map(|d| d.to_string()).unwrap_or_default();
        let hints = [get("device.form_factor"), port, get("device.icon_name")];
        Sink {
            name: i.name.as_ref().map(|n| n.to_string()).unwrap_or_default(),
            about,
            volume: i.volume,
            muted: i.mute,
            headphones: hints.iter().any(|h| h.contains("headphone") || h.contains("headset") || h.contains("earbud")),
        }
    }
}
struct Input {
    index: u32,
    app: String,
    volume: ChannelVolumes,
    muted: bool,
    paused: bool,
    settable: bool,
}
impl Input {
    fn new(i: &SinkInputInfo) -> Input {
        Input { index: i.index, app: String::new(), volume: i.volume, muted: i.mute, paused: i.corked, settable: i.has_volume && i.volume_writable }
    }
}
/// What a stream says about where it comes from.
struct Who {
    pid: u32,
    id: String,
    binary: String,
    name: String,
    event: bool,
}
impl Who {
    fn new(p: &Proplist) -> Who {
        let get = |k: &str| p.get_str(k).unwrap_or_default();
        // Inside a sandbox a program sees another number than everybody else. PipeWire knows the real one.
        let pid = get("pipewire.sec.pid").parse().or_else(|_| get("application.process.id").parse()).unwrap_or(0);
        let id = [get("pipewire.access.portal.app_id"), get("application.id")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
        Who { pid, id, binary: get("application.process.binary"), name: get("application.name"), event: get("media.role") == "event" }
    }
    fn app(&self) -> String {
        if self.event {
            return String::new();
        }
        let exe = crate::util::process_path(self.pid).unwrap_or_default();
        // The program that gives the sound on is not where it comes from.
        let exe = if exe.ends_with("/pipewire-pulse") || exe.ends_with("/pipewire") { String::new() } else { exe };
        let own = entries::with(|v| entries::owner(v, &self.id, &self.binary, &exe).or_else(|| entries::owner(v, &self.name, "", "")));
        own.or(Some(exe).filter(|e| !e.is_empty())).unwrap_or_else(|| if self.name.is_empty() { self.binary.clone() } else { self.name.clone() })
    }
}

fn level(v: &ChannelVolumes) -> f32 {
    v.avg().0 as f32 / Volume::NORMAL.0 as f32
}
/// As loud as that, with the balance between left and right kept.
fn at(v: &ChannelVolumes, to: f32) -> ChannelVolumes {
    let want = Volume((to.clamp(0.0, 1.0) * Volume::NORMAL.0 as f32).round() as u32);
    let mut v = *v;
    if v.max().0 == 0 {
        v.set(v.len(), want);
    } else {
        let k = want.0 as f64 / v.avg().0.max(1) as f64;
        for c in v.get_mut() {
            c.0 = ((c.0 as f64 * k).round() as u32).min(Volume::NORMAL.0);
        }
    }
    v
}

/// Tracks which programs use a microphone.
pub struct Ears {
    p: Pulse,
}
impl Ears {
    /// `changed` is called on other threads and must return at once. After it, ask `recording` again.
    pub fn new(changed: impl Fn() + 'static) -> Result<Ears> {
        let mut p = Pulse::open().ok_or_else(|| Error::new("no sound server"))?;
        p.listen(InterestMaskSet::SOURCE_OUTPUT, changed);
        Ok(Ears { p })
    }
    pub fn recording(&mut self) -> Vec<String> {
        // Listening to an output is not listening to anybody.
        let outputs: Vec<u32> = self.p.list(|c, mut f| {
            c.introspect().get_source_info_list(move |r| match r {
                ListResult::Item(i) if i.monitor_of_sink.is_some() => f(Some(i.index)),
                ListResult::Item(_) => {}
                _ => f(None),
            });
        });
        let all: Vec<(u32, bool, Who)> = self.p.list(|c, mut f| {
            c.introspect().get_source_output_info_list(move |r| match r {
                ListResult::Item(i) => f(Some((i.source, metre(i) || i.corked, Who::new(&i.proplist)))),
                _ => f(None),
            });
        });
        let mut out = vec![];
        for (source, idle, who) in all {
            if idle || outputs.contains(&source) || who.pid == std::process::id() {
                continue;
            }
            let a = who.app();
            if !out.contains(&a) {
                out.push(a);
            }
        }
        out
    }
}
/// The settings of the desktop show how loud a microphone is, which keeps nothing of what is said.
fn metre(i: &SourceOutputInfo) -> bool {
    i.resample_method.as_deref() == Some("peaks") || i.proplist.get_str("application.id").is_some_and(|s| s == "org.PulseAudio.pavucontrol" || s == "org.kde.plasma-pa")
}

/// Runs until the sender is dropped.
pub fn start(post: Post<Sound>) -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    let again = Mutex::new(tx.clone());
    crate::util::thread("audio", move || {
        let mut last = Sound::default();
        let (mut watch, mut next, mut kept) = (false, Cmd::Refresh, None::<Cmd>);
        let mut p: Option<Pulse> = None;
        loop {
            if !p.as_mut().is_some_and(Pulse::alive) {
                p = Pulse::open();
                if let Some(p) = &mut p {
                    let tx = again.lock().unwrap().clone();
                    p.listen(InterestMaskSet::SINK | InterestMaskSet::SERVER | InterestMaskSet::SINK_INPUT | InterestMaskSet::CARD, move || {
                        let _ = tx.send(Cmd::Refresh);
                    });
                }
            }
            if let Cmd::Watch(w) = &next {
                watch = *w;
            }
            let now = p.as_mut().map(|p| turn(p, &next, watch)).unwrap_or_default();
            if now != last {
                last = now.clone();
                post(now);
            }
            // A server that is not there may come later.
            let wait = if p.is_none() { Duration::from_secs(5) } else { Duration::from_secs(3600) };
            next = match kept.take() {
                Some(c) => c,
                None => match rx.recv_timeout(wait) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => Cmd::Refresh,
                    Err(_) => break,
                },
            };
            // A dragged slider sends many values; only the latest matters.
            while let Ok(c) = rx.try_recv() {
                match (&next, &c) {
                    (_, Cmd::Refresh) => {}
                    (Cmd::Refresh, _) | (Cmd::Volume(_), Cmd::Volume(_)) => next = c,
                    (Cmd::Session(a, _), Cmd::Session(b, _)) if a == b => next = c,
                    (Cmd::Step(a), Cmd::Step(b)) => next = Cmd::Step(a + b),
                    _ => {
                        kept = Some(c);
                        break;
                    }
                }
            }
        }
    });
    tx
}
/// Do what is asked, and see how things are then.
fn turn(p: &mut Pulse, c: &Cmd, watch: bool) -> Sound {
    let usual = p.usual();
    let sinks = p.sinks();
    let sink = sinks.iter().find(|s| s.name == usual);
    let mut now = Sound { device: usual.clone(), devices: sinks.iter().map(|s| Device { id: s.name.clone(), name: s.about.clone(), headphones: s.headphones }).collect(), ..Default::default() };
    if let Some(s) = sink {
        (now.volume, now.muted) = (level(&s.volume).min(1.0), s.muted);
        let want = match c {
            Cmd::Volume(v) => Some(*v),
            Cmd::Step(n) => Some((level(&s.volume) * 100.0).round().min(100.0) / 100.0 + *n as f32 / 100.0),
            _ => None,
        };
        if let Some(v) = want.map(|v| v.clamp(0.0, 1.0)) {
            p.with(|p| p.ctx.introspect().set_sink_volume_by_name(&s.name, &at(&s.volume, v), None));
            now.volume = v;
        }
        // Whoever turns it up wants to hear something.
        let mute = match c {
            Cmd::ToggleMute => Some(!s.muted),
            Cmd::Step(n) if *n > 0 && s.muted => Some(false),
            _ => None,
        };
        if let Some(m) = mute {
            p.with(|p| p.ctx.introspect().set_sink_mute_by_name(&s.name, m, None));
            now.muted = m;
        }
    }
    if let Cmd::Device(id) = c {
        p.with(|p| p.ctx.set_default_sink(id, |_| {}));
        let all = p.inputs();
        p.with(|p| {
            for i in &all {
                p.ctx.introspect().move_sink_input_by_name(i.index, id, None);
            }
        });
        now.device = id.clone();
    }
    if watch || matches!(c, Cmd::Session(..) | Cmd::SessionMute(..)) {
        let mut all = p.inputs();
        for i in &mut all {
            match c {
                Cmd::Session(app, v) if *app == i.app && i.settable => {
                    i.volume = at(&i.volume, *v);
                    p.with(|p| p.ctx.introspect().set_sink_input_volume(i.index, &i.volume, None));
                }
                Cmd::SessionMute(app, m) if *app == i.app => {
                    i.muted = *m;
                    p.with(|p| p.ctx.introspect().set_sink_input_mute(i.index, *m, None));
                }
                _ => {}
            }
        }
        for i in all.iter().filter(|i| i.settable) {
            let s = Session { exe: i.app.clone(), volume: level(&i.volume).min(1.0), muted: i.muted, playing: !i.paused };
            match now.sessions.iter_mut().find(|o| o.exe == s.exe) {
                Some(o) => {
                    o.volume = o.volume.max(s.volume);
                    o.muted &= s.muted;
                    o.playing |= s.playing;
                }
                None => now.sessions.push(s),
            }
        }
        now.sessions.sort_by(|a, b| (a.exe.is_empty(), &a.exe).cmp(&(b.exe.is_empty(), &b.exe)));
    }
    now
}

static LISTENING: AtomicU32 = AtomicU32::new(0);
/// Listen to what `app` plays and report how much each band moves, about 30 times a second. `app` is the name the
/// player has in the media controls.
/// Only the levels leave this function; the sound itself is thrown away.
pub fn listen(app: String, post: Post<[f32; BANDS]>) {
    let me = LISTENING.fetch_add(1, Relaxed) + 1;
    crate::util::thread("levels", move || {
        let mut flat = true;
        while LISTENING.load(Relaxed) == me {
            // The output may change or vanish; start over with whatever is there.
            let _ = capture(me, &app, &post, &mut flat);
            if LISTENING.load(Relaxed) != me {
                break;
            }
            if !flat {
                post([0.0; BANDS]);
                flat = true;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}
pub fn stop_listening() {
    LISTENING.fetch_add(1, Relaxed);
}
fn capture(me: u32, app: &str, post: &Post<[f32; BANDS]>, flat: &mut bool) -> Option<()> {
    use pulse::stream::{FlagSet as Flags, PeekResult, State as St, Stream};
    const RATE: u32 = 48000;
    let mut p = Pulse::open()?;
    let own = p.inputs().into_iter().find(|i| i.app == app && !i.paused).map(|i| i.index);
    let spec = pulse::sample::Spec { format: pulse::sample::Format::FLOAT32NE, channels: 1, rate: RATE };
    let from = format!("{}.monitor", p.usual());
    let mut props = Proplist::new()?;
    // So that nobody takes this for somebody at the microphone.
    let _ = props.set_str("media.name", "Levels");
    let _ = props.set_str("stream.monitor", "true");
    let mut s = p.with(|p| {
        let mut s = Stream::new_with_proplist(&mut p.ctx, "Levels", &spec, None, &mut props)?;
        if let Some(i) = own {
            s.set_monitor_stream(i).ok()?;
        }
        let attr = pulse::def::BufferAttr { maxlength: u32::MAX, tlength: u32::MAX, prebuf: u32::MAX, minreq: u32::MAX, fragsize: RATE / 30 * 4 };
        s.connect_record(Some(&from), Some(&attr), Flags::ADJUST_LATENCY | Flags::DONT_MOVE).ok()?;
        Some(s)
    })?;
    let mut ring = vec![0f32; N];
    let mut at = 0;
    let mut dance = Dance::default();
    let since = Instant::now();
    let mut looked = Instant::now();
    while LISTENING.load(Relaxed) == me {
        std::thread::sleep(Duration::from_millis(33));
        let mut any = false;
        let state = p.with(|_| {
            while s.get_state() == St::Ready && s.readable_size().is_some_and(|n| n > 0) {
                match s.peek() {
                    Ok(PeekResult::Data(d)) => {
                        for v in d.as_chunks::<4>().0 {
                            let v = f32::from_ne_bytes(*v);
                            ring[at] = v;
                            at = (at + 1) % N;
                            any |= v != 0.0;
                        }
                        let _ = s.discard();
                    }
                    Ok(PeekResult::Hole(_)) => drop(s.discard()),
                    _ => break,
                }
            }
            s.get_state()
        });
        match state {
            St::Ready => {}
            St::Creating if since.elapsed() < Duration::from_secs(3) => continue,
            _ => break,
        }
        if let Some(levels) = dance.step(if any { bands(&ring, at, RATE as f32) } else { [SILENCE; BANDS] }) {
            if LISTENING.load(Relaxed) == me {
                *flat = levels == [0.0; BANDS];
                post(levels);
            }
        }
        // Nothing to hear for two seconds: is it playing somewhere else by now?
        if dance.quiet > 0 && looked.elapsed() > Duration::from_secs(2) {
            looked = Instant::now();
            let now = p.inputs().into_iter().find(|i| i.app == app && !i.paused).map(|i| i.index);
            if now != own || format!("{}.monitor", p.usual()) != from {
                break;
            }
        }
    }
    p.with(|_| {
        let _ = s.disconnect();
        drop(s);
    });
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_balance_is_kept() {
        let mut v = ChannelVolumes::default();
        v.set(2, Volume::NORMAL);
        v.get_mut()[1] = Volume(Volume::NORMAL.0 / 2);
        let w = at(&v, 0.375);
        assert!((level(&w) - 0.375).abs() < 0.001);
        assert!(w.get()[0].0.abs_diff(w.get()[1].0 * 2) < 3);
        // Up from nothing, where there is no balance to keep.
        let z = at(&at(&v, 0.0), 0.5);
        assert!((level(&z) - 0.5).abs() < 0.001);
    }
}
