using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;

namespace BarDock;

/// <summary>
/// Colours and icons. Two looks, each light or dark: Glass (graphite or frosted white, a fine edge and rounder
/// cards) and Classic (the look before 0.13, matching mockup D4).
/// </summary>
internal sealed class Theme
{
    public Color Fg, Sub, Line, PillBg, BarBg, DockBg, Accent, Dim, Tooltip;
    /// <summary>The fine line around the pills, the island, the dock and cards (separators use <see cref="Line"/>).</summary>
    public Color Edge;
    /// <summary>Menus and cards.</summary>
    public Color CardBg;
    public double CardRadius = 12;
    public bool Glass;

    public Theme(Settings s)
    {
        bool dark = s.Dark;
        bool blur = s.Blur;
        // Your colour, Windows' accent, or one taken from the wallpaper (Settings → Look).
        Accent = WallpaperAccent.Resolve(s, Parse(s.Accent, Color.FromRgb(0x3B, 0x82, 0xF6)));
        if (dark)
        {
            Fg = Color.FromRgb(0xF5, 0xF5, 0xF7);
            Sub = Color.FromArgb(150, 255, 255, 255);
            Line = Color.FromArgb(36, 255, 255, 255);
            PillBg = Color.FromArgb((byte)(blur ? 160 : 225), 30, 30, 40);
            BarBg = Color.FromArgb((byte)(blur ? 220 : 240), 26, 26, 34);
            DockBg = Color.FromArgb((byte)(blur ? 130 : 220), 40, 40, 52);
            Dim = Color.FromArgb(90, 255, 255, 255);
            Tooltip = Color.FromArgb(235, 30, 30, 40);
            CardBg = Color.FromArgb((byte)(blur ? 205 : 245), 32, 32, 42);
        }
        else
        {
            Fg = Color.FromRgb(0x11, 0x18, 0x27);
            Sub = Color.FromArgb(140, 0, 0, 0);
            Line = Color.FromArgb(31, 0, 0, 0);
            PillBg = Color.FromArgb((byte)(blur ? 190 : 235), 248, 248, 252);
            BarBg = Color.FromArgb((byte)(blur ? 235 : 245), 240, 240, 246);
            DockBg = Color.FromArgb((byte)(blur ? 120 : 220), 255, 255, 255);
            Dim = Color.FromArgb(77, 0, 0, 0);
            Tooltip = Color.FromArgb(240, 248, 248, 252);
            CardBg = Color.FromArgb((byte)(blur ? 220 : 248), 250, 250, 253);
        }
        Edge = Line;
        Glass = s.GlassLook;
        if (!Glass) return;

        // Glass: one neutral tone for every surface, see-through enough that the blurred colours behind show (the
        // mockup's blur also brightened them, which Windows' blur doesn't), and a softer edge. The bar's pills and the
        // dock are more see-through than Classic's (they sit over the wallpaper); cards keep the main text at 5:1
        // contrast even over a white page behind.
        CardRadius = 18;
        if (dark)
        {
            Fg = Color.FromRgb(0xF2, 0xF2, 0xF4);
            Edge = Color.FromArgb(28, 255, 255, 255);
            PillBg = Color.FromArgb((byte)(blur ? 150 : 240), 36, 36, 42);
            BarBg = Color.FromArgb((byte)(blur ? 175 : 242), 36, 36, 42);
            DockBg = Color.FromArgb((byte)(blur ? 120 : 235), 36, 36, 42);
            CardBg = Color.FromArgb((byte)(blur ? 175 : 245), 36, 36, 42);
            Tooltip = Color.FromArgb(240, 36, 36, 42);
        }
        else
        {
            Fg = Color.FromRgb(0x1C, 0x1C, 0x22);
            Edge = Color.FromArgb(22, 0, 0, 0);
            // A little less see-through than the dark glass: dark text has to stay readable over bright wallpapers.
            PillBg = Color.FromArgb((byte)(blur ? 175 : 240), 246, 246, 248);
            BarBg = Color.FromArgb((byte)(blur ? 200 : 245), 246, 246, 248);
            DockBg = Color.FromArgb((byte)(blur ? 130 : 235), 246, 246, 248);
            CardBg = Color.FromArgb((byte)(blur ? 195 : 248), 248, 248, 250);
            Tooltip = Color.FromArgb(242, 248, 248, 250);
        }
    }

