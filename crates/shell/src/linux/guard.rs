//! A second, tiny process that waits for the first one to end. However that happens, the panels and
//! shortcuts of Plasma come back.
use crate::win::runtime;
use smooth_platform::{keys, taskbar, util};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What a program that has panicked ends with.
pub const PANIC: u32 = 101;

/// Has to outlive whoever starts it, also when the desktop ends that program together with all it has started.
fn spawn(how: &str, pid: u32) {
    let Ok(exe) = std::env::current_exe() else { return };
    let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut c = Command::new("systemd-run");
    c.args(["--user", "--scope", "--quiet", "--collect", "--slice=session.slice"]).arg(&exe).args([how, &pid.to_string()]);
    let done = quiet(&mut c);
    // Without systemd it goes its own way.
    if let Err(_) | Ok(None) = done.map(|mut p| {
        std::thread::sleep(Duration::from_millis(150));
        matches!(p.try_wait(), Ok(None) | Err(_)).then_some(())
    }) {
        let _ = quiet(Command::new(exe).args([how, &pid.to_string()]));
    }
}
pub fn start() {
    let _ = std::fs::remove_file(runtime("crashed"));
    let pid = std::process::id();
    util::thread("guard", move || spawn("--watch", pid));
}
/// The same as `watch`; Windows needs a step in between.
pub fn detach(pid: u32) {
    watch(pid);
}
/// Leave word that this was no end on purpose.
pub fn crashed() {
    let _ = std::fs::write(runtime("crashed"), "");
}

/// The guard itself.
pub fn watch(pid: u32) {
    unsafe {
        // Closing the terminal it was started from does not take it along.
        libc::setsid();
        for s in [libc::SIGHUP, libc::SIGINT] {
            libc::signal(s, libc::SIG_IGN);
        }
    }
    let started = Instant::now();
    while !ended(pid, Duration::from_secs(3600)) {}
    // The next copy may be there already. It looks after the panels itself.
    if !running() {
        taskbar::restore();
    }
    let second = Duration::from_secs(1);
    std::thread::sleep(second * 2);
    // Come back after a crash, but not in circles, and not when somebody ended it on purpose.
    if runtime("crashed").exists() && started.elapsed() > second * 60 && !running() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = Command::new(exe).spawn();
        }
        return;
    }
    // KWin may be down, or just starting.
    for _ in 0..600 {
        if !taskbar::hidden() && !keys::taken_over() || running() {
            break;
        }
        std::thread::sleep(second);
        taskbar::restore();
    }
}
/// The user wants another shell than us: Plasma's own takes the place. The name stays ours until the end, since
/// systemd ends us the moment it is gone.
pub fn hand_over() {
    let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !quiet(Command::new("systemctl").args(["--user", "start", "--no-block", "smooth-fallback.service"])) {
        smooth_platform::host::stop();
        let _ = Command::new("setsid").args(["-f", "plasmashell", "--no-respawn", "--shell-plugin", "org.kde.plasma.desktop"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}
/// When the session ends all at once, nobody is left to give anything back. Then the next one begins with that.
pub fn tidy() {
    use smooth_platform::clothes;
    if clothes::worn() && !clothes::in_session() {
        if let Err(e) = clothes::undress() {
            eprintln!("the look of the programs could not be given back: {e}");
        }
    }
    let left = || taskbar::hidden() || keys::taken_over();
    if !crate::install::autostart() && !running() && left() {
        for _ in 0..20 {
            taskbar::restore();
            if !left() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// The lock on the file of this copy. Each data folder has its own.
fn lock() -> Option<OwnedFd> {
    let path = std::ffi::CString::new(runtime("lock").to_string_lossy().as_bytes()).ok()?;
    unsafe {
        let fd = libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC, 0o600);
        if fd < 0 {
            return None;
        }
        let fd = OwnedFd::from_raw_fd(fd);
        (libc::flock(fd.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0).then_some(fd)
    }
}
fn running() -> bool {
    lock().is_none()
}
/// `true` when this is the only instance using this data folder.
pub fn alone() -> bool {
    let Some(l) = lock() else { return false };
    // Kept until the process ends.
    std::mem::forget(l);
    true
}
/// Wait for a process to end, but not for longer than that.
pub fn ended(pid: u32, time: Duration) -> bool {
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) as i32;
        if fd < 0 {
            return true;
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let mut p = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        libc::poll(&mut p, 1, time.as_millis().min(i32::MAX as u128) as i32) > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_end_of_a_process_is_seen() {
        let mut p = Command::new("sleep").arg("0.2").spawn().unwrap();
        assert!(!ended(p.id(), Duration::from_millis(10)));
        assert!(ended(p.id(), Duration::from_secs(5)));
        let _ = p.wait();
        assert!(ended(p.id(), Duration::ZERO));
    }
}
