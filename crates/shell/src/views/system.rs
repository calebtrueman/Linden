//! The pages of the settings that belong to the system: Plasma keeps the values, but nobody has to see its windows.
use super::quick::{mode_name, session_height, sessions};
use super::settings::List;
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::{percent, tr};
use smooth_core::rect;
use smooth_platform::power::Mode;
use smooth_platform::setup::{self, act, Cmd, Idle, Kind, Knob, Output};

/// The page of ours that says the same as one of Windows.
pub fn page(uri: &str) -> Option<Page> {
    let p = uri.strip_prefix("ms-settings:")?.split('?').next().unwrap_or("");
    Some(match p {
        "" | "display" | "display-advanced" | "nightlight" => Page::Display,
        "sound" => Page::Sound,
        "network" | "network-status" | "network-wifi" | "bluetooth" | "connecteddevices" => Page::Network,
        "mousetouchpad" | "mouse" | "devices-touchpad" => Page::Mouse,
        "typing" | "keyboard" | "easeofaccess-keyboard" => Page::Keyboard,
        "powersleep" | "batterysaver" | "power" => Page::Power,
        "defaultapps" => Page::Defaults,
        "background" | "personalization-background" => Page::Wallpaper,
        "colors" | "personalization-colors" | "personalization" => Page::Look,
        "notifications" | "quiethours" => Page::Alerts,
        "taskbar" => Page::Bar,
        _ => return None,
    })
}

/// Whether a link to the settings leads anywhere on this computer.
pub fn opens(uri: &str) -> bool {
    page(uri).is_some() || smooth_platform::util::has_page(uri)
}

pub fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Browser => tr("Browser"),
        Kind::Mail => tr("E-mail"),
        Kind::Files => tr("Files"),
        Kind::Text => tr("Texts"),
        Kind::Pictures => tr("Pictures"),
        Kind::Video => tr("Videos"),
        Kind::Music => tr("Music"),
        Kind::Pdf => "PDF",
    }
}
pub fn size_name(m: &setup::Mode) -> String {
    format!("{} × {}", m.size.0, m.size.1)
}
pub fn rate_name(m: &setup::Mode) -> String {
    format!("{:.0} Hz", m.hertz)
}

/// Where a slider stands, from 0 to 1.
pub fn dial(st: &State, d: &Dial) -> f32 {
    let s = &st.setup;
    let pointer = |id: &str| s.pointers.iter().find(|p| p.id == id);
    match d {
        Dial::Warmth => 1.0 - share(s.warmth as f32, *setup::WARMTH.start() as f32, *setup::WARMTH.end() as f32),
        Dial::Speed(id) => pointer(id).map_or(0.5, |p| share(p.speed, -1.0, 1.0)),
        Dial::Scroll(id) => pointer(id).map_or(0.5, |p| if p.scroll < 1.0 { share(p.scroll, 0.1, 1.0) / 2.0 } else { 0.5 + share(p.scroll, 1.0, 3.0) / 2.0 }),
        Dial::Delay => share(s.delay as f32, 200.0, 1000.0),
        Dial::Rate => share(s.rate, 5.0, 60.0),
    }
}
/// What putting it there means.
pub fn turned(d: &Dial, v: f32) -> Cmd {
    let to = |a: f32, b: f32| a + (b - a) * v;
    // The usual speed is easy to find again.
    let v = if matches!(d, Dial::Speed(_) | Dial::Scroll(_)) && (v - 0.5).abs() < 0.03 { 0.5 } else { v };
    match d {
        Dial::Warmth => Cmd::Warmth((to(*setup::WARMTH.end() as f32, *setup::WARMTH.start() as f32) / 100.0).round() as u32 * 100),
        Dial::Speed(id) => Cmd::Speed(id.clone(), v * 2.0 - 1.0),
        Dial::Scroll(id) => Cmd::Scroll(id.clone(), if v < 0.5 { 0.1 + 0.9 * v * 2.0 } else { 1.0 + 2.0 * (v - 0.5) * 2.0 }),
        Dial::Delay => Cmd::Delay((to(200.0, 1000.0) / 50.0).round() as u32 * 50),
        Dial::Rate => Cmd::Rate(to(5.0, 60.0).round()),
    }
}
fn share(v: f32, a: f32, b: f32) -> f32 {
    ((v - a) / (b - a)).clamp(0.0, 1.0)
}

