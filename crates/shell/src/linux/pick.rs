//! Picking a file, and picking a colour from the screen. The desktop has a dialog for both.
use crate::jobs::{Link, Msg};
use smooth_core::color::Color;
use smooth_core::i18n::tr;
use smooth_platform::bus::{self, Dict, Peer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use zbus::zvariant::{OwnedObjectPath, Value};

/// Ask the portal for something and wait until the user has answered.
fn portal<B: serde::Serialize + zbus::zvariant::DynamicType>(iface: &str, method: &str, body: &B) -> Option<Dict> {
    // The answer goes to whoever asked, so listening and asking need the same connection.
    let c = bus::new(false)?;
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("org.freedesktop.portal.Request").ok()?.member("Response").ok()?.build();
    let mut said = zbus::blocking::MessageIterator::for_match_rule(rule, &c, Some(8)).ok()?;
    let m = c.call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", Some(iface), method, body).ok()?;
    let at: OwnedObjectPath = m.body().deserialize().ok()?;
    let answer = said.find_map(|m| m.ok().filter(|m| m.header().path().is_some_and(|p| p.as_str() == at.as_str())))?;
    let (code, d): (u32, Dict) = answer.body().deserialize().ok()?;
    (code == 0).then_some(d)
}

/// Blocks, so call it on its own thread.
pub fn file() -> Option<String> {
    let kinds: Vec<(u32, String)> = ["png", "svg", "ico", "jpg", "jpeg", "webp", "bmp"].iter().map(|e| (0, format!("*.{e}"))).collect();
    let how = HashMap::from([("filters", Value::from(vec![(tr("Picture"), kinds)]))]);
    let d = portal("org.freedesktop.portal.FileChooser", "OpenFile", &("", tr("Picture"), how))?;
    bus::strings(d.get("uris")?).first().and_then(|u| smooth_platform::util::uri_path(u))
}

fn chosen() -> Option<Color> {
    // KWin has a picker of its own, which needs no permission.
    if let Some(p) = Peer::session("org.kde.KWin", "/ColorPicker", "org.kde.kwin.ColorPicker") {
        match p.ask("pick", &()) {
            Ok(m) => return m.body().deserialize::<(u32,)>().ok().map(|c| smooth_core::color::rgb(c.0 & 0xff_ffff)),
            Err(zbus::Error::MethodError(n, ..)) if n.contains("Cancelled") => return None,
            Err(_) => {}
        }
    }
    let how: HashMap<&str, Value> = HashMap::new();
    let d = portal("org.freedesktop.portal.Screenshot", "PickColor", &("", how))?;
    let v = d.get("color")?;
    let Value::Structure(s) = &**v else { return None };
    let c: Vec<u32> = s.fields().iter().filter_map(bus::number).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u32).collect();
    let [r, g, b] = c[..] else { return None };
    Some(smooth_core::color::rgb(r << 16 | g << 8 | b))
}
/// Let the user point at a colour. Until they have, the desktop shows what is under the pointer.
pub fn colour(link: &Link) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, SeqCst) {
        return;
    }
    let link = link.clone();
    smooth_platform::util::thread("colour", move || {
        let c = chosen();
        let (x, y) = smooth_platform::util::cursor();
        BUSY.store(false, SeqCst);
        link.send(Msg::Picked(c.map(|c| (c, x, y, true))));
    });
}
