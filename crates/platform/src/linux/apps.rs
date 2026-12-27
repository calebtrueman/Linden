//! Installed apps, their icons, and starting them.
use crate::entries::{self, Entry as Desktop};
use crate::image::{self, Pixels};
use crate::util::{data_dirs, data_home, file_uri, home, kde, open, process_path, spawn, uri_path, which};
use crate::Post;
use smooth_core::removal::{Entry, Remove};
use smooth_core::tasks::Shortcut;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// The name of its desktop entry, `org.kde.konsole.desktop`; a `steam:` link for games.
    pub id: String,
    pub name: String,
    /// What else it can be found by: what it is, words of its entry, and the name of its program.
    pub words: Vec<String>,
    /// The program behind it.
    pub target: String,
    /// The folder of a game.
    pub place: String,
    pub remove: Remove,
}

/// Everything that belongs in a list of apps.
pub fn installed() -> Vec<App> {
    entries::forget();
    entries::with(|v| v.iter().filter(|e| !e.hidden && !e.name.is_empty()).map(app).collect())
}
fn app(e: &Desktop) -> App {
    let program = entries::program(&e.exec);
    let target = which(&program).map(|p| p.canonicalize().unwrap_or(p).to_string_lossy().into_owned()).unwrap_or_default();
    // A program that starts many others says nothing about this one.
    let target = if entries::vague(&program) { String::new() } else { target };
    let words = std::iter::once(&e.kind).chain(&e.words).cloned().chain([crate::util::file_stem(&target)]).filter(|w| !w.is_empty()).collect();
    App { id: e.id.clone(), name: if e.id == crate::APP_ID { smooth_core::brand::NAME.into() } else { e.name.clone() }, words, target, place: String::new(), remove: Remove::Package(e.id.clone()) }
}
/// Whether an entry is still in the list.
pub fn listed(e: &Entry) -> bool {
    entries::by_id(&e.key).is_some()
}
/// Programs come from packages, and those are looked after by Discover. It opens with the app in question and does
/// the asking. `Ok(false)`: nothing more to wait for here.
pub fn uninstall(r: &Remove) -> std::result::Result<bool, String> {
    let shown = match r {
        Remove::Steam(n) => return Ok(open(&format!("steam://uninstall/{n}"))),
        Remove::Package(id) => discover(&["--application", &format!("appstream://{id}")]),
        _ => discover(&["--mode", "installed"]),
    };
    if shown {
        Ok(false)
    } else {
        Err("Discover is not installed".into())
    }
}
fn discover(args: &[&str]) -> bool {
    let v: Vec<String> = std::iter::once("plasma-discover").chain(args.iter().copied()).map(String::from).collect();
    spawn("org.kde.discover", &v, None, crate::desk::token())
}