/// Show the change at once; the system tells later whether it is true.
pub fn expect(s: &mut setup::Setup, c: &Cmd) {
    let mut pointer = |id: &str, f: &dyn Fn(&mut setup::Pointer)| s.pointers.iter_mut().filter(|p| p.id == id).for_each(f);
    match c {
        Cmd::Speed(id, v) => pointer(id, &|p| p.speed = *v),
        Cmd::Scroll(id, v) => pointer(id, &|p| p.scroll = *v),
        Cmd::Knob(id, k, on) => pointer(id, &|p| match k {
            Knob::Natural => p.natural = *on,
            Knob::Adaptive => p.adaptive = Some(*on),
            Knob::Tap => p.tap = Some(*on),
            Knob::Typing => p.typing = Some(*on),
            Knob::Left => p.left = *on,
        }),
        Cmd::Night(on) => s.night = *on,
        Cmd::NightAlways(on) => s.night_always = *on,
        Cmd::Warmth(k) => s.warmth = *k,
        Cmd::Delay(ms) => s.delay = *ms,
        Cmd::Rate(n) => s.rate = *n,
        Cmd::Idle(true, i) => s.plugged = *i,
        Cmd::Idle(false, i) => s.battery = *i,
        Cmd::Lid(a) => s.lid = Some(*a),
        Cmd::Button(a) => s.button = *a,
        Cmd::App(k, id) => s.defaults.iter_mut().filter(|d| d.kind == *k).for_each(|d| d.app.clone_from(id)),
        Cmd::Keep | Cmd::Back => s.trial = false,
        Cmd::Refresh | Cmd::Output(..) | Cmd::Try(..) | Cmd::Layouts(_) | Cmd::Bluetooth(..) => {}
    }
}

fn set(c: Cmd) -> Act {
    Act::Setup(c)
}
fn slider(l: &mut List, title: &str, sub: &str, says: &str, d: Dial) {
    let Some(q) = l.row(title, sub, 290.0) else { return };
    let v = dial(l.ui.st, &d);
    let r = rect(q.right() - 290.0 + 70.0, q.cy() - 14.0, 220.0, 28.0);
    let dim = l.ui.c.dim;
    l.ui.right(says, rect(q.right() - 290.0, q.y, 60.0, q.h), 12.5, 400, dim);
    l.ui.slider(r, v, None, title, Slide::Setup(d));
}
fn plasma(l: &mut List, title: &str, uri: &str) {
    let uri = format!("ms-settings:{uri}");
    if opens(&uri) {
        l.button(title, "", tr("Open"), Act::Url(uri));
    }
}

pub(super) fn rows(l: &mut List, p: Page) {
    match p {
        Page::Display => display(l),
        Page::Sound => sound(l),
        Page::Wallpaper => wallpaper(l),
        Page::Network => network(l),
        Page::Mouse => mouse(l),
        Page::Keyboard => keyboard(l),
        Page::Power => power(l),
        Page::Defaults => {
            l.section(tr("Opens with"));
            let all = &l.ui.st.setup.defaults;
            for d in all {
                let name = d.apps.iter().find(|a| a.0 == d.app).map_or(tr("Nothing"), |a| a.1.as_str());
                if d.apps.is_empty() {
                    l.row(kind_name(d.kind), tr("No app for this is installed"), 0.0);
                } else {
                    let widest = l.ui.p.measure(name, 13.0, 600);
                    l.select(kind_name(d.kind), "", name, widest, Menu::Opener(d.kind));
                }
            }
            plasma(l, tr("Startup apps"), "startupapps");
        }
        Page::More => {
            l.section(tr("In the settings of Plasma"));
            for (name, uri) in [
                (tr("Accounts"), "yourinfo"),
                (tr("Language and region"), "regionlanguage"),
                (tr("Date and time"), "dateandtime"),
                (tr("Printers and scanners"), "printers"),
                (tr("Accessibility"), "easeofaccess"),
                (tr("Lock screen"), "lockscreen"),
                (tr("Startup apps"), "startupapps"),
                (tr("About this PC"), "about"),
                (tr("Everything else"), "all"),
            ] {
                plasma(l, name, uri);
            }
        }
        _ => {}
    }
}

