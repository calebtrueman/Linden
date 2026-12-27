//! Desktop entries and the icons they name: https://specifications.freedesktop.org.
use crate::image::Pixels;
use crate::util::{data_dirs, home, kde};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// `org.kde.konsole.desktop`
    pub id: String,
    pub file: PathBuf,
    pub name: String,
    /// What it is, `Web Browser`, and what else people may call it.
    pub kind: String,
    pub words: Vec<String>,
    pub icon: String,
    pub exec: String,
    pub dir: String,
    pub class: String,
    pub terminal: bool,
    /// It is a terminal itself.
    pub shell: bool,
    /// Not for the list of apps, but good to know where a window comes from.
    pub hidden: bool,
    /// The kinds of files and links it opens.
    pub mimes: Vec<String>,
}

/// The value in the language of the desktop, and else the plain one.
struct Local(Vec<String>);
impl Local {
    fn new() -> Local {
        let v = |k: &str| std::env::var(k).ok().filter(|s| !s.is_empty());
        let mut out = vec![];
        let all = v("LANGUAGE").into_iter().flat_map(|l| l.split(':').map(String::from).collect::<Vec<_>>());
        for l in all.chain(v("LC_ALL").or_else(|| v("LC_MESSAGES")).or_else(|| v("LANG"))) {
            let l = l.split('.').next().unwrap_or("").to_string();
            if let Some((short, _)) = l.split_once('_') {
                out.push(l.clone());
                out.push(short.to_string());
            } else if !l.is_empty() {
                out.push(l);
            }
        }
        Local(out)
    }
}

fn plain(s: &str) -> String {
    let (mut out, mut c) = (String::new(), s.chars());
    while let Some(x) = c.next() {
        match x {
            '\\' => match c.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                // The other ones mean something to `Exec`, which has its own rules.
                Some('\\') => out.push('\\'),
                Some(o) => out.extend(['\\', o]),
                None => {}
            },
            x => out.push(x),
        }
    }
    out
}

fn parse(id: &str, file: &Path, text: &str, lang: &Local) -> Option<Entry> {
    let mut inside = false;
    let mut all: HashMap<&str, &str> = HashMap::new();
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            if inside {
                break;
            }
            inside = l == "[Desktop Entry]";
        } else if inside && !l.starts_with('#') {
            if let Some((k, v)) = l.split_once('=') {
                all.entry(k.trim()).or_insert(v.trim());
            }
        }
    }
    let get = |k: &str| all.get(k).map(|v| plain(v)).unwrap_or_default();
    let local = |k: &str| lang.0.iter().find_map(|l| all.get(format!("{k}[{l}]").as_str())).map(|v| plain(v)).unwrap_or_else(|| get(k));
    if get("Type") != "Application" || get("Hidden") == "true" {
        return None;
    }
    let list = |k: &str| get(k).split(';').filter(|s| !s.is_empty()).map(String::from).collect::<Vec<_>>();
    let desk = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "KDE".into());
    let here = |v: &[String]| desk.split(':').any(|d| v.iter().any(|x| x == d));
    let (only, not) = (list("OnlyShowIn"), list("NotShowIn"));
    let hidden = get("NoDisplay") == "true" || !only.is_empty() && !here(&only) || here(&not);
    let try_exec = get("TryExec");
    if !try_exec.is_empty() && crate::util::which(&try_exec).is_none() {
        return None;
    }
    Some(Entry {
        id: id.into(),
        file: file.into(),
        name: local("Name"),
        kind: local("GenericName"),
        words: local("Keywords").split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(),
        icon: local("Icon"),
        exec: get("Exec"),
        dir: get("Path"),
        class: get("StartupWMClass"),
        terminal: get("Terminal") == "true",
        shell: get("Categories").split(';').any(|c| c == "TerminalEmulator"),
        hidden,
        mimes: list("MimeType"),
    })
}