const STEAM: &str = "steam://rungameid/";
fn steam_roots() -> Vec<PathBuf> {
    let h = home();
    let all = [h.join(".local/share/Steam"), h.join(".steam/steam"), h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam")];
    let mut out: Vec<PathBuf> = vec![];
    for p in all.into_iter().filter_map(|p| p.canonicalize().ok()) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}
/// The value of a key in a file of Steam: `"name"  "Portal"`.
fn acf<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    text.lines().filter_map(move |l| {
        let mut p = l.split('"');
        (p.nth(1)? == key).then(|| p.nth(1).map(|v| v.replace("\\\\", "\\")))?
    })
}
fn steam_libs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for r in steam_roots() {
        let list = std::fs::read_to_string(r.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        for p in std::iter::once(r.clone()).chain(acf(&list, "path").map(PathBuf::from)) {
            let p = p.join("steamapps");
            if p.is_dir() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}
/// Installed Steam games.
pub fn steam() -> Vec<App> {
    let mut out: Vec<App> = vec![];
    for lib in steam_libs() {
        for f in std::fs::read_dir(&lib).into_iter().flatten().flatten().map(|f| f.path()) {
            let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !name.starts_with("appmanifest_") {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(&f) else { continue };
            let get = |k| acf(&t, k).next().unwrap_or_default();
            let (id, name, dir) = (get("appid"), get("name"), get("installdir"));
            // Steam installs its own tools the same way.
            let tool = ["Proton", "Steam Linux Runtime", "Steamworks Common"].iter().any(|n| name.starts_with(n));
            if id.is_empty() || name.is_empty() || tool || out.iter().any(|a| a.id.ends_with(&format!("/{id}"))) {
                continue;
            }
            out.push(App { id: format!("{STEAM}{id}"), name, words: vec![], target: String::new(), place: lib.join("common").join(dir).to_string_lossy().into_owned(), remove: Remove::Steam(id) });
        }
    }
    out
}
fn steam_icon(app: &str, px: u32) -> Option<Pixels> {
    if let Some(p) = entries::icon(&format!("steam_icon_{app}"), px, None) {
        return Some(p);
    }
    for r in steam_roots() {
        let cache = r.join("appcache/librarycache");
        let old = cache.join(format!("{app}_icon.jpg"));
        // Newer versions keep one folder for each game, where the icon has a name of forty letters.
        let hashed = std::fs::read_dir(cache.join(app)).into_iter().flatten().flatten().map(|f| f.path());
        let hashed = hashed.filter(|p| p.extension().is_some_and(|e| e == "jpg") && p.file_stem().is_some_and(|s| s.len() == 40));
        if let Some(p) = std::iter::once(old).chain(hashed).find_map(|p| image::load(&p.to_string_lossy(), px).ok()) {
            return Some(p);
        }
    }
    None
}

/// The icon of an app or of any file. `px` is the wanted size in pixels.
pub fn icon(id: &str, px: i32) -> Option<Pixels> {
    let px = px.max(16) as u32;
    if let Some(n) = id.strip_prefix(STEAM) {
        return steam_icon(n, px);
    }
    let e = entries::by_id(id).or_else(|| {
        // The path of a program that is running.
        let own = entries::with(|v| entries::owner(v, if id.contains('/') { "" } else { id }, "", id))?;
        entries::by_id(&own)
    });
    if let Some(e) = e {
        return entries::icon(&e.icon, px, None).map(image::trim);
    }
    if !id.starts_with('/') {
        return entries::icon(id, px, None).map(image::trim);
    }
    let p = Path::new(id);
    if p.is_dir() {
        return entries::icon("folder", px, None);
    }
    if !p.exists() {
        return None;
    }
    // A program of the system that is no app. Its first letter says more than the sign for any file there is.
    if ["/usr/", "/opt/"].iter().any(|d| id.starts_with(d)) && ext(p).is_empty() {
        return entries::icon(&p.file_name()?.to_string_lossy(), px, None).map(image::trim);
    }
    if picture(p) {
        if let Ok(i) = image::load(id, px) {
            return Some(i);
        }
    }
    kinds(p).iter().find_map(|n| entries::icon(n, px, None))
}
fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}
fn picture(p: &Path) -> bool {
    ["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "svg", "jxl"].contains(&ext(p).as_str())
}
/// Names of icons for a kind of file, the best first.
fn kinds(p: &Path) -> Vec<String> {
    let e = ext(p);
    let globs = std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
    let ends = format!(":*.{e}");
    let mime = globs.lines().filter(|l| !e.is_empty() && l.ends_with(&ends)).filter_map(|l| l.split(':').nth(1)).next().unwrap_or(if e.is_empty() {
        "application/x-executable"
    } else {
        "application/octet-stream"
    });
    let major = mime.split('/').next().unwrap_or("text");
    vec![mime.replace('/', "-"), format!("{major}-x-generic"), "text-x-generic".into(), "unknown".into()]
}
/// Windows tell their own icons only when their app has none.
pub fn has_icon(exe: &str) -> bool {
    entries::by_id(exe).is_some_and(|e| !e.icon.is_empty())
}
/// A small preview of a file: the picture itself, what a file manager has drawn of it, or else its icon.
pub fn preview(path: &str, px: i32) -> Option<Pixels> {
    if picture(Path::new(path)) {
        if let Ok(p) = image::load(path, px.max(16) as u32) {
            return Some(p);
        }
    }
    thumbnail(path).or_else(|| icon(path, px))
}
fn thumbnail(path: &str) -> Option<Pixels> {
    use md5::Digest;
    let name: String = md5::Md5::digest(file_uri(path).as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let dir = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".cache")).join("thumbnails");
    ["large", "x-large", "xx-large", "normal"].iter().find_map(|s| image::load(&dir.join(s).join(format!("{name}.png")).to_string_lossy(), 0).ok())
}
/// Open a picture where it can be drawn on: in Spectacle, or in whatever opens pictures here.
pub fn draw_on(path: &str) -> bool {
    spawn("org.kde.spectacle", &["spectacle".into(), "--edit-existing".into(), path.into()], None, crate::desk::token()) || open(path)
}
/// What a program that sends notifications calls itself; empty if nobody knows.
pub fn sender_name(id: &str) -> String {
    entries::by_id(id).map(|e| e.name).unwrap_or_default()
}
/// The picture of a program that is no app: its name may be that of an icon.
pub fn sender_icon(id: &str) -> Option<Pixels> {
    if id.starts_with('/') || id.contains("://") {
        return None;
    }
    entries::icon(id, 64, None)
}

pub fn launch(id: &str, _admin: bool) -> bool {
    if id.contains("://") {
        return open(id);
    }
    let token = crate::desk::token();
    if let Some(e) = entries::by_id(id) {
        return spawn(&e.id, &entries::command(&e), Some(Path::new(&e.dir)).filter(|d| d.is_absolute()), token);
    }
    if id.starts_with('/') && which(id).is_some() && !Path::new(id).is_dir() {
        return spawn(&crate::util::file_stem(id), &[id.into()], None, token);
    }
    // Anything else, such as the name of a program that is not there, would be taken for an address on the web.
    id.starts_with('/') && open(id)
}

/// What is pinned to the task manager of Plasma, in its order.
pub fn taskbar_pins() -> Vec<Shortcut> {
    let file = crate::util::config_home().join("plasma-org.kde.plasma.desktop-appletsrc");
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let list =
        text.lines().find_map(|l| l.strip_prefix("launchers=")).unwrap_or("applications:systemsettings.desktop,applications:org.kde.discover.desktop,preferred://filemanager,preferred://browser");
    let mut out: Vec<Shortcut> = vec![];
    for l in list.split(',') {
        // Some carry the activities they belong to: `[…]\napplications:x.desktop`.
        let l = l.rsplit("\\n").next().unwrap_or(l).trim();
        let id = match l {
            "preferred://filemanager" => default_for("inode/directory").unwrap_or_else(|| "org.kde.dolphin.desktop".into()),
            "preferred://browser" => match default_for("x-scheme-handler/https") {
                Some(b) => b,
                None => continue,
            },
            l => match l.strip_prefix("applications:") {
                Some(id) => id.to_string(),
                None => continue,
            },
        };
        if let Some(e) = entries::by_id(&id) {
            if !out.iter().any(|s| s.id == e.id) {
                out.push(Shortcut { id: e.id.clone(), program: app(&e).target, file: e.file.to_string_lossy().into_owned() });
            }
        }
    }
    out
}
/// The app that opens such things.
fn default_for(mime: &str) -> Option<String> {
    if mime.ends_with("https") {
        if let Some(b) = kde("kdeglobals", "General", "BrowserApplication") {
            return Some(if b.ends_with(".desktop") { b } else { format!("{b}.desktop") });
        }
    }
    let mut files = vec![crate::util::config_home().join("kde-mimeapps.list"), crate::util::config_home().join("mimeapps.list")];
    files.extend(["/etc/xdg/kde-mimeapps.list", "/etc/xdg/mimeapps.list"].map(PathBuf::from));
    files.extend(data_dirs().iter().flat_map(|d| [d.join("applications/kde-mimeapps.list"), d.join("applications/mimeapps.list")]));
    let chosen = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).find_map(|t| {
        let v = crate::util::value(&t, "Default Applications", mime)?;
        v.split(';').find(|id| entries::by_id(id).is_some()).map(String::from)
    });
    // Without a choice it is the first that can.
    chosen.or_else(|| {
        data_dirs().iter().find_map(|d| {
            let t = std::fs::read_to_string(d.join("applications/mimeinfo.cache")).ok()?;
            crate::util::value(&t, "MIME Cache", mime)?.split(';').find(|id| entries::by_id(id).is_some()).map(String::from)
        })
    })
}

/// Recently used documents, newest first: name and full path.
pub fn recent(max: usize) -> Vec<(String, String)> {
    let mut all: Vec<(i64, String)> = vec![];
    // Plasma keeps a database, GTK a file.
    let db = data_home().join("kactivitymanagerd/resources/database");
    if db.is_file() {
        let sql = c"SELECT targettedResource, MAX(lastUpdate) FROM ResourceScoreCache WHERE targettedResource LIKE '/%' GROUP BY targettedResource ORDER BY 2 DESC LIMIT ?1";
        let rows = crate::sqlite::Db::open(&db).and_then(|d| d.rows(sql, 60)).unwrap_or_default();
        all.extend(rows.into_iter().filter_map(|r| Some((r.get(1)?.parse().ok()?, r.first()?.clone()))));
    }
    let xbel = std::fs::read_to_string(data_home().join("recently-used.xbel")).unwrap_or_default();
    all.extend(bookmarks(&xbel));
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut out: Vec<(String, String)> = vec![];
    for (_, p) in all {
        let q = Path::new(&p);
        if out.len() < max && q.is_file() && !out.iter().any(|o| o.1 == p) {
            out.push((q.file_name().unwrap_or_default().to_string_lossy().into_owned(), p));
        }
    }
    out
}
fn bookmarks(xbel: &str) -> Vec<(i64, String)> {
    let get = |s: &str, k: &str| s.split(&format!("{k}=\"")).nth(1).and_then(|s| s.split('"').next()).map(|s| s.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\""));
    xbel.split("<bookmark ").skip(1).filter_map(|b| Some((moment(&get(b, "modified")?)?, uri_path(&get(b, "href")?)?))).collect()
}
/// `2026-05-01T12:30:00.123Z` in seconds.
fn moment(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r).and_then(|v| v.parse::<i64>().ok());
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, min, sec) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Days since 1970, with the year starting in March.
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (m * 153 + 2) / 5 + d - 1 - 719_468;
    Some(days * 86400 + h * 3600 + min * 60 + sec)
}

