//! Finding files by name, through the index of Plasma, and where that is switched off by looking.
use crate::Result;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: String,
    pub path: String,
    pub folder: bool,
}
fn hit(p: &Path) -> Option<Hit> {
    Some(Hit { name: p.file_name()?.to_string_lossy().into_owned(), path: p.to_string_lossy().into_owned(), folder: p.is_dir() })
}
fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(|w| w.to_lowercase()).collect()
}
fn fits(name: &str, words: &[String]) -> bool {
    let n = name.to_lowercase();
    words.iter().all(|w| n.contains(w))
}
/// Hidden folders, and those full of what programs have made.
fn of_no_use(p: &Path) -> bool {
    p.components().any(|c| {
        let c = c.as_os_str().to_string_lossy();
        c.starts_with('.') && c.len() > 1 || ["node_modules", "__pycache__", "target"].contains(&c.as_ref())
    })
}

/// Files and folders of the user whose name contains every word of `query`.
pub fn search(query: &str, max: usize) -> Result<Vec<Hit>> {
    let w = words(query);
    if w.is_empty() {
        return Ok(vec![]);
    }
    let home = crate::util::home();
    let mut out: Vec<Hit> = vec![];
    let asked = w.iter().map(|w| format!("filename:\"{}\"", w.replace(['"', '\\'], ""))).collect::<Vec<_>>().join(" AND ");
    if let Ok(o) = Command::new("baloosearch6").args(["-l", "200", "-d"]).arg(&home).arg(asked).output() {
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            let p = Path::new(l.trim());
            let inside = p.strip_prefix(&home).unwrap_or(p);
            if p.is_absolute() && !of_no_use(inside) && p.exists() {
                out.extend(hit(p).filter(|h| fits(&h.name, &w)));
            }
        }
    }
    // The index knows nothing while it is being made, or when it is switched off.
    if out.is_empty() {
        out = look(&home, &w, 200, Duration::from_millis(400));
    }
    rank(&mut out, &w);
    out.truncate(max);
    Ok(out)
}
fn rank(v: &mut [Hit], w: &[String]) {
    v.sort_by_key(|h| (!h.name.to_lowercase().starts_with(&w[0]), h.path.matches('/').count(), h.name.len()));
}
/// Look through folders, the nearest first, for as long as somebody would wait.
fn look(root: &Path, w: &[String], max: usize, time: Duration) -> Vec<Hit> {
    let since = Instant::now();
    let mut next: std::collections::VecDeque<PathBuf> = [root.to_path_buf()].into();
    let mut out = vec![];
    while let Some(d) = next.pop_front() {
        for f in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = f.path();
            if of_no_use(Path::new(&f.file_name())) {
                continue;
            }
            if fits(&f.file_name().to_string_lossy(), w) {
                out.extend(hit(&p));
            }
            // Links could lead in circles.
            if f.file_type().is_ok_and(|t| t.is_dir()) {
                next.push_back(p);
            }
        }
        if out.len() >= max || since.elapsed() > time {
            break;
        }
    }
    out
}
/// The same on other disks.
pub fn elsewhere(query: &str, max: usize) -> Vec<Hit> {
    let w = words(query);
    if w.is_empty() {
        return vec![];
    }
    let home = crate::util::home();
    let mut out = vec![];
    for d in crate::stats::disks().into_iter().map(|d| PathBuf::from(crate::stats::place(d.letter))) {
        if d != Path::new("/") && !home.starts_with(&d) {
            out.extend(look(&d, &w, 50, Duration::from_millis(300)));
        }
    }
    rank(&mut out, &w);
    out.truncate(max);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_word_counts() {
        let w = words("Tax 2026");
        assert!(fits("2026 my TAX return.pdf", &w));
        assert!(!fits("tax 2025.pdf", &w));
        assert!(of_no_use(Path::new("a/.git/x")) && !of_no_use(Path::new("Documents/x.txt")));
    }
    #[test]
    fn folders_are_searched() {
        let d = std::env::temp_dir().join(format!("smooth-files-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a/.hidden")).unwrap();
        for f in ["a/Report one.txt", "a/.hidden/report two.txt"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        let v = look(&d, &words("report"), 10, Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(v.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(), ["Report one.txt"]);
    }
}
