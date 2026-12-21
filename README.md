<p align="center">
  <img src="docs/images/icon.png" width="128" alt="BarDock icon">
</p>

<h1 align="center">BarDock</h1>

<p align="center">
A macOS-style <strong>top bar and dock</strong> for Windows 11. It replaces the
taskbar with floating pills across the top of the screen and a dock of apps
along the bottom.
</p>

<p align="center">
  <img src="docs/images/hero.png" width="800" alt="BarDock on Windows 11: the top bar with the app in front, the clock and status icons, and the dock at the bottom">
</p>

BarDock hides the Windows taskbar and puts two things in its place. The bar
at the top shows the Start button, your virtual desktops, the app in front, a
clock that turns into a music player, and the tray icons. The dock at the
bottom holds your pinned and open apps, stacks for Downloads and any folder you
add, and the Recycle Bin.
Quit it and the taskbar comes back.

## Why

The Windows 11 taskbar does everything at the bottom of the screen in one
strip, and can no longer be moved. BarDock splits it the way macOS does: what
you are doing (the app in front, the time, what is playing) sits at the top,
and what you launch sits in a dock that gets out of the way when a window
needs the room.

## A tour

### The top bar

Three floating pills. On the left: Start, the virtual desktops (click a dot
to switch) and the app in front. In the centre: the clock island. On the
right: the background apps, notifications, network, volume, battery (on
laptops) and search. When a window touches the top of the screen, the pills
join into one seamless bar.

Hover over the clock and it opens into a card with the date and network.
While something plays (Spotify, a browser, Media Player…), the island shows
the song instead and the card has play, pause, next and previous. When you
change the volume, it shows that; scroll over it to adjust. Skipping to the next
song keeps the song showing; it only goes back to the clock a few seconds after
the music stops.

<p align="center">
  <img src="docs/images/island.png" width="420" alt="The clock island opened into a card with the time, date, network and week number">
</p>

### The dock

Pinned apps come first, then other open apps, then the stacks and the Recycle
Bin. Stacks can sit among the pinned apps too: drag one there. A divider
between the pinned and the other open apps is an option in Settings → Dock. Icons magnify under the mouse; turn that off and they rise in a gentle
wave instead, without changing size. Clicking an icon
starts the app, switches to it, or cycles through its windows. Hovering over a
running app shows live previews of its windows; click one to switch to it, or
the × in its corner to close it:

<p align="center">
  <img src="docs/images/preview.png" width="560" alt="A live window preview above Notepad's icon in the dock">
</p>

Drag icons to reorder them. Dropping an open app among the pinned ones pins
it. Right-click an icon for its windows, New window, Keep in Dock, Show in
File Explorer and Close. Drop files on an app to open them with it, on a stack
to move them into its folder, or on the Recycle Bin to recycle them. The Recycle
Bin's icon shows whether anything is in it, the same as on the desktop.

The dock slides away when the window in front covers it. Push the mouse to
the bottom edge to bring it back.

### Stacks

The Downloads stack fans out your newest files. The folder tips open and the
files rise out of it one after another. Any other folder can be a stack too:
drag it from File Explorer onto the dock, right of the divider, or use
**Settings → Dock → Stacks → Add a folder…**. Documents, Desktop, Pictures,
Music and Videos get their own symbol on the folder.

Each stack opens in one of three ways, picked in its right-click menu under
**View as** or in Settings:

- **Fan**: the newest files rise in a curve. Downloads starts this way.
- **Grid**: a panel of big icons with the whole folder, folders first. Click a
  folder to go into it; the arrow at the top brings you back. Folders you add
  start this way.
- **List**: a menu with a small icon, the name and the date on each line.
  Point at a folder and its contents open beside it, so you can reach a file
  a few folders down without opening File Explorer.

<p align="center">
  <img src="docs/images/downloads.png" width="560" alt="The Downloads stack fanned out above the dock, listing the newest files">
</p>

