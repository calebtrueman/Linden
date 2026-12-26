//! Dragging something from the stash into another program. From the moment it begins the compositor leads the
//! pointer and shows the picture; it only tells how it ended.
use crate::jobs::{Link, Msg};
use smooth_compose::Bitmap;
use smooth_platform::util::file_uri;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// What is being dragged.
pub enum Load {
    Files(Vec<String>),
    Text(String),
}

/// One of ours is under way, so our own windows do not want it.
pub static OURS: AtomicBool = AtomicBool::new(false);

/// Begin, while the button is down. The answer is `Msg::Taken`; `false` if there will be none.
pub fn start(link: &Link, load: Load, look: &Bitmap) -> bool {
    let text = |s: String| {
        let s = Arc::new(s.into_bytes());
        ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"].map(|k| (k, s.clone()))
    };
    let data = match load {
        Load::Files(f) => {
            let uris: String = f.iter().map(|p| file_uri(p) + "\r\n").collect();
            [("text/uri-list", Arc::new(uris.into_bytes()))].into_iter().chain(text(f.join("\n"))).collect()
        }
        Load::Text(t) => text(t).to_vec(),
    };
    OURS.store(true, Relaxed);
    let link = Mutex::new(link.clone());
    let done = move |yes| {
        OURS.store(false, Relaxed);
        link.lock().unwrap().send(Msg::Taken(yes));
    };
    let ok = crate::win::drag(data, look, Box::new(done));
    if !ok {
        OURS.store(false, Relaxed);
    }
    ok
}
