# BarDock 0.9

A macOS-style top bar and dock for Windows 11, built from mockup D4.

## New in 0.9

- **A settings window.** Right-click the bar → **Settings…**. Pick a section on the left; the picture at the top shows the bar and dock with your changes. Most changes apply straight away; the ones that need a restart show a **Restart now** button. The Dock section also lists your dock's apps: drag to reorder them, or × to remove one.
- **The Downloads folder opens.** When the fan opens, the folder's front tips forward and the files rise out of it one after another; closing runs it backwards.
- **Dragging feels like the dock.** Background app icons, in the card and in the bar, now follow the mouse as you drag them while the others slide aside.
- **The dock hides as soon as you leave it.** It used to stay up until the mouse was some distance above it.
- The Background apps card stays open behind an app's right-click menu.
- Hovering over the files in the Downloads fan no longer makes the folder grow and shrink.
- A little more room at the ends of the dock.

## Run it

1. Copy `BarDock.exe` anywhere, e.g. `C:\Tools\BarDock\`.
2. Double-click it. Windows SmartScreen may warn because the file isn't signed: click **More info → Run anyway**.
3. The taskbar disappears. The bar appears at the top and the dock at the bottom.

There are two versions:
- **BarDock-0.9.zip** (77 MB): includes .NET, so nothing needs installing.
- **BarDock-0.9-small.zip** (7 MB): needs the free **.NET 10 Desktop Runtime (x64)** from Microsoft. If it's missing, Windows offers to download it the first time you start BarDock.exe.

## Stop it / get the taskbar back

- Right-click the top bar, then choose **Quit BarDock**. This also brings back the taskbar.
- If the bar is gone but the taskbar is still hidden (after a crash, for example), run:
  ```
  BarDock.exe --restore-taskbar
  ```
  Restarting Explorer from Task Manager also brings the taskbar back.

## What's where

**Top bar (left)**
- Start: opens the Start menu.
- Desktop dots: your virtual desktops. Click one to switch.
- The app in front.

**Top bar (centre)**
- Shows the clock.
- Shows music while something plays (Spotify, browser, Media Player…).
- Shows volume when you change it. Scroll over it to adjust.
- Hover over it to open a card: the big clock, or the song with play, pause, next and previous.

**Top bar (right)**
- Background apps (the tray icons), described below.
- Notifications (Win+N).
- Network and volume: open quick settings (Win+A). Scroll over the volume icon to change it.
- Battery: laptops only.
- Search (Win+S).

**Background apps**
- The chevron opens a card with every background app, in two groups: **In the bar** and **Only here**.
- Icons in the first group also sit in the bar, to the left of the network icon.
- Click an icon to do what it does in the Windows tray. Right-click it for the app's own menu, shown in the same glass style as the dock's menus: BarDock reads the items from the app's Windows menu and, when you pick one, chooses it in the app's real menu (out of sight), so it does exactly what it would in Windows.
- Some apps draw their own menu instead of a Windows one (OneDrive, for example). Those can't be restyled: they open as the app draws them, just below the bar. The same goes for menus BarDock can't read; set `trayGlassMenus` to `false` to always get the Windows-style menus.
- Windows Security only tells the Windows taskbar how to click it, so in BarDock a click opens Windows Security and a right-click offers to.
- The pin on an icon (or dragging it from one group to the other) chooses whether it sits in the bar.
- Drag to change the order, in the card or in the bar. Drag an icon down off the bar to put it back in the card.
- At first, the bar shows the icons you had showing on the Windows taskbar.
- Network, volume and battery don't appear here: the bar has its own buttons for them.
- To show these icons, BarDock stands in for the taskbar's tray while it runs (using ManagedShell, as RetroBar and Cairo do). When it quits, the icons go back to the Windows taskbar.

**Whole bar**
- Floating pills by default.
- When any window touches the top (or is maximized), they turn into one seamless bar.

**Dock**
- Pinned apps come first, then other open apps, then Downloads and the Recycle Bin.
- Drag icons to change their order. Dropping an open app among the pinned ones pins it there.
- Clicking an icon:
  - starts the app if it isn't running
  - switches to it if it is running
  - cycles through its windows, or minimizes it if it's already in front
- Hovering over a running app shows live previews of its windows. Click a preview to switch to that window.
- Right-clicking an icon lists the app's windows and offers New window, Keep in Dock, Show in File Explorer, and Close.
- Downloads fans out your newest files. Click anywhere else to close it. Right-click it to choose the sort order.
  - Click a file to open it. Drag it out to a folder, the Recycle Bin or an app, the same as from File Explorer.
  - Right-click a file for Open, Open with…, Show in File Explorer, Copy, Copy as path and Move to Recycle Bin.
- Drop files on the dock's Recycle Bin to recycle them, or on an app to open them in it.
- Right-click the Recycle Bin to see how much is in it, or to empty it.
- The dock slides away when the active window covers it. Push the mouse to the bottom edge of the screen to bring it back.

Right-click the bar for its menu:
- **Start with Windows**
- **Magnify dock icons**
- **Hide the dock**: when covered, always, or never
- **Background apps in the bar** (restarts BarDock)
- **Settings…** (the settings window), **Restart BarDock**, **Quit BarDock**

## Settings

Right-click the bar → **Settings…** opens the settings window, which covers most of what is below. Everything is kept in `%APPDATA%\BarDock\settings.json`; to edit the file by hand, use **General → Settings file → Open** in the window, save it, then choose **Restart BarDock**.

| Setting | Values |
|---|---|
| `theme` | `dark` or `light` |
| `accent` | colour, e.g. `#3B82F6` |
| `use24Hour` | `true` / `false` |
| `showWindowTitle` | also show the window title next to the app name |
| `blur` | blur behind the bar and dock (`false` makes them plain and more opaque) |
| `hideTaskbar` | `false` keeps the Windows taskbar |
| `showDock` | `false` turns the dock off |
| `dockHide` | `dodge` (hide when covered), `always` (only at the bottom edge), `never` |
| `dockIconSize` | 32–96, default 48 |
| `dockMagnify` | `true` / `false` |
| `dockShowRunning` | show open apps that aren't pinned |
| `dockPreviews` | window previews when hovering over an app (`true` / `false`) |
| `downloadsSort` | `date`, `name` or `kind` |
| `pinned` | list of `{ "name", "path", "args", "match" }` |
| `tray` | `false` leaves the tray icons with the Windows taskbar |
| `trayGlassMenus` | `false` shows tray apps' own Windows-style menus instead of glass ones |
| `trayPinned` | tray icons kept in the bar, in order (set by pinning and dragging; `null` follows Windows) |
| `trayOrder` | the order of the other icons in the Background apps card |

`path` in a pin can be:
- an `.exe`
- a `.lnk` shortcut
- a folder
- `shell:AppsFolder\<app id>`, for Store apps
- a URI such as `ms-settings:`

`match` is the exe file name of the app's windows, when it differs from `path`. For example, a Terminal pin uses `"match": "WindowsTerminal.exe"`.

Problems are written to `%APPDATA%\BarDock\log.txt`.

## Building

```
dotnet publish -c Release -r win-x64 --self-contained -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -p:DebugType=none
```

Needs the .NET 10 SDK. Builds on Windows or Linux.
