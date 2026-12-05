using System;
using System.Collections.Generic;
using System.Numerics;
using System.Runtime.InteropServices;
using Windows.UI.Composition;
using Windows.UI.Composition.Desktop;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// A rounded shape in window pixels; radii for the top and bottom corners.
/// <paramref name="Opacity"/> fades the blur in and out; <paramref name="Detail"/> marks tiny pieces (the island's
/// inner curves) that only the smooth blur draws.
/// </summary>
internal readonly record struct BlurShape(int X, int Y, int W, int H, int RadiusTop, int RadiusBottom, double Opacity = 1, bool Detail = false);

/// <summary>
/// Blur behind the bar, the dock, menus and previews.
///
/// On Windows 11 this is one see-through window under the owner. Windows' composition layer paints the blurred
/// desktop into it, one piece per shape, each cut to smooth rounded corners. All pieces show the same blurred
/// picture, so where they overlap nothing gets darker and there are no seams.
///
/// On older Windows there's the fallback: one blurred window per shape, with square corners, because that kind of
/// blur ignores a window's cut-out shape.
/// </summary>
internal sealed class Backdrop
{
    private Host? _host;
    private bool _legacy;
    private readonly List<LegacyPane> _panes = new();
    private bool _hidden;

    /// <summary>True when shapes get real rounded corners and overlapping shapes are fine.</summary>
    public bool Smooth { get { Prepare(); return _host != null; } }

    /// <summary>The window the blur is drawn in, e.g. to put live window thumbnails onto. Created if needed.</summary>
    public IntPtr Prepare()
    {
        if (_host == null && !_legacy)
        {
            _host = Host.TryCreate();
            if (_host == null) _legacy = true;
        }
        if (_host != null) return _host.Hwnd;
        if (_panes.Count == 0) _panes.Add(new LegacyPane());
        return _panes[0].Hwnd;
    }

    /// <summary>Kept for the callers; windows are created on demand.</summary>
    public void Show() { }

    /// <summary>
    /// Put the blur just below <paramref name="owner"/>. <paramref name="px"/> is the owner's window rectangle in
    /// screen pixels; shapes are relative to it.
    /// </summary>
    public void Update(RECT px, IntPtr owner, IReadOnlyList<BlurShape> shapes)
    {
        Prepare();
        if (_host != null) { _host.Update(px, owner, shapes, !_hidden); return; }

        int n = 0;
        foreach (var s in shapes)
        {
            if (s.W <= 0 || s.H <= 0 || s.Detail || s.Opacity < 0.5) continue;
            if (n == _panes.Count) _panes.Add(new LegacyPane());
            _panes[n].Place(owner, px.Left + s.X, px.Top + s.Y, s.W, s.H, !_hidden);
            n++;
        }
        for (int i = n; i < _panes.Count; i++) _panes[i].Hide();
    }

    public void Hide(bool hide)
    {
        _hidden = hide;
        if (!hide) return;
        _host?.Hide();
        foreach (var p in _panes) p.Hide();
    }

    public void Close()
    {
        _host?.Destroy();
        _host = null;
        foreach (var p in _panes) p.Destroy();
        _panes.Clear();
    }

    // ───────────────────────── shared window plumbing ─────────────────────────

    private static WndProcDelegate? _proc;
    private static readonly HashSet<string> _registered = new();

    private static IntPtr WndProc(IntPtr h, int msg, IntPtr w, IntPtr l)
    {
        if (msg == WM_NCHITTEST) return new IntPtr(-1); // HTTRANSPARENT
        if (msg == WM_MOUSEACTIVATE) return new IntPtr(MA_NOACTIVATE);
        return DefWindowProc(h, msg, w, l);
    }