fn display(l: &mut List) {
    let st = l.ui.st;
    let s = &st.setup;
    if s.trial {
        l.choose(tr("Can you see this?"), tr("Otherwise the old picture comes back in a few seconds"), &[(tr("Keep").into(), true, set(Cmd::Keep)), (tr("Back").into(), false, set(Cmd::Back))]);
    }
    let many = s.outputs.len() > 1;
    for o in &s.outputs {
        l.section(if many { &o.name } else { tr("Screen") });
        if many {
            // One has to stay.
            if !o.on || s.outputs.iter().filter(|o| o.on).count() > 1 {
                l.switch(tr("Use this screen"), "", o.on, set(Cmd::Output(o.name.clone(), if o.on { "disable" } else { "enable" }.into())));
            }
            if o.on {
                l.switch(tr("Main screen"), "", o.first, if o.first { Act::None } else { set(Cmd::Output(o.name.clone(), "primary".into())) });
            }
        }
        if o.on {
            output(l, o);
        }
    }
    if many {
        l.button(tr("Arrange screens"), "", tr("Open"), Act::Url("ms-settings:display-arrange".into()));
    }
    l.section(tr("Night light"));
    l.switch(tr("Night light"), tr("Warmer colours, easier on the eyes"), s.night, set(Cmd::Night(!s.night)));
    if s.night {
        l.choose(tr("When"), "", &[(tr("When it is dark").into(), !s.night_always, set(Cmd::NightAlways(false))), (tr("Always").into(), s.night_always, set(Cmd::NightAlways(true)))]);
        slider(l, tr("Warmth"), "", &format!("{} K", s.warmth), Dial::Warmth);
    }
}
fn output(l: &mut List, o: &Output) {
    let st = l.ui.st;
    let lamp = smooth_platform::util::monitors().iter().find(|m| m.name == o.name).and_then(|m| st.screens.iter().find(|x| x.monitor == m.id));
    // In a picture of the page there are no screens to compare with.
    if let Some(x) = lamp.or(st.screens.first().filter(|_| st.setup.outputs.len() == 1)) {
        if let Some(q) = l.row(tr("Brightness"), "", 290.0) {
            l.ui.slider(rect(q.right() - 220.0, q.cy() - 14.0, 220.0, 28.0), x.level, Some(g::SUN), tr("Brightness"), Slide::Brightness(x.monitor));
        }
    }
    let mut scales = vec![1.0, 1.25, 1.5, 1.75, 2.0];
    if !scales.iter().any(|x: &f64| (x - o.scale).abs() < 0.01) {
        scales.push(o.scale);
        scales.sort_by(f64::total_cmp);
    }
    let items: Vec<_> = scales.iter().map(|x| (percent((x * 100.0).round().min(255.0) as u8), (x - o.scale).abs() < 0.01, set(Cmd::Output(o.name.clone(), format!("scale.{x}"))))).collect();
    l.choose(tr("Scale"), tr("How large everything is"), &items);
    if let Some(m) = o.now() {
        let widest = l.ui.p.measure("0000 × 0000", 13.0, 600);
        l.select(tr("Resolution"), "", &size_name(m), widest, Menu::Resolution(o.name.clone()));
        if o.rates().len() > 1 {
            l.select(tr("Refresh rate"), "", &rate_name(m), widest, Menu::Rate(o.name.clone()));
        }
    }
    let turns = [("0°", "normal"), ("90°", "left"), ("180°", "inverted"), ("270°", "right")];
    l.choose(tr("Rotation"), "", &turns.iter().enumerate().map(|(i, (n, k))| (n.to_string(), o.turn as usize == i, set(Cmd::Output(o.name.clone(), format!("rotation.{k}"))))).collect::<Vec<_>>());
}