    private static Color Parse(string hex, Color fallback)
    {
        try { return (Color)ColorConverter.ConvertFromString(hex); } catch { return fallback; }
    }

    public static Color Lerp(Color a, Color b, double t)
    {
        t = Math.Clamp(t, 0, 1);
        return Color.FromArgb(
            (byte)Math.Round(a.A + (b.A - a.A) * t), (byte)Math.Round(a.R + (b.R - a.R) * t),
            (byte)Math.Round(a.G + (b.G - a.G) * t), (byte)Math.Round(a.B + (b.B - a.B) * t));
    }

    public static Color WithAlpha(Color c, double factor) => Color.FromArgb((byte)Math.Round(c.A * Math.Clamp(factor, 0, 1)), c.R, c.G, c.B);

    public static SolidColorBrush Brush(Color c) { var b = new SolidColorBrush(c); b.Freeze(); return b; }
}

/// <summary>Line icons on a 24×24 grid (same drawings as the mockup).</summary>
internal static class Icons
{
    public const string Wifi = "M2 9a15 15 0 0 1 20 0M5.5 12.5a10 10 0 0 1 13 0M9 16a5 5 0 0 1 6 0";
    public const string WifiDot = "M11 19.5a1 1 0 1 0 2 0a1 1 0 1 0 -2 0";
    public const string Ethernet = "M4 14h16v6H4zM8 14v-4h8v4M12 10V4M8 17h.01M12 17h.01M16 17h.01";
    public const string Offline = "M2 9a15 15 0 0 1 20 0M5.5 12.5a10 10 0 0 1 13 0M3 3l18 18";
    public const string Volume = "M4 9h4l5-4v14l-5-4H4z M16.5 8.5a5 5 0 0 1 0 7";
    public const string VolumeLoud = "M4 9h4l5-4v14l-5-4H4z M16.5 8.5a5 5 0 0 1 0 7 M19 6a8.5 8.5 0 0 1 0 12";
    public const string Mute = "M4 9h4l5-4v14l-5-4H4z M17 9l5 6M22 9l-5 6";
    // Where the sound goes, when it isn't the speakers (the canvas's board 14, style A).
    public const string Headphones = "M4 17v-5a8 8 0 0 1 16 0v5 M4 14h2.5a1 1 0 0 1 1 1v4a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1z M20 14h-2.5a1 1 0 0 0-1 1v4a1 1 0 0 0 1 1H19a1 1 0 0 0 1-1z";
    public const string Headset = "M4 16v-4a8 8 0 0 1 16 0v4 M4 12.5h2.5a1 1 0 0 1 1 1v3.5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1z M20 12.5h-2.5a1 1 0 0 0-1 1v3.5a1 1 0 0 0 1 1H19a1 1 0 0 0 1-1z M6 18c0 2.2 2 3.5 5 3.5h1";
    public const string Earbuds = "M8 4a3.3 3.3 0 1 0 0 6.6a3.3 3.3 0 1 0 0-6.6z M9.6 10.2V18.5a1.4 1.4 0 0 1-2.8 0V10.5 M16 4a3.3 3.3 0 1 1 0 6.6a3.3 3.3 0 1 1 0-6.6z M14.4 10.2V18.5a1.4 1.4 0 0 0 2.8 0V10.5";
    public const string BtSpeaker = "M7 2.5h10a2.5 2.5 0 0 1 2.5 2.5v14a2.5 2.5 0 0 1-2.5 2.5H7A2.5 2.5 0 0 1 4.5 19V5A2.5 2.5 0 0 1 7 2.5z M12 10.5a4 4 0 1 0 0 8a4 4 0 1 0 0-8z M12 5.5v.5";
    public const string Screen = "M4 4.5h16a1.5 1.5 0 0 1 1.5 1.5v9a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 15V6A1.5 1.5 0 0 1 4 4.5z M8.5 20.5h7M12 16.5v4 M7.5 9.2h1.8l2.2-1.7v6l-2.2-1.7H7.5z M14 8.6a3 3 0 0 1 0 3.8";
    /// <summary>Drawn across a device to say it's muted.</summary>
    public const string Slash = " M3.5 3.5l17 17";
    public const string Search = "M4 10.5a6.5 6.5 0 1 0 13 0a6.5 6.5 0 1 0 -13 0M20 20l-4.5-4.5";
    public const string Bell = "M6 16V11a6 6 0 0 1 12 0v5l2 2H4zM10 20a2 2 0 0 0 4 0";
    public const string Music = "M9 18V5l11-2v13 M3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0 M14 16a3 3 0 1 0 6 0a3 3 0 1 0 -6 0";
    public const string Prev = "M20 4v16L9 12z M5 4h2.5v16H5z";
    public const string Next = "M4 4v16l11-8z M16.5 4H19v16h-2.5z";
    public const string Play = "M7 4v16l13-8z";
    public const string Pause = "M6 4h4v16H6z M14 4h4v16h-4z";
    public const string Folder = "M3 6h6l2 2h10v11H3z";
    public const string Trash = "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6";
    public const string Grid = "M2 2h7v7H2z M15 2h7v7h-7z M2 15h7v7H2z M15 15h7v7h-7z";

