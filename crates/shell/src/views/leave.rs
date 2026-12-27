//! Leaving: what to do with the computer, and the question before it when programs are still open.
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};

const PAD: f32 = 28.0;
const TILE: (f32, f32) = (122.0, 96.0);
const GAP: f32 = 10.0;
const APP: f32 = 30.0;
/// More open programs than this are only counted.
const LISTED: usize = 6;

/// All ways to leave: glyph, name, what it does.
pub const WAYS: [(char, &str, Session); 5] = [
    (g::LOCK, "Lock", Session::Lock),
    (g::MOON, "Sleep", Session::Sleep),
    (g::SIGN_OUT, "Sign out", Session::SignOut),
    (g::RESTART, "Restart", Session::Restart),
    (g::POWER, "Shut down", Session::ShutDown),
];

/// Whether programs end with it, and with them whatever is not saved.
pub fn ends(s: Session) -> bool {
    matches!(s, Session::SignOut | Session::Restart | Session::ShutDown)
}
fn question(s: Session) -> &'static str {
    match s {
        Session::Restart => tr("Restart now?"),
        Session::ShutDown => tr("Shut down now?"),
        _ => tr("Sign out now?"),
    }
}
/// What the panel is called.
pub fn title(s: Option<Session>) -> &'static str {
    s.map_or(tr("Power"), question)
}

/// Lines of the list, and how many programs did not fit into it.
fn lines(st: &State) -> (usize, usize) {
    match st.open_apps.len() {
        n if n > LISTED => (LISTED, n + 1 - LISTED),
        n => (n.max(1), 0),
    }
}

pub fn size(st: &State, ctx: Ctx, s: Option<Session>) -> (f32, f32) {
    let (w, h) = match s {
        None => (2.0 * PAD + 5.0 * TILE.0 + 4.0 * GAP, 2.0 * PAD + 48.0 + TILE.1),
        Some(_) => (420.0, 2.0 * PAD + 34.0 + 50.0 + lines(st).0 as f32 * APP + 22.0 + 40.0),
    };
    (w.min(ctx.w - 24.0), h.min(ctx.h - 90.0))
}

pub fn draw(ui: &mut Ui, s: Option<Session>) {
    let a = ui.p.area().inset(PAD, PAD);
    match s {
        None => choose(ui, a),
        Some(s) => ask(ui, a, s),
    }
}

fn choose(ui: &mut Ui, mut a: Rect) {
    let c = ui.c;
    ui.text(title(None), a.cut_top(30.0), 20.0, 600, c.text);
    a.cut_top(18.0);
    for ((glyph, name, s), r) in WAYS.into_iter().zip(a.columns(WAYS.len(), GAP)) {
        ui.card(r);
        ui.spot(r, tr(name), 16.0, Act::Session(s));
        ui.p.icon(glyph, rect(r.x, r.y + 20.0, r.w, 28.0), 22.0, c.text);
        ui.center(tr(name), rect(r.x + 4.0, r.bottom() - 36.0, r.w - 8.0, 20.0), 12.5, 400, c.dim);
    }
}

fn ask(ui: &mut Ui, mut a: Rect, s: Session) {
    let (st, c) = (ui.st, ui.c);
    ui.text(question(s), a.cut_top(34.0), 20.0, 600, c.text);
    let mut foot = a.cut_bottom(40.0);
    a.cut_bottom(22.0);
    let about = a.cut_top(50.0);
    if st.open_apps.is_empty() {
        ui.text(tr("No windows"), rect(about.x, about.y, about.w, 22.0), 13.0, 400, c.dim);
    } else {
        ui.para(tr("These programs are still open. What is not saved in them may be lost."), about, 13.0, c.dim);
        let (n, more) = lines(st);
        for (i, id) in st.open_apps.iter().take(n).enumerate() {
            let mut r = a.cut_top(APP);
            if more > 0 && i + 1 == n {
                ui.text(&format!("+{more}"), r.inset(32.0, 0.0), 13.0, 600, c.dim);
                break;
            }
            ui.picture(&IconRef::App(id.clone()), r.cut_left(22.0).center(20.0, 20.0));
            r.cut_left(10.0);
            ui.text(&st.app_name(id), r, 13.0, 400, c.text);
        }
    }
    let (glyph, name, _) = WAYS.into_iter().find(|w| w.2 == s).unwrap();
    let w = (ui.p.measure(tr(name), 13.0, 600) + 58.0).max(130.0);
    let yes = foot.cut_right(w);
    foot.cut_right(8.0);
    let w = (ui.p.measure(tr("Cancel"), 13.0, 600) + 36.0).max(100.0);
    // First in the order of the keyboard, as it harms nobody.
    ui.button(foot.cut_right(w), None, tr("Cancel"), Kind::Normal, Act::Close);
    ui.button(yes, Some(glyph), tr(name), Kind::Primary, Act::Leave(s));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_long_list_is_cut_short_and_nothing_is_forgotten() {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        let mut with = |n: usize| {
            st.open_apps = (0..n).map(|i| i.to_string()).collect();
            lines(&st)
        };
        assert_eq!((with(0), with(1), with(6)), ((1, 0), (1, 0), (6, 0)));
        // Five by name, and the last line counts the other two.
        assert_eq!(with(7), (6, 2));
    }
    #[test]
    fn only_what_ends_programs_is_asked_about() {
        assert_eq!(WAYS.map(|w| ends(w.2)), [false, false, true, true, true]);
    }
}
