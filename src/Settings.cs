using System;
using System.Collections.Generic;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace BarDock;

internal sealed class PinnedApp
{
    public string Name { get; set; } = "";
    /// <summary>An .exe, a shortcut (.lnk), a folder, a shell:AppsFolder\… id, or a URI such as ms-settings:</summary>
    public string Path { get; set; } = "";
    public string? Args { get; set; }
    /// <summary>Optional exe file name that running windows of this app have, e.g. SystemSettings.exe.</summary>
    public string? Match { get; set; }
    /// <summary>A stack placed among the pinned apps: <see cref="Path"/> is its folder, or "downloads:" for Downloads.
    /// Its view, order and icon stay in <see cref="Settings.Stacks"/> (or the Downloads settings).</summary>
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] public bool Stack { get; set; }

    public const string DownloadsPath = "downloads:";
}

/// <summary>A folder kept in the dock next to Downloads; clicking it fans out its newest files.</summary>
internal sealed class StackFolder
{
    public string Path { get; set; } = "";
    public string Sort { get; set; } = "date";   // date | name | kind
    /// <summary>How it opens: fan (newest files in a curve), grid (a panel of the whole folder) or list (a menu with subfolders).</summary>
    public string View { get; set; } = "grid";
    /// <summary>What its dock icon shows: folder, or newest (the newest file on a small pile).</summary>
    public string Icon { get; set; } = "folder";
}

/// <summary>Stored in %APPDATA%\BarDock\settings.json. Edit it and choose Restart from the bar's menu.</summary>
internal sealed class Settings
{
    public string Theme { get; set; } = "auto";            // dark | light | auto (follows Windows)
    public string Accent { get; set; } = "#3B82F6";
    public bool Use24Hour { get; set; } = true;
    public bool ShowWindowTitle { get; set; } = false;
    public bool Blur { get; set; } = true;
    /// <summary>How menus and cards move as they open: full | reduced | off; empty follows Windows' animation setting.</summary>
    public string Motion { get; set; } = "";
    /// <summary>glass (graphite or frosted white, fine edges, rounder cards) | classic (the look before 0.13)</summary>
    public string Look { get; set; } = "glass";
    public bool HideTaskbar { get; set; } = true;
    public bool ShowDock { get; set; } = true;
    public string DockHide { get; set; } = "dodge";        // dodge | always | never
    public int DockIconSize { get; set; } = 48;
    public bool DockMagnify { get; set; } = true;
    /// <summary>How icons answer the mouse when magnify is off: wave | lift | springy.</summary>
    public string DockMotion { get; set; } = "wave";
    public bool DockShowRunning { get; set; } = true;
    /// <summary>The clock island shows the brightness when it changes, like it does the volume.</summary>
    public bool BrightnessIsland { get; set; } = true;
    /// <summary>The sound icon turns into the headphones, earbuds or screen the sound goes to.</summary>
    public bool SoundOutputIcon { get; set; } = true;
    /// <summary>When the sound moves to another device, the clock shows it and its level for a moment.</summary>
    public bool SoundOutputIsland { get; set; } = true;
    /// <summary>BarDock answers the keyboard's volume keys itself, so Windows' own volume pop-up stays away.</summary>
    public bool VolumeKeys { get; set; } = true;
    /// <summary>A divider between the pinned apps and the open ones that aren't pinned.</summary>
    public bool DockDivider { get; set; } = false;
    /// <summary>Keep the Downloads stack in the dock.</summary>
    public bool DockDownloads { get; set; } = true;
    public bool DockPreviews { get; set; } = true;
    /// <summary>Only the windows on the virtual desktop you're on count as open in the dock.</summary>
    public bool DockThisDesktop { get; set; } = false;
    /// <summary>Show the last few apps you closed (that aren't pinned) after a divider.</summary>
    public bool DockRecent { get; set; } = true;
    /// <summary>Those apps, newest first (at most 3).</summary>
    public List<PinnedApp> RecentApps { get; set; } = new();
    public string DownloadsSort { get; set; } = "date";   // date | name | kind
    /// <summary>How Downloads opens: fan | grid | list.</summary>
    public string DownloadsView { get; set; } = "fan";
    /// <summary>What the Downloads icon shows: folder | newest.</summary>
    public string DownloadsIcon { get; set; } = "folder";
    public List<PinnedApp> Pinned { get; set; } = new();
    /// <summary>Folders shown as stacks after Downloads.</summary>
    public List<StackFolder> Stacks { get; set; } = new();
    /// <summary>Show the background apps (tray icons) in the bar. Off gives them back to the Windows taskbar's tray.</summary>
    public bool Tray { get; set; } = true;
    /// <summary>Show background apps' menus in the glass style (where they're ordinary Windows menus).</summary>
    public bool TrayGlassMenus { get; set; } = true;
    /// <summary>Tray icons kept in the bar, in order. Empty until you change it: then the bar follows Windows' own choice.</summary>
    public List<string>? TrayPinned { get; set; }
    /// <summary>The order of the other tray icons in the Background apps card.</summary>
    public List<string> TrayOrder { get; set; } = new();
    // ── Dock: what apps ask for (all off until you turn them on) ──
    /// <summary>An app that wants your attention hops a few times in the dock.</summary>
    public bool DockBounce { get; set; } = true;
    /// <summary>After the hops, an orange dot stays on the app until you open it.</summary>
    public bool DockAttentionDot { get; set; } = true;
    /// <summary>Counts apps put on their taskbar button (unread mail, say), on the dock icon.</summary>
    public bool DockBadges { get; set; } = true;
    /// <summary>A bar on the dock icon while an app shows progress (a download, a copy).</summary>
    public bool DockProgress { get; set; } = true;

