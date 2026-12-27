//! What `plasmashell` does for the rest of Plasma, for when Smooth is the shell of the session: other programs
//! ask it for the wallpaper, send it here when they have something to say, and wait for its name at the start.
use crate::bus::{self, Dict, Peer};
use crate::{wallpaper, Post};
use smooth_core::i18n::tr;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use zbus::blocking::connection::Builder;
use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// Plasma's own shell. There can only be one of them.
const NAME: &str = "org.kde.plasmashell";
static SHELL: AtomicBool = AtomicBool::new(false);

/// Whether we are the shell, and not a guest beside Plasma's.
pub fn shell() -> bool {
    SHELL.load(Relaxed)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Something to say in a word: what it is about, and how it is now.
    Say(String, String),
    /// How much of something there is now, 0–1.
    Level(Level, f32),
    /// Open Start, or close it.
    Start,
    /// Show the desktop, or the windows again.
    Desktop,
    /// Ask whether to leave, and how.
    Leave(Leave),
}
/// What has a key to make it more or less, besides the volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Screen,
    Keyboard,
    Microphone,
}
/// What a program or the power button wants asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leave {
    Any,
    SignOut,
    Restart,
    ShutDown,
}

struct Plasma(Mutex<Post<Event>>);
/// The part of the interface that others use. The rest only makes sense for Plasma's own panels.
#[zbus::interface(name = "org.kde.PlasmaShell")]
impl Plasma {
    #[zbus(name = "wallpaper")]
    fn wallpaper(&self, screen: u32) -> Dict {
        wallpaper::described(screen)
    }
    #[zbus(name = "setWallpaper")]
    fn set_wallpaper(&self, plugin: String, parameters: Dict, screen: u32) {
        wallpaper::chosen(&plugin, &parameters, screen);
    }
    #[zbus(name = "activateLauncherMenu")]
    fn activate_launcher_menu(&self) {
        self.0.lock().unwrap()(Event::Start);
    }
    #[zbus(name = "toggleDashboard")]
    fn toggle_dashboard(&self) {
        self.0.lock().unwrap()(Event::Desktop);
    }
    /// Scripts arrange panels and widgets of Plasma, and there are none.
    #[zbus(name = "evaluateScript")]
    fn evaluate_script(&self, _script: String) -> String {
        String::new()
    }
    #[zbus(property, name = "shell")]
    fn shell(&self) -> String {
        crate::APP_ID.into()
    }
    #[zbus(property, name = "editMode")]
    fn edit_mode(&self) -> bool {
        false
    }
}
struct Osd(Mutex<Post<Event>>);
impl Osd {
    fn say(&self, what: &str, how: String) {
        self.0.lock().unwrap()(Event::Say(what.into(), how));
    }
    fn percent(&self, what: &str, n: i32) {
        if n >= 0 {
            self.say(what, format!("{n} %"));
        }
    }
    fn level(&self, what: Level, n: i32) {
        if n >= 0 {
            self.0.lock().unwrap()(Event::Level(what, (n as f32 / 100.0).min(1.0)));
        }
    }
    fn switch(&self, what: &str, on: bool) {
        self.say(what, tr(if on { "On" } else { "Off" }).into());
    }
}
/// The volume is not here: we see it change by ourselves.
#[zbus::interface(name = "org.kde.osdService")]
impl Osd {
    #[zbus(name = "brightnessChanged")]
    fn brightness(&self, n: i32) {
        self.level(Level::Screen, n);
    }
    #[zbus(name = "screenBrightnessChanged")]
    fn screen(&self, n: i32, _id: String, _label: String, _priority: i32, _at: (i32, i32, i32, i32)) {
        self.level(Level::Screen, n);
    }
    #[zbus(name = "keyboardBrightnessChanged")]
    fn keys(&self, n: i32) {
        self.level(Level::Keyboard, n);
    }
    #[zbus(name = "microphoneVolumeChanged")]
    fn microphone(&self, n: i32) {
        self.level(Level::Microphone, n);
    }
    #[zbus(name = "mediaPlayerVolumeChanged")]
    fn player(&self, n: i32, name: String, _icon: String) {
        self.percent(&name, n);
    }
    #[zbus(name = "kbdLayoutChanged")]
    fn layout(&self, name: String) {
        self.say(&name, String::new());
    }
    #[zbus(name = "virtualDesktopChanged")]
    fn desktop(&self, name: String) {
        self.say(&name, String::new());
    }
    #[zbus(name = "touchpadEnabledChanged")]
    fn touchpad(&self, on: bool) {
        self.switch(tr("Touchpad"), on);
    }
    #[zbus(name = "wifiEnabledChanged")]
    fn wifi(&self, on: bool) {
        self.switch(tr("Wi-Fi"), on);
    }
    #[zbus(name = "bluetoothEnabledChanged")]
    fn bluetooth(&self, on: bool) {
        self.switch("Bluetooth", on);
    }
    #[zbus(name = "showText")]
    fn text(&self, _icon: String, text: String) {
        self.say(&text, String::new());
    }
}
/// Whoever wants to end the session through Plasma, the power button for one, has this ask the user first.
struct Prompt(Mutex<Post<Event>>);
impl Prompt {
    fn ask(&self, l: Leave) {
        self.0.lock().unwrap()(Event::Leave(l));
    }
}
#[zbus::interface(name = "org.kde.LogoutPrompt")]
impl Prompt {
    #[zbus(name = "promptLogout")]
    fn sign_out(&self) {
        self.ask(Leave::SignOut);
    }
    #[zbus(name = "promptReboot")]
    fn restart(&self) {
        self.ask(Leave::Restart);
    }
    #[zbus(name = "promptShutDown")]
    fn shut_down(&self) {
        self.ask(Leave::ShutDown);
    }
    #[zbus(name = "promptAll")]
    fn any(&self) {
        self.ask(Leave::Any);
    }
}

