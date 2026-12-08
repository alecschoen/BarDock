using System;
using System.Collections.Generic;
using System.Linq;

namespace BarDock;

/// <summary>
/// The Control Center's modules: what each is called, the order they come in by default, and which the user
/// has moved or switched off. The card lays them out from this; Settings edits it.
/// </summary>
internal static class ControlCenterModules
{
    public sealed record Module(string Id, string Name, string Blurb, string Icon);

    // Line icons, 24×24.
    public const string BluetoothIcon = "M7 7l10 10-5 5V2l5 5L7 17";
    public const string AirplaneIcon = "M17.8 19.2 16 11l3.5-3.5C21 6 21.5 4 21 3c-1-.5-3 0-4.5 1.5L13 8 4.8 6.2c-.5-.1-.9.1-1.1.5l-.3.5c-.2.5-.1 1 .3 1.3L9 12l-2 3H4l-1 1 3 2 2 3 1-1v-3l3-2 3.5 5.3c.3.4.8.5 1.3.3l.5-.2c.4-.3.6-.7.5-1.2z";
    public const string MoonIcon = "M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z";
    public const string ContrastIcon = "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18zM12 3v18";
    public const string ContrastFill = "M12 3a9 9 0 0 1 0 18z";
    public const string NightIcon = "M12 3v3M4.9 7.9l2.1 2.1M19.1 7.9l-2.1 2.1M2 18h20M7 18a5 5 0 0 1 10 0";
    public const string SunIcon = "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
    public const string LowPowerIcon = BatteryCard.LeafIcon;
    public const string BatteryIcon = "M4 7h13a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2zM22 11v2";

    public static readonly Module[] All =
    {
        new("wifi", "Wi-Fi", "Switch it, and the networks around", Icons.Wifi + Icons.WifiDot),
        new("bluetooth", "Bluetooth", "Switch it, and your devices", BluetoothIcon),
        new("airplane", "Airplane mode", "All radios off at once", AirplaneIcon),
        new("dnd", "Do not disturb", "Hold back notifications", MoonIcon),
        new("dark", "Dark mode", "Windows’ dark or light mode", ContrastIcon),
        new("night", "Night light", "Warmer colours at night", NightIcon),
        new("display", "Display", "The screen’s brightness", SunIcon),
        new("sound", "Sound", "Volume and where sound goes", Icons.VolumeLoud),
        new("media", "Now playing", "What’s playing, to pause or skip", Icons.Music),
        new("battery", "Battery", "Charge and time left, on a laptop", BatteryIcon),
        new("power", "Low power mode", "Windows’ power mode: best power efficiency, or back to balanced", LowPowerIcon),
        new("settings", "Settings", "Into Windows Settings", MenuIcons.Gear),
    };

    public static Module? Find(string id) => All.FirstOrDefault(m => m.Id == id);

    /// <summary>Every module, in the user's order: any the saved order doesn't know go where they'd be by default.</summary>
    public static List<string> Order(Settings s)
    {
        var known = All.Select(m => m.Id).ToList();
        var order = (s.ControlCenterOrder ?? known).Where(known.Contains).Distinct().ToList();
        for (int i = 0; i < known.Count; i++)
        {
            if (order.Contains(known[i])) continue;
            // After the one before it by default, or first.
            int at = i == 0 ? 0 : order.IndexOf(known[i - 1]) + 1;
            order.Insert(Math.Clamp(at, 0, order.Count), known[i]);
        }
        return order;
    }

    public static bool Shown(Settings s, string id) => !s.ControlCenterHidden.Contains(id);

    /// <summary>The modules to show, in order.</summary>
    public static List<string> Visible(Settings s) => Order(s).Where(id => Shown(s, id)).ToList();

    public static bool IsDefault(Settings s) =>
        s.ControlCenterHidden.Count == 0 && Order(s).SequenceEqual(All.Select(m => m.Id)) && s.ControlCenterSizes.Count == 0;

    // ── tile sizes in the grid ──

    /// <summary>A tile's size in the grid: columns (1 to 4) and rows.</summary>
    public readonly record struct Size(int Cols, int Rows);

    public const int Columns = 4;

    /// <summary>The widths a tile comes in: switches small or medium, the sliders and Now playing medium to full.</summary>
    public static int[] Widths(string id) => id is "display" or "sound" or "media" ? new[] { 2, 3, 4 } : new[] { 1, 2 };

    /// <summary>The tiles that switch something on or off.</summary>
    public static bool IsSwitch(string id) => id is "wifi" or "bluetooth" or "airplane" or "dnd" or "dark" or "night" or "power";

    /// <summary>How tall a tile can be at a width: Now playing up to 3 rows, a switch 2 rows at M (2×2).</summary>
    public static int MaxRows(string id, int cols) =>
        id == "media" ? (cols >= 4 ? 3 : 2) : IsSwitch(id) && cols == 2 ? 2 : 1;

    public static Size DefaultSize(string id) => id is "display" or "sound" or "media" ? new(4, 1) : new(2, 1);

    public static Size SizeOf(Settings s, string id)
    {
        if (s.ControlCenterSizes.TryGetValue(id, out var v) && v.Split('x') is [var a, var b]
            && int.TryParse(a, out int c) && int.TryParse(b, out int r) && Widths(id).Contains(c))
            return new(c, Math.Clamp(r, 1, MaxRows(id, c)));
        return DefaultSize(id);
    }

    public static void SetSize(Settings s, string id, Size z)
    {
        if (z == DefaultSize(id)) s.ControlCenterSizes.Remove(id);
        else s.ControlCenterSizes[id] = $"{z.Cols}x{z.Rows}";
    }

    /// <summary>S, M, L or XL, as Edit mode names the widths.</summary>
    public static string WidthName(int cols) => cols switch { 1 => "S", 2 => "M", 3 => "L", _ => "XL" };
}
