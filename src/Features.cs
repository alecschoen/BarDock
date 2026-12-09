using System;
using System.Collections.Generic;
using System.Linq;

namespace BarDock;

/// <summary>
/// An optional feature as the What's new window offers it: when it came, and since when it's on for new installs.
/// Its switch does what the same switch in Settings does.
/// </summary>
internal sealed record Feature(
    string Name, string Blurb, Version Added, Version? OnSince,
    Func<Settings, bool> Get, Action<Settings, bool> Set, Action Apply);

/// <summary>
/// The features to offer after an update. Each version that adds a switchable feature, or turns one on for new
/// installs, adds it here; people updating then see it once instead of finding it (or not) in Settings.
/// Features that need something set up first (a weather place, a printer) aren't offered: Settings has them.
/// </summary>
internal static class Features
{
    private static readonly Version V011 = new(0, 11), V012 = new(0, 12), V013 = new(0, 13), V014 = new(0, 14), V015 = new(0, 15), V016 = new(0, 16);

    private static App A => App.Current_;
    private static Hub? H => A.HubRef;

    private static readonly string[] NewModules = { "airplane", "dnd", "media", "battery" };

    public static readonly Feature[] All =
    {
        new("Sound icon shows the device", "Headphones, earbuds, a headset or a screen in place of the speaker when the sound goes there; the Control Center lists them the same way", V016, V016,
            s => s.SoundOutputIcon, (s, on) => s.SoundOutputIcon = on, () => A.ForBars(b => b.ApplySoundOutput())),
        new("Show when the sound moves", "Plug in headphones or connect earbuds and the clock shows the device and its volume for a moment", V016, V016,
            s => s.SoundOutputIsland, (s, on) => s.SoundOutputIsland = on, () => { }),
        new("Menus that grow from the button", "Menus and cards open out of what you clicked and shrink back into it; Settings › Appearance › Motion also has Reduced and Off", V016, V016,
            s => Motion.Parse(s.Motion) == Motion.Level.Full, (s, on) => s.Motion = on ? "full" : "reduced", () => { }),
        new("Control Center Edit mode", "Tiles in sizes of your choice, Now playing up to 3 rows tall; click Edit at the bottom of the card to move, resize or hide them", V015, V015,
            s => s.ControlCenterGrid, (s, on) => s.ControlCenterGrid = on, () => { }),
        new("Battery card", "Click the battery in the bar for the charge, time left and Windows’ power mode", V014, V014,
            s => s.BatteryCard, (s, on) => s.BatteryCard = on, () => { }),
        new("Low power mode", "A Control Center tile that switches Windows to best power efficiency, and back", V014, V014,
            s => !s.ControlCenterHidden.Contains("power"),
            (s, on) => { s.ControlCenterHidden.RemoveAll(x => x == "power"); if (!on) s.ControlCenterHidden.Add("power"); }, () => { }),
        new("Glass style", "Graphite glass (frosted white in light mode) with fine edges and rounder cards; off is the classic look", V013, V013,
            s => s.GlassLook, (s, on) => s.Look = on ? "glass" : "classic", () => A.ApplyLiveSoon()),
        new("More in the Control Center", "Airplane mode, Do not disturb, what’s playing and the battery, in modules you can reorder or switch off in Settings", V013, V013,
            s => !NewModules.Any(s.ControlCenterHidden.Contains),
            (s, on) => { s.ControlCenterHidden.RemoveAll(NewModules.Contains); if (!on) s.ControlCenterHidden.AddRange(NewModules); }, () => { }),
        new("Follow Windows’ light and dark", "The bar, dock and menus switch with Windows", new(0, 10), V012,
            s => s.AutoTheme, (s, on) => s.Theme = on ? "auto" : s.Dark ? "dark" : "light", () => { }),
        new("Control Center", "Wi-Fi, Bluetooth, dark mode, night light, brightness and sound in one card; the bar’s Wi-Fi and volume icons open it", V011, V012,
            s => s.ControlCenter, (s, on) => s.ControlCenter = on, () => H?.ApplyExtras()),
        new("Wi-Fi and Bluetooth lists", "Pick a network or a device right in the Control Center", V011, V012,
            s => s.ControlCenterLists, (s, on) => s.ControlCenterLists = on, () => { }),
        new("Search", "Apps, files, settings and sums from the magnifier in the bar, or Alt+Space", V011, V012,
            s => s.Search, (s, on) => s.Search = on, () => A.ForBars(b => b.ApplyShortcuts())),
        new("Calendar", "Clicking the clock opens the month", V011, V012,
            s => s.Calendar, (s, on) => s.Calendar = on, () => H?.ApplyExtras()),
        new("BarDock’s Start menu", "The button at the top left opens this PC, settings, recent items and power", V011, V012,
            s => s.StartButton != "windows", (s, on) => s.StartButton = on ? "menu" : "windows", () => A.ApplyStartKey()),
        new("File Explorer buttons", "New folder, copy path, Terminal and hidden files, while File Explorer is in front", V011, V012,
            s => s.ExplorerActions, (s, on) => s.ExplorerActions = on, () => H?.ApplyExtras()),
        new("Shortcut to hide the bar", "Win+Ctrl+B hides the bar; push the mouse to the top edge to peek", V011, V012,
            s => s.BarHideKey, (s, on) => { s.BarHideKey = on; if (!on) s.BarHidden = false; },
            () => { A.ForBars(b => b.ApplyShortcuts()); if (H is { } h) A.SetBarsHidden(h.Settings.BarHidden); }),
        new("Brightness in the clock", "The clock shows the screen’s brightness when it changes, like the volume", V011, V012,
            s => s.BrightnessIsland, (s, on) => s.BrightnessIsland = on, () => A.ForBars(b => b.ApplyBrightness())),
        new("BarDock’s volume pop-up", "The volume keys show the volume in the clock instead of Windows’ pop-up", V011, V012,
            s => s.VolumeKeys, (s, on) => s.VolumeKeys = on, () => A.ApplyVolumeKeys()),
        new("Badges", "Counts apps show on their dock icon, like unread mail", V011, V012,
            s => s.DockBadges, (s, on) => s.DockBadges = on, () => A.ForDocks(d => d.SignalsChanged())),
        new("Progress bars", "A bar on the dock icon while an app downloads or copies", V011, V012,
            s => s.DockProgress, (s, on) => s.DockProgress = on, () => A.ForDocks(d => d.SignalsChanged())),
        new("Bounce when an app needs you", "Its dock icon hops 3 times when it asks for attention", V011, V012,
            s => s.DockBounce, (s, on) => s.DockBounce = on, () => A.ForDocks(d => d.SignalsChanged())),
        new("Attention dot", "Then an orange dot stays until you open the app", V011, V012,
            s => s.DockAttentionDot, (s, on) => s.DockAttentionDot = on, () => A.ForDocks(d => d.SignalsChanged())),
        new("Recent apps", "The last 3 apps you closed, after a divider in the dock", V011, V012,
            s => s.DockRecent, (s, on) => { s.DockRecent = on; if (!on) s.RecentApps.Clear(); }, () => A.ForDocks(d => d.PinsChanged())),
    };

