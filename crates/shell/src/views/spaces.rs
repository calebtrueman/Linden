//! The virtual desktops on the bar.
use super::bar::Flow;
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_platform::desk::Space;
use std::ops::Range;

const SLOT: f32 = 28.0;

/// What a desktop is called, also when nobody has given it a name.
pub fn name(st: &State, s: &Space) -> String {
    if !s.name.is_empty() {
        return s.name.clone();
    }
    let n = st.spaces.iter().position(|x| x.id == s.id).unwrap_or(0);
    tr("Desktop {}").replace("{}", &(n + 1).to_string())
}
/// Which of `n` are shown where only `room` fit: always the one in use, in the middle if possible.
fn shown(n: usize, here: usize, room: usize) -> Range<usize> {
    let from = here.saturating_sub(room / 2).min(n.saturating_sub(room));
    from..(from + room).min(n)
}
/// The one that is `by` further along, if there is one. The row has two ends.
pub fn next(st: &State, by: isize) -> Option<String> {
    let here = st.spaces.iter().position(|s| s.here)?;
    let to = here.checked_add_signed(by)?;
    st.spaces.get(to).map(|s| s.id.clone())
}

/// One number for each. With a single desktop there is nothing to tell, so nothing is there.
pub(super) fn island(f: &mut Flow, st: &State, ctx: Ctx) {
    let c = f.c;
    let n = st.spaces.len();
    if n < 2 {
        return;
    }
    let here = st.spaces.iter().position(|s| s.here).unwrap_or(0);
    let room = ((ctx.w * 0.14 / SLOT) as usize).clamp(3, 9);
    f.gap(6.0);
    for i in shown(n, here, room) {
        let s = &st.spaces[i];
        f.add(SLOT, |ui, r| {
            let q = r.center(SLOT - 2.0, 28.0);
            let label = name(st, s);
            ui.center(
                &(i + 1).to_string(),
                r,
                13.0,
                if s.here { 600 } else { 500 },
                if s.here {
                    c.text
                } else if s.used {
                    c.dim
                } else {
                    c.faint
                },
            );
            if s.here {
                // It glides to the next one.
                ui.out.sprites.push(Sprite { key: "here".into(), r: q, draw: Drawn::Dot(c.accent.alpha(0.28)), magnify: false });
            }
            let spot = ui.spot(q, &label, 13.0, if s.here { Act::Overview } else { Act::Space(s.id.clone()) });
            spot.role = Role::Radio(s.here);
            spot.alt = Act::Open(What::Menu(Menu::Space(s.id.clone())));
            // A click on the one in use shows everything there is.
            spot.tip = Some(if s.here { format!("{label} · {}", tr("All windows")) } else { label });
        });
    }
    f.gap(6.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state(n: usize, here: usize) -> State {
        let look = smooth_platform::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.spaces = (0..n).map(|i| Space { id: i.to_string(), here: i == here, ..Default::default() }).collect();
        st
    }
    #[test]
    fn the_one_in_use_is_always_shown() {
        for n in 2..=20 {
            for here in 0..n {
                let r = shown(n, here, 5);
                assert!(r.contains(&here) && r.len() == n.min(5) && r.end <= n, "{here} of {n}: {r:?}");
            }
        }
    }
    #[test]
    fn the_row_has_two_ends() {
        let st = state(3, 0);
        assert_eq!((next(&st, -1), next(&st, 1), next(&state(3, 2), 1)), (None, Some("1".into()), None));
        assert_eq!(next(&state(0, 0), 1), None);
    }
    #[test]
    fn a_single_desktop_takes_no_room() {
        use smooth_core::config::Island;
        let sh = smooth_compose::Gfx::fonts().unwrap();
        let ctx = Ctx { apps: 0, monitor: 0, w: 1366.0, h: 768.0 };
        let wide = |n, here| super::super::bar::size(&state(n, here), &sh, ctx, Island::Desktops).0;
        assert_eq!((wide(0, 0), wide(1, 0)), (0.0, 0.0));
        assert!(wide(2, 0) > 0.0);
        // It neither twitches when the desktop changes nor grows without end.
        assert_eq!((wide(4, 0), wide(20, 0)), (wide(4, 3), wide(12, 6)));
    }
    #[test]
    fn a_desktop_without_a_name_has_its_number() {
        let mut st = state(2, 0);
        st.spaces[0].name = "Work".into();
        assert_eq!((name(&st, &st.spaces[0]), name(&st, &st.spaces[1])), ("Work".into(), "Desktop 2".into()));
    }
}
