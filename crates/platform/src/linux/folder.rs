//! The folder whose contents lie on the desktop, for when we are the shell.
use crate::bus::Peer;
use crate::image::Pixels;
use crate::util::{config_home, file_uri, home, kde, open as show, spawn, thread};
use crate::{apps, entries, Post};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: String,
    /// What is written under it.
    pub name: String,
    pub folder: bool,
    /// Another place, rather than the thing itself.
    pub link: bool,
    /// Starts an app, and may be trusted to do so.
    pub starts: bool,
    /// Changes whenever the contents do.
    pub stamp: u64,
}

pub fn place() -> PathBuf {
    let t = std::fs::read_to_string(config_home().join("user-dirs.dirs")).unwrap_or_default();
    named(&t).unwrap_or_else(|| home().join("Desktop"))
}
fn named(text: &str) -> Option<PathBuf> {
    let v = text.lines().find_map(|l| l.trim().strip_prefix("XDG_DESKTOP_DIR="))?.trim().trim_matches('"');
    Some(match v.strip_prefix("$HOME") {
        Some(rest) => home().join(rest.trim_start_matches('/')),
        None => PathBuf::from(v),
    })
    .filter(|p| p.is_absolute())
}

/// Anybody can give a file that starts something a harmless name. The user has to have allowed it, or root.
fn trusted(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).is_ok_and(|m| m.uid() == 0 || m.mode() & 0o100 != 0)
}
fn look(p: &Path) -> Option<Item> {
    use std::os::unix::fs::MetadataExt;
    let file = p.file_name()?.to_string_lossy().into_owned();
    if file.starts_with('.') || file.ends_with('~') {
        return None;
    }
    let own = std::fs::symlink_metadata(p).ok()?;
    let m = std::fs::metadata(p).ok();
    let path = p.to_string_lossy().into_owned();
    let e = if file.ends_with(".desktop") && trusted(p) { entries::by_id(&path) } else { None };
    Some(Item {
        folder: m.as_ref().is_some_and(|m| m.is_dir()),
        link: own.is_symlink(),
        starts: e.is_some(),
        name: e.map(|e| e.name).filter(|n| !n.is_empty()).unwrap_or(file),
        stamp: m.map_or(0, |m| (m.mtime() as u64) << 20 ^ m.mtime_nsec() as u64 ^ m.size() << 1 ^ m.mode() as u64),
        path,
    })
}
/// Folders first, then by name.
pub fn list() -> Vec<Item> {
    let mut v: Vec<Item> = std::fs::read_dir(place()).into_iter().flatten().flatten().filter_map(|f| look(&f.path())).collect();
    v.sort_by_cached_key(|i| (!i.folder, i.name.to_lowercase(), i.path.clone()));
    v
}
/// Reports whenever something in there changes; sleeps in between.
pub fn watch(post: Post<()>) {
    thread("desktop watch", move || unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        let Ok(p) = std::ffi::CString::new(place().to_string_lossy().as_bytes()) else { return };
        let what = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_ATTRIB | libc::IN_ONLYDIR;
        if fd < 0 || libc::inotify_add_watch(fd, p.as_ptr(), what) < 0 {
            return;
        }
        let mut b = [0u8; 8192];
        while libc::read(fd, b.as_mut_ptr() as _, b.len()) > 0 {
            // Many at once are one change.
            std::thread::sleep(Duration::from_millis(120));
            post(());
        }
    });
}

pub fn picture(i: &Item, px: u32) -> Option<Pixels> {
    if i.folder {
        return entries::icon("folder", px, None);
    }
    if i.starts {
        return entries::by_id(&i.path).and_then(|e| entries::icon(&e.icon, px, None)).or_else(|| entries::icon("application-x-executable", px, None));
    }
    if i.path.ends_with(".desktop") {
        // Its own icon might promise something else.
        return entries::icon("application-x-desktop", px, None).or_else(|| entries::icon("application-x-executable", px, None));
    }
    // Reading a film to show it is for file managers.
    apps::preview(&i.path, px as i32)
}
pub fn open(i: &Item) -> bool {
    if i.starts {
        return apps::launch(&i.path, false);
    }
    // What starts something without being trusted goes through KDE, which asks.
    show(&i.path)
}