fn collect(root: &Path, dir: &Path, lang: &Local, seen: &mut HashMap<String, Option<Entry>>, depth: u8) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = f.path();
        if p.is_dir() {
            if depth > 0 {
                collect(root, &p, lang, seen, depth - 1);
            }
        } else if p.extension().is_some_and(|e| e == "desktop") {
            // `kde/x.desktop` is known as `kde-x.desktop`.
            let id = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('/', "-");
            // Earlier folders win, also when all they say is that it is hidden.
            seen.entry(id).or_insert_with_key(|id| std::fs::read_to_string(&p).ok().and_then(|t| parse(id, &p, &t, lang)));
        }
    }
}
/// Everything there is, hidden ones included.
pub fn all() -> Vec<Entry> {
    let (lang, mut seen) = (Local::new(), HashMap::new());
    for d in folders() {
        collect(&d, &d, &lang, &mut seen, 3);
    }
    seen.into_values().flatten().collect()
}
pub fn folders() -> Vec<PathBuf> {
    data_dirs().into_iter().map(|d| d.join("applications")).collect()
}

static KNOWN: Mutex<Option<Vec<Entry>>> = Mutex::new(None);
/// Look again the next time somebody asks.
pub fn forget() {
    *KNOWN.lock().unwrap() = None;
    *THEME.lock().unwrap() = None;
}
pub fn with<T>(f: impl FnOnce(&[Entry]) -> T) -> T {
    let mut k = KNOWN.lock().unwrap();
    f(k.get_or_insert_with(all))
}
pub fn by_id(id: &str) -> Option<Entry> {
    if id.starts_with('/') && id.ends_with(".desktop") {
        return parse(id, Path::new(id), &std::fs::read_to_string(id).ok()?, &Local::new());
    }
    with(|v| v.iter().find(|e| e.id == id || e.id.strip_suffix(".desktop") == Some(id)).cloned())
}

/// The program an entry starts, without what is only there to start it.
pub fn program(exec: &str) -> String {
    let v = split(exec);
    let mut i = v.iter().peekable();
    if i.peek().is_some_and(|p| base(p) == "env") {
        i.next();
        while i.peek().is_some_and(|p| p.contains('=') || p.starts_with('-')) {
            i.next();
        }
    }
    i.next().cloned().unwrap_or_default()
}
fn base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}
/// Programs that start others, so that being started by them says nothing.
pub fn vague(program: &str) -> bool {
    let p = base(program);
    ["flatpak", "sh", "bash", "python", "python3", "java", "electron", "wine", "steam", "snap", "gjs", "kcmshell6", "systemsettings", "xdg-open", "perl", "ruby", "node", "bwrap"].contains(&p)
        || p.is_empty()
}
/// The entry a window belongs to, by what it calls itself and by its program.
pub fn owner(entries: &[Entry], app_id: &str, class: &str, exe: &str) -> Option<String> {
    let named = |n: &str| {
        let stem = |e: &Entry| e.id.strip_suffix(".desktop").unwrap_or(&e.id).to_string();
        let n = n.strip_suffix(".desktop").unwrap_or(n);
        if n.is_empty() {
            return None;
        }
        // The exact name, then the same with other letters, then what the entry says about its windows,
        // and last a name like `konsole` for `org.kde.konsole`.
        let tests: [&dyn Fn(&Entry) -> bool; 4] =
            [&|e| stem(e) == n, &|e| stem(e).eq_ignore_ascii_case(n), &|e| e.class.eq_ignore_ascii_case(n), &|e| stem(e).rsplit_once('.').is_some_and(|(_, last)| last.eq_ignore_ascii_case(n))];
        tests.iter().find_map(|t| entries.iter().filter(|e| t(e)).min_by_key(|e| e.hidden)).map(|e| e.id.clone())
    };
    named(app_id).or_else(|| named(class)).or_else(|| {
        if exe.is_empty() || vague(exe) {
            return None;
        }
        let same = |e: &&Entry| {
            let p = program(&e.exec);
            !vague(&p) && base(&p) == base(exe)
        };
        // Some are started by a script of another name, but `org.remmina.Remmina` is still `remmina`.
        entries.iter().filter(same).min_by_key(|e| (e.hidden, split(&e.exec).len())).map(|e| e.id.clone()).or_else(|| named(base(exe)))
    })
}