    private static IntPtr MakeWindow(string cls, int exStyle, IntPtr brush)
    {
        if (!_registered.Contains(cls))
        {
            _proc ??= WndProc;
            var wc = new WNDCLASSEX
            {
                cbSize = Marshal.SizeOf<WNDCLASSEX>(),
                lpfnWndProc = Marshal.GetFunctionPointerForDelegate(_proc),
                hInstance = GetModuleHandle(null),
                hbrBackground = brush,
                lpszClassName = cls,
            };
            if (RegisterClassEx(ref wc) == 0) Log.Write("blur: RegisterClassEx failed " + Marshal.GetLastWin32Error());
            _registered.Add(cls);
        }
        var hwnd = CreateWindowEx(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT_ | exStyle,
            cls, "", WS_POPUP, -32000, -32000, 1, 1, IntPtr.Zero, IntPtr.Zero, GetModuleHandle(null), IntPtr.Zero);
        if (hwnd == IntPtr.Zero) { Log.Write("blur: CreateWindowEx failed " + Marshal.GetLastWin32Error()); return hwnd; }
        int pref = 1; // DWMWCP_DONOTROUND
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref pref, sizeof(int));
        int noBorder = unchecked((int)0xFFFFFFFE); // DWMWA_COLOR_NONE
        DwmSetWindowAttribute(hwnd, 34 /* DWMWA_BORDER_COLOR */, ref noBorder, sizeof(int));
        return hwnd;
    }

    // ───────────────────────── Windows 11: composition ─────────────────────────
    //
    // All of this runs on a thread of its own. Windows applies composition changes only when the thread that made
    // them is idle, and the bar's thread is never idle while it animates: the blur used to freeze at its starting
    // size and catch up with a jump once the animation ended.

    [StructLayout(LayoutKind.Sequential)]
    private struct DispatcherQueueOptions { public int dwSize, threadType, apartmentType; }

    [DllImport("CoreMessaging.dll")]
    private static extern int CreateDispatcherQueueController(DispatcherQueueOptions options, out IntPtr controller);

    private static Windows.System.DispatcherQueueController? _queueController; // kept for the life of the app
    private static Windows.System.DispatcherQueue? _queue;
    private static int _queueThread;
    private static Compositor? _compositor;
    private static CompositionBrush? _blurBrush;
    private static bool _compositorTried;

    /// <summary>Run on the blur thread and wait for it (only used for setting things up).</summary>
    private static void RunSync(Action a)
    {
        if (_queue == null) throw new InvalidOperationException("no blur thread");
        if (Environment.CurrentManagedThreadId == _queueThread) { a(); return; }
        using var done = new System.Threading.ManualResetEventSlim();
        Exception? err = null;
        bool queued = _queue.TryEnqueue(() => { try { a(); } catch (Exception ex) { err = ex; } finally { done.Set(); } });
        if (!queued || !done.Wait(3000)) throw new TimeoutException("blur thread didn't answer");
        if (err != null) throw err;
    }

    private static void Post(Action a) => _queue?.TryEnqueue(() => { try { a(); } catch (Exception ex) { Log.Write("blur: " + ex.Message); } });

    private static bool StartCompositor()
    {
        if (_compositorTried) return _compositor != null;
        _compositorTried = true;
        try
        {
            if (Environment.OSVersion.Version.Build < 22000) { Log.Write("blur: Windows 10, using square-cornered blur"); return false; }
            var o = new DispatcherQueueOptions { dwSize = Marshal.SizeOf<DispatcherQueueOptions>(), threadType = 1 /* own thread */, apartmentType = 2 /* STA */ };
            int hr = CreateDispatcherQueueController(o, out IntPtr ctrl);
            if (hr != 0) throw new COMException("CreateDispatcherQueueController", hr);
            _queueController = Windows.System.DispatcherQueueController.FromAbi(ctrl);
            Marshal.Release(ctrl);
            _queue = _queueController.DispatcherQueue;
            using (var ready = new System.Threading.ManualResetEventSlim())
            {
                _queue.TryEnqueue(() => { _queueThread = Environment.CurrentManagedThreadId; ready.Set(); });
                if (!ready.Wait(3000)) throw new TimeoutException("blur thread didn't start");
            }
            RunSync(() =>
            {
                _compositor = new Compositor();
                _blurBrush = _compositor.CreateHostBackdropBrush();
            });
        }
        catch (Exception ex)
        {
            Log.Write("blur: composition unavailable, using square-cornered blur: " + ex.Message);
            _compositor = null;
        }
        return _compositor != null;
    }

    private static unsafe DesktopWindowTarget? CreateTarget(Compositor c, IntPtr hwnd)
    {
        var iid = new Guid("29E691FA-4567-4DCA-B319-D0F207EB6807"); // ICompositorDesktopInterop
        IntPtr unk = ((WinRT.IWinRTObject)c).NativeObject.ThisPtr;
        if (Marshal.QueryInterface(unk, in iid, out IntPtr interop) != 0) return null;
        try
        {
            var create = (delegate* unmanaged[Stdcall]<IntPtr, IntPtr, int, IntPtr*, int>)(*(*(void***)interop + 3));
            IntPtr raw;
            int hr = create(interop, hwnd, 0, &raw);
            if (hr != 0 || raw == IntPtr.Zero) { Log.Write("blur: CreateDesktopWindowTarget failed 0x" + hr.ToString("X")); return null; }
            var target = DesktopWindowTarget.FromAbi(raw);
            Marshal.Release(raw); // the wrapper holds its own reference
            return target;
        }
        finally { Marshal.Release(interop); }
    }

    /// <summary>The blur window. Created and changed only on the blur thread; the bar's thread just hands it work.</summary>
    private sealed class Host
    {
        private sealed record Pending(RECT Px, IntPtr Owner, BlurShape[] Shapes, bool Show);

        public IntPtr Hwnd { get; private set; }
        private readonly Compositor _c;
        private readonly DesktopWindowTarget _target;
        private readonly ContainerVisual _root;
        private readonly List<(SpriteVisual Sprite, CompositionRoundedRectangleGeometry Shape)> _sprites = new();
        private string _rgnKey = "";
        private bool _visible;
        private readonly object _lock = new();
        private Pending? _pending;
        private bool _scheduled, _dead;

        private Host(IntPtr hwnd, Compositor c, DesktopWindowTarget target)
        {
            Hwnd = hwnd; _c = c; _target = target;
            _root = c.CreateContainerVisual();
            _target.Root = _root;
        }

        public static Host? TryCreate()
        {
            if (!StartCompositor()) return null;
            Host? host = null;
            try
            {
                RunSync(() =>
                {
                    IntPtr hwnd = MakeWindow("BarDockBlurHost", 0x00200000 /* WS_EX_NOREDIRECTIONBITMAP */, IntPtr.Zero);
                    if (hwnd == IntPtr.Zero) return;
                    int on = 1;
                    DwmSetWindowAttribute(hwnd, 17 /* DWMWA_USE_HOSTBACKDROPBRUSH */, ref on, sizeof(int));
                    var target = CreateTarget(_compositor!, hwnd);
                    if (target == null) { DestroyWindow(hwnd); return; }
                    host = new Host(hwnd, _compositor!, target);
                });
            }
            catch (Exception ex) { Log.Write("blur: " + ex.Message); }
            return host;
        }

        /// <summary>From the bar's thread: only the newest request is kept, so the blur never falls behind.</summary>
        public void Update(RECT px, IntPtr owner, IReadOnlyList<BlurShape> shapes, bool show)
        {
            var arr = new BlurShape[shapes.Count];
            for (int i = 0; i < arr.Length; i++) arr[i] = shapes[i];
            lock (_lock)
            {
                if (_dead) return;
                _pending = new Pending(px, owner, arr, show);
                if (_scheduled) return;
                _scheduled = true;
            }
            Post(Drain);
        }

        private void Drain()
        {
            Pending? p;
            lock (_lock) { p = _pending; _pending = null; _scheduled = false; if (_dead) return; }
            if (p != null) Apply(p);
        }

        private void Apply(Pending p)
        {
            int n = 0;
            var rgnKey = new System.Text.StringBuilder();
            foreach (var s in p.Shapes)
            {
                if (s.W <= 0 || s.H <= 0 || s.Opacity <= 0.005) continue;
                if (n == _sprites.Count)
                {
                    var sprite = _c.CreateSpriteVisual();
                    sprite.Brush = _blurBrush;
                    var geo = _c.CreateRoundedRectangleGeometry();
                    sprite.Clip = _c.CreateGeometricClip(geo);
                    _root.Children.InsertAtTop(sprite);
                    _sprites.Add((sprite, geo));
                }
                var (sp, g) = _sprites[n];
                sp.IsVisible = true;
                sp.Opacity = (float)Math.Clamp(s.Opacity, 0, 1);
                sp.Offset = new Vector3(s.X, s.Y, 0);
                sp.Size = new Vector2(s.W, s.H);
                // One radius per shape. A square top (the island hanging out of the full bar) is made by letting the
                // rounded outline start above the piece; a square bottom by letting it end below.
                int r = Math.Max(s.RadiusTop, s.RadiusBottom);
                r = Math.Min(r, Math.Min(s.W, s.H + (s.RadiusTop == s.RadiusBottom ? 0 : r)) / 2);
                g.CornerRadius = new Vector2(r, r);
                if (s.RadiusTop == s.RadiusBottom) { g.Offset = Vector2.Zero; g.Size = new Vector2(s.W, s.H); }
                else if (s.RadiusTop < s.RadiusBottom) { g.Offset = new Vector2(0, -r); g.Size = new Vector2(s.W, s.H + r); }
                else { g.Offset = Vector2.Zero; g.Size = new Vector2(s.W, s.H + r); }
                rgnKey.Append(s.X).Append(',').Append(s.Y).Append(',').Append(s.W).Append(',').Append(s.H).Append(';');
                n++;
            }
            for (int i = n; i < _sprites.Count; i++) _sprites[i].Sprite.IsVisible = false;

            // The window only answers the mouse inside the shapes' rectangles, so the rest of the screen keeps working.
            string key = rgnKey.ToString();
            if (key != _rgnKey)
            {
                _rgnKey = key;
                IntPtr rgn = CreateRectRgn(0, 0, 0, 0);
                foreach (var s in p.Shapes)
                {
                    if (s.W <= 0 || s.H <= 0 || s.Opacity <= 0.005) continue;
                    IntPtr part = CreateRectRgn(s.X, s.Y, s.X + s.W, s.Y + s.H);
                    CombineRgn(rgn, rgn, part, RGN_OR);
                    DeleteObject(part);
                }
                SetWindowRgn(Hwnd, rgn, false); // Windows owns the region from here on
            }

            bool show = p.Show && n > 0;
            uint flags = SWP_NOACTIVATE | (show ? SWP_SHOWWINDOW : SWP_HIDEWINDOW);
            SetWindowPos(Hwnd, p.Owner == IntPtr.Zero ? HWND_TOPMOST : p.Owner, p.Px.Left, p.Px.Top, p.Px.Right - p.Px.Left, p.Px.Bottom - p.Px.Top, flags);
            _visible = show;
        }

        public void Hide()
        {
            lock (_lock) { _pending = null; if (_dead) return; }
            Post(() => { if (_visible && !_dead) { _visible = false; ShowWindow(Hwnd, SW_HIDE); } });
        }

        public void Destroy()
        {
            lock (_lock) { if (_dead) return; _dead = true; _pending = null; }
            var h = Hwnd;
            Post(() =>
            {
                try { _target.Root = null; _root.Dispose(); _target.Dispose(); } catch { }
                if (h != IntPtr.Zero) DestroyWindow(h);
            });
            Hwnd = IntPtr.Zero;
        }
    }

    // ───────────────────────── fallback: square blurred windows ─────────────────────────

    private sealed class LegacyPane
    {
        public IntPtr Hwnd { get; private set; }
        private bool _visible;

        public LegacyPane()
        {
            Hwnd = MakeWindow("BarDockBlurPane", 0, GetStockObject(4 /* BLACK_BRUSH */));
            if (Hwnd == IntPtr.Zero) return;
            EnableBlur(Hwnd, true);
            int none = 2; // DWMNCRP_DISABLED
            DwmSetWindowAttribute(Hwnd, 2 /* DWMWA_NCRENDERING_POLICY */, ref none, sizeof(int));
        }

        public void Place(IntPtr owner, int x, int y, int w, int h, bool show)
        {
            if (Hwnd == IntPtr.Zero) return;
            SetWindowPos(Hwnd, owner == IntPtr.Zero ? HWND_TOPMOST : owner, x, y, w, h, SWP_NOACTIVATE | (show ? SWP_SHOWWINDOW : 0));
            if (show) _visible = true;
        }

        public void Hide()
        {
            if (Hwnd == IntPtr.Zero || !_visible) return;
            _visible = false;
            ShowWindow(Hwnd, SW_HIDE);
        }

        public void Destroy()
        {
            if (Hwnd != IntPtr.Zero) DestroyWindow(Hwnd);
            Hwnd = IntPtr.Zero;
        }
    }
}