    // ── Top bar extras (the ones that need nothing set up start on; see Features for what changed when) ──
    /// <summary>Clicking the clock opens a month calendar with today's events.</summary>
    public bool Calendar { get; set; } = true;
    /// <summary>Calendar links (ICS) to read events from, encrypted for this Windows user.</summary>
    public List<string> CalendarFeedsProtected { get; set; } = new();
    /// <summary>The temperature in the bar, with a forecast card.</summary>
    public bool Weather { get; set; } = false;
    public string WeatherPlace { get; set; } = "";
    public double? WeatherLat { get; set; }
    public double? WeatherLon { get; set; }
    /// <summary>c | f</summary>
    public string WeatherUnit { get; set; } = "c";
    /// <summary>The bar's battery opens a card with the charge and Windows' power mode (off: Windows' battery settings).</summary>
    public bool BatteryCard { get; set; } = true;
    /// <summary>A Control Center button: Wi-Fi, Bluetooth, dark mode, night light, brightness and sound.</summary>
    public bool ControlCenter { get; set; } = true;
    /// <summary>An arrow on the Control Center's Wi-Fi and Bluetooth tiles opens the networks or devices around.</summary>
    public bool ControlCenterLists { get; set; } = true;
    /// <summary>The Control Center's modules in the order chosen (ids from ControlCenterModules); null is the default order.</summary>
    public List<string>? ControlCenterOrder { get; set; }
    /// <summary>The Control Center's modules switched off.</summary>
    public List<string> ControlCenterHidden { get; set; } = new();
    /// <summary>The Control Center as a grid of tiles in sizes of your choice, with an Edit mode in the card itself
    /// (off: the classic layout).</summary>
    public bool ControlCenterGrid { get; set; } = true;
    /// <summary>Tiles not at their default size: id to "columns x rows", e.g. "1x1" or "4x2".</summary>
    public Dictionary<string, string> ControlCenterSizes { get; set; } = new();
    /// <summary>CPU, memory and network speed in the bar.</summary>
    public bool SystemMonitor { get; set; } = false;
    /// <summary>A running 3D print shows in the clock island.</summary>
    public bool Printer3D { get; set; } = false;
    public PrinterSettings Printer { get; set; } = new();
    /// <summary>Buttons for File Explorer (new folder, copy path…) when it's in front.</summary>
    public bool ExplorerActions { get; set; } = true;
    /// <summary>The front app's windows as tabs in the bar.</summary>
    public bool WindowTabs { get; set; } = false;
    /// <summary>Clicking the app's name opens a menu for it (windows, minimise, quit…).</summary>
    public bool AppMenu { get; set; } = false;
    /// <summary>A shortcut hides the bar; push the mouse to the top edge to peek at it.</summary>
    public bool BarHideKey { get; set; } = true;
    public string BarHideShortcut { get; set; } = "Win+Ctrl+B";
    /// <summary>What "hidden" means: "dodge" (out of the way only while a window reaches into its strip, like the
    /// dock) or "always" (gone until you push the mouse against the top edge).</summary>
    public string BarHideMode { get; set; } = "dodge";
    /// <summary>The bar's Start button: windows (Windows' Start) | menu (BarDock's menu) | launcher (the menu,
    /// and the Windows key opens BarDock's launcher).</summary>
    public string StartButton { get; set; } = "menu";
    /// <summary>"Clear menu" in Recent items: files opened before this are left out.</summary>
    public DateTime? RecentClearedAt { get; set; }
    /// <summary>The bar is hidden right now (kept across restarts).</summary>
    public bool BarHidden { get; set; } = false;
    /// <summary>BarDock's own search for apps, files, settings and sums.</summary>
    public bool Search { get; set; } = true;
    public string SearchShortcut { get; set; } = "Alt+Space";

    // ── Screens ──
    /// <summary>Where the top bar shows: main | all | pick.</summary>
    public string BarScreens { get; set; } = "main";
    public List<string> BarScreenIds { get; set; } = new();
    /// <summary>Where the dock shows: main | all | pick.</summary>
    public string DockScreens { get; set; } = "main";
    public List<string> DockScreenIds { get; set; } = new();

