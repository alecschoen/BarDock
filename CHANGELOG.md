# Changelog

## 0.17.10

- **Signed downloads:** BarDock.exe and the installer are now signed with
  the maintainer's code-signing certificate, so Windows shows who made them
  ("Open Source Developer Alec Schoenmaekers") and that they haven't been
  changed. SmartScreen may still warn for a while, until the new signature
  has built up trust.
- **Open source under the MIT License:** BarDock now has a license. The
  parts ported from ManagedShell stay under its Apache License 2.0. The zip
  and the installer carry `LICENSE.txt` and `THIRD-PARTY-NOTICES.txt` next
  to BarDock.exe.
- **Badges no longer cut off:** on a magnified dock icon, the attention dot
  and the app's badge were clipped where they stuck out past the icon.
  They're drawn whole now.

## 0.17.9

- **Windows no longer stay under the bar after a screen change:** after
  plugging in or unplugging a screen, maximized and snapped windows could be
  left reaching up under the bar until you moved them. The bar now moves
  them down to fit within a second. Other windows are left where they are.

## 0.17.8

- **Screens coming and going:** after plugging in, unplugging or
  rearranging screens, a screen the bar had left could keep an empty gap
  at the top, and the screen with the bar could lose its strip, so windows
  went under the bar. The bar now keeps asking Windows until its strip is
  free, checks it every couple of seconds, and gives back an empty gap left
  on a screen without the bar.

## 0.17.7

- **Disconnect any Bluetooth device:** in the Control Center's Bluetooth
  list only headphones and speakers had a Disconnect button. Every connected
  device has one now, keyboards, mice, phones and controllers included.
  Those connect again by themselves once you use them.

## 0.17.6

- **The island blends into the bar:** while the clock island opened there
  was a sharp line where it left the bar, and once open its sides showed
  as straight edges running up into the bar. Its glass now fades softly
  into the bar's all the way across.

## 0.17.5

- **The bar keeps its colour when the island opens:** opening the clock
  island over a window made the whole bar darker or lighter, because the
  blur picked up the window under the island. The bar now only blurs what's
  right behind it, and the island blurs what's under it, fading into the
  bar's glass where the two meet.

## 0.17.4

- **Smoother glass under the bar:** when the clock island opened or closed,
  the blur behind it was cut in steps along its curved sides and trailed a
  frame behind the drawing. The blur now follows the bar's exact outline,
  curves included, and moves in the same frame.
- **The code here is now the Rust version** that 0.17 and later are built
  from. The C# code stays in the history.

## 0.17.3

- **Desktop dots keep up:** clicking a desktop dot changed its colour, but
  the wide dot stayed on the old desktop until you moved the mouse. It now
  moves over straight away. Switching desktops with Ctrl+Win+arrows or Task
  View also updates the dots as you arrive, instead of a few seconds later.

## 0.17.2

