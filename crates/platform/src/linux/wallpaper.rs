//! The picture behind everything, for glass and for the colour that goes with it.
use crate::bus::{text, Dict, Peer};
use crate::desk;
use crate::image::{load, Pixels};
use crate::util::{data_dirs, home, uri_path};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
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
    let d: Dict = plasma().and_then(|p| p.get("wallpaper", &(number(x, y),))).unwrap_or_default();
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

/// The desktop at `w`×`h`, cropped the way it fills the screen.
pub fn pixels(p: &Picture, w: u32, h: u32) -> Pixels {
    let plain = |r: u8, g: u8, b: u8| Pixels { w, h, bgra: [b, g, r, 255].repeat((w * h) as usize) };
    match p {
        Picture::Colour(r, g, b) => plain(*r, *g, *b),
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
    let Some(p) = plasma() else { return false };
    let uri = crate::util::file_uri(path);
    (0..desk::monitors().len().max(1) as u32).all(|n| {
        let d = std::collections::HashMap::from([("Image", Value::from(uri.as_str()))]);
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
