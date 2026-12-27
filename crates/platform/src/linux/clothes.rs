//! In a session of Smooth the programs of KDE wear its colours and its frame. The user's own look is written down
//! before, and comes back with the end of the session, however that ends.
use crate::util::{config_home, data_dir, data_home};
use smooth_core::clothes::{colours, frames, looks, put, same, take, write};
use smooth_core::color::{Color, Palette};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

type Ours = fn(&str, &str) -> bool;
const FILES: [(&str, Ours); 2] = [("kdeglobals", looks), ("kwinrc", frames)];
/// The plugin that draws the frames; see `packaging/fedora/frame`.
const FRAME: &str = "io.github.fursonek.smooth.frame";

/// Lines in Breeze that are seen, but not much.
const CONTRAST: &str = "contrast=4\nframeContrast=0.2";

/// What was there before, by file. While this exists, our look is worn.
fn before() -> PathBuf {
    data_dir().join("look-before.json")
}
fn last() -> PathBuf {
    data_dir().join("accent")
}
/// The accent of the last session, until the wallpaper has been looked at.
pub fn last_accent() -> Option<Color> {
    Color::parse(std::fs::read_to_string(last()).ok()?.trim())
}
/// One of the user's own settings that ours stand in place of. `None`: they are not in the way.
pub fn own(file: &str, group: &str, key: &str) -> Option<Option<String>> {
    let (_, ours) = FILES.iter().find(|f| f.0 == file)?;
    if !ours(&format!("[{group}]"), key) {
        return None;
    }
    let all: BTreeMap<String, String> = serde_json::from_str(&std::fs::read_to_string(before()).ok()?).ok()?;
    Some(all.get(file).and_then(|t| crate::util::value(t, group, key)))
}

fn read(p: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}
/// All of it or nothing, also where the file is only a link to one that is kept elsewhere.
fn replace(p: &Path, text: &str) -> std::io::Result<()> {
    let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if read(&p)? == text {
        return Ok(());
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let new = p.with_extension("smooth-new");
    std::fs::write(&new, text)?;
    if let Ok(m) = std::fs::metadata(&p) {
        std::fs::set_permissions(&new, m.permissions())?;
    }
    std::fs::rename(&new, &p)
}

static ONE: Mutex<()> = Mutex::new(());

/// Write down what is there and put on ours. For the beginning of a session.
pub fn dress(p: &Palette) -> std::io::Result<()> {
    let first = {
        let _one = ONE.lock().unwrap();
        // After a session that was cut off, what is there is ours already.
        let first = !before().exists();
        if first {
            let mut all = BTreeMap::new();
            for (file, ours) in FILES {
                all.insert(file, take(&read(&config_home().join(file))?, ours).1);
            }
            std::fs::create_dir_all(data_dir())?;
            smooth_core::store::save(&before(), &all)?;
        }
        first
    };
    let done = wear(p);
    if done.is_err() && first {
        let _ = undress();
    }
    done
}
/// Colours that have changed. Does nothing where our look is not worn.
pub fn wear(p: &Palette) -> std::io::Result<()> {
    let _one = ONE.lock().unwrap();
    if !before().exists() {
        return Ok(());
    }
    let colours = write(&colours(p));
    let scheme = format!("[General]\nColorScheme=Smooth\nName=Smooth\n\n[KDE]\n{CONTRAST}\n\n{colours}");
    let file = data_home().join("color-schemes/Smooth.colors");
    let icons = if p.dark { "breeze-dark" } else { "breeze" };
    let ours =
        [format!("[General]\nColorScheme=Smooth\n\n[Icons]\nTheme={icons}\n\n[KDE]\nwidgetStyle=Breeze\n{CONTRAST}\n\n{colours}"), format!("[org.kde.kdecoration2]\nlibrary={FRAME}\ntheme=Smooth\n")];
    let mut changed = read(&file)? != scheme;
    replace(&file, &scheme)?;
    for ((name, is_ours), add) in FILES.iter().zip(&ours) {
        let path = config_home().join(name);
        let (rest, had) = take(&read(&path)?, is_ours);
        // Plasma adds a checksum of the colours at the next login.
        let had: String = had.lines().filter(|l| !l.starts_with("ColorSchemeHash=")).map(|l| format!("{l}\n")).collect();
        if !same(add, &had) {
            replace(&path, &put(&rest, add))?;
            changed = true;
        }
    }
    let _ = std::fs::write(last(), p.accent.hex());
    crate::wallpaper::leave_accent(p.accent);
    if changed {
        tell();
    }
    Ok(())
}
/// Give back what was there.
pub fn undress() -> std::io::Result<()> {
    let _one = ONE.lock().unwrap();
    let Ok(text) = std::fs::read_to_string(before()) else { return Ok(()) };
    let all: BTreeMap<String, String> = serde_json::from_str(&text).map_err(std::io::Error::other)?;
    for (name, ours) in FILES {
        let path = config_home().join(name);
        let rest = take(&read(&path)?, ours).0;
        replace(&path, &put(&rest, all.get(name).map_or("", |s| s.as_str())))?;
    }
    let _ = std::fs::remove_file(data_home().join("color-schemes/Smooth.colors"));
    // Only now, so that a second try is possible until everything is back.
    std::fs::remove_file(before())?;
    tell();
    Ok(())
}
/// The same as `wear`, a moment later and on a thread of its own. Of several in a row only the last one counts.
pub fn wear_soon(p: &Palette) {
    static NEXT: Mutex<Option<Palette>> = Mutex::new(None);
    if NEXT.lock().unwrap().replace(*p).is_some() {
        return;
    }
    crate::util::thread("clothes", || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let p = NEXT.lock().unwrap().take();
        if let Some(Err(e)) = p.map(|p| wear(&p)) {
            eprintln!("the look of the programs could not be changed: {e}");
        }
    });
}
/// Is the session that runs now one of Smooth? What it has set up names the process that did.
pub fn in_session() -> bool {
    let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") else { return false };
    let file = PathBuf::from(run).join("systemd/user/plasma-plasmashell.service.d/smooth.conf");
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    let pid = text.lines().filter(|l| l.starts_with("ExecStart=")).find_map(|l| l.rsplit(' ').next()?.parse::<u32>().ok());
    pid.and_then(|p| std::fs::read(format!("/proc/{p}/cmdline")).ok()).is_some_and(|c| String::from_utf8_lossy(&c).contains("smooth-session"))
}
pub fn worn() -> bool {
    before().exists()
}
/// Programs that run look at the settings again.
fn tell() {
    // At the beginning and at the end of a session nobody is there to be told.
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return;
    }
    let Some(c) = crate::bus::session() else { return };
    let none = None::<&str>;
    // The way KConfig itself says so. KWin only paints the frames of open windows again after this one.
    let keys = |k: &[&str]| k.iter().map(|k| k.as_bytes().to_vec()).collect::<Vec<_>>();
    let all = BTreeMap::from([("General", keys(&["ColorScheme"])), ("WM", keys(&["activeBackground"])), ("Icons", keys(&["Theme"]))]);
    let _ = c.emit_signal(none, "/kdeglobals", "org.kde.kconfig.notify", "ConfigChanged", &(all,));
    let _ = c.emit_signal(none, "/KGlobalSettings", "org.kde.KGlobalSettings", "notifyChange", &(0i32, 0i32));
    let _ = c.emit_signal(none, "/KIconLoader", "org.kde.KIconLoader", "iconChanged", &(0i32,));
    let _ = c.emit_signal(none, "/KWin", "org.kde.KWin", "reloadConfig", &());
}