- **New icons:** the bar, dock, menus, Control Center and Settings now use
  [Lucide](https://lucide.dev)'s icons. Things that showed up in two places
  with two different drawings (Wi-Fi, headphones, folders, the sun and
  moon) now look the same everywhere, arrows are one size, and icons sit
  evenly. Start with Windows, Background apps and earbuds got clearer
  icons.
- **Wi-Fi and Bluetooth pages come in in order:** the list showed up before
  the header and links around it. The page now fills in from top to
  bottom.

## 0.17.1

- **The Control Center changes with Dark mode:** switching Dark mode from
  its own tile turned what's in the card dark but left the card light, so
  the text was hard to read until you opened it again. The whole card now
  turns light or dark at once, and so do other open menus.
- **One zip:** the release has `BarDock-0.17.1.zip` and the installer;
  the small zip is gone.

## 0.17

- **Rebuilt from the ground up, without .NET:** BarDock is now a single
  program of about 4 MB that needs nothing else installed. It looks and
  works as before, and your settings, pinned apps and stacks carry over.
  Updating from 0.16 works as usual.
- **Notifications from BarDock** (an extra, off until you turn it on in the
  setup window or Settings): the bell lists your notifications, and new
  ones pop up from BarDock instead of Windows' banners, in the top-right
  corner or out of the clock island.
- **Follows Windows' colours as they change:** with the theme on Automatic,
  the bar, dock and menus turn light or dark the moment Windows does, and
  the Windows accent colour updates live too.
- **Doesn't freeze when Windows is slow:** reserving the bar's strip,
  starting apps, asking File Explorer for its folder, reading a stack's
  folder, recycling files, opening Settings pages and links, and the Start
  menu's recent files no longer hold up the bar and dock while Windows
  takes its time (after waking, during an antivirus scan, with a network
  folder that doesn't answer).
- **Holds up over days:** the volume keys keep working after Windows'
  sound service restarts, the taskbar stays hidden after File Explorer
  restarts, and memory no longer creeps up over long uptimes.
- **The Control Center has one layout:** the grid of tiles. The older
  list layout is gone.
- **One download from 0.18 on:** this release still has the small zip so
  copies of 0.16 can update; after it there's one zip.
- **Settings preview:** the screen's rounded corners and edge now hold for
  everything in it; the bar floats inside it with rounded ends; and
  magnify works like the real dock: the icons grow up out of the dock
  instead of making it taller.
- **The clock island keeps its size:** it no longer grows a little wider
  every minute.

## 0.16.1

- **Updating works after Windows updates .NET:** if Windows Update replaced
  .NET while BarDock was running, updating BarDock could fail with "Could
  not load file or assembly System.IO.Compression". BarDock now loads what
  it needs for updating when it starts, and if a file is missing anyway it
  restarts and finishes the update by itself.

## 0.16

- **Menus that grow from the button:** menus and cards now open out of
  what you clicked, with a little spring, and shrink back into it when
  they close. Their rows come in one after another. The Control Center's
  Wi-Fi and Bluetooth lists grow and shrink to fit as they open.
- **Settings › Appearance › Motion:** Full, Reduced (a quick fade only) or
  Off (everything appears at once). Until you pick one, it follows Windows'
  "Animation effects" setting. Scrolling song titles follow it too.
- **A new look for Settings:** it opens on General, with new outline icons
  in the sidebar and a highlight that slides to the section you pick.
  Where Windows 11 allows it, the window is frosted glass to match the bar
  and dock (it stays solid with Glass blur off).
- **A preview you can click:** click the bar, the background-app icons,
  the dock or a corner of the preview to jump to its settings. Hovering
  shows what each part opens, and the dock magnifies under the pointer
  the way yours does.
- **The sound icon shows where the sound goes:** with headphones, earbuds,
  a headset, a Bluetooth speaker or a TV/monitor playing, the speaker in
  the bar turns into that device (crossed out when muted). The Control
  Center's Sound tile and its list of outputs show the same icons. When
  the sound moves, say you plug in headphones or your earbuds connect, the
  clock shows the device and its volume for a moment. Both have a switch
  in Settings.
- **Bluetooth says Connecting… until it's connected:** clicking Connect
  used to show Connected straight away, flip back to Not connected, then
  settle. Now the device shows Connecting… with a turning ring until
  Windows says it's really connected, and the Bluetooth tile says
  "Connecting to …" meanwhile. If nothing happens in 20 seconds it says
  "Didn't connect. Is it on and in reach?" with a Try again button.
- **A proper cog for Settings:** the Settings icon in the Control Center,
  BarDock's menu, the Start menu and search was a circle with rays that
  looked like the brightness sun. It's a cog now.

## 0.15.1

- **Switches can be 2×2 in the Control Center:** in Edit mode, pick M and
  then Height 2 (or drag the tile's corner down) for a big tile with the
  name and status underneath. Wi-Fi and Bluetooth keep an arrow at the top
  right for their lists; click anywhere else on the tile to switch.

## 0.15

- **Control Center Edit mode:** the Control Center is now a grid of tiles
  you arrange in the card itself. Click **Edit** at the bottom of the card
  (or right-click a tile) to drag tiles around, hide them with −, bring
  them back from the Hidden tray, and pick a tile's size: S (one square,
  just the icon), M, L or XL (the full width). Click a tile for its size
  buttons, or drag its corner. Reset puts everything back.
- Wi-Fi, Bluetooth and Airplane mode are tiles of their own now, so they
  can sit anywhere.
- **Now playing in more sizes:** 2 wide with the art and previous, pause
  and next; 3 wide adds the title and artist; full width has all of them.
  It can also be 2 or 3 rows tall, with bigger art, how far along the song
  is (click the bar to jump, where the app allows it) and, at 3 rows, which
  app is playing and where the sound goes.
- Titles and artists too long for their tile fade at the edge and scroll
  by every few seconds, like on a Mac (they stay still if Windows is set to
  show fewer animations).
- Prefer the classic layout? Switch Edit mode off in Settings › Top bar ›
  Control Center; your order and hidden modules carry over either way.

## 0.14.1

- **Opening a folder in the dock no longer freezes the dock.** After the
  PC had been on for a while, the first folder opened could hang for a few
  seconds while Windows found its files' icons. Icons now load in the
  background and appear as they come; search's icons too.
- BarDock's log notes when an app sets or clears its dock badge, to check
  a badge that seems to stay too long (Teams only clears its own once it
  has caught up that a message was read).

## 0.14

- **Battery card:** clicking the battery in the bar opens a card with the
  charge and the time left, Windows' power mode (Best power efficiency,
  Balanced or Best performance) to pick from, whether Energy saver is on,
  and a way into Windows' power settings. Switch it off in Settings › Top
  bar to have the battery open Windows' settings as before.
- **Low power mode in the Control Center:** a new tile switches Windows to
  Best power efficiency, and back to Balanced. It sits beside the battery
  and can be moved or switched off like the other modules.
- Windows has no way for apps to switch Energy saver itself, so the card
  shows whether it's on and opens its settings.
- App badges on the dock (like Teams' status) are drawn at their own size
  instead of enlarged, so they stay sharp. They're smaller than before.

## 0.13.4

- **Run as administrator from search:** Ctrl+Shift+Enter (or Ctrl+Shift
  and a click) starts the chosen app, Windows tool or program as
  administrator, as in Windows' own search. The row's hint says "As
  administrator" while Ctrl and Shift are held. Declining Windows' prompt
  starts nothing; what can't run as administrator starts as usual.
- **Disconnect connected Bluetooth headphones:** the Bluetooth list now
  shows Disconnect beside a connected headset or speaker on every PC. On
  PCs where reading a disconnected sound device never finishes, connected
  devices had no button at all; BarDock now reads the connected ones on
  their own, and a device you disconnect keeps its Connect button.

## 0.13.3

- **Style switches straight away:** choosing Glass or Classic in Settings ›
  Appearance now redraws the bar and the dock at once. Before, the change
  only showed after BarDock restarted.

## 0.13.2

- **Glass looks like glass:** the bar, the dock, menus and the Control
  Center let more of the blurred colours behind them show through, and
  cards are a little rounder. Before, Glass was hardly different from
  Classic, and its bar and dock were even a little more solid. Classic is
  unchanged.

## 0.13.1

- **Bluetooth shows your connected devices again:** on some PCs Windows
  takes a long time to list paired devices, so the Control Center's
  Bluetooth list stayed on "…" and the Bluetooth row said only "On". The
  list now appears straight away, and a device that connects or
  disconnects shows within a few seconds.

## 0.13

**Glass style**

- **A new look, on by default:** graphite glass in dark mode and frosted
  white in light mode, with a fine edge around the bar, the dock and every
  card, and rounder cards. **Classic** brings back the look from before;
  choose in Settings → Appearance → Style, on the setup's look page, or in
  What's new.

**Control Center**

- **Rebuilt as modules:** Wi-Fi, Bluetooth and Airplane mode share a block
  of rows (click the round switch to switch, the name to see the list); Do
  not disturb, Dark mode and Night light are tiles beside them; then the
  display's brightness, sound with its output, what's playing (with play,
  pause and next), the battery with the time left, and a way into Settings.
  Half-width modules pair up side by side.
- **Bluetooth shows what's connected:** its row names the connected device
  (headphones and speakers first, "+1" when there are more) instead of "On".
- **New: Airplane mode and Do not disturb**, switched the same way Windows'
  own quick settings do it. Where a PC can't, the tile opens Settings.
- **Pick your modules:** Settings → Top bar → Control Center lists every
  module. Drag to change the order, switch off what you don't use, and go
  back to the default layout with one button.

**Fixes**

- **Bluetooth's "My devices" no longer stays on "…".** On some PCs reading
  a disconnected audio device never finished, and the list waited for it.
  Each step now has a time limit, the list shows what it found, and the page
  opens with the last list it read.
- **Connecting a Bluetooth speaker or headset** no longer hangs after it has
  connected: BarDock stopped asking the device's other channels once one
  answered, and shows it connected right away.

## 0.12

**A fuller first run**

- **New installs start with more on:** the theme follows Windows' light and
  dark mode, and the Control Center with its Wi-Fi and Bluetooth lists,
  Search (Alt+Space), the calendar, BarDock's Start menu, the File Explorer
  buttons, the shortcut to hide the bar, brightness and BarDock's volume
  pop-up in the clock, and the dock's badges, progress bars, bounce,
  attention dot and recent apps. Weather, system info, 3D printers, window
  tabs, the app menu, a dock per desktop, hot corners and the wallpaper
  accent stay off. Every one of them still has its own switch.
- **Updating keeps your choices.** Nothing you had set changes.

**What's new**

- **A What's new window** opens once after an update. It lists what the
  update added and what is now on for new installs but off for you, each
  with its switch, plus **Turn all on** and **Done**. Nothing changes until
  you flip something. Open it again from Settings → General → What's new, or
  turn it off there (or on the setup's first page).

**Fixes**

- **The bar's Wi-Fi and volume icons open BarDock's Control Center** when it
  is on, the Wi-Fi icon straight to the network list, instead of Windows'
  quick settings.
- **A Wi-Fi or Bluetooth list's own switch** now shows the right state when
  the list is opened from the bar's icon.
- **The setup and What's new windows open in front** of whatever window was
  active when BarDock started.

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
- **Wi-Fi and Bluetooth lists.** An arrow on those tiles shows the networks
  and devices around: join a network (with its password), disconnect, connect
  your Bluetooth devices with their battery level, or pair new ones, right
  in the card.
- **BarDock's Start menu.** The Start button can open a menu of its own:
  About this PC, Settings, the Store, recent apps and documents, Force quit,
  Sleep, Restart, Shut down, Lock and Sign out (the last three ask first).
  With "Menu + launcher" the Windows key alone opens a launcher with search,
  your pinned apps and recent files; Win plus another key still goes to
  Windows.
- **System info.** CPU, memory and network speed in the bar; click for the
  busiest apps.
- **3D printer.** A running print shows in the clock island: progress, time
  left, layer and temperatures, with pause and stop. Bambu Lab (LAN mode),
  Klipper (Moonraker) and OctoPrint.
- **File Explorer buttons.** While File Explorer is in front: where you are,
  New folder, Copy path, Open in Terminal and Show hidden files, as plain
  words. When the bar runs short of room they fold into a "•••" menu (and
  window tabs into "+N") rather than run into the clock.
- **Window tabs.** When the app in front has several windows, they show as
  tabs in the bar. Click one to switch, middle-click to close it.
- **App menu.** Clicking the app's name lists its windows and can minimise,
  zoom, close or quit it, or show it in File Explorer.
- **Hide the bar with a shortcut** (Win+Ctrl+B unless you pick another).
  Hidden, it gets out of the way like the dock: it's there while the top of
  the screen is clear and goes when a window reaches it. Or pick Fully to
  keep it gone. Push the mouse against the top edge to peek at it.
- **Brightness in the clock.** When the screen's brightness changes, the clock
  island shows it the way it shows the volume; scroll on it to adjust.
  Windows still shows its own brightness pop-up as well.
- **BarDock's volume pop-up.** The volume keys show the change in the clock
  island instead of Windows' pop-up.
- **Seek in the music card.** Click or drag on the progress bar to jump
  through the song (when the app allows it), with the time gone and left
  beside it.
- **Click the song to go to its app.** The player, or the browser window
  playing it, comes to the front.
- **The music card is evenly spaced.** The song, the bar and the buttons sit
  in the middle of the card, with as much room above as below.

**Dock**

- **Badges and progress.** Counts apps put on their taskbar button (unread
  mail, say) and progress bars (downloads, copies) show on the dock icon.
- **Bounce and attention dot.** An app that needs you hops a few times, and an
  orange dot can stay on it until you open it.
- **Two more motions without magnify:** Lift (only the icon under the mouse
  rises) and Springy (it grows a little and springs back).
- **Recent apps.** The last 3 apps you closed, after a divider. Store apps
  (the new Outlook, Notepad, Calculator) count too.
- **Stacks among your pinned apps.** Drag Downloads or any stack in between
  the pinned apps, or back to the right.
- **Downloads can be removed** from the dock (right-click → Remove from Dock);
  Settings → Dock brings it back.
- **A divider before open apps** is now an option, off unless you turn it on.
- **The folder opens with every view.** Grid and List lift the folder's lid
  the way Fan does.
- **Only this desktop's windows.** With several virtual desktops, the dock
  shows the apps open on the one you're on.
- **Stacks can show their newest file** on a little pile instead of the folder.
- **New window previews.** Each window has a row above its picture with the
  app's icon, its name and a × that shows under the mouse; the window under
  the mouse gets a light tile instead of a blue ring. Pictures have rounded
  corners, and a minimized window shows how it looked before it went down
  rather than a blank.

**Screens and look**

- **Settings apply without restarting.** Theme, accent, glass, icon size,
  background apps, the taskbar and the dock's badges change in a moment; the
  bar and dock are redrawn in place.

- **The bar and the dock on any screen.** The main screen, all of them, or
  the ones you pick, in Settings → Screens & corners. Your choice survives
  unplugging and Windows renumbering its screens.
- **Hot corners.** Push the mouse into a corner to show the desktop, open Task
  View or Search, lock the PC or turn the screen off.
- **Accent colour from Windows or the wallpaper,** following it when it
  changes.

**Fixes**

- List-view rows no longer run under the scrollbar.
- After you minimise File Explorer (or any last window), the bar no longer
  keeps showing its name and buttons.
- Switching the weather between °C and °F no longer pushes the right side of
  the bar off the screen for a moment.
- The Night light tile works on PCs where Night light was never turned on
  before, instead of only offering to open Settings.
- With the Windows taskbar showing, the dock sits above it instead of over
  it.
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