static CONN: Mutex<Option<Connection>> = Mutex::new(None);

/// Take the place of Plasma's shell. Fails while that one is running.
pub fn start(post: Post<Event>) -> Result<(), String> {
    if bus::session().is_some_and(|c| bus::there(c, NAME)) {
        return Err("plasmashell is running. Smooth can only be the shell of a session that has no other.".into());
    }
    let make = || -> zbus::Result<Connection> {
        Builder::session()?
            .serve_at("/PlasmaShell", Plasma(Mutex::new(post.clone())))?
            .serve_at("/org/kde/osdService", Osd(Mutex::new(post.clone())))?
            .serve_at("/LogoutPrompt", Prompt(Mutex::new(post.clone())))?
            .name(NAME)?
            .build()
    };
    // Whoever asks before the name is there would be told that there is no wallpaper.
    SHELL.store(true, Relaxed);
    match make() {
        Ok(c) => {
            // Without it Plasma's own question comes, which is no reason not to start.
            let _ = c.request_name("org.kde.LogoutPrompt");
            *CONN.lock().unwrap() = Some(c);
            Ok(())
        }
        Err(e) => {
            SHELL.store(false, Relaxed);
            Err(e.to_string())
        }
    }
}
/// The bar is there: the picture that covers the start of the session can go.
pub fn ready() {
    crate::util::thread("splash", || {
        if let Some(p) = Peer::session("org.kde.KSplash", "/KSplash", "org.kde.KSplash") {
            let _ = p.ask("setStage", &("desktop",));
        }
    });
}
/// Tell everybody, ourselves included, that the picture is another one.
pub(crate) fn wallpaper_changed(screen: u32) {
    if let Some(c) = CONN.lock().unwrap().as_ref() {
        let _ = c.emit_signal(None::<&str>, "/PlasmaShell", "org.kde.PlasmaShell", "wallpaperChanged", &(screen,));
    }
}
/// Leave the name to whoever comes next.
pub fn stop() {
    drop(CONN.lock().unwrap().take());
}
/// A dictionary the bus understands.
pub(crate) fn dict(v: Vec<(&str, Value)>) -> Dict {
    v.into_iter().filter_map(|(k, v)| Some((k.to_string(), v.try_to_owned().ok()?))).collect()
}
