//! What is playing, and the buttons for it: every player that speaks MPRIS.
use crate::bus::{self, flag, num, text, Dict, Peer};
use crate::image::{decode, load, Pixels};
use crate::{entries, Post};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::zvariant::ObjectPath;

#[derive(Clone, Debug)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Pixels>>,
    pub playing: bool,
    /// Seconds at the moment `at`.
    pub position: f64,
    pub duration: f64,
    pub at: Instant,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    /// How many apps offer something to play.
    pub sources: usize,
}
impl Track {
    pub fn now(&self) -> f64 {
        let p = self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }
}
impl PartialEq for Track {
    fn eq(&self, o: &Self) -> bool {
        let same_cover = match (&self.cover, &o.cover) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        same_cover
            && (&self.app, &self.title, &self.artist, self.playing, self.duration, self.can_next, self.can_prev, self.can_seek, self.sources)
                == (&o.app, &o.title, &o.artist, o.playing, o.duration, o.can_next, o.can_prev, o.can_seek, o.sources)
            && (self.now() - o.now()).abs() < 1.5
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    /// Players came or went; look again.
    Sessions,
    /// Something about the current one changed.
    Changed,
    /// Title or cover changed.
    Song,
    Toggle,
    Next,
    Prev,
    Seek(f64),
    /// Follow the next app that has something to play.
    Other,
    Players,
    Preview(u64, Button),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Previous,
    Play,
    Pause,
    Next,
}
/// Window previews need only the transport state, even for players that are not current.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub key: u64,
    pub app: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

struct One {
    name: String,
    app: String,
    peer: Peer,
    d: Dict,
    meta: Dict,
}
impl One {
    fn playing(&self) -> bool {
        text(&self.d, "PlaybackStatus") == "Playing"
    }
    fn stopped(&self) -> bool {
        text(&self.d, "PlaybackStatus") == "Stopped"
    }
    fn title(&self) -> String {
        text(&self.meta, "xesam:title")
    }
    fn can(&self, what: &str) -> bool {
        flag(&self.d, "CanControl") && flag(&self.d, what)
    }
    fn player(&self) -> Player {
        Player {
            key: key(&self.name),
            app: self.app.clone(),
            playing: self.playing(),
            can_play_pause: self.can("CanPlay") || self.can("CanPause"),
            can_prev: self.can("CanGoPrevious"),
            can_next: self.can("CanGoNext"),
        }
    }
}
fn key(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
fn meta(d: &Dict) -> Dict {
    d.get("Metadata").and_then(|v| v.try_clone().ok()).and_then(|v| Dict::try_from(v).ok()).unwrap_or_default()
}
fn all() -> Vec<One> {
    let Some(c) = bus::session() else { return vec![] };
    let mut out: Vec<One> = vec![];
    let mut doubles: Vec<u32> = vec![];
    for name in bus::names(c).into_iter().filter(|n| n.starts_with(PREFIX)) {
        let Some(peer) = Peer::session(&name, PATH, PLAYER) else { continue };
        let d = peer.all();
        if d.is_empty() {
            continue;
        }
        let root = peer.at(PATH, "org.mpris.MediaPlayer2").all();
        let entry = text(&root, "DesktopEntry");
        let who = if entry.is_empty() { name[PREFIX.len()..].split(".instance").next().unwrap_or("").to_string() } else { entry };
        let app = entries::with(|v| entries::owner(v, &who, &text(&root, "Identity"), "")).unwrap_or_else(|| {
            let i = text(&root, "Identity");
            if i.is_empty() {
                who
            } else {
                i
            }
        });
        let meta = meta(&d);
        // The add-on of Plasma speaks for a browser, which speaks for itself as well.
        if name.contains("plasma-browser-integration") {
            doubles.extend(num(&meta, "kde:pid").map(|p| p as u32));
        }
        out.push(One { name, app, peer, d, meta });
    }
    out.retain(|o| o.name.contains("plasma-browser-integration") || doubles.is_empty() || !doubles.contains(&bus::pid(c, &o.name)));
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}
fn cover(url: &str) -> Option<Pixels> {
    const BIG: u32 = 512;
    if let Some(p) = crate::util::uri_path(url) {
        return load(&p, BIG).ok();
    }
    if let Some(d) = url.strip_prefix("data:").and_then(|d| d.split_once(";base64,")) {
        return decode(&base64(d.1)?, BIG).ok();
    }
    decode(&crate::web::fetch(url, 4 << 20, |_| {}).ok()?, BIG).ok()
}
fn base64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for b in s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=') {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    Some(out)
}

pub fn start(post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    let say = |rule: &str, c: Cmd| {
        let tx = Mutex::new(tx.clone());
        bus::on(false, rule, move |_| tx.lock().unwrap().send(c).is_ok());
    };
    say("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0namespace='org.mpris.MediaPlayer2'", Cmd::Sessions);
    say("type='signal',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',path='/org/mpris/MediaPlayer2'", Cmd::Changed);
    say("type='signal',interface='org.mpris.MediaPlayer2.Player',member='Seeked'", Cmd::Changed);
    crate::util::thread("media", move || {
        let mut current = String::new();
        let mut last: Option<Track> = None;
        let mut told: Vec<Player> = vec![];
        let mut picture: (String, Option<Arc<Pixels>>) = Default::default();
        let mut next = Cmd::Sessions;
        loop {
            let list = all();
            let pick = |name: &str| list.iter().find(|o| o.name == name);
            // What was playing stays, as long as nothing else plays while it is silent.
            let now = pick(&current).filter(|o| o.playing() || !list.iter().any(One::playing));
            let mut now = now.or_else(|| list.iter().find(|o| o.playing())).or_else(|| list.iter().find(|o| !o.title().is_empty()));
            if next == Cmd::Other && list.len() > 1 {
                let i = list.iter().position(|o| Some(&o.name) == now.map(|n| &n.name)).unwrap_or(0);
                now = list.get((i + 1) % list.len());
            }
            current = now.map(|o| o.name.clone()).unwrap_or_default();
            if let Some(o) = now {
                match next {
                    Cmd::Toggle => drop(o.peer.ask("PlayPause", &())),
                    Cmd::Next => drop(o.peer.ask("Next", &())),
                    Cmd::Prev => drop(o.peer.ask("Previous", &())),
                    Cmd::Seek(s) => {
                        let (to, id) = ((s * 1e6) as i64, text(&o.meta, "mpris:trackid"));
                        match ObjectPath::try_from(id.as_str()) {
                            Ok(p) => drop(o.peer.ask("SetPosition", &(p, to))),
                            // Without a name for the song it only goes by how far.
                            Err(_) => drop(o.peer.ask("Seek", &(to - num(&o.d, "Position").unwrap_or(0.0) as i64,))),
                        }
                    }
                    _ => {}
                }
            }
            if let Cmd::Preview(k, b) = next {
                if let Some(o) = list.iter().find(|o| key(&o.name) == k) {
                    let _ = o.peer.ask(
                        match b {
                            Button::Previous => "Previous",
                            Button::Play => "Play",
                            Button::Pause => "Pause",
                            Button::Next => "Next",
                        },
                        &(),
                    );
                }
            }
            let players: Vec<Player> = list.iter().map(One::player).collect();
            if players != told || next == Cmd::Players {
                told = players.clone();
                post_players(players);
            }
            let sources = list.iter().filter(|o| !o.title().is_empty()).count();
            let track = now.filter(|o| !o.title().is_empty() && !o.stopped()).map(|o| {
                let art = text(&o.meta, "mpris:artUrl");
                if picture.0 != art {
                    picture = (art.clone(), cover(&art).map(Arc::new));
                }
                let artist = o.meta.get("xesam:artist").map(|v| bus::strings(v).join(", ")).unwrap_or_default();
                Track {
                    app: o.app.clone(),
                    title: o.title(),
                    artist,
                    cover: picture.1.clone(),
                    playing: o.playing(),
                    position: num(&o.d, "Position").unwrap_or(0.0) / 1e6,
                    duration: num(&o.meta, "mpris:length").unwrap_or(0.0) / 1e6,
                    at: Instant::now(),
                    can_next: o.can("CanGoNext"),
                    can_prev: o.can("CanGoPrevious"),
                    can_seek: o.can("CanSeek"),
                    sources,
                }
            });
            if track != last {
                last = track.clone();
                post(track);
            }
            next = match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            };
            // Players report one song in several pieces.
            if matches!(next, Cmd::Changed | Cmd::Sessions | Cmd::Song) {
                std::thread::sleep(Duration::from_millis(60));
                while let Ok(c) = rx.try_recv() {
                    if !matches!(c, Cmd::Changed | Cmd::Sessions | Cmd::Song) {
                        next = c;
                        break;
                    }
                }
            }
        }
    });
    tx
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pictures_inside_an_address() {
        assert_eq!(base64("SGVsbG8=").unwrap(), b"Hello");
        assert_eq!(base64("SGVs\nbG8h").unwrap(), b"Hello!");
        assert!(base64("a!").is_none());
    }
}