Click a file to open it, or drag it out to a folder, the Recycle Bin or an
app, the same as from File Explorer. Right-click a file for Open, Open with…,
Show in File Explorer, Copy, Copy as path and Move to Recycle Bin. Right-click
a stack to change its view, sort it by date, name or kind, or remove it from
the dock. Downloads can be removed too; Settings → Dock brings it back.

### Background apps

The chevron in the right pill opens a card with every tray icon, in two
groups: **In the bar** and **Only here**. Pin an icon, or drag it between the
groups, to choose whether it sits in the bar. Drag to reorder, in the card or
in the bar.

Clicking an icon does what it does in the Windows tray. Right-clicking it
shows the app's own menu in BarDock's glass style: BarDock reads the items
from the app's Windows menu and, when you pick one, chooses it in the real
menu, so it does exactly what it would on the taskbar. Apps that draw their
own menu (OneDrive, for example) open it as they draw it, just below the bar.

### Settings

Right-click the bar for the quick menu:

<p align="center">
  <img src="docs/images/menu.png" width="360" alt="The BarDock menu: Start with Windows, Magnify dock icons, Hide the dock, Background apps in the bar, Settings, Restart and Quit">
</p>

**Settings…** opens the settings window. Pick a section on the left; the
picture at the top shows the bar and dock with your changes. Changes apply
straight away, colours and icon size included: the bar and dock are redrawn
in a moment, without restarting BarDock. The Dock section lists the dock's
apps: drag to reorder, or × to remove one.

After an update, a **What's new** window opens once with the new features
and their switches; it's under General in Settings too.

<p align="center">
  <img src="docs/images/settings.png" width="620" alt="The settings window on the Dock section, with a live preview of the dock above its settings">
</p>

## Features

- Hides the Windows taskbar while it runs and brings it back when it quits
  (or with `BarDock.exe --restore-taskbar` after a crash)
- Registers the bar as a Windows app bar, so maximized windows stop below it
- Floating pills that merge into a solid bar when a window reaches the top
- Clock island with a hover card, now-playing controls and a volume readout
- Virtual desktop dots, the app in front (and optionally the window title)
- Tray icons hosted by BarDock itself, with glass-style menus, pinning and
  drag-to-reorder
- Dock with pinned and running apps, magnification (or a gentle wave), live window previews (with a × to close a window),
  drag-to-reorder and file drops
- Stacks for Downloads and any folder you add, shown as a fan, a grid or a list,
  with drag-out, drop-in and File Explorer's right-click actions
