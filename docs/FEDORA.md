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

## As the whole shell

After installing the package there is a second session on the login screen: choose **Linden** instead of *Plasma*. In it
`plasmashell` does not run at all, and Smooth does its work:

- the **wallpaper**, one for each screen. The first time it is the one you had; change it in *System Settings* as before.
- the **desktop**: the files in your desktop folder, on the first screen. Drag them around or into folders, into and out of Dolphin,
  mark several with a frame, rename with F2, delete to the trash. The right button has the rest.
- **notifications** of all programs, Flatpaks included, with their buttons. Urgent ones stay until you have seen them, and a program
  that shows a presentation can ask for quiet.
- the **messages in the middle of the screen**: brightness, keyboard layout, touchpad and so on appear in the pill.
- the **clipboard** keeps what you copied after the program it came from has ended.

Plasma's *Welcome Center* does not open in this session, neither at the first login nor after an update. Nor do its requests for
donations and for its addition to the browser.

**On Fedora it is called Linden.** Files, folders, the package and its commands keep the name of the project this is based on, Smooth.

**Panels float beside the bar** here, so what you clicked stays in reach and a second click closes them. *Settings → Bar* has the way of
Windows, where they grow out of the bar. The clock opens a calendar of its own; the pill opens the home panel.

**Two typefaces**: headings are in Fraunces, everything else is in Inter, in the programs of KDE as well. Headings with letters that our
Fraunces does not have, such as Polish or Cyrillic ones, stay in Inter. A typeface of your own under *Settings → Appearance* replaces both.

**One look**: ivory on bark, or ink on linen, whatever the accent is. Text has seven sizes (11, 12, 13, 15, 20, 28 and 40), and what a view asks
for goes to the nearest one (`compose/linux/painter.rs`). The glass is less see-through than on Windows, so that everything on it can be read in
front of any picture; a test holds that at 4.5 to 1 (`shapes/color.rs`). *Tint* in the settings still changes how much shows through. Without a
picture to take the accent from, it is the green of a linden leaf, which is also the mark.

**Virtual desktops** have an island of their own as soon as there is more than one. It is bright on the one you are on, and pale where nothing is
open. A click goes there, and so does the wheel, one desktop at a time. The right button adds and removes desktops; removing one moves its windows
to the one beside it. *Move to desktop* is in the menu of every app on the bar, and in that of a single window under its preview: to a desktop, to a
new one or to all of them. A first second desktop comes from *New desktop* in the menu of the bar, from the search or with Win+Ctrl+D. If you had arranged
your bar before, the island stands next to the apps and the rest stays where it was; *Settings → Bar* takes it away for good.

**All windows at a glance** is the overview of KWin, with the desktops along it. Win+Tab opens it, as do the menu of the bar, the search and a click
on the desktop you are on. It needs a graphics card with OpenGL.

| | |
|---|---|
| Win+Tab | all windows and desktops |
| Win+Ctrl+← → | the desktop beside this one |
| Win+Ctrl+Shift+← → | the same, and the window comes along |
| Win+Ctrl+D | a new desktop |
| Ctrl+Alt+Del | lock, sleep, sign out, restart or shut down |

**Before the session ends you are asked**, if any program is still open on any desktop. The question names them. That goes for signing out, restarting and
shutting down, from the menus and the search, and when another program or the power button has Plasma ask. With nothing open it happens at once.

**All programs look like Smooth** in this session. Those of KDE wear its colours, light or dark and with the accent of the moment,
and every window that leaves its frame to the desktop gets one with round corners and quiet buttons. The colours follow at once
when you change them in the settings of Smooth. What you had chosen in Plasma is written down before
(`~/.local/share/smooth/look-before.json`) and is back when the session ends, also when Plasma's shell has to take over. If the
computer was switched off in the middle, that happens at the next login to *Plasma*. Colours, icons and window frames that you
change in *System Settings* during a session of Smooth do not last.

**The settings of the system are pages of Smooth**: display and night light, wallpaper, sound, network and Bluetooth, mouse and touchpad,
keyboard, power and sleep, and default apps. KWin and the services of Plasma still keep the values, so they are the same in both
sessions. A new resolution goes back by itself after 15 seconds unless you confirm it. What is needed less often, such as printers,
accounts, VPN and pairing a Bluetooth device, still opens the window of Plasma.
What is not installed is not offered: About this PC needs `kinfocenter`, and printers need the print manager of Plasma.

