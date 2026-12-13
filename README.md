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
- To build the code in this repository: the .NET 10 SDK, on Windows or Linux
  (see [Building](#building)).

## Getting it

Download it from [Releases](../../releases), or build it yourself (below).

**The installer**, `BarDock-<version>-setup.exe`, installs BarDock for your
account only, without admin, in `%LOCALAPPDATA%\Programs\BarDock`. It adds
BarDock to Start and can start it when you sign in. Uninstall it from Windows'
**Settings → Apps**; your settings stay.

**Or a zip**, if you'd rather not install:

1. Unzip it anywhere, for example `C:\Tools\BarDock\`.
2. Double-click `BarDock.exe`.

BarDock isn't signed, so SmartScreen may warn you either way: click **More
info → Run anyway**. The taskbar disappears, the bar appears at the top and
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

The code here is BarDock up to 0.16, written in C# for .NET. From 0.17 the
releases are built from a rewrite that needs no .NET, which isn't published
yet; the C# code below still builds and runs.

```bash
Scripts/build.sh          # both zips and the installer
Scripts/build.sh full     # self-contained, includes .NET (~75 MB zipped)
Scripts/build.sh small    # needs the .NET 10 Desktop Runtime (~8 MB zipped), and the installer
```

The zips land in `dist/` as `BarDock-<version>.zip` and
`BarDock-<version>-small.zip`. The version comes from `<Version>` in
`BarDock.csproj`. Each zip holds `BarDock/BarDock.exe` and this README.
The script also writes `BarDock-<version>-SHA256SUMS.txt`.

The installer, `BarDock-<version>-setup.exe`, is built from
`installer/BarDock.iss` by `Scripts/installer.sh`, which runs Inno Setup
under Wine on Linux (in its own Wine prefix; the first run downloads Inno
Setup and checks its SHA-256). See [installer/README.md](installer/README.md).

To publish a release, tag it `v<version>` and upload all four files. The
updater refuses a release without the checksum file:

```bash
gh release create v0.11 dist/BarDock-0.11.zip dist/BarDock-0.11-small.zip dist/BarDock-0.11-setup.exe dist/BarDock-0.11-SHA256SUMS.txt
```

To build by hand instead:

```bash
dotnet publish -c Release -r win-x64 --self-contained \
  -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true \
  -p:EnableCompressionInSingleFile=true -p:DebugType=none -o out/full
```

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
BarDock.csproj              .NET 10 WPF project
app.manifest                per-monitor DPI awareness
assets/BarDock.ico          app icon (from docs/images/icon.svg)
src/
  App.cs                    startup, the bar's menu, restart and quit
  Hub.cs                    shared state: windows, foreground app, media, volume
  TopBar.cs                 the three pills and the clock island
  AppBar.cs                 reserves the top strip as a Windows app bar
  TaskbarHider.cs           hides and restores the Windows taskbar
  Dock.cs                   the dock: icons, magnify, drag, hiding
  Folder.cs                 a stack's folder, drawn so it can open
  StackView.cs              a stack's Grid and List views
  FileDrag.cs               dragging files out, File Explorer style
  WindowPreview.cs          live window thumbnails above dock icons
  WindowSnapshots.cs        pictures of windows, for minimized ones' previews
  WindowTracker.cs          open windows and friendly app names
  Launcher.cs               starting apps, matching windows to pins
  TrayHost.cs               hosts the notification area (via ManagedShell)
  TrayCard.cs               the Background apps card
  TrayMenu.cs               tray apps' menus in glass style
  GlassMenu.cs              the glass menus and their icons
  SettingsWindow.cs         the settings window
  Settings.cs               settings.json and the default pins
  MediaWatcher.cs           now playing, from Windows media controls
  AudioVolume.cs            master volume (Core Audio)
  SystemInfo.cs             virtual desktops, network, battery
  IconCache.cs              sharp shell icons, cached
  Theme.cs, Ui.cs, Anim.cs  colours, UI helpers, easing
  Backdrop.cs, Native.cs    blur and Win32 calls
  MouseHook.cs              clicks outside BarDock's windows
  Updater.cs                checks GitHub releases, downloads, swaps the exe
  SetupPages.cs             the first-run setup window
  WhatsNewPage.cs           the What's new window after an update
  Features.cs               the features it offers, and when each came
  SettingsExtras.cs         settings for the extras, screens and hot corners
  Screens.cs                which screens get a bar and a dock
  HotCorners.cs, Hotkeys.cs hot corners and keyboard shortcuts
  TopBarExtras.cs           window tabs, app menu, Explorer buttons in the bar
  ExplorerActions.cs        File Explorer's current folder and its buttons
  Search.cs, SearchSources.cs, Calc.cs   search, its sources, and sums
  CalendarCard.cs, CalendarFeed.cs       the calendar and calendar links
  Weather.cs, WeatherCard.cs             Open-Meteo forecast and its card
  ControlCenter.cs, SystemControls.cs    Control Center and what it switches
  ControlCenterModules.cs   its modules, their order, sizes and which are shown
  ControlCenterGrid.cs      its grid of tiles and Edit mode
  TileGrid.cs, Marquee.cs   the grid's layout, and titles that scroll
  SettingsControlCenter.cs  the module list in Settings
  QuickToggles.cs           Airplane mode and Do not disturb
  PowerMode.cs, BatteryCard.cs           Windows' power mode, the battery card
  ControlCenterLists.cs, RadioLists.cs   its Wi-Fi and Bluetooth lists
  StartMenu.cs              BarDock's Start menu and the Windows-key launcher
  SysMonitor.cs             CPU, memory and network speed
  Printer.cs                3D printers (Bambu Lab, Moonraker, OctoPrint)
  TaskSignals.cs            badges, progress and attention from apps
  WallpaperAccent.cs        the accent colour from the wallpaper
Scripts/build.sh            builds and zips both versions, and the installer
Scripts/installer.sh        builds the installer with Inno Setup under Wine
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

Tray hosting uses [ManagedShell](https://github.com/cairoshell/ManagedShell)
(Apache-2.0), as RetroBar and Cairo do. Calendar links are read with
[Ical.Net](https://github.com/ical-org/ical.net) (MIT), which uses
[NodaTime](https://nodatime.org) (Apache-2.0). Weather data comes from
[Open-Meteo](https://open-meteo.com) (CC BY 4.0). Icons are from
[Lucide](https://lucide.dev) (ISC, with MIT for the icons that came from Feather).

See [CHANGELOG.md](CHANGELOG.md) for what changed in each version.
