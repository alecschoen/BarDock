using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Microsoft.Win32;

namespace BarDock;

/// <summary>
/// Where the accent colour comes from (setting AccentSource): your own colour, Windows' accent colour, or a
/// colour picked from the desktop wallpaper.
/// </summary>
internal static class WallpaperAccent
{
    private static readonly object Gate = new();
    private static string? _cacheKey;
    private static Color? _cacheColor;
    private static bool _logged;

    private static void LogOnce(string what, Exception ex)
    {
        if (_logged) return;
        _logged = true;
        Log.Write("accent " + what + ": " + ex.Message);
    }

    /// <summary>The accent colour for the chosen source, or <paramref name="fallback"/> if there's none.</summary>
    public static Color Resolve(Settings s, Color fallback)
    {
        switch ((s.AccentSource ?? "").ToLowerInvariant())
        {
            case "windows":
                return WindowsAccent() ?? fallback;
            case "wallpaper":
                return CachedWallpaperColor() ?? fallback;
            default:
                try { return (Color)ColorConverter.ConvertFromString(s.Accent); } catch { return fallback; }
        }
    }

    /// <summary>The wallpaper's colour, worked out again only when the wallpaper changes.</summary>
    private static Color? CachedWallpaperColor()
    {
        string? key = CurrentWallpaperKey();
        lock (Gate)
        {
            if (key != null && key == _cacheKey) return _cacheColor;
        }
        var c = FromWallpaper();
        lock (Gate) { _cacheKey = key; _cacheColor = c; }
        return c;
    }

    // ───────────────────────── Windows' accent ─────────────────────────

    /// <summary>The accent colour chosen in Windows Settings → Personalisation → Colours.</summary>
    public static Color? WindowsAccent()
    {
        try
        {
            using var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\DWM");
            if (k?.GetValue("AccentColor") is int v)
            {
                uint abgr = unchecked((uint)v);
                return Color.FromRgb((byte)(abgr & 0xFF), (byte)((abgr >> 8) & 0xFF), (byte)((abgr >> 16) & 0xFF));
            }
        }
        catch (Exception ex) { LogOnce("windows", ex); }
        try
        {
            if (DwmGetColorizationColor(out uint argb, out _) == 0)
                return Color.FromRgb((byte)((argb >> 16) & 0xFF), (byte)((argb >> 8) & 0xFF), (byte)(argb & 0xFF));
        }
        catch (Exception ex) { LogOnce("dwm", ex); }
        return null;
    }

    // ───────────────────────── the wallpaper ─────────────────────────

    /// <summary>
    /// Something that changes when the wallpaper does (its file and when it was written), to tell cheaply
    /// whether to pick the colour again. Null if the wallpaper can't be found.
    /// </summary>
    public static string? CurrentWallpaperKey()
    {
        try
        {
            var (path, solid) = Wallpaper();
            if (path != null) return path + "|" + File.GetLastWriteTimeUtc(path).Ticks;
            if (solid != null) return "colour|" + solid.Value;
        }
        catch (Exception ex) { LogOnce("wallpaper key", ex); }
        return null;
    }

    /// <summary>
    /// A vivid colour from the wallpaper, made dark enough for white text. Null if the wallpaper is grey or
    /// can't be read. Reading the picture takes some milliseconds: <see cref="FromWallpaperAsync"/> keeps it
    /// off the UI thread.
    /// </summary>
    public static Color? FromWallpaper()
    {
        try
        {
            var (path, solid) = Wallpaper();
            if (path != null) return FromPicture(path);
            if (solid != null)
            {
                // A plain colour background: use it if it's a colour at all.
                var c = solid.Value;
                ToHsv(c.R / 255.0, c.G / 255.0, c.B / 255.0, out _, out double s, out double v);
                return s < 0.2 || v < 0.2 ? null : Usable(c);
            }
        }
        catch (Exception ex) { LogOnce("wallpaper", ex); }
        return null;
    }

    public static Task<Color?> FromWallpaperAsync() => Task.Run(FromWallpaper);

