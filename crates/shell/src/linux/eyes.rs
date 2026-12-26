//! Pictures of windows, taken again and again while they are on show. KWin gives them only to programs whose
//! entry in the menu asks for that.
use smooth_compose::Bitmap;
use smooth_platform::image::Pixels;
use smooth_platform::{bus::Peer, desk, util::thread};
use std::collections::HashMap;
use std::os::fd::{FromRawFd, OwnedFd};
use std::rc::Rc;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use zbus::zvariant::{Fd, Value};

/// The windows somebody looks at.
static WANTED: Mutex<Vec<isize>> = Mutex::new(vec![]);
static MORE: Condvar = Condvar::new();
static SEEN: Mutex<Vec<(isize, Pixels)>> = Mutex::new(vec![]);
/// The longer side. Nowhere are they shown larger.
const BIG: u32 = 640;
const PAUSE: Duration = Duration::from_millis(400);

/// Say which windows are on show, and get the pictures that were taken since the last time.
pub fn seen(wanted: Vec<isize>) -> Vec<(isize, Rc<Bitmap>)> {
    thread_local!(static LAST: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(vec![]) });
    LAST.with_borrow_mut(|last| {
        if *last != wanted {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| thread("window pictures", watch));
            last.clone_from(&wanted);
            *WANTED.lock().unwrap() = wanted;
            MORE.notify_one();
        }
        if last.is_empty() {
            return vec![];
        }
        SEEN.lock().unwrap().drain(..).map(|(id, p)| (id, Bitmap::new(p.w, p.h, p.bgra))).collect()
    })
}
fn watch() {
    loop {
        let list = {
            let w = MORE.wait_while(WANTED.lock().unwrap(), |w| w.is_empty()).unwrap();
            w.clone()
        };
        let since = Instant::now();
        for id in &list {
            if let Some(p) = take(*id) {
                SEEN.lock().unwrap().push((*id, p));
                crate::win::wake(0);
            }
        }
        // Someone else may be wanted in the meantime.
        let left = PAUSE.saturating_sub(since.elapsed()).max(Duration::from_millis(100));
        let _ = MORE.wait_timeout_while(WANTED.lock().unwrap(), left, |w| *w == list);
    }
}
fn take(id: isize) -> Option<Pixels> {
    let w = desk::window(id).filter(|w| w.state & desk::MINIMIZED == 0)?;
    let kwin = Peer::session("org.kde.KWin", "/org/kde/KWin/ScreenShot2", "org.kde.KWin.ScreenShot2")?;
    let mut ends = [0; 2];
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    let (from, to) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    let how: HashMap<&str, Value> = HashMap::from([("include-decoration", Value::from(true)), ("include-shadow", Value::from(false))]);
    let m = kwin.ask("CaptureWindow", &(w.uuid.as_str(), how, Fd::from(&to))).ok()?;
    drop(to);
    let d: smooth_platform::bus::Dict = m.body().deserialize().ok()?;
    let n = |k: &str| smooth_platform::bus::num(&d, k).map(|n| n as u32);
    let (w, h, stride) = (n("width")?, n("height")?, n("stride")? as usize);
    let b = desk::read_all(from, 256 << 20)?;
    if w == 0 || h == 0 || stride < w as usize * 4 || b.len() < stride * h as usize {
        return None;
    }
    let mut bgra: Vec<u8> = b.chunks_exact(stride).take(h as usize).flat_map(|r| &r[..w as usize * 4]).copied().collect();
    // The numbers Qt gives to the ways a picture is stored.
    let kind = n("format");
    if matches!(kind, Some(16..=18)) {
        bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
    }
    // Some have no transparency, and nothing sensible in its place.
    if matches!(kind, Some(4 | 16)) {
        bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
    }
    let p = Pixels { w, h, bgra };
    let k = BIG as f32 / w.max(h) as f32;
    Some(if k < 1.0 { p.shrink(((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1)) } else { p })
}