- Recycle Bin whose icon shows whether it's empty, and that can empty it
- Three ways to hide the dock: when covered, always, or never
- Dark, light, or automatic (following Windows' mode), six accent colours,
  optional blur; a Glass style (graphite, or frosted white in light mode, with
  fine edges and rounder cards) or the Classic look from before 0.13
- Start with Windows
- Updates itself from GitHub releases, after asking (you can turn this off)
- A settings window with a live preview, plus a plain JSON settings file
- A setup window on first start, and an installer (the zips still work too)

Extras, each off until you turn it on (in the setup window or Settings),
and costing nothing while off:

- Top bar: search for apps, files, settings and sums (Ctrl+Shift+Enter
  starts an app as administrator); a battery card with the time left and
  Windows' power mode; a calendar from the
  clock (with events from calendar links you add); weather; a Control Center
  card of tiles (Wi-Fi, Bluetooth, Airplane mode, Do not disturb, Low power
  mode, dark mode, night light, brightness, sound and its output, what's
  playing, the battery) that you move, resize and hide in its own Edit mode,
  with lists of Wi-Fi networks and Bluetooth devices to join or pair; BarDock's
  own Start menu, and a launcher on the Windows key;
  CPU, memory and network speed; a 3D print in the clock island (Bambu Lab,
  Klipper, OctoPrint); File Explorer buttons; window tabs; an app menu; a
  shortcut to hide the bar (out of the way like the dock, or fully); the screen's brightness in the clock island;
  BarDock's own volume pop-up in place of Windows' one; BarDock's own
  notifications, listed from the bell and popping up in the top-right corner
  or out of the clock
- Dock: badges and progress bars, a bounce and an orange dot when an app needs
  you, Lift and Springy motions, recent apps, only this desktop's windows,
  stacks that show their newest file
- The bar and the dock on the main screen, every screen or the ones you pick;
  hot corners; the accent colour from Windows or the wallpaper

## Privacy

- Everything happens on your PC: no analytics, no crash reporter. Out of
  the box, the only thing BarDock sends over the network is the update check
  below. Some extras connect when you turn them on, and only then:
  - **Weather** asks [Open-Meteo](https://open-meteo.com) for the forecast
    (and, while you search for a place, for its name). Only the place's
    coordinates are sent. With **current location**, Windows asks whether
    BarDock may use it.
  - **Calendar** downloads the calendar links you add, from wherever they
    point. The links are stored encrypted for your Windows account.
  - **3D printer** talks to the printer on your own network. Its access code
    or API key is stored encrypted for your Windows account.
  - **Search** looks through the Start menu and Windows' own search index on
    your PC.
- Once a day it asks GitHub for the newest BarDock release. The request
  carries BarDock's version and nothing about you. Turn it off with
  **Settings → General → Check for updates**.
- It reads window titles, the tray icons and the "now playing" information
  to show them, and keeps none of it.
- Settings are kept in `%APPDATA%\BarDock\settings.json` and problems are
  logged to `%APPDATA%\BarDock\log.txt`. Nothing else is written.

## Requirements

- Windows 11 (x64). It may run on recent Windows 10, but is built and tested
  on 11.
- Nothing else: from 0.17, BarDock is one program and needs no .NET.
- To build the code in this repository: Rust and the MinGW-w64 toolchain, on
  Linux (see [Building](#building)).

## Getting it

Download it from [Releases](../../releases), or build it yourself (below).

**The installer**, `BarDock-<version>-setup.exe`, installs BarDock for your
account only, without admin, in `%LOCALAPPDATA%\Programs\BarDock`. It adds
BarDock to Start and can start it when you sign in. Uninstall it from Windows'
**Settings → Apps**; your settings stay.

**Or a zip**, if you'd rather not install:

1. Unzip it anywhere, for example `C:\Tools\BarDock\`.
2. Double-click `BarDock.exe`.

From 0.17.10 the exe and the installer are signed: Windows shows the
publisher as "Open Source Developer Alec Schoenmaekers". SmartScreen only
trusts a new signature once enough people have run it, so it may still warn
you for a while: click **More info → Run anyway**. The taskbar disappears, the bar appears at the top and
the dock at the bottom, and a short setup window lets you pick the extras.

### Updates

When a new release is out, a small card under the bar offers it:
**Update and restart**, **What's new** or **Later**. It doesn't take the
keyboard from what you're doing, and clicking anywhere else puts it away. The
bar's menu and **Settings → General** keep offering it until you update.

Updating downloads the release's zip, checks it
against the release's SHA-256 list, swaps the exe and restarts BarDock. Keep
BarDock in a folder you can write to; in a read-only folder such as
`C:\Program Files` it opens the download page instead.

### Stopping it

To stop it, right-click the bar and choose **Quit BarDock**. That also brings
the taskbar back. If the bar is gone but the taskbar is still hidden, run
`BarDock.exe --restore-taskbar`, or restart Explorer from Task Manager.

## Building

BarDock is written in Rust and calls Windows directly (Direct2D, DirectWrite
and the composition layer through the [`windows`](https://github.com/microsoft/windows-rs)
crate); up to 0.16 it was C# and WPF, and that code is in this repository's
history. It's built on Linux, cross-compiled for Windows with MinGW-w64:

```bash
rustup target add x86_64-pc-windows-gnu
# and MinGW-w64: pacman -S mingw-w64-gcc, apt install gcc-mingw-w64-x86-64, ...
cargo build --release     # target/x86_64-pc-windows-gnu/release/BarDockRs.exe
```

`.cargo/config.toml` picks the Windows target, so plain `cargo build` works.
`build.rs` puts the icon, the version and the commit into the exe.

To make a release:

```bash
tools/release 0.18
```

That builds with the version given and writes `dist/release/BarDock-0.18.zip`
(`BarDock/BarDock.exe`, stripped, this README, `LICENSE.txt` and
`THIRD-PARTY-NOTICES.txt`),
`BarDock-0.18-setup.exe` and `BarDock-0.18-SHA256SUMS.txt`. The installer is
built from `installer/BarDock.iss` by `tools/installer`, which runs Inno
Setup under Wine in its own Wine prefix (the first run downloads Inno Setup
and checks its SHA-256). See [installer/README.md](installer/README.md).

`tools/release --sign 0.18` also signs `BarDock.exe` (before it's zipped and
packed) and the installer with the code-signing certificate on the
maintainer's smart card, through `tools/sign`. It asks for the card's PIN
once, and the checksums are of the signed files.

To publish it, tag it `v<version>` and upload all three files. The updater
refuses a release without the checksum file:

```bash
gh release create v0.18 dist/release/BarDock-0.18.zip dist/release/BarDock-0.18-setup.exe dist/release/BarDock-0.18-SHA256SUMS.txt
```

The unstripped exe is kept in `dist/symbols/`: `tools/stack log.txt` turns
the stacks in a `log.txt` that BarDock wrote (when it hung or crashed) into
function names and lines.

## Settings file

The settings window covers most of these. To edit the file by hand, use
**General → Settings file → Open** in the settings window, save it, then
choose **Restart BarDock** from the bar's menu.

| Setting | Values |
|---|---|
| `theme` | `dark`, `light` or `auto` (follows Windows' mode; the default) |
| `accent` | colour, e.g. `#3B82F6` |
| `use24Hour` | `true` / `false` |
| `showWindowTitle` | also show the window title next to the app name |
| `blur` | blur behind the bar and dock (`false` makes them plain and more opaque) |
| `look` | `glass` (graphite, or frosted white in light mode) or `classic` (the look before 0.13) |
| `hideTaskbar` | `false` keeps the Windows taskbar |
| `showDock` | `false` turns the dock off |
| `dockHide` | `dodge` (hide when covered), `always` (only at the bottom edge), `never` |
| `dockIconSize` | 32–96, default 48 |
| `dockMagnify` | `true` / `false` |
| `dockShowRunning` | show open apps that aren't pinned |
| `dockPreviews` | window previews when hovering over an app |
| `downloadsSort` | `date`, `name` or `kind` |
| `downloadsView` | `fan`, `grid` or `list` |
| `pinned` | list of `{ "name", "path", "args", "match" }` |
| `stacks` | folders after Downloads: list of `{ "path", "sort", "view" }` |
| `tray` | `false` leaves the tray icons with the Windows taskbar |
| `trayGlassMenus` | `false` shows tray apps' own Windows-style menus |
| `trayPinned` | tray icons kept in the bar, in order (`null` follows Windows) |
| `trayOrder` | the order of the other icons in the Background apps card |
| `checkForUpdates` | look for a new version once a day (`true` / `false`) |
| `whatsNew` | show the What's new window once after an update (`true` / `false`) |
| `lastVersion` | the version that ran last (`0.12`); BarDock keeps it to know when it was updated |

The extras have their own keys (`weather`, `calendar`, `search`,
`controlCenterLists`, `controlCenterOrder`, `controlCenterHidden`, `startButton`, `barHideMode`, `barScreens`,
`cornerTopLeft`…); the settings window and the setup window set
them all. Extras that need nothing set up start on in a new install; the
ones that need a place, a printer or a habit change (weather, system info,
printers, window tabs, the app menu, hot corners) start off.

`path` in a pin can be an `.exe`, a `.lnk` shortcut, a folder,
`shell:AppsFolder\<app id>` for Store apps, or a URI such as `ms-settings:`.
`match` is the exe name of the app's windows when it differs from `path`;
a Terminal pin, for example, uses `"match": "WindowsTerminal.exe"`.

## Project layout

```
Cargo.toml, build.rs        the crate; build.rs adds the icon and version info
.cargo/config.toml          builds for x86_64-pc-windows-gnu
res/                        app icon (from docs/images/icon.svg), Lucide's and
                            ManagedShell's licenses
src/
  main.rs                   startup, the message loop, restart and quit
  bar.rs, bar/              the top bar: pills, the clock island and its glass,
                            calendar, weather, media, notes, printers, desktops
  dock.rs, dock/            the dock: icons, magnify, stacks, previews, badges
  compdock.rs               the dock drawn as composition visuals
  hub.rs                    open windows and the one in front
  cc/                       Control Center: tiles, Wi-Fi and Bluetooth lists,
                            battery, system monitor, Edit mode
  search/                   search, its sources, sums, the Start menu, launching
  shell/                    tray hosting, the taskbar, app bar, screens,
                            hotkeys, hot corners, virtual desktops
  sys/                      network, sound, Bluetooth, brightness, night light
  prefs/                    Settings, the setup and What's new windows, updates
  ui/                       glass panels and menus: layout, text, animation
  gfx.rs, path.rs, icons.rs drawing, SVG icon paths, shell icons
  settings.rs, theme.rs     settings.json, colours
  accent.rs, audio.rs       accent colour, volume
  watchdog.rs               logs where BarDock hangs, and recovers
  win.rs                    safe wrappers for common Windows calls
tools/release               builds a release: zip, installer, checksums
tools/sign                  signs the exe and installer with the signing card
tools/installer             builds the installer with Inno Setup under Wine
tools/stack                 turns the stacks in a log.txt into source lines
tools/notices               the third-party licenses a release carries
installer/BarDock.iss       the installer's script
docs/images/                icon and screenshots
```

## Limitations

- Bars and docks on several screens haven't been tried on a real multi-screen
  setup yet, only on one screen.
- BarDock isn't code-signed, so SmartScreen warns on first run.
- Tray apps that draw their own menus (OneDrive, for example) keep their own
  look. Windows Security only tells the real taskbar how to click it, so in
  BarDock a click opens Windows Security instead.
- While BarDock runs it stands in for the taskbar's tray. Quitting hands the
  icons back to the Windows taskbar.
- Virtual desktops are read from where Explorer keeps them; switching uses
  the Windows shortcut keys.
- A laptop's brightness keys still show Windows' own brightness pop-up, next
  to the clock's. BarDock can't yet stop that one the way it does for the
  volume keys.

## Credits

Tray hosting and the taskbar signals (badges, progress, attention) are
ported from [ManagedShell](https://github.com/cairoshell/ManagedShell)
(Apache-2.0), which BarDock used up to 0.16, as RetroBar and Cairo do. It's
built with Microsoft's [`windows`](https://github.com/microsoft/windows-rs)
crate (MIT or Apache-2.0), [serde](https://serde.rs) and
[serde_json](https://github.com/serde-rs/json), [indexmap](https://github.com/indexmap-rs/indexmap)
and [miniz_oxide](https://github.com/Frommi/miniz_oxide) (all MIT or Apache-2.0).
Weather data comes from
[Open-Meteo](https://open-meteo.com) (CC BY 4.0). Icons are from
[Lucide](https://lucide.dev) (ISC, with MIT for the icons that came from Feather).

Releases carry these projects' licenses in `THIRD-PARTY-NOTICES.txt`, next
to `BarDock.exe`.

See [CHANGELOG.md](CHANGELOG.md) for what changed in each version.

## License

BarDock is free and open source under the [MIT License](LICENSE). The parts
ported from ManagedShell stay under its Apache License 2.0
([res/managedshell-license.txt](res/managedshell-license.txt)).