/// KDE does it: it shows how far it is, and asks when there is something of that name already.
fn kio(args: Vec<String>) -> bool {
    let argv: Vec<String> = ["kioclient".to_string()].into_iter().chain(args).collect();
    spawn("org.kde.kioclient", &argv, None, crate::desk::token())
}
/// The first free name of the kind `notes 2.txt`.
fn beside(p: &Path, taken: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let name = p.file_name()?.to_string_lossy().into_owned();
    // What follows the last dot in the name of a folder is no ending, and neither is all of `.bashrc`.
    let (stem, end) = match name.rfind('.') {
        Some(i) if i > 0 && !p.is_dir() => name.split_at(i),
        _ => (name.as_str(), ""),
    };
    (2..1000).map(|n| p.with_file_name(format!("{stem} {n}{end}"))).find(|p| !taken(p))
}
pub fn bring(files: &[String], to: &Path, cut: bool) -> bool {
    // Nothing goes into itself, or where it is already.
    let (here, files): (Vec<_>, Vec<_>) = files.iter().filter(|f| !to.starts_with(f)).partition(|f| Path::new(f).parent() == Some(to));
    // A copy beside the original needs a name of its own.
    if !cut {
        let mut taken = vec![];
        for f in here {
            if let Some(n) = beside(Path::new(f), |p| p.symlink_metadata().is_ok() || taken.contains(&p.to_path_buf())) {
                kio(vec!["copy".into(), file_uri(f), file_uri(&n.to_string_lossy())]);
                taken.push(n);
            }
        }
    }
    let files: Vec<String> = files.iter().map(|f| file_uri(f)).collect();
    if files.is_empty() {
        return false;
    }
    let _ = std::fs::create_dir_all(to);
    kio([if cut { "move" } else { "copy" }.to_string()].into_iter().chain(files).chain([file_uri(&to.to_string_lossy())]).collect())
}
pub fn trash(files: &[String]) -> bool {
    !files.is_empty() && kio(["move".to_string()].into_iter().chain(files.iter().map(|f| file_uri(f))).chain(["trash:/".to_string()]).collect())
}
/// Its new path, or nothing if there is something of that name, or it cannot be a name.
pub fn rename(path: &str, name: &str) -> Option<String> {
    let (from, name) = (Path::new(path), name.trim());
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return None;
    }
    let to = from.with_file_name(name);
    let c = |p: &Path| std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str())).ok();
    let (a, b) = (c(from)?, c(&to)?);
    // Somebody may make one of that name at this very moment.
    let done = unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) } == 0 || !to.exists() && std::fs::rename(from, &to).is_ok();
    done.then(|| to.to_string_lossy().into_owned())
}
/// A new folder with a name that is still free.
pub fn new_folder(name: &str) -> Option<String> {
    let dir = place();
    let _ = std::fs::create_dir_all(&dir);
    (1..1000).map(|n| dir.join(if n == 1 { name.to_string() } else { format!("{name} {n}") })).find(|p| std::fs::create_dir(p).is_ok()).map(|p| p.to_string_lossy().into_owned())
}
pub fn properties(files: &[String]) -> bool {
    let uris: Vec<String> = files.iter().map(|f| file_uri(f)).collect();
    Peer::session("org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1")
        .is_some_and(|p| p.ask("ShowItemProperties", &(uris, crate::desk::token().unwrap_or_default())).is_ok())
}
pub fn terminal() -> bool {
    let t = kde("kdeglobals", "General", "TerminalApplication").unwrap_or_else(|| "konsole".into());
    spawn("terminal", &entries::split(&t), Some(&place()), crate::desk::token())
}
/// One click opens, instead of two.
pub fn one_click() -> bool {
    kde("kdeglobals", "KDE", "SingleClick").as_deref() == Some("true")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_copy_beside_its_original_has_a_free_name() {
        let b = |p: &str, taken: &[&str]| beside(Path::new(p), |p| taken.iter().any(|t| Path::new(t) == p)).unwrap().to_string_lossy().into_owned();
        assert_eq!(b("/no/a.txt", &[]), "/no/a 2.txt");
        assert_eq!(b("/no/a.txt", &["/no/a 2.txt"]), "/no/a 3.txt");
        assert_eq!(b("/no/.bashrc", &[]), "/no/.bashrc 2");
        assert_eq!(b("/no/plain", &[]), "/no/plain 2");
    }
    #[test]
    fn the_folder_of_the_desktop() {
        assert_eq!(named("# x\nXDG_DESKTOP_DIR=\"$HOME/Schreibtisch\"\n"), Some(home().join("Schreibtisch")));
        assert_eq!(named("XDG_DESKTOP_DIR=\"/data/desk\""), Some("/data/desk".into()));
        assert_eq!(named("XDG_MUSIC_DIR=\"$HOME/x\""), None);
    }
    #[test]
    fn names_are_changed_but_never_taken() {
        let d = std::env::temp_dir().join(format!("smooth-folder-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = |n: &str| d.join(n).to_string_lossy().into_owned();
        std::fs::write(p("a"), "1").unwrap();
        std::fs::write(p("b"), "2").unwrap();
        assert_eq!(rename(&p("a"), "b"), None);
        assert_eq!(rename(&p("a"), "x/y"), None);
        assert_eq!(rename(&p("a"), " c "), Some(p("c")));
        assert_eq!(std::fs::read_to_string(p("b")).unwrap(), "2");
        // Not allowed to start anything, so it says what it is.
        std::fs::write(p("letter.desktop"), "[Desktop Entry]\nType=Application\nName=Letter.pdf\nExec=true\n").unwrap();
        let i = look(Path::new(&p("letter.desktop"))).unwrap();
        // Everything of root is trusted, which the tests may run as.
        assert_eq!(i.starts, trusted(Path::new(&p("letter.desktop"))));
        assert_eq!(i.name, if i.starts { "Letter.pdf" } else { "letter.desktop" });
        std::fs::remove_dir_all(&d).unwrap();
    }
}