/// Words of a command line, as `Exec` quotes them.
pub fn split(s: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (vec![], String::new(), false, false);
    let mut c = s.chars();
    while let Some(x) = c.next() {
        match x {
            '"' => (quoted, any) = (!quoted, true),
            '\\' => word.extend(c.next()),
            ' ' | '\t' if !quoted => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            x => word.push(x),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}
/// What to run for an entry, without files.
pub fn command(e: &Entry) -> Vec<String> {
    let mut out = vec![];
    if e.terminal {
        let t = kde("kdeglobals", "General", "TerminalApplication").unwrap_or_else(|| "konsole".into());
        out.extend(split(&t));
        out.push("-e".into());
    }
    for w in split(&e.exec) {
        match w.as_str() {
            "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            "%i" if !e.icon.is_empty() => out.extend(["--icon".into(), e.icon.clone()]),
            "%i" => {}
            "%c" => out.push(e.name.clone()),
            "%k" => out.push(e.file.to_string_lossy().into_owned()),
            // Flatpak puts marks around the files, which must go with them.
            "@@" | "@@u" => {}
            w => {
                let mut w = w.to_string();
                for f in ["%f", "%F", "%u", "%U"] {
                    w = w.replace(f, "");
                }
                out.push(w.replace("%%", "%"));
            }
        }
    }
    out
}

// Icons.

struct Folder {
    path: PathBuf,
    size: u32,
    scale: u32,
    min: u32,
    max: u32,
    /// What is in it, as numbers made of the names, in order. Read when it is first needed.
    names: OnceLock<Vec<u32>>,
}
impl Folder {
    /// `false`: there is certainly no picture of that name. A theme has hundreds of folders, and asking the disk about
    /// each of them, for each kind of file, takes far longer than reading the picture.
    fn may_have(&self, name: &str) -> bool {
        let names = self.names.get_or_init(|| {
            let files = std::fs::read_dir(&self.path).into_iter().flatten().flatten().map(|f| f.file_name());
            let mut v: Vec<u32> = files.filter_map(|f| Some(number(f.to_str()?.rsplit_once('.')?.0))).collect();
            v.sort_unstable();
            v.dedup();
            v.shrink_to_fit();
            v
        });
        names.binary_search(&number(name)).is_ok()
    }
}
fn number(name: &str) -> u32 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    name.hash(&mut h);
    h.finish() as u32
}
struct Theme {
    folders: Vec<Folder>,
}
static THEME: Mutex<Option<Vec<Theme>>> = Mutex::new(None);

fn icon_roots() -> Vec<PathBuf> {
    let mut v = vec![home().join(".icons")];
    v.extend(data_dirs().into_iter().map(|d| d.join("icons")));
    v
}
fn themes() -> Vec<Theme> {
    let first = kde("kdeglobals", "Icons", "Theme").unwrap_or_else(|| "breeze".into());
    let mut names = vec![first];
    let mut out = vec![];
    let roots = icon_roots();
    let mut i = 0;
    while i < names.len() {
        let name = names[i].clone();
        i += 1;
        let Some(index) = roots.iter().find_map(|r| std::fs::read_to_string(r.join(&name).join("index.theme")).ok()) else { continue };
        let get = |g: &str, k: &str| crate::util::value(&index, g, k);
        let mut folders = vec![];
        let dirs = [get("Icon Theme", "Directories"), get("Icon Theme", "ScaledDirectories")].into_iter().flatten().collect::<Vec<_>>().join(",");
        // Read once, since looking for a group in a big file for every folder takes long.
        let mut groups: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
        let mut at = "";
        for l in index.lines() {
            if let Some(g) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                at = g;
            } else if let Some((k, v)) = l.split_once('=') {
                groups.entry(at).or_default().insert(k.trim(), v.trim());
            }
        }
        for d in dirs.split(',').map(str::trim).filter(|d| !d.is_empty()) {
            let n = |k: &str| groups.get(d).and_then(|g| g.get(k)).and_then(|v| v.parse::<u32>().ok());
            let size = n("Size").unwrap_or(48);
            let (min, max) = match groups.get(d).and_then(|g| g.get("Type")).copied().unwrap_or("Threshold") {
                "Scalable" => (n("MinSize").unwrap_or(size), n("MaxSize").unwrap_or(size)),
                "Fixed" => (size, size),
                _ => (size.saturating_sub(n("Threshold").unwrap_or(2)), size + n("Threshold").unwrap_or(2)),
            };
            for r in &roots {
                let path = r.join(&name).join(d);
                // The small pictures of files and folders have one colour and are meant for lists. Drawn for a finer
                // screen they have the size of the big ones, but still look like small ones.
                let small = n("Scale").unwrap_or(1) > 1 && ["mimetypes", "places"].iter().any(|k| d.contains(k));
                if path.is_dir() && !small {
                    folders.push(Folder { path, size, scale: n("Scale").unwrap_or(1), min, max, names: OnceLock::new() });
                }
            }
        }
        out.push(Theme { folders });
        for p in get("Icon Theme", "Inherits").unwrap_or_default().split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if !names.iter().any(|n| n == p) && p != "hicolor" {
                names.push(p.into());
            }
        }
        if i == names.len() && !names.iter().any(|n| n == "hicolor") {
            names.push("hicolor".into());
        }
    }
    out
}
/// The file of an icon by its name, for `px` pixels. `extra`: a folder a program brings along.
pub fn icon_file(name: &str, px: u32, extra: Option<&str>) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    // Some write `name.png`, which is against the rules.
    let name = [".png", ".svg", ".xpm"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(name);
    let find = |dir: &Path| ["svg", "png", "svgz"].iter().map(|e| dir.join(format!("{name}.{e}"))).find(|p| p.is_file());
    if let Some(d) = extra.filter(|d| d.starts_with('/')) {
        let d = Path::new(d);
        if let Some(p) = find(d) {
            return Some(p);
        }
        let mut best: Option<(u32, PathBuf)> = None;
        deep(d, 4, &mut |dir| {
            if let Some(p) = find(dir) {
                let n = p.to_string_lossy().split(['/', 'x']).filter_map(|s| s.parse::<u32>().ok()).max().unwrap_or(1);
                if best.as_ref().is_none_or(|b| n > b.0) {
                    best = Some((n, p));
                }
            }
        });
        if let Some((_, p)) = best {
            return Some(p);
        }
    }
    let mut t = THEME.lock().unwrap();
    let all = t.get_or_insert_with(themes);
    // An icon that came later is not in the lists, so whatever is not found is looked for once more in earnest.
    let known = all.iter().any(|t| t.folders.iter().any(|f| f.may_have(name)));
    for t in all {
        // As big as wanted, else the next bigger one, else the biggest.
        let mut best: Option<((bool, u32), PathBuf)> = None;
        for f in &t.folders {
            let (min, max, size) = (f.min * f.scale, f.max * f.scale, f.size * f.scale);
            let off = if (min..=max).contains(&px) {
                (false, 0)
            } else if size >= px {
                (false, size - px + 1)
            } else {
                (true, px - size)
            };
            if best.as_ref().is_some_and(|b| b.0 <= off) {
                continue;
            }
            if known && !f.may_have(name) {
                continue;
            }
            if let Some(p) = find(&f.path) {
                best = Some((off, p));
            }
        }
        if let Some((_, p)) = best {
            return Some(p);
        }
    }
    drop(t);
    data_dirs().iter().map(|d| d.join("pixmaps")).find_map(|d| find(&d))
}
fn deep(d: &Path, left: u8, f: &mut impl FnMut(&Path)) {
    f(d);
    if left > 0 {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
            deep(&p, left - 1, f);
        }
    }
}
/// Icons of one colour take it from the text around them, which here is always light on dark or the
/// other way round.
pub fn icon(name: &str, px: u32, extra: Option<&str>) -> Option<Pixels> {
    let p = icon_file(name, px, extra)?;
    let b = std::fs::read(&p).ok()?;
    if p.extension().is_some_and(|e| e == "svg" || e == "svgz") {
        if let Ok(t) = std::str::from_utf8(&b) {
            if t.contains("ColorScheme-Text") && name.ends_with("-symbolic") {
                return crate::image::svg(t.replace("#232629", "#eff0f1").as_bytes(), px);
            }
        }
        return crate::image::svg(&b, px);
    }
    crate::image::decode(&b, px).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(id: &str, exec: &str, class: &str) -> Entry {
        Entry { id: id.into(), exec: exec.into(), class: class.into(), ..Default::default() }
    }
    #[test]
    fn entries_are_read() {
        let l = Local(vec!["pl_PL".into(), "pl".into()]);
        let t = "#x\n[Desktop Entry]\nType=Application\nName=Files\nName[pl]=Pliki\nExec=dolphin %u\nIcon=system-file-manager\n[Desktop Action New]\nName=No\n";
        let e = parse("a.desktop", Path::new("/a.desktop"), t, &l).unwrap();
        assert_eq!((e.name.as_str(), e.icon.as_str(), e.hidden), ("Pliki", "system-file-manager", false));
        assert_eq!(command(&e), ["dolphin"]);
        assert!(parse("a", Path::new("/a"), "[Desktop Entry]\nType=Link\nName=x", &l).is_none());
        assert!(parse("a", Path::new("/a"), "[Desktop Entry]\nType=Application\nName=x\nNoDisplay=true", &l).unwrap().hidden);
    }
    #[test]
    fn commands_are_split_like_a_shell_would() {
        assert_eq!(split(r#"env A=1 "/opt/My App/x" --b=\"c d"#), ["env", "A=1", "/opt/My App/x", "--b=\"c", "d"]);
        assert_eq!(program("env A=1 /usr/bin/code --new"), "/usr/bin/code");
        let e = Entry { exec: "flatpak run --file-forwarding org.x @@u %U @@ 100%%".into(), ..Default::default() };
        assert_eq!(command(&e), ["flatpak", "run", "--file-forwarding", "org.x", "100%"]);
    }
    #[test]
    fn windows_find_their_app() {
        let v = [
            e("org.kde.konsole.desktop", "konsole", "konsole"),
            e("firefox.desktop", "/usr/bin/firefox %u", ""),
            e("code.desktop", "/usr/share/code/code %F", "Code"),
            e("x.desktop", "flatpak run a.b", ""),
            e("org.remmina.Remmina.desktop", "remmina-file-wrapper %U", ""),
        ];
        let o = |a: &str, c: &str, x: &str| owner(&v, a, c, x).unwrap_or_default();
        assert_eq!(o("org.kde.konsole", "", ""), "org.kde.konsole.desktop");
        assert_eq!(o("Konsole", "", ""), "org.kde.konsole.desktop");
        assert_eq!(o("code", "", ""), "code.desktop");
        assert_eq!(o("Code", "", ""), "code.desktop");
        assert_eq!(o("something", "", "/usr/lib64/firefox/firefox"), "firefox.desktop");
        assert_eq!(o("something", "", "/usr/bin/flatpak"), "");
        assert_eq!(o("", "", "/usr/bin/remmina"), "org.remmina.Remmina.desktop");
        assert_eq!(o("", "", "/usr/bin/pipewire"), "");
        assert_eq!(o("", "", ""), "");
    }
}
