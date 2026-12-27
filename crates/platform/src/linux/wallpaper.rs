//! The picture behind everything, for glass and for the colour that goes with it.
use crate::bus::{text, Dict, Peer};
use crate::desk;
use crate::image::{load, Pixels};
use crate::util::{data_dirs, home, uri_path};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zbus::zvariant::Value;

/// The picture shown at a point of the desktop, or a plain colour if there is none.
pub enum Picture {
    File(String),
    Colour(u8, u8, u8),
}

fn plasma() -> Option<Peer> {
    Peer::session("org.kde.plasmashell", "/PlasmaShell", "org.kde.PlasmaShell")
}
/// Plasma counts screens in the order the user has put them in, the main one first.
fn number(x: i32, y: i32) -> u32 {
    let mut all = desk::monitors();
    let at = desk::monitor_at(x, y);
    all.sort_by_key(|m| (!m.primary, m.x, m.y));
    all.iter().position(|m| m.id == at).unwrap_or(0) as u32
}
pub fn current(x: i32, y: i32) -> Picture {
    let d: Dict = if crate::host::shell() { described(number(x, y)) } else { plasma().and_then(|p| p.get("wallpaper", &(number(x, y),))).unwrap_or_default() };
    let plugin = text(&d, "wallpaperPlugin");
    if plugin == "org.kde.color" {
        // Written as `(u)` with 0xaarrggbb.
        let c = d.get("Color").and_then(|v| colour(v)).unwrap_or(0x14161e);
        return Picture::Colour((c >> 16) as u8, (c >> 8) as u8, c as u8);
    }
    // Others that show a picture name it the same way.
    let image = ["Image", "ImageDefault"].iter().map(|k| text(&d, k)).find(|s| !s.is_empty() && s != "null").unwrap_or_default();
    let m = desk::monitors().into_iter().find(|m| m.id == desk::monitor_at(x, y));
    let size = m.map_or((1920, 1080), |m| (m.w, m.h));
    let path = if image.is_empty() { PathBuf::from("/usr/share/wallpapers/Default") } else { place(&image) };
    match best(&path, size, crate::util::system_look().dark) {
        Some(p) => Picture::File(p.to_string_lossy().into_owned()),
        None => Picture::Colour(20, 22, 30),
    }
}

// When there is no Plasma to remember it.

/// What a screen shows: the kind of wallpaper as Plasma calls it, and the picture or the colour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Kept {
    plugin: String,
    image: String,
    colour: u32,
}
fn file() -> PathBuf {
    crate::util::data_dir().join("wallpaper.json")
}
fn kept() -> BTreeMap<u32, Kept> {
    // The first time, what Plasma showed.
    let old = || of_plasma(&std::fs::read_to_string(crate::util::config_home().join("plasma-org.kde.plasma.desktop-appletsrc")).unwrap_or_default());
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(old)
}
/// The wallpapers in the file where Plasma keeps its panels and desktops.
fn of_plasma(text: &str) -> BTreeMap<u32, Kept> {
    let mut all: HashMap<&str, (Option<u32>, bool, Kept)> = HashMap::new();
    let mut group: Vec<&str> = vec![];
    for l in text.lines().map(str::trim) {
        if let Some(g) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = g.split("][").collect();
        } else if let (Some((k, v)), ["Containments", n, rest @ ..]) = (l.split_once('='), &group[..]) {
            let c = all.entry(n).or_default();
            match (rest, k) {
                ([], "lastScreen") => c.0 = v.parse().ok(),
                // Panels are the others that have a place on a screen.
                ([], "formfactor") => c.1 = v == "0",
                ([], "wallpaperplugin") => c.2.plugin = v.into(),
                (["Wallpaper", _, "General"], "Image") => c.2.image = v.into(),
                (["Wallpaper", _, "General"], "Color") => c.2.colour = v.split(',').take(3).filter_map(|n| n.trim().parse::<u32>().ok()).fold(0, |a, n| a << 8 | n & 255),
                _ => {}
            }
        }
    }
    all.into_values().filter(|c| c.1).filter_map(|c| Some((c.0?, c.2))).collect()
}
/// What Plasma would say about a screen.
pub(crate) fn described(screen: u32) -> Dict {
    let all = kept();
    // A new screen looks like the first.
    let k = all.get(&screen).or_else(|| all.values().next()).cloned().unwrap_or_default();
    crate::host::dict(vec![("wallpaperPlugin", Value::from(k.plugin)), ("Image", Value::from(k.image)), ("Color", Value::from(k.colour))])
}
/// Somebody has chosen another one, for instance in the settings of Plasma.
pub(crate) fn chosen(plugin: &str, d: &Dict, screen: u32) {
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap();
    let mut all = kept();
    let k = all.entry(screen).or_default();
    k.plugin = plugin.into();
    if d.contains_key("Image") {
        k.image = text(d, "Image");
    }
    if let Some(c) = d.get("Color").and_then(|v| colour(v)) {
        k.colour = c;
    }
    if let Ok(b) = serde_json::to_vec_pretty(&all) {
        let _ = std::fs::create_dir_all(crate::util::data_dir());
        let _ = smooth_core::store::write_atomic(&file(), &b);
    }
    drop(one);
    crate::host::wallpaper_changed(screen);
}