The Windows key opens the search of Smooth, so **Alt+Space** no longer opens KRunner. Alt+F2 still does: it can run any command.

**The lock screen looks like Smooth**, with your wallpaper, your accent and a pill that grows into the place for the password.
Locking and the check of the password are still those of Plasma, fingerprint reader included. If our screen does not load, that of
Plasma takes its place. Should you ever be stuck all the same: Ctrl+Alt+F3, log in, and `loginctl unlock-sessions` opens it.

KWin and the other services of Plasma stay what they were. Your panels and widgets are not touched
either; they are there again when you choose *Plasma* the next time.

If Smooth crashes, systemd starts it again. If that happens several times within a minute, or when you choose *Quit*, Plasma's own
shell takes over in the running session. Nothing about the ordinary *Plasma* session is changed by the package.

What the shell of Plasma has and Smooth does not:

- widgets on the desktop and activities;
- wallpapers that move or change by themselves, and other ways of fitting a picture than filling the screen;
- the common list of copies that are under way: Dolphin and others show a window of their own instead;
- answering a message from within the notification;
- input methods while renaming a file on the desktop.

The session needs the systemd start of Plasma, which Fedora uses. If you have switched that off, you get the ordinary shell.

## The login screen

The login screen belongs to the whole computer, so the package brings one but does not switch it on. It is a theme for SDDM:

```
sudo dnf install sddm sddm-wayland-plasma
sudo smooth-login on        from the next start of the computer
sudo smooth-login off       the one you had, likewise
```

It shows the wallpaper of whoever signed in last, if that was in the session of Smooth. For that, Smooth leaves a copy of the picture on
your first screen in `/var/lib/smooth-login`, where everybody who uses this computer can read it. The login screen you had stays
installed. If SDDM cannot start, it takes over by itself, and removing the package brings it back as well. Should the screen ever stay
empty, Ctrl+Alt+F3 has a login in text, where you can switch it off.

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
| Night light | is on the Display page of the settings |
| Running as administrator, Windows Security, casting | do not exist, so their buttons are not there |
| Window previews | are pictures that are refreshed a few times a second while you look at them |
| Screen readers | are not supported yet |

KWin only lets a program take pictures of windows, send a paste and list windows when its `.desktop` file asks for it. That is why
Smooth should be started from its package, or after `smooth --install`, and not from a build folder.

## Not tested

- Wi-Fi, Bluetooth, battery, power plans and laptop brightness, for want of the hardware.
- Graphics cards other than those of Intel.
- The *Smooth* session behind a real login screen. It was started, crashed, quit and ended with a real systemd, KWin and Plasma
  in a container.
- The icons and the wallpaper of that session on a screen with a scale such as 125 or 150 %.
- Touch screens, input methods, games in full screen, ARM64.

## Building the package

```
sudo dnf install cargo gcc rpm-build pulseaudio-libs-devel libxkbcommon-devel \
    cmake gcc-c++ extra-cmake-modules kdecoration-devel kf6-kcoreaddons-devel qt6-qtbase-devel
packaging/fedora/build.sh
```

The package is then in `target/rpm`. Rust 1.90 or newer is needed.

## How it is made

The frame of the windows is a small plugin for KWin, `packaging/fedora/frame`. It is the only part in C++, because KWin loads
nothing else. If it does not fit a newer KWin, that one uses its own frame.

The lock screen and the login screen are in `packaging/fedora/screens`. `Face.qml` is what you see, in both; `lock` and `login` connect
it to whoever checks the password. `words.py` takes their texts out of the translations when the package is built.

`crates/scene` stands in for the Windows compositor: the same surfaces, shadows and springs, drawn into one Wayland layer-shell surface for each screen. The graphics card does it through
OpenGL ES 3; without one, or with `SMOOTH_SOFTWARE=1`, the processor does. Only what changed is drawn again, and nothing at all while nothing moves. The blur behind the
glass is the one of KWin. The files in the `linux` folders of `compose`, `platform` and `shell` have the same names and functions as their
Windows twins next to them.