    // ── Hot corners: none | desktop | taskview | search | lock | screenoff ──
    public string CornerTopLeft { get; set; } = "none";
    public string CornerTopRight { get; set; } = "none";
    public string CornerBottomLeft { get; set; } = "none";
    public string CornerBottomRight { get; set; } = "none";

    /// <summary>Where the accent colour comes from: custom (Accent) | windows | wallpaper.</summary>
    public string AccentSource { get; set; } = "custom";

    /// <summary>The first-run setup has been shown.</summary>
    public bool SetupDone { get; set; } = false;
    /// <summary>The version that ran last (major.minor): after an update, what's new since then is offered once.</summary>
    public string LastVersion { get; set; } = "";
    /// <summary>After an update, a window lists the new features (and ones now on by default) to switch on.</summary>
    public bool WhatsNew { get; set; } = true;

    /// <summary>Look for a new version on GitHub once a day and offer it.</summary>
    public bool CheckForUpdates { get; set; } = true;
    /// <summary>For testing: where to read the newest release from instead of GitHub (a URL or a file).</summary>
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] public string? UpdateFeed { get; set; }

    [JsonIgnore] public bool Dark => Theme.ToLowerInvariant() switch
    {
        "light" => false,
        "auto" => !WindowsIsLight(),
        _ => true,
    };

    [JsonIgnore] public bool GlassLook => !string.Equals(Look, "classic", StringComparison.OrdinalIgnoreCase);
    [JsonIgnore] public bool AutoTheme => string.Equals(Theme, "auto", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// Whether Windows is in light mode, as its taskbar and Start are ("Choose your Windows mode" in
    /// Settings → Personalisation → Colours; that's the one a taskbar follows, not the apps' mode).
    /// </summary>
    public static bool WindowsIsLight()
    {
        try
        {
            using var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
            return k?.GetValue("SystemUsesLightTheme") is int v && v != 0;
        }
        catch { return false; }
    }

    public static string Folder => System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "BarDock");
    public static string FilePath => System.IO.Path.Combine(Folder, "settings.json");

    private static readonly JsonSerializerOptions Json = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
    };

    public static Settings Load()
    {
        try
        {
            if (File.Exists(FilePath))
            {
                var s = JsonSerializer.Deserialize<Settings>(File.ReadAllText(FilePath), Json);
                if (s != null)
                {
                    // The first default, Win+Ctrl+T, is taken on some PCs (PowerToys' Always on top uses it): move it.
                    if (s.BarHideShortcut == "Win+Ctrl+T") s.BarHideShortcut = "Win+Ctrl+B";
                    return s;
                }
            }
        }
        catch (Exception ex)
        {
            // Keep the user's file: move it aside and start from the defaults.
            Log.Write("settings: " + ex.Message + " (moved to settings.json.bad)");
            try { File.Copy(FilePath, FilePath + ".bad", true); } catch { }
        }
        var d = new Settings { Pinned = DefaultPins() };
        d.Save();
        return d;
    }

    public void Save()
    {
        try
        {
            Directory.CreateDirectory(Folder);
            File.WriteAllText(FilePath, JsonSerializer.Serialize(this, Json));
        }
        catch (Exception ex) { Log.Write("save settings: " + ex.Message); }
    }

    private static List<PinnedApp> DefaultPins()
    {
        string win = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        string pf86 = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86);
        string pf = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        var list = new List<PinnedApp>
        {
            new() { Name = "File Explorer", Path = System.IO.Path.Combine(win, "explorer.exe") },
        };
        foreach (var (name, path) in new[]
        {
            ("Microsoft Edge", System.IO.Path.Combine(pf86, @"Microsoft\Edge\Application\msedge.exe")),
            ("Google Chrome", System.IO.Path.Combine(pf, @"Google\Chrome\Application\chrome.exe")),
            ("Firefox", System.IO.Path.Combine(pf, @"Mozilla Firefox\firefox.exe")),
            ("Visual Studio Code", System.IO.Path.Combine(local, @"Programs\Microsoft VS Code\Code.exe")),
            ("Terminal", System.IO.Path.Combine(local, @"Microsoft\WindowsApps\wt.exe")),
            ("Notepad", System.IO.Path.Combine(win, @"System32\notepad.exe")),
        })
        {
            if (File.Exists(path))
                list.Add(new PinnedApp { Name = name, Path = path, Match = name == "Terminal" ? "WindowsTerminal.exe" : null });
        }
        list.Add(new PinnedApp
        {
            Name = "Settings",
            Path = @"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            Match = "SystemSettings.exe",
        });
        return list;
    }
}

internal static class Log
{
    private static readonly object Gate = new();
    public static void Write(string msg)
    {
        try
        {
            lock (Gate)
            {
                Directory.CreateDirectory(Settings.Folder);
                File.AppendAllText(System.IO.Path.Combine(Settings.Folder, "log.txt"), $"{DateTime.Now:yyyy-MM-dd HH:mm:ss} {msg}{Environment.NewLine}");
            }
        }
        catch { }
    }
}
