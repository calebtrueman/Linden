//! Wi-Fi, wired networks and Bluetooth, through NetworkManager and BlueZ.
use crate::bus::{self, flag, num, text, Dict, Peer};
use crate::Post;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Wifi {
    pub ssid: String,
    /// 0–100.
    pub signal: u32,
    pub secure: bool,
    pub known: bool,
    pub connected: bool,
    /// Where NetworkManager keeps what it knows about it.
    pub profile: String,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bluetooth {
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Net {
    pub online: bool,
    /// Name of the connection; the network's name on Wi-Fi.
    pub name: String,
    pub wireless: bool,
    /// 0–4.
    pub bars: u8,
    /// `None`: this computer has no such radio.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub networks: Vec<Wifi>,
    pub scanning: bool,
    /// Never on Linux: nobody keeps the list of networks from us.
    pub blocked: bool,
    /// The network that could not be joined last time.
    pub failed: Option<String>,
    pub devices: Vec<Bluetooth>,
}
#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    /// Look around for Wi-Fi networks.
    Scan,
    Scanned(Instant),
    /// List paired Bluetooth devices.
    Devices,
    WifiPower(bool),
    BluetoothPower(bool),
    Connect(String, Option<String>),
    /// See whether joining this network has worked; so many looks are left, and whether to forget on failure.
    Check(String, u8, bool),
    Disconnect,
}

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
fn manager() -> Option<Peer> {
    let c = bus::system()?;
    bus::there(c, NM).then(|| Peer::system(NM, ROOT, NM))?
}
fn path(d: &Dict, k: &str) -> Option<String> {
    Some(text(d, k)).filter(|p| p.len() > 1)
}
/// The adapter for Wi-Fi: the one in use, if there are several.
fn adapter(m: &Peer) -> Option<Peer> {
    let all: Vec<OwnedObjectPath> = m.get("GetDevices", &())?;
    let mut v: Vec<(bool, Peer)> = all
        .iter()
        .map(|p| m.at(p.as_str(), "org.freedesktop.NetworkManager.Device"))
        .map(|p| (p.all(), p))
        .filter(|(d, _)| num(d, "DeviceType") == Some(2.0))
        .map(|(d, p)| (num(&d, "State") == Some(100.0), p))
        .collect();
    v.sort_by_key(|x| !x.0);
    v.into_iter().next().map(|x| x.1)
}
fn status(n: &mut Net, m: &Peer) {
    let d = m.all();
    (n.name, n.wireless, n.bars) = (String::new(), false, 0);
    // 4 is "full". Without a way to check, being connected has to do.
    n.online = match num(&d, "Connectivity").unwrap_or(0.0) as u32 {
        0 => num(&d, "State").unwrap_or(0.0) >= 60.0,
        c => c == 4,
    };
    n.wifi = adapter(m).map(|_| flag(&d, "WirelessEnabled"));
    let Some(p) = path(&d, "PrimaryConnection") else { return };
    let c = m.at(&p, "org.freedesktop.NetworkManager.Connection.Active").all();
    n.name = text(&c, "Id");
    n.bars = 4;
    // A tunnel is named, but what it runs on says how good it is.
    if text(&c, "Type") == "802-11-wireless" {
        n.wireless = true;
        if let Some(ap) = path(&c, "SpecificObject") {
            let a = m.at(&ap, "org.freedesktop.NetworkManager.AccessPoint").all();
            let s = num(&a, "Strength").unwrap_or(0.0);
            n.bars = bars(s as u32);
            n.name = ssid(&a).unwrap_or(std::mem::take(&mut n.name));
        }
    }
}
fn bars(strength: u32) -> u8 {
    match strength {
        0..=4 => 0,
        5..=29 => 1,
        30..=54 => 2,
        55..=79 => 3,
        _ => 4,
    }
}
fn bytes(v: &Value) -> Option<Vec<u8>> {
    match v {
        Value::Array(a) => a.iter().map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect(),
        Value::Value(v) => bytes(v),
        _ => None,
    }
}
fn ssid(d: &Dict) -> Option<String> {
    d.get("Ssid").and_then(|v| bytes(v)).filter(|b| !b.is_empty()).map(|b| String::from_utf8_lossy(&b).into_owned())
}
type Settings = HashMap<String, HashMap<String, OwnedValue>>;
/// Known networks and where each is kept.
fn known(m: &Peer) -> HashMap<String, String> {
    let s = m.at("/org/freedesktop/NetworkManager/Settings", "org.freedesktop.NetworkManager.Settings");
    let all: Vec<OwnedObjectPath> = s.get("ListConnections", &()).unwrap_or_default();
    let name = |p: &OwnedObjectPath| {
        let c: Settings = m.at(p.as_str(), "org.freedesktop.NetworkManager.Settings.Connection").get("GetSettings", &())?;
        let b = bytes(c.get("802-11-wireless")?.get("ssid")?)?;
        Some((String::from_utf8_lossy(&b).into_owned(), p.as_str().to_string()))
    };
    all.iter().filter_map(name).collect()
}
struct Air {
    wifi: Wifi,
    ap: String,
    /// Only WPA3.
    sae: bool,
}
fn around(m: &Peer, a: &Peer) -> Vec<Air> {
    let w = a.at(&a.path, "org.freedesktop.NetworkManager.Device.Wireless");
    let now = w.prop("ActiveAccessPoint").and_then(|v| bus::string(&v)).unwrap_or_default();
    let all: Vec<OwnedObjectPath> = w.get("GetAllAccessPoints", &()).unwrap_or_default();
    let known = known(m);
    let mut out: Vec<Air> = vec![];
    for p in all {
        let d = m.at(p.as_str(), "org.freedesktop.NetworkManager.AccessPoint").all();
        let Some(ssid) = ssid(&d) else { continue };
        let n = |k: &str| num(&d, k).unwrap_or(0.0) as u32;
        let (wpa, rsn) = (n("WpaFlags"), n("RsnFlags"));
        // 0x100: a shared password as before; 0x400: that of WPA3.
        let air = Air {
            wifi: Wifi {
                signal: n("Strength"),
                secure: n("Flags") & 1 != 0 || wpa | rsn != 0,
                known: known.contains_key(&ssid),
                connected: p.as_str() == now,
                profile: known.get(&ssid).cloned().unwrap_or_default(),
                ssid,
            },
            ap: p.as_str().into(),
            sae: rsn & 0x400 != 0 && (wpa | rsn) & 0x100 == 0,
        };
        match out.iter_mut().find(|o| o.wifi.ssid == air.wifi.ssid) {
            Some(o) => {
                o.wifi.connected |= air.wifi.connected;
                o.wifi.secure |= air.wifi.secure;
                if air.wifi.signal > o.wifi.signal {
                    (o.wifi.signal, o.ap, o.sae) = (air.wifi.signal, air.ap, air.sae);
                }
            }
            None => out.push(air),
        }
    }
    out.sort_by_key(|a| (!a.wifi.connected, !a.wifi.known, std::cmp::Reverse(a.wifi.signal)));
    out
}
/// `Some(forget_on_fail)` when an attempt was started.
fn connect(m: &Peer, name: &str, password: Option<&str>) -> Option<bool> {
    let a = adapter(m)?;
    let air = around(m, &a).into_iter().find(|x| x.wifi.ssid == name)?;
    let (dev, ap) = (ObjectPath::try_from(a.path.as_str()).ok()?, ObjectPath::try_from(air.ap.as_str()).ok()?);
    if air.wifi.known && password.is_none() {
        let c = ObjectPath::try_from(air.wifi.profile.as_str()).ok()?;
        return m.ask("ActivateConnection", &(c, dev, ap)).ok().map(|_| false);
    }
    if air.wifi.secure && password.is_none() {
        return None;
    }
    // A new password means that the old one is wrong.
    if air.wifi.known {
        forget(m, name);
    }
    let mut s: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
    s.insert("connection", HashMap::from([("id", Value::from(name)), ("type", Value::from("802-11-wireless"))]));
    s.insert("802-11-wireless", HashMap::from([("ssid", Value::from(name.as_bytes().to_vec()))]));
    if let Some(p) = password {
        s.insert("802-11-wireless-security", HashMap::from([("key-mgmt", Value::from(if air.sae { "sae" } else { "wpa-psk" })), ("psk", Value::from(p))]));
    }
    m.ask("AddAndActivateConnection", &(s, dev, ap)).ok().map(|_| true)
}
fn forget(m: &Peer, name: &str) {
    if let Some(p) = known(m).get(name) {
        let _ = m.at(p, "org.freedesktop.NetworkManager.Settings.Connection").ask("Delete", &());
    }
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, Dict>>;
fn bluez() -> Objects {
    let ask = || {
        let c = bus::system()?;
        if !bus::there(c, "org.bluez") {
            return None;
        }
        Peer::system("org.bluez", "/", "org.freedesktop.DBus.ObjectManager")?.get("GetManagedObjects", &())
    };
    ask().unwrap_or_default()
}
const ADAPTER: &str = "org.bluez.Adapter1";
fn bluetooth(n: &mut Net, devices: bool) {
    let all = bluez();
    let mut on = None;
    for a in all.values().filter_map(|o| o.get(ADAPTER)) {
        on = Some(on.unwrap_or(false) || flag(a, "Powered"));
    }
    n.bluetooth = on;
    if !devices {
        return;
    }
    n.devices = all
        .values()
        .filter_map(|o| {
            let d = o.get("org.bluez.Device1").filter(|d| flag(d, "Paired"))?;
            Some(Bluetooth { name: text(d, "Alias"), connected: flag(d, "Connected"), battery: o.get("org.bluez.Battery1").and_then(|b| num(b, "Percentage")).map(|p| p as u8) })
        })
        .collect();
    n.devices.sort_by(|a, b| (!a.connected, &a.name).cmp(&(!b.connected, &b.name)));
}

/// Connect a paired device, or let it go.
pub(crate) fn link(name: &str, on: bool) {
    for (p, o) in bluez() {
        if o.get("org.bluez.Device1").is_some_and(|d| flag(d, "Paired") && text(d, "Alias") == name) {
            if let Some(d) = Peer::system("org.bluez", p.as_str(), "org.bluez.Device1") {
                let _ = d.ask(if on { "Connect" } else { "Disconnect" }, &());
            }
        }
    }
}

pub fn start(post: Post<Net>) -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    let changed = |rule: &str| {
        let tx = Mutex::new(tx.clone());
        bus::on(true, rule, move |_| tx.lock().unwrap().send(Cmd::Refresh).is_ok());
    };
    changed("type='signal',sender='org.freedesktop.NetworkManager',interface='org.freedesktop.DBus.Properties',path='/org/freedesktop/NetworkManager'");
    changed("type='signal',sender='org.bluez',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged'");
    changed("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.NetworkManager'");
    let me = Mutex::new(tx.clone());
    crate::util::thread("net", move || {
        let later = |c: Cmd, ms: u64| {
            let tx = me.lock().unwrap().clone();
            crate::util::thread("net wait", move || {
                std::thread::sleep(Duration::from_millis(ms));
                let _ = tx.send(c);
            });
        };
        let mut n = Net::default();
        let mut last = None;
        // Somebody has looked at the list of networks or devices, so it is kept up to date.
        let (mut lists, mut devices) = (false, false);
        let mut next = Cmd::Refresh;
        loop {
            let m = manager();
            match (&next, &m) {
                (Cmd::Scan, Some(m)) => {
                    lists = true;
                    if let Some(a) = adapter(m) {
                        let none: HashMap<&str, Value> = HashMap::new();
                        // Refused when it has just looked, which is as good.
                        n.scanning = a.at(&a.path, "org.freedesktop.NetworkManager.Device.Wireless").ask("RequestScan", &(none,)).is_ok();
                        if n.scanning {
                            later(Cmd::Scanned(Instant::now()), 3500);
                        }
                    }
                }
                (Cmd::Scanned(_), _) => n.scanning = false,
                (Cmd::Devices, _) => devices = true,
                (Cmd::WifiPower(on), Some(m)) => {
                    m.set("WirelessEnabled", Value::from(*on));
                    later(Cmd::Refresh, 1500);
                }
                (Cmd::BluetoothPower(on), _) => {
                    for (p, _) in bluez().iter().filter(|(_, o)| o.contains_key(ADAPTER)) {
                        if let Some(a) = Peer::system("org.bluez", p.as_str(), ADAPTER) {
                            a.set("Powered", Value::from(*on));
                        }
                    }
                }
                (Cmd::Connect(name, password), Some(m)) => {
                    n.failed = None;
                    match connect(m, name, password.as_deref()) {
                        Some(forget) => later(Cmd::Check(name.clone(), 30, forget), 700),
                        None => n.failed = Some(name.clone()),
                    }
                }
                (Cmd::Check(name, left, new), Some(m)) => {
                    let state = adapter(m).and_then(|a| a.prop("State")).and_then(|v| bus::number(&v)).unwrap_or(0.0) as u32;
                    let here = state == 100 && adapter(m).is_some_and(|a| around(m, &a).iter().any(|x| x.wifi.connected && x.wifi.ssid == *name));
                    // 120 is "failed", 60 waits for a password nobody else will give.
                    if !here && (*left == 0 || matches!(state, 120 | 60 | 30)) {
                        n.failed = Some(name.clone());
                        if *new {
                            forget(m, name);
                        }
                    } else if !here {
                        later(Cmd::Check(name.clone(), left - 1, *new), 700);
                    }
                }
                (Cmd::Disconnect, Some(m)) => {
                    if let Some(a) = adapter(m) {
                        let _ = a.ask("Disconnect", &());
                    }
                }
                _ => {}
            }
            match &m {
                Some(m) => {
                    status(&mut n, m);
                    if lists {
                        n.networks = adapter(m).map(|a| around(m, &a).into_iter().map(|a| a.wifi).collect()).unwrap_or_default();
                    }
                }
                // Something else looks after the network. All that can be said is whether there is one.
                None => {
                    n.online = std::fs::read_to_string("/proc/net/route").is_ok_and(|t| t.lines().any(|l| l.split_whitespace().nth(1) == Some("00000000")));
                    (n.wifi, n.wireless, n.bars) = (None, false, 4);
                }
            }
            bluetooth(&mut n, devices);
            if last.as_ref() != Some(&n) {
                last = Some(n.clone());
                post(n.clone());
            }
            next = match rx.recv() {
                Ok(Cmd::Refresh) => {
                    // Changes come in bursts.
                    std::thread::sleep(Duration::from_millis(150));
                    let mut c = Cmd::Refresh;
                    while let Ok(x) = rx.try_recv() {
                        c = x;
                        if !matches!(c, Cmd::Refresh) {
                            break;
                        }
                    }
                    c
                }
                Ok(c) => c,
                Err(_) => break,
            };
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strength_in_bars() {
        assert_eq!([0, 10, 40, 60, 100].map(bars), [0, 1, 2, 3, 4]);
    }
    #[test]
    fn names_are_bytes() {
        let v = Value::from("Café".as_bytes().to_vec());
        assert_eq!(bytes(&v).unwrap(), "Café".as_bytes());
        assert_eq!(bytes(&Value::from("x")), None);
    }
}