    /// <summary>This build's version, major.minor.</summary>
    public static Version Current
    {
        get
        {
            var v = typeof(App).Assembly.GetName().Version ?? new Version(0, 0);
            return new Version(v.Major, v.Minor);
        }
    }

    public static string Show(Version v) => v.Major + "." + v.Minor;

    /// <summary>
    /// What to offer someone coming from <paramref name="from"/>: features added since, and features turned on for
    /// new installs since that are off here (their old choice, or the old default, is kept until they say).
    /// </summary>
    public static (List<Feature> added, List<Feature> nowOn) Since(Version from, Settings s)
    {
        var cur = Current;
        var added = All.Where(f => f.Added > from && f.Added <= cur).ToList();
        var nowOn = All.Where(f => f.Added <= from && f.OnSince is { } v && v > from && v <= cur && !f.Get(s)).ToList();
        return (added, nowOn);
    }

    /// <summary>Everything this version added or turned on, whatever its state (Settings › General › What's new).</summary>
    public static (List<Feature> added, List<Feature> nowOn) InThisVersion()
    {
        var cur = Current;
        return (All.Where(f => f.Added == cur).ToList(), All.Where(f => f.Added < cur && f.OnSince == cur).ToList());
    }

    public static Version? Parse(string text) =>
        Version.TryParse(text, out var v) ? new Version(v.Major, v.Minor) : null;
}