/// Reports whenever apps are installed or removed; sleeps in between.
pub fn watch(post: Post<()>) {
    crate::util::thread("apps watch", move || unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        if fd < 0 {
            return;
        }
        let what = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE;
        let dirs = entries::folders().into_iter().chain(steam_libs());
        for d in dirs {
            if let Ok(p) = std::ffi::CString::new(d.to_string_lossy().as_bytes()) {
                libc::inotify_add_watch(fd, p.as_ptr(), what);
            }
        }
        let mut b = [0u8; 8192];
        while libc::read(fd, b.as_mut_ptr() as _, b.len()) > 0 {
            // A package brings many files.
            std::thread::sleep(Duration::from_millis(500));
            entries::forget();
            post(());
        }
    });
}
/// The app a process belongs to.
pub fn of_process(pid: u32) -> String {
    let exe = process_path(pid).unwrap_or_default();
    entries::with(|v| entries::owner(v, "", "", &exe)).unwrap_or(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_of_steam_are_read() {
        let t = "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"name\"\t\t\"Portal 2\"\n}";
        assert_eq!(acf(t, "name").next().unwrap(), "Portal 2");
        assert_eq!(acf(t, "appid").next().unwrap(), "620");
        assert!(acf(t, "nothing").next().is_none());
    }
    #[test]
    fn bookmarks_of_recent_files() {
        let v = bookmarks(
            r#"<xbel><bookmark href="file:///a%20b.txt" added="x" modified="2026-05-01T12:30:00.123Z" visited="y"><info/></bookmark><bookmark href="https://x" modified="2026-05-01T12:30:00Z"/></xbel>"#,
        );
        assert_eq!(v, [(1_777_638_600, "/a b.txt".to_string())]);
        assert_eq!(moment("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(moment("2000-02-29T00:00:01Z"), Some(951_782_401));
    }
}
