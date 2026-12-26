//! Battery, power profiles and the brightness of screens.
use crate::bus::{self, flag, num, text, Peer};
use crate::{desk, Post};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use zbus::zvariant::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub saver: bool,
    pub minutes: Option<u32>,
}
/// The profile that saves power is on.
static SAVING: AtomicBool = AtomicBool::new(false);

pub fn battery() -> Option<Battery> {
    let d = Peer::system("org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice", "org.freedesktop.UPower.Device")?.all();
    // Kind 2 is a battery; a computer without one still has the entry.
    if !flag(&d, "IsPresent") || num(&d, "Type") != Some(2.0) {
        return None;
    }
    let state = num(&d, "State").unwrap_or(0.0) as u32;
    let left = num(&d, "TimeToEmpty").filter(|s| *s > 0.0).map(|s| (s / 60.0) as u32);
    let plugged = !matches!(state, 2 | 3 | 6);
    Some(Battery {
        percent: num(&d, "Percentage").unwrap_or(0.0).round().clamp(0.0, 100.0) as u8,
        charging: state == 1,
        plugged,
        saver: SAVING.load(Relaxed) && !plugged,
        minutes: left.filter(|_| !plugged),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}
fn profiles() -> Option<Peer> {
    // It has moved to another name, and answers to both only in some versions.
    let c = bus::system()?;
    let new = Peer::system("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles", "org.freedesktop.UPower.PowerProfiles")?;
    if bus::there(c, &new.name) {
        return Some(new);
    }
    Peer::system("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles")
}
/// The profile that is on. `None` when this computer has none.
pub fn mode() -> Option<Mode> {
    let p = profiles()?.prop("ActiveProfile").and_then(|v| bus::string(&v))?;
    let m = match p.as_str() {
        "power-saver" => Mode::Efficiency,
        "performance" => Mode::Performance,
        _ => Mode::Balanced,
    };
    SAVING.store(m == Mode::Efficiency, Relaxed);
    Some(m)
}
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub id: u128,
    pub name: String,
    pub active: bool,
}
/// Only Windows has these.
pub fn plans() -> Vec<Plan> {
    vec![]
}
#[derive(Clone, Copy, Debug)]
pub enum Pick {
    Refresh,
    Mode(Mode),
    Plan(u128),
}
/// Sets and tells the profile away from the interface.
pub fn schemes(post: Post<(Option<Mode>, Vec<Plan>)>) -> Sender<Pick> {
    let (tx, rx) = channel();
    crate::util::thread("power", move || {
        for p in rx {
            if let Pick::Mode(m) = p {
                let name = match m {
                    Mode::Efficiency => "power-saver",
                    Mode::Balanced => "balanced",
                    Mode::Performance => "performance",
                };
                if let Some(p) = profiles() {
                    p.set("ActiveProfile", Value::from(name));
                }
            }
            post((mode(), plans()));
        }
    });
    tx
}

/// One screen whose brightness can be changed, 0–1.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub monitor: isize,
    pub level: f32,
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Refresh,
    Set(isize, f32),
}

struct Lamp {
    monitor: isize,
    peer: Peer,
    now: i32,
    max: i32,
    /// The way of older versions of Plasma, which know one screen only.
    old: bool,
}
/// Plasma does not say which lamp is on which screen, but which of them is built in.
fn pair(inside: &[bool], screens: &[(isize, bool)]) -> Vec<isize> {
    let mut left: Vec<(isize, bool)> = screens.to_vec();
    inside
        .iter()
        .map(|i| {
            let at = left.iter().position(|s| s.1 == *i).or(if left.is_empty() { None } else { Some(0) });
            at.map_or(0, |n| left.remove(n).0)
        })
        .collect()
}
fn lamps() -> Vec<Lamp> {
    let screens: Vec<(isize, bool)> = desk::monitors().iter().map(|m| (m.id, ["eDP", "LVDS", "DSI"].iter().any(|p| m.name.starts_with(p)))).collect();
    if let Some(all) = Peer::session("org.kde.ScreenBrightness", "/org/kde/ScreenBrightness", "org.kde.ScreenBrightness") {
        let names = all.prop("DisplaysDBusNames").map(|v| bus::strings(&v)).unwrap_or_default();
        if !names.is_empty() {
            let v: Vec<_> = names
                .iter()
                .map(|n| all.at(&format!("/org/kde/ScreenBrightness/{n}"), "org.kde.ScreenBrightness.Display"))
                .map(|p| (p.all(), p))
                .filter(|(d, _)| !text(d, "Label").is_empty() || num(d, "MaxBrightness").is_some())
                .collect();
            let inside: Vec<bool> = v.iter().map(|(d, _)| flag(d, "IsInternal")).collect();
            let on = pair(&inside, &screens);
            return v
                .into_iter()
                .zip(on)
                .filter(|(_, m)| *m != 0)
                .map(|((d, peer), monitor)| Lamp { monitor, peer, now: num(&d, "Brightness").unwrap_or(0.0) as i32, max: num(&d, "MaxBrightness").unwrap_or(0.0) as i32, old: false })
                .filter(|l| l.max > 0)
                .collect();
        }
    }
    let Some(peer) = Peer::session("org.kde.Solid.PowerManagement", "/org/kde/Solid/PowerManagement/Actions/BrightnessControl", "org.kde.Solid.PowerManagement.Actions.BrightnessControl") else {
        return vec![];
    };
    let (Some(now), Some(max)) = (peer.get::<_, i32>("brightness", &()), peer.get::<_, i32>("brightnessMax", &())) else { return vec![] };
    let Some(monitor) = screens.iter().find(|s| s.1).or(screens.first()).map(|s| s.0) else { return vec![] };
    if max > 0 {
        vec![Lamp { monitor, peer, now, max, old: true }]
    } else {
        vec![]
    }
}
pub fn brightness(post: Post<Vec<Screen>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("brightness", move || {
        let mut all: Vec<Lamp> = vec![];
        while let Ok(mut c) = rx.recv() {
            // A dragged slider sends many values; only the latest matters.
            while let Ok(n) = rx.try_recv() {
                match (&c, &n) {
                    (Cmd::Set(..), Cmd::Refresh) => {}
                    _ => c = n,
                }
            }
            match c {
                Cmd::Set(m, v) => {
                    if let Some(l) = all.iter_mut().find(|l| l.monitor == m) {
                        // Never quite dark: nobody could find the slider again.
                        l.now = ((v.clamp(0.0, 1.0) * l.max as f32).round() as i32).max(l.max / 100).max(1);
                        // Without the picture Plasma shows for it.
                        let _ = if l.old { l.peer.ask("setBrightnessSilent", &(l.now,)) } else { l.peer.ask("SetBrightness", &(l.now, 1u32)) };
                    }
                }
                Cmd::Refresh => all = lamps(),
            }
            post(all.iter().map(|l| Screen { monitor: l.monitor, level: l.now as f32 / l.max as f32 }).collect());
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lamps_go_to_the_right_kind_of_screen() {
        assert_eq!(pair(&[false, true], &[(7, true), (8, false)]), [8, 7]);
        assert_eq!(pair(&[true], &[(8, false)]), [8]);
        assert_eq!(pair(&[false, false], &[(8, false)]), [8, 0]);
    }
}