    /// <summary>Scale a 24×24 drawing to <paramref name="size"/>, keeping the grid (so all icons line up).</summary>
    private static Geometry Scaled(string data, double size)
    {
        var g = Geometry.Parse(data).Clone();
        g.Transform = new ScaleTransform(size / 24.0, size / 24.0);
        g.Freeze();
        return g;
    }

    /// <summary>A stroked line icon. The stroke width is in screen units.</summary>
    public static Path Line(string data, double size, Brush stroke, double thickness = 1.6)
    {
        return new Path
        {
            Data = Scaled(data, size), Stroke = stroke, StrokeThickness = thickness,
            StrokeLineJoin = PenLineJoin.Round, StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round,
            Width = size, Height = size, Stretch = Stretch.None,
        };
    }

    /// <summary>A line icon with filled parts (dots, a strip): <paramref name="stroke"/> is drawn as lines,
    /// <paramref name="fill"/> filled, both in <paramref name="brush"/>.</summary>
    public static UIElement Outline(string stroke, string? fill, double size, Brush brush, double thickness = 1.6)
    {
        var g = new Grid { Width = size, Height = size };
        g.Children.Add(Line(stroke, size, brush, thickness));
        if (fill != null) g.Children.Add(Fill(fill, size, brush));
        return g;
    }

    /// <summary>A circle as path data, for icon drawings.</summary>
    public static string Dot(double cx, double cy, double r) =>
        FormattableString.Invariant($"M{cx - r} {cy}a{r} {r} 0 1 0 {2 * r} 0a{r} {r} 0 1 0 {-2 * r} 0");

    /// <summary>A filled icon.</summary>
    public static Path Fill(string data, double size, Brush fill)
    {
        return new Path { Data = Scaled(data, size), Fill = fill, Width = size, Height = size, Stretch = Stretch.None };
    }

    /// <summary>The four-dot Start button.</summary>
    public static UIElement StartDots(double size, Brush fill)
    {
        var g = new Canvas { Width = size, Height = size };
        double r = size * 0.15, a = size * 0.25, b = size * 0.75;
        foreach (var (x, y) in new[] { (a, a), (b, a), (a, b), (b, b) })
        {
            var e = new Ellipse { Width = r * 2, Height = r * 2, Fill = fill };
            Canvas.SetLeft(e, x - r); Canvas.SetTop(e, y - r);
            g.Children.Add(e);
        }
        return g;
    }

    /// <summary>A battery outline filled to <paramref name="percent"/>.</summary>
    public static UIElement Battery(int percent, bool charging, Brush fg, Brush accent)
    {
        var root = new Grid { Width = 25, Height = 13 };
        root.Children.Add(new Border { Width = 22, Height = 12, HorizontalAlignment = HorizontalAlignment.Left, CornerRadius = new CornerRadius(3.5), BorderBrush = fg, BorderThickness = new Thickness(1.2), Opacity = 0.9 });
        root.Children.Add(new Border { Width = 2, Height = 4, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 0, 0.5, 0), CornerRadius = new CornerRadius(0, 1, 1, 0), Background = fg, Opacity = 0.6 });
        double w = Math.Max(1.5, 17 * Math.Clamp(percent, 0, 100) / 100.0);
        var low = percent <= 20 && !charging;
        root.Children.Add(new Border
        {
            Width = w, Height = 7.5, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(2.5, 0, 0, 0),
            CornerRadius = new CornerRadius(1.8),
            Background = low ? Theme.Brush(Color.FromRgb(0xEF, 0x44, 0x44)) : charging ? Theme.Brush(Color.FromRgb(0x22, 0xC5, 0x5E)) : fg,
        });
        return root;
    }
}
