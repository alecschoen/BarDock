using System;
using System.Windows;
using System.Windows.Controls;

namespace BarDock;

/// <summary>
/// The battery card: drops from the battery in the bar's right pill. The charge and time left, Windows' power
/// mode to pick from, whether Energy saver is on, and a way into Windows' power settings.
/// </summary>
internal static class BatteryCard
{
    private const double Width = 260;

    public static GlassMenu? Open_ { get; private set; }
    public static DateTime ClosedAt { get; private set; } = DateTime.MinValue;

    public const string LeafIcon = "M11 20A7 7 0 0 1 9.8 6.1C15.5 5 17 4.48 19 2c1 2 2 4.18 2 8 0 5.5-4.78 10-10 10zM2 21c0-3 1.85-5.36 5.08-6";

    /// <summary>What the battery is doing, in a few words: charging, charged, or the time left.</summary>
    public static string Note(int pct, bool plugged) =>
        plugged ? (pct >= 100 ? "Charged" : "Charging")
        : SystemStatus.BatteryLeft() is TimeSpan left
            ? (left.TotalHours >= 1 ? $"{(int)left.TotalHours} h {left.Minutes} min left" : $"{Math.Max(1, left.Minutes)} min left")
            : "On battery";

    /// <summary>Open the card under the bar, its right edge at <paramref name="rightPx"/>.</summary>
    public static GlassMenu Show(Theme t, bool blur, int rightPx, int topPx, double scale)
    {
        var m = new GlassMenu(t, blur, Width);
        var fg = Theme.Brush(t.Fg);
        var accent = Theme.Brush(t.Accent);

        if (SystemStatus.Battery() is { } b)
        {
            var pic = new Border { Width = 30, Height = 30, Child = Icons.Battery(b.percent, b.charging && b.percent < 100, fg, accent) };
            m.Header(pic, b.percent + "%", Note(b.percent, b.charging));
        }
        else m.Header(null, null, LeafIcon, "Power", "Plugged in");

        if (PowerMode.Get() is { } now)
        {
            m.Separator();
            m.Caption("Power mode");
            foreach (var mode in new[] { PowerMode.Mode.Efficiency, PowerMode.Mode.Balanced, PowerMode.Mode.Performance })
                m.Radio(PowerMode.Name(mode), mode == now, () =>
                {
                    if (!PowerMode.Set(mode)) SystemControls.OpenUri("ms-settings:powersleep");
                });
        }

        m.Separator();
        m.Item("Energy saver", LeafIcon, () => SystemControls.OpenUri("ms-settings:batterysaver"), note: PowerMode.EnergySaver() ? "On" : "Off");
        m.Item("Power & battery settings…", null, () => SystemControls.OpenUri("ms-settings:powersleep"));

        m.Closed += (_, _) =>
        {
            if (Open_ == m) Open_ = null;
            ClosedAt = DateTime.Now;
        };
        Open_ = m;
        m.Open(rightPx, topPx, above: false, scale, alignRight: true);
        return m;
    }
}
