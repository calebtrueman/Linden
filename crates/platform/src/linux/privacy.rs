//! Who listens and who watches.
use crate::{apps, audio, Post};
use std::sync::mpsc::channel;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct InUse {
    /// Programs or apps.
    pub microphone: Vec<String>,
    pub camera: Vec<String>,
}

/// The programs that have a camera open. PipeWire looks after cameras, too: then it is named, as nobody else can be.
fn cameras() -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for pid in std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|f| f.file_name().to_str()?.parse::<u32>().ok()) {
        let open =
            std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten().filter_map(|f| std::fs::read_link(f.path()).ok()).any(|p| p.to_string_lossy().starts_with("/dev/video"));
        if open {
            let app = apps::of_process(pid);
            // It keeps them open to know what they can do.
            if !app.ends_with("/wireplumber") && !out.contains(&app) {
                out.push(app);
            }
        }
    }
    out
}
fn videos() -> Vec<std::path::PathBuf> {
    std::fs::read_dir("/dev").into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.to_string_lossy().starts_with("/dev/video")).collect()
}

/// Reports now and on every change - sleeps in between.
pub fn watch(post: Post<InUse>) {
    let (tx, rx) = channel::<()>();
    let cam = tx.clone();
    crate::util::thread("camera", move || unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        if fd < 0 {
            return;
        }
        let add = |p: &std::path::Path, what: u32| {
            if let Ok(p) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) {
                libc::inotify_add_watch(fd, p.as_ptr(), what);
            }
        };
        // Cameras come and go with their cables.
        add("/dev".as_ref(), libc::IN_CREATE | libc::IN_DELETE);
        let mut b = [0u8; 8192];
        loop {
            for v in videos() {
                add(&v, libc::IN_OPEN | libc::IN_CLOSE);
            }
            if libc::read(fd, b.as_mut_ptr() as _, b.len()) <= 0 || cam.send(()).is_err() {
                return;
            }
        }
    });
    crate::util::thread("privacy", move || {
        let ears = tx.clone();
        let mut ears = audio::Ears::new(move || {
            let _ = ears.send(());
        })
        .ok();
        let mut last = None;
        loop {
            let now = InUse { microphone: ears.as_mut().map(|e| e.recording()).unwrap_or_default(), camera: if videos().is_empty() { vec![] } else { cameras() } };
            if last.as_ref() != Some(&now) {
                last = Some(now.clone());
                post(now);
            }
            if rx.recv().is_err() {
                return;
            }
            // Programs open things several times when they start.
            std::thread::sleep(Duration::from_millis(300));
            while rx.try_recv().is_ok() {}
        }
    });
}
