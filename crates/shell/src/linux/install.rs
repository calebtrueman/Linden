//! Everything written outside the data folder: starting with the session, and a copy of the program for those
//! who do not use the package. All of it belongs to the current user and can be undone.
use crate::claude::*;
use crate::win::{call, Call};
use smooth_core::brand;
use smooth_core::i18n::tr;
use smooth_platform::{taskbar, util, APP_ID};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use windows::core::{Error, Result};

type Done = Result<()>;

/// How the desktop knows the program, and what KWin lets it do.
const ENTRY: &str = include_str!("../../res/linux/io.github.fursonek.smooth.desktop");
const PICTURE: &[u8] = include_bytes!("../../res/linux/smooth.svg");
const OURS: &str = "/usr/bin/smooth";

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
fn wrong(m: impl std::fmt::Display) -> Error {
    Error::new(m.to_string())
}
fn entry() -> String {
    // A path with spaces has to be in quotes.
    let p = exe().to_string_lossy().into_owned();
    ENTRY.replace(OURS, &if p.contains(' ') { format!("\"{p}\"") } else { p })
}

/// At the start of the session nobody asks for the settings of a copy that is there already.
fn at_start(entry: &str) -> String {
    entry.lines().map(|l| if l.starts_with("Exec=") { format!("{l} --start\n") } else { format!("{l}\n") }).collect()
}
fn start_file() -> PathBuf {
    util::config_home().join("autostart").join(format!("{APP_ID}.desktop"))
}
pub fn autostart() -> bool {
    // The settings of Plasma switch it off by hiding it.
    std::fs::read_to_string(start_file()).is_ok_and(|t| !t.lines().any(|l| l.trim().eq_ignore_ascii_case("hidden=true")))
}
pub fn set_autostart(on: bool) -> Done {
    let f = start_file();
    if on {
        std::fs::create_dir_all(f.parent().unwrap()).map_err(wrong)?;
        std::fs::write(&f, at_start(&entry())).map_err(wrong)
    } else {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(wrong(e)),
            _ => Ok(()),
        }
    }
}

/// Where a copy goes that was not installed as a package.
fn home() -> PathBuf {
    util::home().join(".local/bin/smooth")
}
fn shortcut() -> PathBuf {
    util::data_home().join("applications").join(format!("{APP_ID}.desktop"))
}
fn picture() -> PathBuf {
    util::data_home().join("icons/hicolor/scalable/apps").join(format!("{APP_ID}.svg"))
}
/// Tell Plasma to look at the entries again, KWin's permissions among them.
fn announce() {
    let _ = Command::new("kbuildsycoca6").stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Copy this program to the user's programs, with an entry in the menu.
pub fn install() -> Done {
    let (from, to) = (exe(), home());
    if from == std::path::Path::new(OURS) {
        return Err(wrong(tr("Smooth is already installed")));
    }
    if from != to {
        if let Some(pid) = call(Call::Quit) {
            if !crate::guard::ended(pid, Duration::from_secs(6)) {
                return Err(wrong(tr("Smooth is still running")));
            }
        }
        std::fs::create_dir_all(to.parent().unwrap()).map_err(wrong)?;
        // Beside it first: a file that is running cannot be written to.
        let new = to.with_extension("new");
        std::fs::copy(&from, &new).and_then(|_| std::fs::rename(&new, &to)).map_err(wrong)?;
    }
    for (f, b) in [(shortcut(), ENTRY.replace(OURS, &to.to_string_lossy()).into_bytes()), (picture(), PICTURE.to_vec())] {
        std::fs::create_dir_all(f.parent().unwrap()).map_err(wrong)?;
        std::fs::write(f, b).map_err(wrong)?;
    }
    announce();
    if from != to {
        if autostart() {
            std::fs::write(start_file(), at_start(&ENTRY.replace(OURS, &to.to_string_lossy()))).map_err(wrong)?;
        }
        Command::new(&to).spawn().map_err(wrong)?;
    }
    Ok(())
}
/// The package has its version from elsewhere. Only what was written before `--start` was there is brought up to date.
pub fn refresh() {
    if autostart() && std::fs::read_to_string(start_file()).is_ok_and(|t| !t.contains(" --start\n")) {
        let _ = set_autostart(true);
    }
}

/// Undo all of it. Settings and lists are deleted only when the user says so.
pub fn uninstall() -> Done {
    if !ask(tr("Remove Smooth from this computer?")) {
        return Ok(());
    }
    if let Some(pid) = call(Call::Quit) {
        crate::guard::ended(pid, Duration::from_secs(6));
    }
    taskbar::restore();
    if claude_undo().is_ok() {
        // Both were only there to give the status line back.
        for f in [earlier_line(), before_us(&claude_settings())] {
            let _ = std::fs::remove_file(f);
        }
    }
    set_autostart(false)?;
    // A folder chosen by a variable may hold more than our files.
    let ours = std::env::var_os("SMOOTH_HOME").is_none() && util::data_dir().exists();
    if ours && ask(tr("Delete your settings, notes and lists too?")) {
        let _ = std::fs::remove_dir_all(util::data_dir());
    } else if ours {
        smooth_core::store::forget(&util::data_dir());
    }
    for f in [shortcut(), picture(), home()] {
        let _ = std::fs::remove_file(f);
    }
    announce();
    if std::path::Path::new(OURS).exists() {
        // Only the package manager can take the rest away.
        println!("sudo dnf remove smooth-shell");
    }
    println!("{}", tr("Smooth has been removed."));
    Ok(())
}
fn ask(text: &str) -> bool {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() {
        eprint!("{text} [y/N] ");
        let mut s = String::new();
        return std::io::stdin().read_line(&mut s).is_ok() && s.trim().eq_ignore_ascii_case("y");
    }
    Command::new("kdialog").args(["--title", brand::name(), "--yesno", text]).status().is_ok_and(|s| s.success())
}

pub fn failed(e: &Error) {
    eprintln!("{}: {e}", brand::name());
    if std::env::var_os("SMOOTH_TEST").is_none() {
        let _ = Command::new("kdialog").args(["--title", brand::name(), "--error", &e.message()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}
