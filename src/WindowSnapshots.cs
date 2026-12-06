using System;
using System.Collections.Concurrent;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Small pictures of windows taken while they're on screen, for the dock's previews of minimized windows:
/// Windows draws no live picture of a minimized window. The window in front is pictured a moment after it
/// comes to the front and every few seconds while it stays there (one small capture, off the UI thread),
/// and the dock takes one just before it minimizes a window. Only while the dock's previews are on.
/// </summary>
internal static class WindowSnapshots
{
    private const int MaxW = 400, MaxH = 260;

    private static readonly ConcurrentDictionary<IntPtr, BitmapSource> Shots = new();
    private static Hub? _hub;
    private static IntPtr _lastFront;
    private static readonly DispatcherTimer Every = new() { Interval = TimeSpan.FromSeconds(8) };
    private static readonly DispatcherTimer Soon = new() { Interval = TimeSpan.FromMilliseconds(700) };
    private static int _busy;
    private static DateTime _busySince;

    [DllImport("user32.dll")] private static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] private static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
    [DllImport("gdi32.dll")] private static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
    [DllImport("gdi32.dll")] private static extern bool DeleteDC(IntPtr dc);
    private const uint PW_RENDERFULLCONTENT = 2;

    public static void Start(Hub hub)
    {
        _hub = hub;
        hub.Changed += OnChanged;
        Every.Tick += (_, _) => CaptureFront();
        Soon.Tick += (_, _) => { Soon.Stop(); CaptureFront(); };
        Every.Start();
    }

    private static bool Wanted => _hub is { } h && h.Settings.ShowDock && h.Settings.DockPreviews;

    /// <summary>The last picture of a window, if one was taken.</summary>
    public static BitmapSource? Get(IntPtr hwnd) => Shots.TryGetValue(hwnd, out var b) ? b : null;

    private static void OnChanged()
    {
        if (_hub == null) return;
        if (!Wanted) { if (!Shots.IsEmpty) Shots.Clear(); return; }
        var front = _hub.Foreground?.Hwnd ?? IntPtr.Zero;
        if (front != _lastFront)
        {
            _lastFront = front;
            Soon.Stop();
            Soon.Start(); // after it has drawn itself
        }
        if (!Shots.IsEmpty)
        {
            var live = _hub.Windows.Select(w => w.Hwnd).ToHashSet();
            foreach (var k in Shots.Keys) if (!live.Contains(k)) Shots.TryRemove(k, out _);
        }
    }

    private static void CaptureFront()
    {
        if (!Wanted || _hub?.Foreground is not { Minimized: false } f) return;
        // One at a time; a window that doesn't answer holds it up for at most 10 seconds.
        if (Interlocked.CompareExchange(ref _busy, 1, 0) != 0 && (DateTime.Now - _busySince).TotalSeconds < 10) return;
        _busy = 1;
        _busySince = DateTime.Now;
        var hwnd = f.Hwnd;
        var th = new Thread(() =>
        {
            try { if (Capture(hwnd) is { } b) Shots[hwnd] = b; }
            catch (Exception ex) { SystemControls.LogOnce("snapshot", ex); }
            finally { _busy = 0; }
        }) { IsBackground = true, Name = "BarDock snapshot" };
        th.SetApartmentState(ApartmentState.STA);
        th.Start();
    }

    /// <summary>Picture a window now, on this thread (the dock, just before it minimizes one).</summary>
    public static void CaptureNow(IntPtr hwnd)
    {
        if (!Wanted) return;
        try { if (Capture(hwnd) is { } b) Shots[hwnd] = b; }
        catch (Exception ex) { SystemControls.LogOnce("snapshot", ex); }
    }

    private static BitmapSource? Capture(IntPtr hwnd)
    {
        if (!IsWindowVisible(hwnd) || IsIconic(hwnd) || IsCloaked(hwnd)) return null;
        GetWindowRect(hwnd, out RECT wr);
        var fr = GetFrame(hwnd);
        int w = wr.Right - wr.Left, h = wr.Bottom - wr.Top;
        if (w < 16 || h < 16 || w > 16000 || h > 16000) return null;
        // The visible frame inside the window's rectangle (which has invisible borders for resizing).
        int fx = Math.Clamp(fr.Left - wr.Left, 0, w - 1), fy = Math.Clamp(fr.Top - wr.Top, 0, h - 1);
        int fw = Math.Clamp(fr.Right - fr.Left, 1, w - fx), fh = Math.Clamp(fr.Bottom - fr.Top, 1, h - fy);

        IntPtr screen = GetDC(IntPtr.Zero);
        IntPtr dc = CreateCompatibleDC(screen);
        IntPtr bmp = CreateCompatibleBitmap(screen, w, h);
        ReleaseDC(IntPtr.Zero, screen);
        if (dc == IntPtr.Zero || bmp == IntPtr.Zero)
        {
            if (dc != IntPtr.Zero) DeleteDC(dc);
            if (bmp != IntPtr.Zero) DeleteObject(bmp);
            return null;
        }
        try
        {
            var old = SelectObject(dc, bmp);
            bool ok = PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT);
            SelectObject(dc, old);
            if (!ok) return null;
            BitmapSource src = Imaging.CreateBitmapSourceFromHBitmap(bmp, IntPtr.Zero, new Int32Rect(fx, fy, fw, fh), BitmapSizeOptions.FromEmptyOptions());
            double k = Math.Min(1, Math.Min((double)MaxW / fw, (double)MaxH / fh));
            if (k < 1) src = new TransformedBitmap(src, new ScaleTransform(k, k));
            // Opaque, and copied so the full-size capture can go.
            var small = new WriteableBitmap(new FormatConvertedBitmap(src, PixelFormats.Bgr32, null, 0));
            small.Freeze();
            return small;
        }
        finally
        {
            DeleteDC(dc);
            DeleteObject(bmp);
        }
    }
}
