//! Right-click menus.
use crate::search;
use crate::state::*;
use crate::ui::*;
use smooth_compose::painter::Shared;
use smooth_core::i18n::tr;
use smooth_core::rect;
use smooth_core::removal::{self, Remove};
use smooth_core::stash::StashKind;

struct Item {
    glyph: char,
    label: String,
    act: Act,
    bad: bool,
}
const ROW: f32 = 34.0;
const GAP: f32 = 9.0;
/// Marks a line that only says something.
const QUESTION: char = ' ';
/// Leaves the place of the icon empty.
const NONE: char = '\0';
/// A menu does not scroll.
#[cfg(not(windows))]
const LONGEST: usize = 16;

/// Names what the uninstaller belongs to, which may be more than the app that was clicked.
pub fn question(st: &State, id: &str) -> String {
    let name = match st.app(id).map(|a| &a.remove) {
        Some(Remove::Entry(e)) => removal::title(&st.app_name(id), e),
        _ => st.app_name(id),
    };
    tr("Uninstall {}?").replace("{}", &name)
}
fn items(st: &State, monitor: isize, m: &Menu) -> Vec<Option<Item>> {
    let i = |glyph, label: &str, act| Some(Item { glyph, label: label.into(), act, bad: false });
    let bad = |glyph, label: &str, act| Some(Item { glyph, label: label.into(), act, bad: true });
    match m {
        Menu::App(id) => {
            let t = st.tasks.iter().find(|t| t.id == *id);
            let windows = st.windows_on(id, monitor).len();
            let open = windows > 0;
            let game = id.starts_with("steam:");
            let mut v = vec![];
            if open && !game {
                v.push(i(g::ADD, tr("New window"), Act::NewWindow(id.clone())));
            } else if !open {
                v.push(i(g::WINDOW, tr("Open"), Act::Launch(id.clone())));
            }
            if cfg!(windows) && !game {
                v.push(i(g::SHIELD, tr("Run as administrator"), Act::Admin(id.clone())));
            }
            v.extend(search::place(st, id).map(|(glyph, label, act)| i(glyph, label, act)));
            if windows > 1 {
                // The way to them without a mouse to hover with.
                v.push(i(g::APPS, tr("All windows"), Act::Windows(id.clone())));
            }
            #[cfg(not(windows))]
            if open {
                v.push(i(g::SCREEN, tr("Move to desktop"), Act::Open(What::Menu(Menu::Send(st.windows_on(id, monitor).iter().map(|w| w.hwnd).collect())))));
            }
            v.push(None);
            v.push(if t.is_some_and(|t| t.pinned) { i(g::UNPIN, tr("Unpin from the bar"), Act::Unpin(id.clone())) } else { i(g::PIN, tr("Pin to the bar"), Act::Pin(id.clone())) });
            v.push(if st.cfg.bar.icons.contains_key(id) { i(g::RESTART, tr("Original icon"), Act::ResetIcon(id.clone())) } else { i(g::PICTURE, tr("Change icon…"), Act::ChooseIcon(id.clone())) });
            v.push(i(g::HIDE, tr("Hide from the bar"), Act::HideApp(id.clone())));
            if open {
                v.push(None);
                v.push(i(g::CLOSE, if windows > 1 { tr("Close all windows") } else { tr("Close") }, Act::CloseApp(id.clone())));
                // Explorer is also the desktop.
                if !id.eq_ignore_ascii_case(smooth_core::tasks::EXPLORER) {
                    v.push(bad(g::STOP, tr("End task"), Act::EndTask(id.clone())));
                }
            }
            v
        }
        Menu::StartApp(id) => {
            let [run, pins, gone] = search::with_app(st, id);
            let mut v = vec![i(g::WINDOW, tr("Open"), Act::Launch(id.clone()))];
            v.extend(run.into_iter().map(|(glyph, label, act)| i(glyph, label, act)));
            v.push(None);
            v.extend(pins.into_iter().map(|(glyph, label, act)| i(glyph, label, act)));
            if !gone.is_empty() {
                v.push(None);
                v.extend(gone.into_iter().map(|(glyph, label, act)| bad(glyph, label, act)));
            }
            v
        }
        Menu::Uninstall(id) => {
            // The question comes first, right under the pointer, so a second click hits nothing.
            let first = Item { glyph: QUESTION, label: question(st, id), act: Act::None, bad: false };
            vec![Some(first), None, bad(g::DELETE, tr("Uninstall"), Act::Uninstall(id.clone())), i(g::CLOSE, tr("Cancel"), Act::None)]
        }
        Menu::File(path) => {
            vec![i(g::WINDOW, tr("Open"), Act::Url(path.clone())), i(g::FOLDER, tr("Show in folder"), Act::Reveal(path.clone())), i(g::COPY, tr("Copy the path"), Act::Copy(path.clone()))]
        }
        Menu::Bar => {
            let mut v = vec![];
            if st.update.newer().is_some() {
                v = vec![i(g::DOWNLOAD, tr("Update Smooth"), Act::Open(What::Update)), None];
            }
            v.extend([i(g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General))), i(g::APPS, tr("What is on the bar"), Act::Open(What::Settings(Page::Bar))), None]);
            #[cfg(not(windows))]
            v.extend([i(g::WINDOW, tr("All windows"), Act::Overview), i(g::ADD, tr("New desktop"), Act::NewSpace), None]);
            v.extend([i(g::SPEED, tr("Task Manager"), Act::Url("taskmgr.exe".into())), i(g::RESTART, tr("Restart Explorer"), Act::RestartExplorer), None, i(g::CLOSE, tr("Quit"), Act::Quit)]);
            v
        }
        #[cfg(not(windows))]
        Menu::Space(id) => vec![
            i(g::APPS, tr("All windows"), Act::Overview),
            None,
            i(g::ADD, tr("New desktop"), Act::NewSpace),
            i(g::DELETE, tr("Remove this desktop"), Act::RemoveSpace(id.clone())),
            None,
            i(g::SETTINGS, tr("What is on the bar"), Act::Open(What::Settings(Page::Bar))),
        ],
        #[cfg(not(windows))]
        Menu::Send(windows) => {
            use smooth_platform::desk::{self, To};
            // Where all of them are already, and only there, is marked.
            let on: Vec<Vec<String>> = windows.iter().filter_map(|w| desk::window(*w)).map(|w| w.desktops).collect();
            let there = |to: &[&String]| !on.is_empty() && on.iter().all(|d| d.iter().eq(to.iter().copied()));
            let line = |label: &str, here: bool, to: To| i(if here { g::CHECK } else { NONE }, label, if here { Act::None } else { Act::Send(windows.clone(), to) });
            let title = Item { glyph: QUESTION, label: tr("Move to desktop").into(), act: Act::None, bad: false };
            let mut v = vec![Some(title), None];
            if st.spaces.len() > 1 {
                v.extend(st.spaces.iter().take(LONGEST).map(|s| line(&super::spaces::name(st, s), there(&[&s.id]), To::Space(s.id.clone()))));
                v.push(line(tr("On all desktops"), there(&[]), To::Everywhere));
                v.push(None);
            }
            v.push(i(g::ADD, tr("New desktop"), Act::Send(windows.clone(), To::New)));
            v
        }
        Menu::Language => {
            let now = st.cfg.general.language.as_str();
            let line = |code: &str, label: &str| {
                let chosen = code.to_string();
                let act = Act::Set(std::rc::Rc::new(move |c: &mut smooth_core::config::Config| c.general.language = chosen.clone()));
                i(if now == code { g::CHECK } else { NONE }, label, act)
            };
            let mut v = vec![line(smooth_core::i18n::AUTO, tr("Auto"))];
            v.extend(smooth_core::i18n::locales().iter().map(|l| line(l.code, l.name())));
            v
        }
        #[cfg(not(windows))]
        Menu::Resolution(name) | Menu::Rate(name) => {
            use super::system::{rate_name, size_name};
            let Some(o) = st.setup.outputs.iter().find(|o| o.name == *name) else { return vec![] };
            let sizes = matches!(m, Menu::Resolution(_));
            let all = if sizes { o.sizes() } else { o.rates() };
            let now = o.now();
            let line = |m: &smooth_platform::setup::Mode| {
                let here = now.is_some_and(|n| if sizes { n.size == m.size } else { n.id == m.id });
                let act = if here { Act::None } else { Act::Setup(smooth_platform::setup::Cmd::Try(name.clone(), format!("mode.{}", m.id))) };
                i(if here { g::CHECK } else { NONE }, &if sizes { size_name(m) } else { rate_name(m) }, act)
            };
            all.into_iter().take(LONGEST).map(line).collect()
        }
        #[cfg(not(windows))]
        Menu::Opener(kind) => {
            let Some(d) = st.setup.defaults.iter().find(|d| d.kind == *kind) else { return vec![] };
            let line = |(id, name): &(String, String)| i(if *id == d.app { g::CHECK } else { NONE }, name, Act::Setup(smooth_platform::setup::Cmd::App(*kind, id.clone())));
            d.apps.iter().take(LONGEST).map(line).collect()
        }
        Menu::Power => vec![
            i(g::LOCK, tr("Lock"), Act::Session(Session::Lock)),
            i(g::MOON, tr("Sleep"), Act::Session(Session::Sleep)),
            i(g::SIGN_OUT, tr("Sign out"), Act::Session(Session::SignOut)),
            None,
            i(g::RESTART, tr("Restart"), Act::Session(Session::Restart)),
            i(g::POWER, tr("Shut down"), Act::Session(Session::ShutDown)),
        ],
        Menu::Tray(pid, key) => {
            let (glyph, label) = if st.cfg.bar.tray_pins.contains(key) { (g::UNPIN, tr("Unpin from the bar")) } else { (g::PIN, tr("Pin to the bar")) };
            let mut rows = vec![i(glyph, label, super::quick::toggle_pin(key.clone()))];
            if let Some(pid) = pid {
                rows.push(bad(g::STOP, tr("End task"), Act::EndProcess(*pid)));
            }
            rows
        }
        #[cfg(not(windows))]
        Menu::Desk(on) => {
            use crate::desktop::Do;
            let d = |glyph, label, what| i(glyph, label, Act::Desk(what));
            if on.chosen > 0 {
                let mut v = vec![d(g::WINDOW, tr("Open"), Do::Open), None, d(g::CUT, tr("Cut"), Do::Cut), d(g::COPY, tr("Copy"), Do::Copy)];
                if on.chosen == 1 {
                    v.push(d(g::EDIT, tr("Rename"), Do::Rename));
                }
                v.extend([bad(g::DELETE, tr("Move to trash"), Act::Desk(Do::Trash)), None, d(g::INFO, tr("Properties"), Do::Properties)]);
                return v;
            }
            let mut v = vec![d(g::ADD, tr("New folder"), Do::Folder)];
            if on.paste {
                v.push(d(g::PASTE, tr("Paste"), Do::Paste));
            }
            v.extend([
                d(g::CHECK, tr("Select all"), Do::All),
                d(g::APPS, tr("Sort by name"), Do::Sort),
                None,
                d(g::CODE, tr("Open terminal"), Do::Terminal),
                i(g::PICTURE, tr("Wallpaper"), Act::Url("ms-settings:background".into())),
                i(g::SCREEN, tr("Display"), Act::Url("ms-settings:display".into())),
                None,
                i(g::SETTINGS, tr("Settings"), Act::Open(What::Settings(Page::General))),
            ]);
            v
        }
        #[cfg(not(windows))]
        Menu::Program(key, path) => {
            // Down to the menu within the menu.
            let all = path.iter().try_fold(&st.tray_menu.1, |v, id| v.iter().find(|i| i.id == *id).map(|i| &i.items));
            let row = |x: &smooth_platform::tray::Item| {
                if x.line {
                    return None;
                }
                let glyph = if x.items.is_empty() { x.ticked.filter(|t| *t).map_or(NONE, |_| g::CHECK) } else { g::RIGHT };
                let act = if !x.enabled {
                    Act::None
                } else if x.items.is_empty() {
                    Act::Choose(key.clone(), x.id)
                } else {
                    Act::Open(What::Menu(Menu::Program(key.clone(), path.iter().copied().chain([x.id]).collect())))
                };
                i(glyph, &x.label, act)
            };
            all.into_iter().flatten().map(row).collect()
        }
        Menu::Stash(id) => {
            let Some(x) = st.stash.items.iter().find(|i| i.id == *id) else { return vec![] };
            let mut v = vec![
                i(g::PASTE, tr("Paste"), Act::Paste(*id)),
                i(g::COPY, tr("Copy"), Act::StashCopy(*id)),
                i(if x.pinned { g::UNPIN } else { g::PIN }, if x.pinned { tr("Unpin") } else { tr("Keep") }, Act::StashPin(*id)),
                None,
            ];
            match &x.kind {
                StashKind::Files(f) => {
                    if let Some(f) = f.first() {
                        v.push(i(g::WINDOW, tr("Open"), Act::Url(f.clone())));
                        v.push(i(g::FOLDER, tr("Show in folder"), Act::Reveal(f.clone())));
                    }
                }
                StashKind::Text(_) if x.link().is_some() => v.extend(x.link().map(|l| i(g::GLOBE, tr("Open link"), Act::Url(l.into())))),
                StashKind::Image(p) => {
                    v.extend([i(g::WINDOW, tr("Open"), Act::Url(p.clone())), i(g::EDIT, tr("Draw on it"), Act::Edit(p.clone())), i(g::FOLDER, tr("Show in folder"), Act::Reveal(p.clone()))])
                }
                _ => {}
            }
            if v.last().is_some_and(|l| l.is_some()) {
                v.push(None);
            }
            v.push(bad(g::DELETE, tr("Delete"), Act::StashDelete(*id)));
            v
        }
    }
}