fn wallpaper(l: &mut List) {
    let st = l.ui.st;
    l.button(tr("Picture"), "", tr("Choose"), Act::OwnWallpaper);
    l.a.cut_top(8.0);
    for row in st.wallpapers.chunks(3) {
        let a = l.a.cut_top(122.0);
        if l.dry {
            continue;
        }
        let c = l.ui.c;
        for (p, r) in row.iter().zip(a.columns(3, 10.0)) {
            let r = rect(r.x, r.y, r.w, r.h - 10.0);
            let on = *p == st.wall;
            if on {
                l.ui.p.fill(r, 14.0, c.accent);
            }
            let r = if on { r.inset(3.0, 3.0) } else { r };
            // Reading one takes a second, so only those are asked for that are on show or about to be.
            match l.ui.p.sees(r).then(|| st.icon(&format!("wall:{p}"))).flatten() {
                Some(b) => l.ui.p.image(&b, r, 12.0, 1.0),
                None => l.ui.p.fill(r, 12.0, c.card),
            }
            l.ui.spot(r, &smooth_platform::util::file_stem(p), 12.0, Act::Wallpaper(p.clone())).role = Role::Radio(on);
        }
    }
}
fn sound(l: &mut List) {
    let st = l.ui.st;
    l.section(tr("Volume"));
    if let Some(q) = l.row(tr("Volume"), "", 290.0) {
        l.ui.slider(rect(q.right() - 220.0, q.cy() - 14.0, 220.0, 28.0), if st.sound.muted { 0.0 } else { st.sound.volume }, Some(super::bar::volume_glyph(st)), tr("Volume"), Slide::Volume);
    }
    l.switch(tr("Mute"), "", st.sound.muted, Act::Mute);
    l.section(tr("Play through"));
    for d in &st.sound.devices {
        let on = d.id == st.sound.device;
        l.switch(&d.name, "", on, if on { Act::None } else { Act::Output(d.id.clone()) });
    }
    if st.sound.devices.is_empty() {
        l.note(tr("No output"));
    }
    l.section(tr("Apps"));
    let r = l.a.cut_top(session_height(st) + 8.0);
    if !l.dry {
        sessions(l.ui, r);
    }
    plasma(l, tr("Microphone and more"), "sound-more");
}

fn network(l: &mut List) {
    let st = l.ui.st;
    let n = &st.net;
    if let Some(on) = n.wifi {
        l.section("Wi-Fi");
        l.switch("Wi-Fi", if on && n.wireless { &n.name } else { "" }, on, Act::Wifi(!on));
        if on && n.networks.is_empty() {
            l.note(tr("Looking for networks…"));
        }
        for w in n.networks.iter().filter(|_| on).take(12) {
            let failed = n.failed.as_deref() == Some(&w.ssid);
            let sub = if w.connected {
                tr("Connected").to_string()
            } else if failed {
                tr("Could not connect").to_string()
            } else {
                percent(w.signal.min(100) as u8)
            };
            let (label, act) = if w.connected { (tr("Disconnect"), Act::Disconnect) } else { (tr("Connect"), Act::Connect(w.ssid.clone(), w.secure && !w.known)) };
            l.button(&w.ssid, &sub, label, act);
            if st.wifi_ask.as_deref() == Some(&w.ssid) {
                l.field(tr("Password"), "", Field::WifiPassword, tr("Password"));
            }
        }
    } else {
        l.section(tr("Network"));
        l.row(if n.name.is_empty() { tr("Not connected") } else { &n.name }, "", 0.0);
    }
    if let Some(on) = n.bluetooth {
        l.section("Bluetooth");
        l.switch("Bluetooth", "", on, Act::Bluetooth(!on));
        for d in n.devices.iter().filter(|_| on) {
            let mut sub = if d.connected { tr("Connected") } else { tr("Paired") }.to_string();
            if let Some(b) = d.battery {
                sub = format!("{sub} · {}", percent(b));
            }
            l.button(&d.name, &sub, if d.connected { tr("Disconnect") } else { tr("Connect") }, set(Cmd::Bluetooth(d.name.clone(), !d.connected)));
        }
        if on {
            l.button(tr("Add a device"), "", tr("Open"), Act::Url("bluedevil-wizard".into()));
        }
    }
    l.section(tr("More"));
    plasma(l, tr("VPN and wired networks"), "network-ethernet");
}