    /// <summary>The primary screen's wallpaper file, or the background colour if there's no picture.</summary>
    private static (string? path, Color? solid) Wallpaper()
    {
        string? path = null;
        Color? solid = null;
        try { (path, solid) = FromDesktopWallpaper(); } catch (Exception ex) { LogOnce("desktop wallpaper", ex); }
        if (Usable(path)) return (path, null);

        try
        {
            var sb = new StringBuilder(520);
            if (SystemParametersInfo(SPI_GETDESKWALLPAPER, (uint)sb.Capacity, sb, 0) && Usable(sb.ToString())) return (sb.ToString(), null);
        }
        catch (Exception ex) { LogOnce("spi", ex); }

        // What Windows keeps a copy of (the original file may have been moved or deleted).
        string transcoded = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"Microsoft\Windows\Themes\TranscodedWallpaper");
        if (solid == null && File.Exists(transcoded)) return (transcoded, null);
        return (null, solid);
    }

    private static bool Usable(string? path) => !string.IsNullOrWhiteSpace(path) && File.Exists(path);

    private static (string? path, Color? solid) FromDesktopWallpaper()
    {
        object? obj = null;
        try
        {
            obj = new DesktopWallpaperClass();
            var dw = (IDesktopWallpaper)obj;
            string? path = null;

            // The primary screen's wallpaper (each screen can have its own).
            var primary = Native.PrimaryMonitor().rcMonitor;
            if (dw.GetMonitorDevicePathCount(out uint n) == 0)
            {
                for (uint i = 0; i < n && path == null; i++)
                {
                    if (dw.GetMonitorDevicePathAt(i, out var id) != 0 || id == null) continue;
                    if (dw.GetMonitorRECT(id, out var r) != 0) continue;
                    if (r.Left == primary.Left && r.Top == primary.Top && r.Right == primary.Right && r.Bottom == primary.Bottom
                        && dw.GetWallpaper(id, out var p) == 0 && !string.IsNullOrEmpty(p))
                        path = p;
                }
                if (path == null && n > 0 && dw.GetMonitorDevicePathAt(0, out var first) == 0 && first != null
                    && dw.GetWallpaper(first, out var p0) == 0 && !string.IsNullOrEmpty(p0))
                    path = p0;
            }
            if (path != null) return (path, null);

            if (dw.GetBackgroundColor(out uint bgr) == 0)
                return (null, Color.FromRgb((byte)(bgr & 0xFF), (byte)((bgr >> 8) & 0xFF), (byte)((bgr >> 16) & 0xFF)));
            return (null, null);
        }
        finally
        {
            try { if (obj != null) Marshal.ReleaseComObject(obj); } catch { }
        }
    }

    /// <summary>
    /// Shrink the picture to about 64 pixels wide, sort its colourful pixels into 24 hues, weighted by how
    /// vivid they are, and take the average colour of the strongest hue.
    /// </summary>
    private static Color? FromPicture(string path)
    {
        BitmapSource src;
        using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        {
            var bi = new BitmapImage();
            bi.BeginInit();
            bi.CacheOption = BitmapCacheOption.OnLoad;
            bi.CreateOptions = BitmapCreateOptions.IgnoreColorProfile;
            bi.DecodePixelWidth = 64;
            bi.StreamSource = fs;
            bi.EndInit();
            bi.Freeze();
            src = bi;
        }
        if (src.Format != PixelFormats.Bgra32)
        {
            var conv = new FormatConvertedBitmap(src, PixelFormats.Bgra32, null, 0);
            conv.Freeze();
            src = conv;
        }
        int w = src.PixelWidth, h = src.PixelHeight;
        if (w <= 0 || h <= 0) return null;
        var px = new byte[w * h * 4];
        src.CopyPixels(px, w * 4, 0);

        const int Buckets = 24;
        var weight = new double[Buckets];
        var rs = new double[Buckets];
        var gs = new double[Buckets];
        var bs = new double[Buckets];
        int count = 0;
        for (int i = 0; i < px.Length; i += 4)
        {
            if (px[i + 3] < 128) continue;
            count++;
            double b = px[i] / 255.0, g = px[i + 1] / 255.0, r = px[i + 2] / 255.0;
            ToHsv(r, g, b, out double hue, out double s, out double v);
            // Leave out greys, near-black and near-white: they're not what makes a picture's colour.
            if (s < 0.2 || v < 0.18 || (v > 0.92 && s < 0.3)) continue;
            int k = Math.Min(Buckets - 1, (int)(hue / 360 * Buckets));
            double wt = s * v;
            weight[k] += wt;
            rs[k] += r * wt; gs[k] += g * wt; bs[k] += b * wt;
        }
        if (count == 0) return null;

        // The strongest hue, counting its neighbours a little so a colour split across two buckets still wins.
        int best = -1;
        double bestScore = 0;
        for (int k = 0; k < Buckets; k++)
        {
            double score = weight[k] + 0.5 * (weight[(k + Buckets - 1) % Buckets] + weight[(k + 1) % Buckets]);
            if (score > bestScore) { bestScore = score; best = k; }
        }
        // Almost nothing colourful: a grey or black-and-white picture.
        if (best < 0 || weight[best] < count * 0.02) return null;

        double W = weight[best];
        var avg = Color.FromRgb(
            (byte)Math.Round(Math.Clamp(rs[best] / W, 0, 1) * 255),
            (byte)Math.Round(Math.Clamp(gs[best] / W, 0, 1) * 255),
            (byte)Math.Round(Math.Clamp(bs[best] / W, 0, 1) * 255));
        return Usable(avg);
    }

    /// <summary>
    /// Turn a colour into one that works as an accent: saturated enough to look like a colour, and not so
    /// light that white text on it is hard to read.
    /// </summary>
    private static Color Usable(Color c)
    {
        ToHsv(c.R / 255.0, c.G / 255.0, c.B / 255.0, out double h, out double s, out double v);
        s = Math.Max(s, 0.45);
        v = Math.Clamp(v, 0.55, 0.85);
        var outC = FromHsv(h, s, v);
        // Yellows and light greens are bright even at the same value: darken until white text has 3:1 contrast.
        while (v > 0.55 && 1.05 / (Luminance(outC) + 0.05) < 3)
        {
            v = Math.Max(0.55, v - 0.03);
            outC = FromHsv(h, s, v);
        }
        return outC;
    }

    private static double Luminance(Color c)
    {
        static double L(byte x) { double s = x / 255.0; return s <= 0.03928 ? s / 12.92 : Math.Pow((s + 0.055) / 1.055, 2.4); }
        return 0.2126 * L(c.R) + 0.7152 * L(c.G) + 0.0722 * L(c.B);
    }

    private static void ToHsv(double r, double g, double b, out double h, out double s, out double v)
    {
        double max = Math.Max(r, Math.Max(g, b)), min = Math.Min(r, Math.Min(g, b)), d = max - min;
        v = max;
        s = max <= 0 ? 0 : d / max;
        if (d <= 0) { h = 0; return; }
        if (max == r) h = 60 * (((g - b) / d) % 6);
        else if (max == g) h = 60 * ((b - r) / d + 2);
        else h = 60 * ((r - g) / d + 4);
        if (h < 0) h += 360;
    }

    private static Color FromHsv(double h, double s, double v)
    {
        double c = v * s, x = c * (1 - Math.Abs(h / 60 % 2 - 1)), m = v - c;
        (double r, double g, double b) = h switch
        {
            < 60 => (c, x, 0.0),
            < 120 => (x, c, 0.0),
            < 180 => (0.0, c, x),
            < 240 => (0.0, x, c),
            < 300 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        return Color.FromRgb((byte)Math.Round((r + m) * 255), (byte)Math.Round((g + m) * 255), (byte)Math.Round((b + m) * 255));
    }

    // ───────────────────────── Windows ─────────────────────────

    private const uint SPI_GETDESKWALLPAPER = 0x0073;

    [DllImport("dwmapi.dll")] private static extern int DwmGetColorizationColor(out uint colorization, out bool opaqueBlend);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool SystemParametersInfo(uint action, uint param, StringBuilder sb, uint winIni);

    [StructLayout(LayoutKind.Sequential)]
    private struct WRECT { public int Left, Top, Right, Bottom; }

    [ComImport, Guid("C2CF3110-460E-4FC1-B9D0-8A1C0C9CC4BD")]
    private class DesktopWallpaperClass { }

    // Only the methods up to the ones used; the order is what matters.
    [ComImport, Guid("B92B56A9-8B55-4E14-9A89-0199BBB6F93B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IDesktopWallpaper
    {
        [PreserveSig] int SetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string? monitorId, [MarshalAs(UnmanagedType.LPWStr)] string path);
        [PreserveSig] int GetWallpaper([MarshalAs(UnmanagedType.LPWStr)] string? monitorId, [MarshalAs(UnmanagedType.LPWStr)] out string? path);
        [PreserveSig] int GetMonitorDevicePathAt(uint index, [MarshalAs(UnmanagedType.LPWStr)] out string? monitorId);
        [PreserveSig] int GetMonitorDevicePathCount(out uint count);
        [PreserveSig] int GetMonitorRECT([MarshalAs(UnmanagedType.LPWStr)] string monitorId, out WRECT rect);
        [PreserveSig] int SetBackgroundColor(uint color);
        [PreserveSig] int GetBackgroundColor(out uint color);
    }
}
