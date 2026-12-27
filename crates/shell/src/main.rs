#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// The compositor for systems without one of their own has the names Windows gives it.
#[cfg(not(windows))]
extern crate smooth_scene as windows;
#[cfg(not(windows))]
extern crate smooth_scene as windows_numerics;

mod acts;
mod app;
mod claude;
mod clips;
#[cfg(not(windows))]
#[path = "linux/desktop.rs"]
mod desktop;
#[cfg_attr(not(windows), path = "linux/drop.rs")]
mod drop;
mod ev;
#[cfg(not(windows))]
#[path = "linux/eyes.rs"]
mod eyes;
#[cfg_attr(not(windows), path = "linux/guard.rs")]
mod guard;
mod icons;
mod input;
#[cfg_attr(not(windows), path = "linux/install.rs")]
mod install;
mod jobs;
mod layout;
mod overlay;
#[cfg_attr(not(windows), path = "linux/pick.rs")]
mod pick;
mod render;
mod search;
mod state;
mod surface;
#[cfg_attr(not(windows), path = "linux/take.rs")]
mod take;
mod ui;
#[cfg_attr(not(windows), path = "linux/uia.rs")]
mod uia;
#[cfg_attr(not(windows), path = "linux/update.rs")]
mod update;
mod views;
#[cfg_attr(not(windows), path = "linux/win.rs")]
mod win;

use smooth_platform::{taskbar, util};
use std::time::{Duration, Instant};

#[cfg(windows)]
const HELP: &str = "smooth [option]
  (nothing)     start, or open the settings of the running copy
  --try         start beside the Windows taskbar: nothing is hidden, no keys are taken
  --quit        end the running copy
  --restore     bring the Windows taskbar back
  --install     copy to your programs, with a shortcut
  --uninstall   remove that copy
  --version";

#[cfg(not(windows))]
const HELP: &str = "smooth [option]
  (nothing)     start, or open the settings of the running copy
  --try         start beside the panel of Plasma: nothing is hidden, no keys are taken
  --start       start, unless it runs already
  --shell       be the shell of the session: with a wallpaper and a desktop, in place of plasmashell
  --quit        end the running copy
  --restore     bring the panels and shortcuts of Plasma back
  --install     copy to ~/.local/bin, with an entry in the menu; not needed after installing the package
  --uninstall   remove what was set up for you, and that copy
  --version";

/// How long to wait for Explorer where there is nothing else to do.
const PATIENCE: Duration = Duration::from_secs(2);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map_or("", |s| s.as_str());
    let first = arg(0);
    if matches!(first, "--render" | "--help" | "-h" | "/?" | "--version") {
        // A program without a console can still write to the one it was started from.
        #[cfg(windows)]
        let _ = unsafe { windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS) };
    }
    let end = |r: windows::core::Result<()>| {
        if let Err(e) = r {
            install::failed(&e);
            std::process::exit(1);
        }
    };
    #[cfg(windows)]
    let _ = unsafe { windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    smooth_core::i18n::set_language(util::system_look().language);
    match first {
        "" | "--try" => run(first),
        #[cfg(not(windows))]
        "--start" | "--shell" => run(first),
        "--render" => {
            if let Err(e) = render::run(&args[1..]) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        "--guard" => guard::detach(arg(1).parse().unwrap_or(0)),
        "--watch" => guard::watch(arg(1).parse().unwrap_or(0)),
        "--handover" => update::hand_over(arg(1).parse().unwrap_or(0), arg(2), &args[3.min(args.len())..]),
        "--restore" => taskbar::restore(),
        // At every login: whoever was cut off by the end of the last session is given their shortcuts back.
        #[cfg(not(windows))]
        "--tidy" => guard::tidy(),
        // Around a session of Smooth: its look for all programs, and the user's own again.
        #[cfg(not(windows))]
        "--dress" | "--undress" => {
            let done = if first == "--dress" { app::dress() } else { smooth_platform::clothes::undress() };
            if let Err(e) = done {
                eprintln!("{}: {e}", smooth_core::APP);
                std::process::exit(1);
            }
        }
        "--quit" => {
            // Come back only when it is gone, so that whatever follows can start a new one.
            if let Some(pid) = win::call(win::Call::Quit) {
                guard::ended(pid, Duration::from_secs(10));
            }
        }
        "--install" => end(install::install()),
        "--uninstall" => end(install::uninstall()),
        "--claude-statusline" => claude::claude_line(),
        "--version" => println!("{} {}", smooth_core::APP, env!("CARGO_PKG_VERSION")),
        "--help" | "-h" | "/?" => println!("{HELP}"),
        other => {
            eprintln!("unknown option: {other}\n{HELP}");
            std::process::exit(2);
        }
    }
}

fn run(first: &str) {
    let (trial, shell) = (first == "--try", first == "--shell");
    let since = Instant::now();
    while !guard::alone() {
        // The other copy may be about to end. Then this one takes its place.
        if first == "--start" {
            return;
        }
        // The shell needs the place, and does not ask for the settings.
        match win::call(if shell { win::Call::Quit } else { win::Call::Show }) {
            Some(pid) if !guard::ended(pid, Duration::from_millis(1500)) => return,
            _ if since.elapsed() > Duration::from_secs(5) => return,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let var = |k: &str| std::env::var(k).ok();
    let screens = var("SMOOTH_SCREEN").map_or(0, |s| s.split(',').filter_map(|n| n.trim().parse::<u32>().ok()).filter(|n| *n < 32).fold(0, |bits, n| bits | 1 << n));
    let how = app::Run { trial, shell, hands_off: var("SMOOTH_TEST").is_some(), screens };
    #[cfg(not(windows))]
    {
        smooth_compose::painter::warm();
        if shell {
            install::refresh();
        }
    }
    // The shell is looked after by systemd.
    if !trial && !shell {
        // A copy that did not end properly may have left the taskbar hidden.
        taskbar::give_back(PATIENCE);
        guard::start();
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let text = format!("{} {}\n{p}\n{}\n", smooth_core::APP, env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        let _ = std::fs::write(util::data_dir().join("crash.txt"), text);
        before(p);
    }));
    match std::panic::catch_unwind(|| app::start(how)) {
        #[cfg(not(windows))]
        Ok(r) if shell => match r {
            // Whoever started it starts it again.
            Ok(()) if win::broken() => std::process::exit(1),
            Ok(()) if !win::session_ends() => guard::hand_over(),
            Ok(()) => {}
            Err(e) => {
                eprintln!("{}: {e}", smooth_core::APP);
                std::process::exit(1);
            }
        },
        #[cfg(not(windows))]
        Err(_) if shell => {
            smooth_platform::keys::restore();
            std::process::exit(guard::PANIC as i32);
        }
        #[cfg(not(windows))]
        Ok(Ok(())) if win::broken() => {
            // The compositor has crashed, or the session is over. The guard finds out which.
            guard::crashed();
        }
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            taskbar::give_back(PATIENCE);
            install::failed(&e);
            std::process::exit(1);
        }
        Err(_) => {
            taskbar::give_back(PATIENCE);
            #[cfg(not(windows))]
            guard::crashed();
            std::process::exit(guard::PANIC as i32);
        }
    }
}