fn mouse(l: &mut List) {
    let st = l.ui.st;
    for p in &st.setup.pointers {
        let knob = |k, on: bool| set(Cmd::Knob(p.id.clone(), k, !on));
        l.section(&p.name);
        slider(l, tr("Pointer speed"), "", "", Dial::Speed(p.id.clone()));
        if let Some(on) = p.adaptive {
            l.switch(tr("Pointer acceleration"), tr("Off, the pointer always follows the hand evenly"), on, knob(Knob::Adaptive, on));
        }
        if let Some(on) = p.tap {
            l.switch(tr("Tap to click"), "", on, knob(Knob::Tap, on));
        }
        slider(l, tr("Scroll speed"), "", "", Dial::Scroll(p.id.clone()));
        l.switch(tr("Natural scrolling"), tr("The page follows your fingers"), p.natural, knob(Knob::Natural, p.natural));
        if let Some(on) = p.typing.filter(|_| p.touchpad) {
            l.switch(tr("Off while typing"), "", on, knob(Knob::Typing, on));
        }
        l.switch(tr("Swap left and right"), tr("For the left hand"), p.left, knob(Knob::Left, p.left));
    }
    if st.setup.pointers.is_empty() {
        l.note(tr("No mouse and no touchpad"));
    }
}

/// Layouts that fit what was typed.
pub fn found(st: &State) -> Vec<&'static setup::Layout> {
    let q = st.draft(Field::Layout).trim().to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let mut v: Vec<_> = setup::all_layouts().iter().filter(|x| x.name.to_lowercase().contains(&q) && !st.setup.layouts.iter().any(|h| h.id == x.id)).collect();
    // What begins with it first, and the plain ones before their variants.
    v.sort_by_key(|x| (!x.name.to_lowercase().starts_with(&q), x.id.contains('('), x.name.len()));
    v.truncate(6);
    v
}
fn keyboard(l: &mut List) {
    let st = l.ui.st;
    let s = &st.setup;
    let ids: Vec<String> = s.layouts.iter().map(|x| x.id.clone()).collect();
    l.section(tr("Layouts"));
    for (i, x) in s.layouts.iter().enumerate() {
        let without: Vec<String> = ids.iter().filter(|o| **o != x.id).cloned().collect();
        if ids.len() == 1 {
            l.row(&x.name, "", 0.0);
        } else {
            let front = std::iter::once(x.id.clone()).chain(without.iter().cloned()).collect();
            l.choose(&x.name, "", &[(tr("First").into(), i == 0, set(Cmd::Layouts(front))), (tr("Remove").into(), false, set(Cmd::Layouts(without)))]);
        }
    }
    // X knows no more than four at a time.
    if ids.len() < 4 {
        l.field(tr("Add a layout"), tr("By its English name"), Field::Layout, tr("Search"));
        for x in found(st) {
            l.button(&x.name, "", tr("Choose"), set(Cmd::Layouts(ids.iter().cloned().chain([x.id.clone()]).collect())));
        }
    }
    l.section(tr("When a key is held"));
    slider(l, tr("Wait before repeating"), "", &format!("{} ms", s.delay), Dial::Delay);
    slider(l, tr("Repeats"), "", &format!("{:.0}{}", s.rate, tr("/s")), Dial::Rate);
    l.section(tr("Shortcuts"));
    l.button(tr("Shortcuts"), "", tr("Open"), Act::Open(What::Settings(Page::Keys)));
}

