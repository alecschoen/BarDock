# Changelog

## 0.11

Everything new here starts off: turn on what you want in Settings, or in the
setup that opens once after updating. What's off costs nothing.

**Getting started**

- **A setup window.** It opens once (after installing, and once after this
  update), one page per area: Welcome, Look, Top bar, Dock, Screens. Its
  switches are the ones in Settings. Run it again from Settings → General.
- **An installer.** `BarDock-0.11-setup.exe` installs BarDock for your
  account (no admin needed), adds it to Start, can start it when you sign in,
  and fetches the .NET 10 Desktop Runtime if it's missing. The zips are still
  there if you'd rather not install.

**Top bar**

- **Search.** BarDock's own search for apps, files, settings and sums, from
  the bar's magnifier or a shortcut (Alt+Space unless you pick another).
- **Calendar.** Clicking the clock opens the month. Add calendar links (the
  ICS address Google, Outlook or iCloud give you for sharing) to see your
  events; they're stored encrypted for your Windows account.
- **Weather.** The temperature in the bar; click it for the next hours and
  days. Pick a place or use your current location.
- **Control Center.** Wi-Fi, Bluetooth, dark mode, night light, brightness and
  sound output in one card.
- **System info.** CPU, memory and network speed in the bar; click for the
  busiest apps.
- **3D printer.** A running print shows in the clock island: progress, time
  left, layer and temperatures, with pause and stop. Bambu Lab (LAN mode),
  Klipper (Moonraker) and OctoPrint.
- **File Explorer buttons.** While File Explorer is in front: where you are,
  New folder, Copy path, Open in Terminal and Show hidden files.
- **Window tabs.** When the app in front has several windows, they show as
  tabs in the bar. Click one to switch, middle-click to close it.
- **App menu.** Clicking the app's name lists its windows and can minimise,
  zoom, close or quit it, or show it in File Explorer.
- **Hide the bar with a shortcut** (Win+Ctrl+T unless you pick another).
  While it's hidden, push the mouse against the top edge to peek at it.

**Dock**

- **Badges and progress.** Counts apps put on their taskbar button (unread
  mail, say) and progress bars (downloads, copies) show on the dock icon.
- **Bounce and attention dot.** An app that needs you hops a few times, and an
  orange dot can stay on it until you open it.
- **Two more motions without magnify:** Lift (only the icon under the mouse
  rises) and Springy (it grows a little and springs back).
- **Recent apps.** The last 3 apps you closed, after a divider.
- **Only this desktop's windows.** With several virtual desktops, the dock
  shows the apps open on the one you're on.
- **Stacks can show their newest file** on a little pile instead of the folder.

**Screens and look**

- **The bar and the dock on any screen.** The main screen, all of them, or
  the ones you pick, in Settings → Screens & corners. Your choice survives
  unplugging and Windows renumbering its screens.
- **Hot corners.** Push the mouse into a corner to show the desktop, open Task
  View or Search, lock the PC or turn the screen off.
- **Accent colour from Windows or the wallpaper,** following it when it
  changes.

**Fixes**

- List-view rows no longer run under the scrollbar.
- Media problems are logged with the reason, so they can be looked into.

## 0.10

- **Stacks open as a Fan, a Grid or a List.** Grid shows the whole folder as
  big icons and goes into subfolders in place; List is a menu with names and
  dates, and subfolders open beside it. Right-click a stack → View as, or set
  it in Settings → Dock. Downloads stays a Fan; folders you add start as a
  Grid.
- **Close a window from its preview.** Hovering over a window's preview in
  the dock shows a × in its corner.
- **Any folder can be a stack.** Drag a folder from File Explorer onto the
  dock, right of the divider: a gap opens and it's kept there, next to
  Downloads. Or add one in Settings → Dock → Stacks. Each stack fans out its
  newest files like Downloads, has its own sort order, and Documents, Desktop,
  Pictures, Music and Videos get their own symbol. Dropping files on a stack
  moves them into its folder (copies them if it's on another drive).
- **The Recycle Bin shows when it has something in it.** Its icon switches
  between empty and full, the same icons the desktop uses.
- **Theme: Automatic.** Follows Windows' light or dark mode, and switches
  when Windows does.
- **The music stays up between songs.** Skipping to the next song no longer
  drops the island back to the clock for a moment; the cover doesn't flash
  either.
- **Updates itself.** Once a day BarDock asks GitHub for the newest release
  and, if it's newer, offers it in a card under the bar (Update and restart,
  What's new, Later). Updating downloads the matching zip, checks its SHA-256,
  swaps the exe and restarts. Turn it off in Settings → General, where you can
  also check now.
- **The dock moves even with magnify off.** Icons rise in a gentle wave that
  follows the mouse: the one under it rises most and its neighbours a little.
  Nothing changes size, so icons never shift sideways. The settings preview
  shows it too.

## 0.9

First public release.

- **A settings window.** Right-click the bar → **Settings…**. Pick a section
  on the left; the picture at the top shows the bar and dock with your
  changes. Most changes apply straight away; the ones that need a restart
  show a **Restart now** button. The Dock section lists the dock's apps: drag
  to reorder them, or × to remove one.
- **The Downloads folder opens.** When the fan opens, the folder's front tips
  forward and the files rise out of it one after another; closing runs it
  backwards.
- **Dragging feels like the dock.** Background app icons, in the card and in
  the bar, follow the mouse as you drag them while the others slide aside.
- **The dock hides as soon as you leave it.** It used to stay up until the
  mouse was some distance above it.
- **A logo.** BarDock has an app icon, also shown in its menu and settings.
- The Background apps card stays open behind an app's right-click menu.
- Hovering over the files in the Downloads fan no longer makes the folder
  grow and shrink.
- Apps whose description ends in ".exe" (the new Notepad) are named without it.
- A little more room at the ends of the dock.
