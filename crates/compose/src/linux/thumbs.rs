//! Pictures of windows. On Windows they are live; here somebody else takes them, again and again while they are
//! on show, and hands them in with `give`.
use crate::painter::Bitmap;
use smooth_scene::{stage, Picture, Surface};
use smooth_shapes::Rect;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
struct Desk {
    pictures: HashMap<isize, Rc<Surface>>,
    /// By our window: which windows are on show there, where, and how round their corners are.
    shown: HashMap<isize, (Vec<(isize, Rect)>, f32)>,
}
thread_local!(static DESK: RefCell<Desk> = RefCell::default());

/// The windows that are on show now, each once.
pub fn wanted() -> Vec<isize> {
    DESK.with_borrow(|d| {
        let mut v: Vec<isize> = d.shown.values().flat_map(|(l, _)| l.iter().map(|x| x.0)).collect();
        v.sort_unstable();
        v.dedup();
        v
    })
}
/// A new picture of a window.
pub fn give(window: isize, b: &Bitmap) {
    DESK.with_borrow_mut(|d| {
        match d.pictures.get(&window) {
            Some(s) => s.repaint(b.w, b.h, |px| px.copy_from_slice(&b.pixels())),
            None => {
                d.pictures.insert(window, Surface::new(b.w, b.h, b.pixels()));
            }
        }
        d.shown.iter().filter(|(_, (l, _))| l.iter().any(|x| x.0 == window)).for_each(|(win, _)| d.put(*win));
    });
}
impl Desk {
    fn put(&self, win: isize) {
        let Some((list, radius)) = self.shown.get(&win) else { return stage(win).show(vec![]) };
        let one = |(id, at): &(isize, Rect)| {
            let s = self.pictures.get(id)?;
            let (w, h) = (s.size().0 as f32, s.size().1 as f32);
            let k = (at.w / w).min(at.h / h).min(1.0);
            let q = at.center((w * k).round(), (h * k).round());
            Some(Picture { surface: s.clone(), x: q.x.round(), y: q.y.round(), w: q.w, h: q.h, radius: *radius })
        };
        stage(win).show(list.iter().filter_map(one).collect());
    }
}

pub struct Thumbs {
    win: isize,
}

impl Thumbs {
    pub fn new(win: isize) -> Thumbs {
        Thumbs { win }
    }
    pub fn healthy(&self) -> bool {
        true
    }
    /// Whether exactly this list is on show.
    pub fn shows(&self, list: &[(isize, Rect)]) -> bool {
        DESK.with_borrow(|d| d.shown.get(&self.win).map_or(&[][..], |s| &s.0) == list)
    }
    pub fn recover(&mut self) {
        self.clear();
    }
    /// Show exactly these windows at these places, in pixels of our window. Each is fitted inside its place.
    pub fn show(&mut self, list: &[(isize, Rect)], radius: f32) {
        if self.shows(list) {
            return;
        }
        DESK.with_borrow_mut(|d| {
            d.shown.insert(self.win, (list.to_vec(), radius));
            d.put(self.win);
        });
    }
    /// Whether any of these windows is on show.
    pub fn any(&self, list: &[(isize, Rect)]) -> bool {
        DESK.with_borrow(|d| d.shown.get(&self.win).is_some_and(|s| s.0.iter().any(|p| list.iter().any(|l| l.0 == p.0))))
    }
    pub fn clear(&mut self) {
        DESK.with_borrow_mut(|d| {
            if d.shown.remove(&self.win).is_some() {
                d.put(self.win);
            }
            // Old pictures would only be in the way next time, and they are large.
            if d.shown.is_empty() {
                d.pictures.clear();
            }
        });
    }
}
impl Drop for Thumbs {
    fn drop(&mut self) {
        let _ = DESK.try_with(|d| d.try_borrow_mut().map(|mut d| d.shown.remove(&self.win)));
    }
}