pub fn size(st: &State, sh: &Shared, ctx: Ctx, m: &Menu) -> (f32, f32) {
    let v = items(st, ctx.monitor, m);
    let w = v.iter().flatten().map(|i| sh.measure(&i.label, 13.0, if i.glyph == QUESTION { 600 } else { 400 }, None).0 - if i.glyph == QUESTION { 28.0 } else { 0.0 });
    let w = w.fold(120.0, f32::max).min(320.0);
    (w.ceil() + 68.0, v.iter().map(|i| if i.is_some() { ROW } else { GAP }).sum::<f32>() + 14.0)
}

pub fn draw(ui: &mut Ui, m: &Menu) {
    let c = ui.c;
    let mut a = ui.p.area().inset(7.0, 7.0);
    for i in items(ui.st, ui.ctx.monitor, m) {
        let Some(i) = i else {
            let r = a.cut_top(GAP);
            ui.p.fill(rect(r.x + 8.0, r.cy() - 0.5, r.w - 16.0, 1.0), 0.0, c.line);
            continue;
        };
        let r = a.cut_top(ROW);
        if i.glyph == QUESTION {
            ui.text(&i.label, r.inset(11.0, 0.0), 13.0, 600, c.text);
            continue;
        }
        let off = matches!(i.act, Act::None);
        if !off {
            ui.spot(r, &i.label, 11.0, i.act);
        }
        let mut q = r.inset(11.0, 0.0);
        let col = if i.bad {
            c.bad
        } else if off {
            c.dim
        } else {
            c.text
        };
        let place = q.cut_left(16.0);
        if i.glyph != NONE {
            ui.p.icon(i.glyph, place, 14.0, if i.bad { c.bad } else { c.dim });
        }
        q.cut_left(12.0);
        ui.text(&i.label, q, 13.0, 400, col);
    }
}