fn colour(v: &Value) -> Option<u32> {
    match v {
        Value::Structure(s) => s.fields().first().and_then(colour),
        Value::Value(v) => colour(v),
        v => crate::bus::number(v).map(|n| n as u32),
    }
}
fn place(s: &str) -> PathBuf {
    uri_path(s).map(PathBuf::from).unwrap_or_else(|| s.trim_start_matches("file:").into())
}
/// Wallpapers of Plasma are folders with the same picture in many sizes.
fn best(p: &Path, (w, h): (i32, i32), dark: bool) -> Option<PathBuf> {
    if p.is_file() {
        return Some(p.into());
    }
    let dirs = [dark.then(|| p.join("contents/images_dark")), Some(p.join("contents/images"))];
    let mut all = vec![];
    for d in dirs.into_iter().flatten() {
        all = std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| shown(p)).collect::<Vec<_>>();
        if !all.is_empty() {
            break;
        }
    }
    let size = |p: &PathBuf| p.file_stem()?.to_str()?.split_once('x').and_then(|(a, b)| Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?)));
    all.into_iter().min_by_key(|p| {
        let (a, b) = size(p).unwrap_or((1, 1));
        // The shape first, then the size, rather too big than too small.
        let shape = ((a as f64 / b as f64).ln() - (w as f64 / h as f64).ln()).abs();
        ((shape * 50.0) as i64, if a >= w { (a - w) as i64 } else { (w - a) as i64 * 4 })
    })
}
fn shown(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["jpg", "jpeg", "png", "bmp", "webp", "jxl"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

type When = Option<std::time::SystemTime>;
fn when(f: &str) -> When {
    std::fs::metadata(f).and_then(|m| m.modified()).ok()
}
/// The picture, at least as big as the biggest screen if the file has that much; nothing for a plain colour. Reading a big one takes seconds, and more than
/// one asks for it at the same time.
pub fn whole(p: &Picture) -> Option<Arc<Pixels>> {
    static LAST: Mutex<Option<(String, When, Arc<Pixels>)>> = Mutex::new(None);
    let Picture::File(f) = p else { return None };
    let mut last = LAST.lock().unwrap();
    if let Some(l) = last.as_ref().filter(|l| l.0 == *f && l.1 == when(f)) {
        return Some(l.2.clone());
    }
    // Glass needs `MIDDLING`, even next to a tiny screen.
    let (w, h) = desk::monitors().iter().fold((MIDDLING, MIDDLING * 9 / 16), |s, m| (s.0.max(m.w as u32), s.1.max(m.h as u32)));
    let i = Arc::new(crate::image::load_for(f, w, h).ok()?);
    *last = Some((f.clone(), when(f), i.clone()));
    drop(last);
    crate::util::thread("wallpaper", || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        LAST.lock().unwrap().take();
        MIDDLE.lock().unwrap().take();
        crate::util::give_back();
    });
    Some(i)
}
const MIDDLING: u32 = 1280;
static MIDDLE: Mutex<Option<(String, When, Arc<Pixels>)>> = Mutex::new(None);
/// The same, small enough for glass and colours. All of them ask at the same moment, and only the first has to go through the whole.
fn middling(p: &Picture) -> Option<Arc<Pixels>> {
    let Picture::File(f) = p else { return None };
    let mut last = MIDDLE.lock().unwrap();
    if let Some(l) = last.as_ref().filter(|l| l.0 == *f && l.1 == when(f)) {
        return Some(l.2.clone());
    }
    let i = whole(p)?;
    let w = i.w.min(MIDDLING);
    let i = Arc::new(i.shrink(w, w * i.h / i.w.max(1)));
    *last = Some((f.clone(), when(f), i.clone()));
    Some(i)
}
fn cache(p: &Picture, w: u32, h: u32) -> Option<PathBuf> {
    let Picture::File(f) = p else { return None };
    let key = crate::util::sha256(format!("{f}\n{:?}\n{w}x{h}", when(f)).as_bytes());
    let dir = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::util::home().join(".cache"));
    Some(dir.join("smooth").join(format!("wallpaper-{}.png", &key[..24])))
}
/// To choose by. The big ones take a second each to read, so it is kept.
pub fn small(path: &str) -> Option<Pixels> {
    let at = cache(&Picture::File(path.into()), 280, 0)?;
    let at = at.with_file_name(at.file_name()?.to_string_lossy().replace("wallpaper-", "choice-"));
    if let Ok(p) = load(&at.to_string_lossy(), 0) {
        return Some(p);
    }
    let p = load(path, 280).ok()?;
    crate::util::give_back();
    if let Ok(b) = crate::image::png(&p) {
        let _ = std::fs::create_dir_all(at.parent()?);
        let _ = smooth_core::store::write_atomic(&at, &b);
    }
    Some(p)
}
/// What was kept of this picture at this size.
pub fn kept_at(p: &Picture, w: u32, h: u32) -> Option<Pixels> {
    load(&cache(p, w, h)?.to_string_lossy(), 0).ok().filter(|i| (i.w, i.h) == (w, h))
}
/// Keep it, so that the next session begins with it at once.
pub fn keep_at(p: &Picture, i: &Pixels) {
    let Some((f, b)) = cache(p, i.w, i.h).zip(crate::image::png(i).ok()) else { return };
    let Some(dir) = f.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    let _ = smooth_core::store::write_atomic(&f, &b);
    // Those of earlier pictures are of no use any more.
    let mut all: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("wallpaper-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    all.sort();
    let many = all.len().saturating_sub(24);
    all.iter().take(many).for_each(|(_, p)| drop(std::fs::remove_file(p)));
}
/// Leave a picture for the lock screen and for the login screen, which cannot ask us. Everybody sees the latter
/// before a password is typed, so nothing goes there but what is on the screen anyway.
fn leave_as(end: &str, png: &[u8]) {
    let put = |f: PathBuf| {
        if std::fs::read(&f).ok().as_deref() != Some(png) {
            let _ = smooth_core::store::write_atomic(&f, png);
        }
    };
    put(crate::util::data_dir().join(format!("screens/wallpaper{end}")));
    // Made by the package. Nobody can replace the picture of another there.
    let login = PathBuf::from("/var/lib/smooth-login");
    if let Some(name) = std::env::var("USER").ok().filter(|n| !n.is_empty() && !n.contains('/') && login.is_dir()) {
        put(login.join(format!("{name}{end}")));
    }
}
pub fn leave(p: &Picture, w: u32, h: u32) {
    let kept = cache(p, w, h).and_then(|f| std::fs::read(f).ok());
    if let Some(b) = kept.or_else(|| crate::image::png(&pixels(p, w.min(64), h.min(36))).ok()) {
        leave_as(".png", &b);
    }
}
/// The accent goes there as a picture of one point: nothing else can be read without running it.
pub fn leave_accent(c: smooth_core::color::Color) {
    if let Ok(b) = crate::image::png(&Pixels { w: 1, h: 1, bgra: [c.b, c.g, c.r, 1.0].map(|v| (v * 255.0).round() as u8).to_vec() }) {
        leave_as(".accent.png", &b);
    }
}
/// The desktop at `w`×`h`, cropped the way it fills the screen.
pub fn pixels(p: &Picture, w: u32, h: u32) -> Pixels {
    if let Some(i) = kept_at(p, w, h) {
        return i;
    }
    let i = read(p, w, h);
    keep_at(p, &i);
    i
}
fn read(p: &Picture, w: u32, h: u32) -> Pixels {
    let plain = |r: u8, g: u8, b: u8| Pixels { w, h, bgra: [b, g, r, 255].repeat((w * h) as usize) };
    match p {
        Picture::Colour(r, g, b) => plain(*r, *g, *b),
        // The desktop needs all of it at the same moment.
        Picture::File(_) if crate::host::shell() => middling(p).map_or_else(|| plain(20, 22, 30), |i| crop(&i, w, h)),
        Picture::File(f) => {
            // Reading a big one takes a moment, and every screen asks for the same.
            static LAST: Mutex<Option<(String, std::time::SystemTime, Pixels)>> = Mutex::new(None);
            let mut last = LAST.lock().unwrap();
            let when = std::fs::metadata(f).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            if !last.as_ref().is_some_and(|l| l.0 == *f && l.1 == when && l.2.w >= w) {
                // Cropped afterwards, so it may have to be bigger than what is asked for.
                *last = load(f, w.max(h) * 2).ok().map(|i| (f.clone(), when, i));
            }
            last.as_ref().map_or_else(|| plain(20, 22, 30), |l| crop(&l.2, w, h))
        }
    }
}
fn crop(i: &Pixels, w: u32, h: u32) -> Pixels {
    let k = (w as f32 / i.w as f32).max(h as f32 / i.h as f32);
    let (sw, sh) = ((w as f32 / k) as u32, (h as f32 / k) as u32);
    let (x, y) = ((i.w - sw.min(i.w)) / 2, (i.h - sh.min(i.h)) / 2);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for r in 0..h {
        let sy = (y + (r as f32 / k) as u32).min(i.h - 1);
        for c in 0..w {
            let sx = (x + (c as f32 / k) as u32).min(i.w - 1);
            let at = ((sy * i.w + sx) * 4) as usize;
            out.extend_from_slice(&i.bgra[at..at + 4]);
        }
    }
    Pixels { w, h, bgra: out }
}

pub fn set(path: &str) -> bool {
    if crate::host::shell() {
        let d = crate::host::dict(vec![("Image", Value::from(crate::util::file_uri(path)))]);
        (0..desk::monitors().len().max(1) as u32).for_each(|n| chosen("org.kde.image", &d, n));
        return true;
    }
    let Some(p) = plasma() else { return false };
    let uri = crate::util::file_uri(path);
    (0..desk::monitors().len().max(1) as u32).all(|n| {
        let d = HashMap::from([("Image", Value::from(uri.as_str()))]);
        p.ask("setWallpaper", &("org.kde.image", d, n)).is_ok()
    })
}

/// Pictures to choose from: next to the current one, one's own, and the ones that come with the system.
pub fn choices(max: usize) -> Vec<String> {
    let mut dirs = vec![];
    if let Picture::File(f) = current(0, 0) {
        dirs.extend(Path::new(&f).parent().filter(|p| !p.ends_with("images") && !p.ends_with("images_dark")).map(|p| p.to_path_buf()));
    }
    dirs.push(home().join("Pictures/Wallpapers"));
    dirs.push(home().join("Pictures/wallpapers"));
    let mut out: Vec<String> = vec![];
    let mut add = |p: PathBuf| {
        let p = p.to_string_lossy().into_owned();
        if !out.contains(&p) {
            out.push(p);
        }
    };
    for d in dirs {
        let mut v: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.is_file() && shown(p)).collect();
        v.sort();
        v.into_iter().for_each(&mut add);
    }
    let dark = crate::util::system_look().dark;
    // Gnome and Fedora keep theirs here, in folders within folders.
    let mut dirs: Vec<(PathBuf, u32)> = data_dirs().iter().map(|d| (d.join("backgrounds"), 0)).collect();
    while let Some((d, deep)) = dirs.pop() {
        let mut v: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| !p.is_symlink()).collect();
        v.sort();
        dirs.extend(v.iter().filter(|p| deep < 2 && p.is_dir()).map(|p| (p.clone(), deep + 1)));
        v.into_iter().filter(|p| p.is_file() && shown(p)).for_each(&mut add);
    }
    for d in data_dirs() {
        let mut v: Vec<_> = std::fs::read_dir(d.join("wallpapers")).into_iter().flatten().flatten().map(|f| f.path()).collect();
        v.sort();
        // `Default` is another name for one of the others.
        v.into_iter().filter(|p| !p.is_symlink()).filter_map(|p| best(&p, (1920, 1080), dark)).filter(|p| shown(p)).for_each(&mut add);
    }
    out.truncate(max);
    out
}
/// Calls when another picture was chosen.
pub fn watch(f: impl Fn() + Send + 'static) {
    crate::bus::on(false, "type='signal',interface='org.kde.PlasmaShell',member='wallpaperChanged'", move |_| {
        f();
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_wallpaper_of_plasma_is_taken_over() {
        let t = "[Containments][1]\nformfactor=0\nlastScreen=0\nwallpaperplugin=org.kde.image\n\n[Containments][1][Wallpaper][org.kde.image][General]\nImage=file:///a.jpg\n\n\
                 [Containments][2]\nformfactor=2\nlastScreen=0\nwallpaperplugin=org.kde.image\n\n[Containments][3]\nformfactor=0\nlastScreen=1\nwallpaperplugin=org.kde.color\n\
                 [Containments][3][Wallpaper][org.kde.color][General]\nColor=1,2,3\n";
        let k = of_plasma(t);
        assert_eq!(k.len(), 2);
        assert_eq!((k[&0].image.as_str(), k[&1].plugin.as_str(), k[&1].colour), ("file:///a.jpg", "org.kde.color", 0x010203));
    }
}