fn power(l: &mut List) {
    let st = l.ui.st;
    let s = &st.setup;
    if let Some(m) = st.mode {
        l.section(tr("Power"));
        l.choose(tr("Mode"), "", &[Mode::Efficiency, Mode::Balanced, Mode::Performance].map(|x| (mode_name(x).to_string(), x == m, Act::Mode(x))));
    }
    let mut times = |title: &str, plugged: bool, now: Idle| {
        l.section(title);
        let mut row = |name: &str, usual: [u32; 5], at: u32, to: &dyn Fn(u32) -> Idle| {
            let mut all = usual.to_vec();
            if at > 0 && !all.contains(&at) {
                all.push(at);
                all.sort();
            }
            all.push(0);
            let items: Vec<_> = all.iter().map(|m| (if *m == 0 { tr("Never").to_string() } else { m.to_string() }, *m == at, set(Cmd::Idle(plugged, to(*m))))).collect();
            l.choose(name, tr("After minutes without you"), &items);
        };
        row(tr("Screen off"), [2, 5, 10, 15, 30], now.screen, &|screen| Idle { screen, ..now });
        row(tr("Sleep"), [5, 10, 15, 30, 60], now.sleep, &|sleep| Idle { sleep, ..now });
    };
    times(if st.battery.is_some() { tr("Plugged in") } else { tr("When nobody is there") }, true, s.plugged);
    if st.battery.is_some() {
        times(tr("On battery"), false, s.battery);
    }
    l.section(tr("Lid and button"));
    let pick = |now: u32, to: fn(u32) -> Cmd, all: &[(&str, u32)]| all.iter().map(|(n, a)| (n.to_string(), now == *a, set(to(*a)))).collect::<Vec<_>>();
    if let Some(now) = s.lid {
        l.choose(tr("Closing the lid"), "", &pick(now, Cmd::Lid, &[(tr("Sleep"), act::SLEEP), (tr("Lock"), act::LOCK), (tr("Screen off"), act::SCREEN), (tr("Nothing"), act::NOTHING)]));
    }
    l.choose(tr("Power button"), "", &pick(s.button, Cmd::Button, &[(tr("Ask"), act::ASK), (tr("Sleep"), act::SLEEP), (tr("Lock"), act::LOCK), (tr("Nothing"), act::NOTHING)]));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sliders_stay_where_they_were_put() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.setup.pointers.push(setup::Pointer { id: "event1".into(), ..Default::default() });
        for d in [Dial::Warmth, Dial::Speed("event1".into()), Dial::Scroll("event1".into()), Dial::Delay, Dial::Rate] {
            for v in [0.0, 0.25, 0.5, 0.8, 1.0] {
                expect(&mut st.setup, &turned(&d, v));
                assert!((dial(&st, &d) - v).abs() < 0.04, "{d:?} {v} {}", dial(&st, &d));
            }
        }
    }
    #[test]
    fn links_lead_to_our_pages() {
        assert_eq!(page("ms-settings:network-wifi"), Some(Page::Network));
        assert_eq!(page("ms-settings:"), Some(Page::Display));
        assert_eq!(page("ms-settings:personalization-background"), Some(Page::Wallpaper));
        // These stay with Plasma, also those our own pages lead to.
        for p in ["printers", "all", "sound-more", "display-arrange", "network-ethernet", "startupapps"] {
            assert_eq!(page(&format!("ms-settings:{p}")), None, "{p}");
        }
        assert_eq!(page("https://example.org"), None);
    }
}
