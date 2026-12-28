<h1 align="center">Linden</h1>
<p align="center">A desktop shell for Fedora with KDE Plasma 6: a floating bar of glass islands, and one pill that grows into whatever you need.</p>
<p align="center"><a href="#installing">Install</a> · <a href="https://github.com/calebtrueman/Linden/releases/latest">Download</a> · <a href="CHANGELOG.md">What is new</a></p>

![Dark theme: Start below the bar](docs/images/dark.jpg)

Linden takes the place of Plasma's panel, launcher, Alt+Tab, quick settings, notifications, desktop and lock screen. KWin and the
services of Plasma keep working underneath, so your programs, networks and settings stay what they were. It is one native program
written in Rust and drawn by the graphics card. No browser engine, no telemetry, no account.

It is based on [Smooth](https://github.com/fursonek/smooth), a shell for Windows 11 by fursonek. Linden is only for Fedora with KDE Plasma.

> **State: early.** It is in use on one laptop, a ThinkPad T480 with Fedora 45. Expect rough edges, and see
> [what is not tested](docs/FEDORA.md#not-tested). The ordinary *Plasma* session stays on the login screen, unchanged.

## What it does

- **The bar** has one island per thing: apps, status and clock, memory, processor, disks, network, virtual desktops, AI plan limits, screen time
  and more. Drag them to reorder them. It stands at the top or the bottom, on every screen, and can hide by itself.
- **The pill** in the middle shows what matters now: music, a timer, the next event, a notification, the volume or the brightness. Click it for the
  home panel, with what you copied, a to-do list and notifications.
- **Start and search** open with the Windows key: apps, files, settings, sums and the web.
- **Quick settings** hold Wi-Fi, Bluetooth, sound, brightness, the power mode, night light and the icons of programs in the background.
- **The settings of the system** are pages of Linden: display, wallpaper, sound, network, mouse and touchpad, keyboard, power, default apps.
- **Windows and desktops**: Alt+Tab with pictures of the windows, an overview, and virtual desktops with an island of their own.
- **One look everywhere**: the accent follows the wallpaper, KDE programs wear the same colours and window frames, and the lock screen matches. There is
  a login screen too, which you can switch on.
- **16 languages**, a dark and a light theme.

![Light theme: the display settings](docs/images/light.jpg)

| Keys | |
|---|---|
| <kbd>Win</kbd> | Start and search |
| <kbd>Win</kbd>+<kbd>1</kbd>…<kbd>9</kbd> | that app on the bar |
| <kbd>Win</kbd>+<kbd>A</kbd> | quick settings |
| <kbd>Win</kbd>+<kbd>N</kbd> | notifications |
| <kbd>Win</kbd>+<kbd>V</kbd> | what you copied |
| <kbd>Win</kbd>+<kbd>Tab</kbd> | all windows and desktops |
| <kbd>Win</kbd>+<kbd>Ctrl</kbd>+<kbd>←</kbd> <kbd>→</kbd> | the desktop beside this one |
| <kbd>Win</kbd>+<kbd>Ctrl</kbd>+<kbd>D</kbd> | a new desktop |
| <kbd>Alt</kbd>+<kbd>Tab</kbd> | windows |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Del</kbd> | lock, sleep, sign out, restart or shut down |

![Quick settings](docs/images/quick.jpg)

## Installing

For Fedora 45 with KDE Plasma 6 on Wayland, 64-bit Intel or AMD:

```
sudo dnf install https://github.com/calebtrueman/Linden/releases/latest/download/linden.x86_64.rpm
```

Then sign out and choose **Linden** instead of *Plasma* on the login screen. To look at it first, `smooth --try` shows it beside the panel of
Plasma and takes no keys. The package and its commands keep the name `smooth`.

To go back, choose *Plasma* on the login screen. `sudo dnf remove smooth-shell` removes it. If Linden keeps crashing, Plasma's own shell takes
over in the running session.

New versions do not come by themselves: run the same command again. The package is not signed; each [release](https://github.com/calebtrueman/Linden/releases)
has a checksum. You can also [build it yourself](docs/FEDORA.md#building-the-package).

[docs/FEDORA.md](docs/FEDORA.md) has the details: the session, the login screen, what Plasma has and Linden does not.

## What it costs

Measured in December 2026 on a ThinkPad T480, one 1080p screen, plugged in:

| | |
|---|---|
| Processor while nothing is touched | about 15 ms a minute, 0.03 % of one core |
| Memory in use | about 110 MB, shared libraries included |

## Privacy

There is no telemetry and no account. These talk to the network only once you switch them on:

| | |
|---|---|
| Weather | what you type to find your town, then its coordinates, to [Open-Meteo](https://open-meteo.com) |
| GitHub activity | your public contributions page, once you enter a user name |
| Calendars | the `.ics` addresses you add |
| AI plan limits | the `https://` addresses you add, if any |

What you copied, notes and screen time stay in `~/.local/share/smooth`.

## The code

| | |
|---|---|
| [`crates/motion`](crates/motion) | springs that can be interrupted at any moment |
| [`crates/shapes`](crates/shapes) | colours, palettes from a wallpaper, rectangles |
| [`crates/scene`](crates/scene) | surfaces, shadows and movement, drawn with OpenGL ES |
| [`crates/compose`](crates/compose) | glass and text |
| [`crates/core`](crates/core) | everything decided without asking the system; fully unit-tested |
| [`crates/platform`](crates/platform) | windows, sound, media, notifications, network |
| [`crates/shell`](crates/shell) | the program |
| [`packaging/fedora`](packaging/fedora) | the package, window frames, lock and login screens |

What is for Fedora is in the `linux` folders. The files for Windows beside them come from Smooth. They are neither built nor tested here, and are
kept so that improvements from Smooth can still be taken over. [docs/DESIGN.md](docs/DESIGN.md) is from Smooth as well and
explains the ideas behind both. [CONTRIBUTING.md](CONTRIBUTING.md) says how to change something.

## Licence

Free software under the [GNU GPL, version 3](LICENSE), like Smooth, whose authors wrote most of what this stands on. `motion`, `shapes` and `compose` can
be used in anything, under MIT or Apache 2.0. Weather data by [Open-Meteo](https://open-meteo.com), CC BY 4.0. The wallpaper in the pictures is
by the Fedora KDE SIG, CC BY-SA 4.0.

An independent project, not connected with Fedora, KDE, Microsoft or Smooth.
