# Smooth on Fedora

Smooth runs on Fedora with KDE Plasma 6 on Wayland. It is the same program as on Windows: the bar, the pill, Start and search,
Alt+Tab, the quick settings, the clipboard list and the settings are the same code. Only what talks to the system is different.
It does not work with GNOME, other desktops or an X11 session.

> **State: first version.** It has been tried in a Plasma 6 session without real hardware behind it. See [what is not
> tested](#not-tested) before you rely on it.

## Installing

```
sudo dnf install ./smooth-shell-0.6.0-1.x86_64.rpm
smooth --try        beside the panel of Plasma, no keys taken
smooth              the real thing
```

It is in the application menu as well. The welcome page and *Settings* can make it start with the session. `smooth --quit`
ends it, `smooth --restore` brings the panel back whatever happened, and `sudo dnf remove smooth-shell` removes it. Run
`smooth --uninstall` first if you also want your settings gone; they live in `~/.local/share/smooth`.

## Your panel always comes back

Smooth hides the panels at the edges of the screen and borrows the Windows key, Alt+Tab, Win+V and the others from Plasma. What they
were like is written down before. A second, tiny process waits for the first, and gives everything back when Smooth quits, crashes or
is killed. If the session itself is cut off, a small program at the next login (`smooth --tidy`) does it.

## What is different from Windows

| | |
|---|---|
| Updates | come with the package, not from inside |
| Volume of each app, sound devices | PulseAudio or PipeWire |
| Wi-Fi, Bluetooth, battery, power plan | NetworkManager, BlueZ, UPower and power-profiles-daemon |
| Brightness | the brightness service of Plasma |
| Music | every player that supports MPRIS |
| Icons in the background | everything that uses StatusNotifierItem; very old programs that only know the X11 tray do not show up |
| File search | Baloo, the index of Plasma |
| Screenshots | Spectacle |
| Night light | opens the settings page of Plasma, as on Windows |
| Running as administrator, Windows Security, casting | do not exist, so their buttons are not there |
| Window previews | are pictures that are refreshed a few times a second while you look at them |
| Screen readers | are not supported yet |

KWin only lets a program take pictures of windows, send a paste and list windows when its `.desktop` file asks for it. That is why
Smooth should be started from its package, or after `smooth --install`, and not from a build folder.

## Not tested

- Wi-Fi, Bluetooth, battery, power plans and laptop brightness, for want of the hardware.
- Real graphics cards: everything was drawn by the processor in the tests.
- Touch screens, input methods, games in full screen, ARM64.

## Building the package

```
sudo dnf install cargo gcc rpm-build pulseaudio-libs-devel libxkbcommon-devel
packaging/fedora/build.sh
```

The package is then in `target/rpm`. Rust 1.90 or newer is needed.

## How it is made

`crates/scene` stands in for the Windows compositor: the same surfaces, shadows and springs, drawn by the processor into one
Wayland layer-shell surface for each screen. Only what changed is drawn again, and nothing at all while nothing moves. The blur behind the
glass is the one of KWin. The files in the `linux` folders of `compose`, `platform` and `shell` have the same names and functions as their
Windows twins next to them.
