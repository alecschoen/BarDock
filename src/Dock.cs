using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// The dock from mockup D4: pinned apps, then other open apps, then the stacks (Downloads and any folders
/// you add) and the Recycle Bin.
/// Icons magnify under the mouse, open apps get a dot, launching bounces the icon.
/// It slides away when the active window covers it (or is maximized); push the mouse to the bottom edge to bring it back.
/// A stack fans its folder's newest files out above the dock.
/// </summary>
internal sealed class Dock : Window
{
    private enum Kind { App, Separator, Stack, Trash }

    private sealed class Item
    {
        public Kind Kind;
        public string Key = "";
        public string Name = "";
        public PinnedApp? Pin;
        public string? ExePath;
        /// <summary>A stack's folder (Downloads, or one the user added).</summary>
        public string? Folder;
        public FolderIcon? FolderIcon;
        /// <summary>The file a "newest file" stack icon shows (null: it shows the folder).</summary>
        public string? NewestShown;
        public List<AppWindow> Windows = new();
        public readonly Border Tile = new();
        public readonly Ellipse Dot = new() { Width = 4, Height = 4 };
        public readonly Smooth Scale = new(1, 18);
        /// <summary>How far the icon rises in the wave that follows the mouse when magnify is off (in DIPs).</summary>
        public readonly Smooth Rise = new(0, 16);
        public DateTime BounceStart = DateTime.MinValue;
        /// <summary>When the app last asked for attention with a bounce (they hop higher, and at most every 30 s).</summary>
        public DateTime AttnStart = DateTime.MinValue;
        /// <summary>An app asked for attention and hasn't been brought to the front since.</summary>
        public bool Attention, WasFlashing;
        /// <summary>Progress bar and attention dot, drawn over the icon and scaled with it (only made when apps' signals are on).</summary>
        public Viewbox? Deco;
        /// <summary>The app's badge, beside the icon's top-right corner: drawn at its own pixel size, never stretched, so it stays sharp.</summary>
        public Image? BadgeImg;
        public Border? ProgTrack, ProgFill;
        public Ellipse? AttnDot;
        public TaskSignals.ProgressKind ProgKind;
        public bool BadgeLaidOut;
        /// <summary>The "springy" motion: how big the icon is drawn (1 = its size) and how fast that's changing.</summary>
        public double Spring = 1, SpringV;
        public double X, Size, Center;
        /// <summary>Where the icon is drawn while things slide around during a drag (X is its slot).</summary>
        public readonly Smooth DrawX = new(0, 20);
        public bool Placed;
    }

    private sealed class FanItem
    {
        public FileSystemInfo File = null!;
        public readonly Canvas Root = new();
        public readonly Border Icon = new();
        public readonly Border Label = new();
        public double LabelW;
    }

    private const double Pad = 7, Gap = 6, BottomMargin = 6, MaxScale = 1.55;
    private const double SidePad = 13;  // room at the panel's ends, so the first and last icons don't hug its rounded edges

    private readonly Hub _hub;
    private readonly Theme _t;
    private readonly Settings _s;
    private readonly double S;
    private readonly Brush _fg, _sub, _dotBrush, _accent;

    private IntPtr _hwnd;
    private Backdrop? _backdrop;
    private double _scale = 1, _winW = 900;
    private readonly Canvas _root = new() { Background = Brushes.Transparent };
    private readonly Border _panel = new();
    private readonly Border _label = new();
    private readonly TextBlock _labelText;
    private readonly List<Item> _items = new();
    private readonly List<string> _runningOrder = new();
    private string _itemsKey = "";
    private double _mouseX = double.NaN, _mouseY = double.NaN;
    private double _panelTop;          // where the panel's top is, in the window (for the fan and drops)
    private Item? _dropItem;           // the icon files are being dragged over
    private int _dropStackAt = -1;     // folders dragged right of the divider: where in _items they'd go as a stack
    private string _dropStackName = "";
    private readonly Smooth _dropGap = new(0, 18); // the room that opens there
    private int _lastGapAt;
    private FanItem? _fanPress;        // a fan file the mouse went down on (it may turn into a drag)
    private Point _fanPressPt;
    private Item? _hoverItem;

    // Dragging an icon to a new place
    private Item? _press, _drag;
    private Point _pressPt;
    private double _dragX;
    private DateTime _slideUntil = DateTime.MinValue;

    private readonly Smooth _slide = new(0, 11);   // 0 shown, 1 hidden
    private bool _revealed;
    private DateTime _outsideSince = DateTime.MaxValue;
    private readonly DispatcherTimer _cursor = new() { Interval = TimeSpan.FromMilliseconds(60) };
    private readonly FrameLoop _loop;
    private bool _menuOpen;

    // The Recycle Bin's icon shows whether anything is in it. Asking Windows can take a moment with a big bin,
    // so it's asked off the UI thread every few seconds, and straight away after something is dropped on it.
    private readonly DispatcherTimer _binTimer = new() { Interval = TimeSpan.FromSeconds(3) };
    private bool _binFull, _binChecking;

    private readonly List<FanItem> _fan = new();
    private double _fanU;               // how far the fan is through opening, 0 to 1, on a steady clock
    private const double FanOpenSec = 0.45, FanCloseSec = 0.45;
    private Item? _fanStack;            // the stack whose fan is open (or still closing)
    private bool _fanOpen;
    private IntPtr _fanOpenedOver;
    private RECT _panelPx;
    private IDisposable? _fanHook;

    // The window is only as tall as the magnified icons need; it grows while the Downloads fan is open.
    private double _winH = 200, _maxH = 800;

    // Live window previews above a hovered app
    private WindowPreview? _preview;
    private Item? _previewItem;
    private readonly DispatcherTimer _previewTimer = new() { Interval = TimeSpan.FromMilliseconds(450) };
    private DateTime _previewLeave = DateTime.MaxValue;
    /// <summary>Where the mouse was when a window was closed from the preview: the card, now smaller, stays until it moves.</summary>
    private POINT? _previewHoldAt;

    /// <summary>The screen it's on (null: the main screen), and that screen's handle as last looked up.</summary>
    private readonly string? _screenId;
    private IntPtr _screen;
    /// <summary>On the main screen (only that one handles shortcuts and the like).</summary>
    public bool IsMain => _screenId == null;
    /// <summary>Screens changed: look this one up again (its handle can change).</summary>
    public void RefreshScreen() => _screen = Screens.Handle(_screenId);
    public string? ScreenId => _screenId;
    private MONITORINFO Mon() => _screenId == null ? PrimaryMonitor() : Screens.Of(_screen);

    public Dock(Hub hub, string? screenId = null)
    {
        _screenId = screenId;
        _screen = Screens.Handle(screenId);
        _hub = hub; _t = hub.Theme; _s = hub.Settings;
        IconCache.Light = _t.Fg.R < 128;
        S = Math.Clamp(_s.DockIconSize, 32, 96);
        _fg = Theme.Brush(_t.Fg); _sub = Theme.Brush(_t.Sub);
        _dotBrush = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.75)); _accent = Theme.Brush(_t.Accent);

        Title = "BarDock dock";
        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        FontFamily = Ui.Font;
        UseLayoutRounding = true;
        _winH = BaseHeight();
        Width = 900; Height = _winH; Left = 0; Top = 0;
        Content = _root;
        RenderOptions.SetBitmapScalingMode(_root, BitmapScalingMode.HighQuality);

        _panel.Background = Theme.Brush(_t.DockBg);
        _panel.BorderBrush = Theme.Brush(_t.Edge);
        _panel.BorderThickness = new Thickness(1);
        _panel.CornerRadius = new CornerRadius(Math.Round(S * 0.42));
        _root.Children.Add(_panel);

        _labelText = Ui.Text("", _fg, 12.5, FontWeights.SemiBold);
        _label.Child = _labelText;
        _label.Background = Theme.Brush(_t.Tooltip);
        _label.BorderBrush = Theme.Brush(_t.Edge);
        _label.BorderThickness = new Thickness(1);
        _label.CornerRadius = new CornerRadius(7);
        _label.Padding = new Thickness(10, 4, 10, 5);
        _label.IsHitTestVisible = false;
        _label.Opacity = 0;
        Panel.SetZIndex(_label, 100);
        _root.Children.Add(_label);

        _loop = new FrameLoop(Frame);
        _root.MouseMove += (_, e) => { var p = e.GetPosition(_root); _mouseX = p.X; _mouseY = p.Y; _loop.Kick(); };
        _root.MouseLeave += (_, _) => { _mouseX = _mouseY = double.NaN; _loop.Kick(); };

        // Files dropped on the dock: on the Recycle Bin they're recycled, on a stack they move into its folder,
        // on an app they open in it. A folder dropped right of the divider is kept as a stack.
        _root.AllowDrop = true;
        _root.DragOver += OnDragOver;
        _root.DragEnter += OnDragOver;
        _root.DragLeave += (_, _) => { _dropItem = null; _dropStackAt = -1; _mouseX = _mouseY = double.NaN; _loop.Kick(); };
        _root.Drop += OnDrop;

        _cursor.Tick += (_, _) => CheckCursor();
        _binTimer.Tick += (_, _) => { CheckBin(); CheckNewest(); };
        _previewTimer.Tick += (_, _) => { _previewTimer.Stop(); MaybeShowPreview(); };
        _hub.Changed += OnHubChanged;
        _signals = _hub.Signals;
        if (_signals != null) _signals.Changed += OnSignal;
        SourceInitialized += OnSourceInitialized;
        DpiChanged += (_, _) => Dispatcher.BeginInvoke(new Action(Reposition));
        Loaded += (_, _) => { OnHubChanged(); _cursor.Start(); _binTimer.Start(); CheckBin(); CheckNewest(); _slide.Snap(); _loop.Kick(); };
    }

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        _hwnd = new WindowInteropHelper(this).Handle;
        MakeToolWindow(_hwnd, noActivate: true);
        int pref = 1;
        DwmSetWindowAttribute(_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref pref, sizeof(int));
        HwndSource.FromHwnd(_hwnd)?.AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool handled) =>
        {
            if (msg == WM_MOUSEACTIVATE) { handled = true; return new IntPtr(MA_NOACTIVATE); }
            return IntPtr.Zero;
        });
        if (_s.Blur) { _backdrop = new Backdrop(); _backdrop.Show(); }
        Reposition();
    }

    /// <summary>Bottom centre of the primary monitor, wide enough for the magnified icons and the fan labels.</summary>
    public void Reposition()
    {
        if (_hwnd == IntPtr.Zero) return;
        var info = Mon();
        var mon = info.rcMonitor;
        // With the Windows taskbar showing, sit on top of it rather than over it.
        if (!_s.HideTaskbar && info.rcWork.Bottom < mon.Bottom && info.rcWork.Bottom > mon.Top + mon.Height / 2) mon.Bottom = info.rcWork.Bottom;
        SetWindowPos(_hwnd, HWND_TOPMOST, mon.Left + mon.Width / 2 - 50, mon.Bottom - 100, 100, 100, SWP_NOACTIVATE);
        _scale = GetDpiForWindow(_hwnd) / 96.0;
        if (_scale <= 0) _scale = 1;
        foreach (var it in _items) it.BadgeLaidOut = false; // badges are sized in screen pixels
        double baseW = BaseWidth();
        double monW = mon.Width / _scale;
        _winW = Math.Min(monW, Math.Max(700, baseW * MaxScale + 2 * S + 560));
        _maxH = mon.Height / _scale - 44; // never reach up into the top bar
        // Always tall enough for the Downloads fan. Resizing the window when the fan opens made the dock flash;
        // the empty part is fully see-through, so clicks there go to the windows underneath.
        _winH = Math.Min(_maxH, Math.Max(BaseHeight(), S + 2 * Pad + BottomMargin + 14 + 11 * (S + 10) + 36));
        int wpx = (int)Math.Ceiling(_winW * _scale), hpx = (int)Math.Ceiling(_winH * _scale);
        SetWindowPos(_hwnd, HWND_TOPMOST, mon.Left + (mon.Width - wpx) / 2, mon.Bottom - hpx, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        _root.Width = _winW; _root.Height = _winH;
        _loop.Kick();
    }

    /// <summary>Room for the icons at full magnification, a launch bounce and the name label.</summary>
    private double BaseHeight() => Math.Ceiling(S * MaxScale + S * 0.45 + 2 * Pad + BottomMargin + 48);

    /// <summary>The pinned apps (or whether open apps show) changed in the settings window.</summary>
    public void PinsChanged()
    {
        _itemsKey = "";
        OnHubChanged();
    }

    /// <summary>With a dock on several screens, the others show this dock's change to pins or stacks too.</summary>
    private void SyncOthers(bool stacks = false) =>
        App.Current_.ForDocks(d => { if (!ReferenceEquals(d, this)) { d.PinsChanged(); if (stacks) d.StacksChanged(); } });

    /// <summary>A stack's icon choice changed in the settings window.</summary>
    public void StacksChanged() => CheckNewest();

    /// <summary>A setting changed from the bar's menu.</summary>
    public void SettingsChanged()
    {
        _revealed = false;
        UpdateHidden();
        _loop.Kick();
    }

    private double BaseWidth()
    {
        double w = 2 * SidePad;
        foreach (var it in _items) w += (it.Kind == Kind.Separator ? 1 + 2 * Gap : S) + Gap;
        return Math.Max(w - Gap, S + 2 * SidePad);
    }

    // ───────────────────────── items ─────────────────────────

    /// <summary>Keys that stay the same when pins are reordered, so the icons can slide instead of being rebuilt.</summary>
    private static List<string> PinKeys(List<PinnedApp> pins)
    {
        var seen = new Dictionary<string, int>();
        var keys = new List<string>();
        foreach (var p in pins)
        {
            string k = "pin:" + p.Path + "|" + p.Args;
            seen[k] = seen.TryGetValue(k, out int n) ? n + 1 : 0;
            keys.Add(k + "#" + seen[k]);
        }
        return keys;
    }

    private void OnHubChanged()
    {
        // Don't reshuffle the icons under a drag; catch up when it ends.
        if (_drag != null) return;
        var windows = _hub.Windows;
        if (_s.DockThisDesktop) windows = windows.Where(w => VirtualDesktop.IsOnCurrent(w.Hwnd)).ToList();
        var pins = _s.Pinned;
        var list = new List<(Kind kind, string key, string name, PinnedApp? pin, string? exe, List<AppWindow> wins)>();
        var claimed = new HashSet<AppWindow>();
        var pinKeys = PinKeys(pins);
        for (int pi = 0; pi < pins.Count; pi++)
        {
            var p = pins[pi];
            if (p.Stack)
            {
                // A stack moved in among the pinned apps.
                bool dl = p.Path == PinnedApp.DownloadsPath;
                if (dl ? !_s.DockDownloads : !_s.Stacks.Any(x => SamePath(x.Path, p.Path))) continue;
                list.Add((Kind.Stack, StackKey(p.Path), dl ? "Downloads" : Launcher.FolderName(p.Path), p, dl ? Launcher.Downloads : p.Path, new()));
                continue;
            }
            var wins = windows.Where(w => Launcher.Matches(p, w)).ToList();
            foreach (var w in wins) claimed.Add(w);
            list.Add((Kind.App, pinKeys[pi], p.Name, p, Launcher.Target(p.Path), wins));
        }
        if (_s.DockShowRunning)
        {
            var groups = windows.Where(w => !claimed.Contains(w)).GroupBy(w => w.AppKey).ToDictionary(g => g.Key, g => g.ToList());
            foreach (var k in groups.Keys) if (!_runningOrder.Contains(k)) _runningOrder.Add(k);
            _runningOrder.RemoveAll(k => !groups.ContainsKey(k));
            bool sep = false;
            foreach (var k in _runningOrder)
            {
                var wins = groups[k];
                if (!sep && _s.DockDivider) list.Add((Kind.Separator, "sep1", "", null, null, new()));
                sep = true;
                list.Add((Kind.App, "run:" + k, WindowTracker.DisplayName(wins[0]), null, wins[0].ExePath, wins));
            }
        }
        if (_s.DockRecent)
        {
            // All desktops' windows: switching desktops doesn't close anything.
            TrackRecent(_hub.Windows, claimed);
            var pinned = pins.Select(p => Launcher.Target(p.Path) ?? p.Path).ToHashSet(StringComparer.OrdinalIgnoreCase);
            bool sep = false;
            foreach (var r in _s.RecentApps.Where(r => !IsOpen(r, _hub.Windows) && !pinned.Contains(r.Path)).Take(3))
            {
                if (!sep) { list.Add((Kind.Separator, "sep3", "", null, null, new())); sep = true; }
                list.Add((Kind.App, "recent:" + r.Path.ToLowerInvariant(), r.Name, null, r.Path, new()));
            }
        }
        list.Add((Kind.Separator, "sep2", "", null, null, new()));
        // The stacks that aren't among the pinned apps: Downloads first, then the others.
        if (_s.DockDownloads && !pins.Any(p => p.Stack && p.Path == PinnedApp.DownloadsPath))
            list.Add((Kind.Stack, "downloads", "Downloads", null, Launcher.Downloads, new()));
        foreach (var st in _s.Stacks)
            if (!pins.Any(p => p.Stack && SamePath(p.Path, st.Path)))
                list.Add((Kind.Stack, StackKey(st.Path), Launcher.FolderName(st.Path), null, st.Path, new()));
        list.Add((Kind.Trash, "trash", "Recycle Bin", null, null, new()));

        string key = string.Join("\n", list.Select(i => i.key));
        if (key != _itemsKey)
        {
            var old = new Dictionary<string, Item>();
            foreach (var it in _items) old[it.Key] = it;
            foreach (var it in _items) { _root.Children.Remove(it.Tile); _root.Children.Remove(it.Dot); if (it.Deco != null) _root.Children.Remove(it.Deco); if (it.BadgeImg != null) _root.Children.Remove(it.BadgeImg); }
            _items.Clear();
            foreach (var d in list)
            {
                var it = old.TryGetValue(d.key, out var o) ? o
                    : d.kind == Kind.Stack ? NewItem(d.kind, d.key, d.name, null, null, folder: d.exe)
                    : NewItem(d.kind, d.key, d.name, d.pin, d.exe);
                if (it.Kind == Kind.Stack) it.Pin = d.pin; // among the pinned apps, or not
                _items.Add(it);
                _root.Children.Add(it.Tile);
                _root.Children.Add(it.Dot);
                if (_hub.Signals != null && it.Kind == Kind.App)
                {
                    _root.Children.Add(it.Deco ??= MakeDeco(it));
                    _root.Children.Add(it.BadgeImg!);
                }
            }
            _itemsKey = key;
            Reposition();
        }
        // Update windows and running dots
        var fgKey = _hub.Foreground?.AppKey;
        for (int i = 0; i < list.Count; i++)
        {
            var it = _items[i];
            it.Windows = list[i].wins;
            bool running = it.Windows.Count > 0;
            bool front = running && fgKey != null && it.Windows.Any(w => w.AppKey == fgKey);
            it.Dot.Fill = front ? _accent : _dotBrush;
            it.Dot.Visibility = running ? Visibility.Visible : Visibility.Hidden;
            // Bringing the app to the front answers its call for attention.
            if (front || !running) it.Attention = false;
        }
        UpdateSignals();
        UpdateHidden();
        if (_fanStack != null && !_items.Contains(_fanStack)) { SetFan(false); ClearFan(); }
        if (_fanOpen && _hub.Foreground != null && _hub.Foreground.Hwnd != _fanOpenedOver) SetFan(false);
        if (_preview != null && _previewItem != null)
        {
            if (!_items.Contains(_previewItem) || _previewItem.Windows.Count == 0) HidePreview();
            else ShowPreview(_previewItem, onlyIfChanged: true);
        }
    }

    private static bool SamePath(string a, string b) => string.Equals(a.TrimEnd('\\'), b.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase);

    /// <summary>A stack's item key, the same wherever it sits in the dock (so it slides instead of being rebuilt).</summary>
    private static string StackKey(string path) => path == PinnedApp.DownloadsPath ? "downloads" : "stack:" + path.ToLowerInvariant();

    private Dictionary<string, PinnedApp>? _lastOpen;

    /// <summary>Notice apps that were open (and not pinned) and now aren't: they go to the front of the recent list.</summary>
    private void TrackRecent(List<AppWindow> windows, HashSet<AppWindow> claimed)
    {
        var now = new Dictionary<string, PinnedApp>();
        foreach (var w in windows)
        {
            if (claimed.Contains(w) || now.ContainsKey(w.AppKey) || w.ExePath.Length == 0) continue;
            // How to start it again: its exe, or a Store app's id (asked while it's still open).
            if (_lastOpen != null && _lastOpen.TryGetValue(w.AppKey, out var known)) { now[w.AppKey] = known; continue; }
            if (WindowTracker.PinFor(w, WindowTracker.DisplayName(w)) is PinnedApp p) now[w.AppKey] = p;
        }
        // Only one dock keeps the list, or each screen's dock would add the same app again.
        if (_lastOpen != null && ReferenceEquals(App.Current_.DockWindow, this))
        {
            bool changed = false;
            foreach (var (key, app) in _lastOpen)
            {
                if (now.ContainsKey(key)) continue;
                if (app.Match == null && !File.Exists(app.Path)) continue;
                _s.RecentApps.RemoveAll(r => SameApp(r, app));
                _s.RecentApps.Insert(0, app);
                changed = true;
            }
            if (changed)
            {
                if (_s.RecentApps.Count > 3) _s.RecentApps.RemoveRange(3, _s.RecentApps.Count - 3);
                _s.Save();
            }
        }
        _lastOpen = now;
    }

    private static bool SameApp(PinnedApp a, PinnedApp b) => string.Equals(a.Path, b.Path, StringComparison.OrdinalIgnoreCase);

    /// <summary>Whether one of these windows belongs to the recent app (by exe, or a Store app's exe name).</summary>
    private static bool IsOpen(PinnedApp r, List<AppWindow> windows) => r.Match != null
        ? windows.Any(w => System.IO.Path.GetFileName(w.ExePath).Equals(r.Match, StringComparison.OrdinalIgnoreCase))
        : windows.Any(w => string.Equals(w.ExePath, r.Path, StringComparison.OrdinalIgnoreCase));

    private bool _signalsDue;

    /// <summary>A badge or progress setting changed: redraw (turning the attention dot off also clears it).</summary>
    public void SignalsChanged()
    {
        if (!_s.DockAttentionDot) foreach (var it in _items) it.Attention = false;
        UpdateSignals();
    }
    private static readonly Brush AttnBrush = Theme.Brush(Color.FromRgb(0xF5, 0x9E, 0x0B));

    /// <summary>The progress bar and attention dot over an app's icon, laid out on a 52-unit icon and scaled with it; and
    /// its badge, which is laid out on its own (see <see cref="PlaceBadge"/>).</summary>
    private Viewbox MakeDeco(Item it)
    {
        var c = new Canvas { Width = 52, Height = 52 };
        it.BadgeImg = new Image { Stretch = Stretch.Fill, Visibility = Visibility.Collapsed, IsHitTestVisible = false };
        RenderOptions.SetBitmapScalingMode(it.BadgeImg, BitmapScalingMode.NearestNeighbor);
        it.BadgeImg.Effect = new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 3, ShadowDepth = 1, Opacity = 0.4 };
        Panel.SetZIndex(it.BadgeImg, 6);
        it.ProgFill = new Border { Height = 5, CornerRadius = new CornerRadius(2.5), HorizontalAlignment = HorizontalAlignment.Left, Background = Brushes.White };
        it.ProgTrack = new Border
        {
            Width = 40, Height = 5, CornerRadius = new CornerRadius(2.5), Background = new SolidColorBrush(Color.FromArgb(140, 0, 0, 0)),
            BorderBrush = new SolidColorBrush(Color.FromArgb(120, 255, 255, 255)), BorderThickness = new Thickness(0.75), // the empty part shows on dark icons too
            Child = it.ProgFill, ClipToBounds = true, Visibility = Visibility.Collapsed,
        };
        Canvas.SetLeft(it.ProgTrack, 6); Canvas.SetTop(it.ProgTrack, 42);
        it.AttnDot = new Ellipse { Width = 14, Height = 14, Fill = AttnBrush, Stroke = Theme.Brush(Color.FromRgb(_t.DockBg.R, _t.DockBg.G, _t.DockBg.B)), StrokeThickness = 2, Visibility = Visibility.Collapsed };
        Canvas.SetTop(it.AttnDot, -4);
        c.Children.Add(it.ProgTrack);
        c.Children.Add(it.AttnDot);
        var v = new Viewbox { Child = c, Stretch = Stretch.Uniform, IsHitTestVisible = false };
        Panel.SetZIndex(v, 5);
        return v;
    }

    /// <summary>
    /// Put the badge on the icon drawn at (left, top), <paramref name="drawn"/> DIPs square: its middle where the
    /// icon's top-right corner is, at the picture's own size in screen pixels and on whole pixels, as the taskbar
    /// shows it. Apps send small pictures (Teams' status is about 16 pixels), which blur when they're enlarged.
    /// </summary>
    private void PlaceBadge(Item it, double left, double top, double drawn)
    {
        var b = it.BadgeImg;
        if (b?.Source == null) return;
        if (!it.BadgeLaidOut)
        {
            int px = b.Source is BitmapSource bs ? bs.PixelWidth : 16, py = b.Source is BitmapSource bs2 ? bs2.PixelHeight : 16;
            b.Width = px / _scale; b.Height = py / _scale;
            it.BadgeLaidOut = true;
        }
        double cx = left + drawn * 47 / 52, cy = top + drawn * 5 / 52;
        Canvas.SetLeft(b, Math.Round((cx - b.Width / 2) * _scale) / _scale);
        Canvas.SetTop(b, Math.Round((cy - b.Height / 2) * _scale) / _scale);
        b.Opacity = it.Tile.Opacity;
    }

    /// <summary>Show what apps sent about their windows: badges, progress, and bounce for attention.</summary>
    private void UpdateSignals()
    {
        _signalsDue = false;
        var sig = _hub.Signals;
        if (sig == null) return;
        var now = DateTime.Now;
        foreach (var it in _items)
        {
            if (it.Deco == null || it.BadgeImg == null || it.ProgTrack == null || it.ProgFill == null || it.AttnDot == null) continue;
            ImageSource? badge = null;
            var prog = (kind: TaskSignals.ProgressKind.None, value: 0.0);
            bool flashing = false;
            foreach (var w in it.Windows)
            {
                if (badge == null && _s.DockBadges) badge = sig.Badge(w.Hwnd);
                if (prog.kind == TaskSignals.ProgressKind.None && _s.DockProgress) prog = sig.Progress(w.Hwnd);
                flashing |= sig.IsFlashing(w.Hwnd);
            }
            // A new call for attention (not one that's still going on).
            bool front = _hub.Foreground != null && it.Windows.Any(w => w.Hwnd == _hub.Foreground.Hwnd);
            if (flashing && !it.WasFlashing && !front)
            {
                if (_s.DockBounce && (now - it.AttnStart).TotalSeconds > 30) { it.AttnStart = now; _loop.Kick(); }
                if (_s.DockAttentionDot) it.Attention = true;
            }
            it.WasFlashing = flashing;

            if (it.BadgeImg.Source != badge)
            {
                it.BadgeImg.Source = badge;
                it.BadgeImg.Visibility = badge != null ? Visibility.Visible : Visibility.Collapsed;
                it.BadgeLaidOut = false;
            }
            it.AttnDot.Visibility = it.Attention ? Visibility.Visible : Visibility.Collapsed;
            Canvas.SetLeft(it.AttnDot, badge != null ? -4 : 42);

            it.ProgTrack.Visibility = prog.kind == TaskSignals.ProgressKind.None ? Visibility.Collapsed : Visibility.Visible;
            if (prog.kind != it.ProgKind)
            {
                it.ProgFill.Background = prog.kind switch
                {
                    TaskSignals.ProgressKind.Error => Theme.Brush(Color.FromRgb(0xEF, 0x44, 0x44)),
                    TaskSignals.ProgressKind.Paused => Theme.Brush(Color.FromRgb(0xFA, 0xCC, 0x15)),
                    _ => Brushes.White,
                };
                if (prog.kind == TaskSignals.ProgressKind.Indeterminate)
                {
                    // No amount known: a short piece slides back and forth.
                    it.ProgFill.Width = 14;
                    var tr = new TranslateTransform();
                    it.ProgFill.RenderTransform = tr;
                    tr.BeginAnimation(TranslateTransform.XProperty, new System.Windows.Media.Animation.DoubleAnimation(0, 26, TimeSpan.FromSeconds(0.9))
                    { AutoReverse = true, RepeatBehavior = System.Windows.Media.Animation.RepeatBehavior.Forever });
                }
                else it.ProgFill.RenderTransform = Transform.Identity;
                it.ProgKind = prog.kind;
            }
            if (prog.kind is not (TaskSignals.ProgressKind.None or TaskSignals.ProgressKind.Indeterminate))
                it.ProgFill.Width = Math.Max(3, 40 * prog.value);
        }
    }

    private Item NewItem(Kind kind, string key, string name, PinnedApp? pin, string? exe, string? folder = null)
    {
        var it = new Item { Kind = kind, Key = key, Name = name, Pin = pin, ExePath = exe, Folder = folder };
        if (kind == Kind.Separator)
        {
            it.Tile.Width = 1; it.Tile.Background = Theme.Brush(_t.Line);
            it.Tile.IsHitTestVisible = false;
            it.Dot.Visibility = Visibility.Hidden;
            return it;
        }
        if (kind == Kind.Stack)
        {
            // Drawn rather than Windows' icon, so its front can tip open as the fan's files rise out of it.
            it.Tile.Background = Brushes.Transparent;
            it.Tile.Child = it.FolderIcon = new FolderIcon(FolderIcon.GlyphFor(folder ?? ""));
            Panel.SetZIndex(it.Tile, 3);
        }
        else if ((kind == Kind.Trash ? BinIcon(_binFull)
                  : IconCache.Get(pin?.Path ?? exe ?? "", 128) ?? (exe != null ? IconCache.Get(exe, 128) : null)) is ImageSource img)
        {
            it.Tile.Background = IconCache.Brush(img);
        }
        else
        {
            // No icon: a rounded tile with the first letter.
            it.Tile.Background = Theme.Brush(_t.Accent);
            it.Tile.CornerRadius = new CornerRadius(S * 0.23);
            it.Tile.Child = new Viewbox { Margin = new Thickness(S * 0.22), Child = Ui.Text(name.Length > 0 ? name[..1].ToUpperInvariant() : "?", Brushes.White, 20, FontWeights.Bold) };
        }
        Ui.AutomationName(it.Tile, name);
        it.Tile.Cursor = Cursors.Arrow;
        it.Tile.MouseEnter += (_, _) => { _hoverItem = it; _loop.Kick(); OnHoverChanged(); };
        it.Tile.MouseLeave += (_, _) => { if (_hoverItem == it) _hoverItem = null; _loop.Kick(); };
        it.Tile.MouseLeftButtonDown += (_, e) =>
        {
            e.Handled = true;
            if (it.Kind is not (Kind.App or Kind.Stack)) return;
            _press = it;
            _pressPt = e.GetPosition(_root);
            it.Tile.CaptureMouse();
        };
        it.Tile.MouseMove += (_, e) =>
        {
            if (_press != it || e.LeftButton != MouseButtonState.Pressed) return;
            var p = e.GetPosition(_root);
            if (_drag == null && (Math.Abs(p.X - _pressPt.X) > 6 || Math.Abs(p.Y - _pressPt.Y) > 6)) StartDrag(it);
            if (_drag == it) { _dragX = p.X; DragTo(); _loop.Kick(); }
        };
        it.Tile.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            bool dragged = _drag == it;
            bool pressed = _press == it || it.Kind is not (Kind.App or Kind.Stack);
            _press = null;
            if (it.Tile.IsMouseCaptured) it.Tile.ReleaseMouseCapture();
            if (dragged) EndDrag();
            else if (pressed) Click(it);
        };
        it.Tile.LostMouseCapture += (_, _) => { if (_drag == it) EndDrag(); if (_press == it) _press = null; };
        it.Tile.MouseRightButtonDown += (_, e) => e.Handled = true;
        it.Tile.MouseRightButtonUp += (_, e) => { e.Handled = true; ShowMenu(it); };
        it.Dot.IsHitTestVisible = false;
        return it;
    }

    private static ImageSource? BinIcon(bool full)
    {
        var (empty, fullIcon) = Launcher.RecycleBinIcons();
        return IconCache.FromResource(full ? fullIcon : empty, 128) ?? IconCache.Get(Launcher.RecycleBin, 128);
    }

    /// <summary>Look whether the Recycle Bin has anything in it and switch its icon if that changed.</summary>
    private async void CheckBin()
    {
        if (_binChecking) return;
        _binChecking = true;
        long items;
        try { items = await System.Threading.Tasks.Task.Run(() => Launcher.RecycleBinInfo().items); }
        finally { _binChecking = false; }
        if (items < 0) return;
        bool full = items > 0;
        if (full == _binFull) return;
        _binFull = full;
        var bin = _items.FirstOrDefault(i => i.Kind == Kind.Trash);
        if (bin != null && BinIcon(full) is ImageSource img) bin.Tile.Background = IconCache.Brush(img);
    }

    // ───────────────────────── drag to reorder ─────────────────────────

    private void StartDrag(Item it)
    {
        HidePreview();
        SetFan(false);
        _drag = it;
        _dragX = it.X + it.Size / 2;
        Panel.SetZIndex(it.Tile, 50);
        _slideUntil = DateTime.MaxValue;
        _loop.Kick();
    }

    private bool _dragToPins;   // where the dragged icon is now: among the pinned apps, or back in its own part of the dock

    /// <summary>
    /// Move the dragged icon to the slot under the mouse. Everything can go among the pinned apps (dropping an
    /// app there pins it, a stack moves there). Besides that, an open app can go among the open apps, and a stack
    /// back among the stacks on the right. Pinned apps stay among the pinned ones.
    /// </summary>
    private void DragTo()
    {
        var d = _drag!;
        bool IsPin(Item i) => i.Pin != null && i.Kind is Kind.App or Kind.Stack;
        var pinC = _items.Where(i => i != d && IsPin(i)).ToList();
        // The dragged icon's own part of the dock, if it may go back there.
        List<Item>? home = d.Kind == Kind.Stack ? _items.Where(i => i != d && i.Kind == Kind.Stack && i.Pin == null).ToList()
            : d.Key.StartsWith("run:") ? _items.Where(i => i != d && i.Key.StartsWith("run:")).ToList()
            : d.Key.StartsWith("recent:") ? _items.Where(i => i != d && i.Key.StartsWith("recent:")).ToList()
            : null;
        int count = pinC.Concat(home ?? new()).Count(i => i.X + i.Size / 2 < _dragX);
        var lastPin = pinC.LastOrDefault();
        double pinsEnd = lastPin != null ? lastPin.X + lastPin.Size : _items.FirstOrDefault()?.X ?? 0;

        _items.Remove(d);
        int at;
        if (count < pinC.Count) { at = _items.IndexOf(pinC[count]); _dragToPins = true; }
        else
        {
            // Past the last pinned app: still among them, or already in its own part?
            double boundary = home == null ? double.MaxValue
                : d.Kind == Kind.Stack ? _items.FirstOrDefault(i => i.Key == "sep2") is Item s2 ? s2.X + s2.Size / 2 : double.MaxValue
                : _items.FirstOrDefault(i => i.Key is "sep1" or "sep3" && i.X > pinsEnd) is Item sp ? sp.X + sp.Size / 2
                : home.Count > 0 ? (pinsEnd + home[0].X) / 2
                : pinsEnd + S;
            int k = count - pinC.Count;
            if (home == null || (k == 0 && _dragX < boundary))
            {
                at = lastPin != null ? _items.IndexOf(lastPin) + 1 : 0;
                _dragToPins = true;
            }
            else
            {
                _dragToPins = false;
                if (k < home.Count) at = _items.IndexOf(home[k]);
                else if (home.Count > 0) at = _items.IndexOf(home[^1]) + 1;
                else
                {
                    // Its part is empty apart from itself: just after the divider that starts it.
                    string sepKey = d.Kind == Kind.Stack ? "sep2" : d.Key.StartsWith("recent:") ? "sep3" : "sep1";
                    int si = _items.FindIndex(i => i.Key == sepKey);
                    at = si >= 0 ? si + 1 : lastPin != null ? _items.IndexOf(lastPin) + 1 : 0;
                }
            }
        }
        _items.Insert(Math.Clamp(at, 0, _items.Count), d);
    }

    private void EndDrag()
    {
        var d = _drag;
        if (d == null) return;
        _drag = null;
        Panel.SetZIndex(d.Tile, 0);
        d.DrawX.Value = _dragX - d.Size / 2;   // fly from the mouse into its slot
        _slideUntil = DateTime.Now.AddMilliseconds(450);

        // Save the new order: the pins (an app dropped among them becomes a pin, a stack moves there), then the
        // open apps, then the stacks on the right.
        if (d.Kind == Kind.Stack && !_dragToPins) d.Pin = null;
        var pinned = new List<(Item item, PinnedApp pin)>();
        foreach (var i in _items)
        {
            bool inPins = i == d ? _dragToPins : i.Pin != null;
            if (!inPins) continue;
            if (i.Kind == Kind.Stack)
            {
                i.Pin ??= new PinnedApp
                {
                    Name = i.Name, Stack = true,
                    Path = i.Key == "downloads" ? PinnedApp.DownloadsPath : StackOf(i)?.Path ?? i.Folder ?? "",
                };
                pinned.Add((i, i.Pin));
            }
            else if (i.Kind == Kind.App)
            {
                if (i.Pin == null)
                {
                    if (NewPin(i) is not PinnedApp np) continue;
                    i.Pin = np;
                }
                pinned.Add((i, i.Pin));
            }
        }
        var pins = pinned.Select(x => x.pin).ToList();
        var keys = PinKeys(pins);
        for (int n = 0; n < pinned.Count; n++)
            if (pinned[n].item.Kind == Kind.App) pinned[n].item.Key = keys[n];
        _s.Pinned = pins;
        // The stacks on the right, in their new order (the ones among the pins keep their place in the list).
        var right = _items.Where(i => i.Kind == Kind.Stack && i.Pin == null).Select(StackOf).OfType<StackFolder>().ToList();
        if (right.Count > 0)
        {
            var rest = _s.Stacks.Where(x => !right.Contains(x)).ToList();
            _s.Stacks = right.Concat(rest).ToList();
        }
        _s.Save();
        SyncOthers();
        var run = _items.Where(i => i.Key.StartsWith("run:")).Select(i => i.Key[4..]).ToList();
        foreach (var k in _runningOrder) if (!run.Contains(k)) run.Add(k);
        _runningOrder.Clear();
        _runningOrder.AddRange(run);

        _itemsKey = "";
        OnHubChanged();
        CheckNewest();
        _loop.Kick();
    }

    /// <summary>What to keep in the dock for an app that isn't pinned yet (a Store app by its id, not its exe).</summary>
    private PinnedApp? NewPin(Item it)
    {
        if (it.Key.StartsWith("recent:") && _s.RecentApps.FirstOrDefault(r => string.Equals(r.Path, it.ExePath, StringComparison.OrdinalIgnoreCase)) is PinnedApp r)
            return new PinnedApp { Name = r.Name, Path = r.Path, Match = r.Match };
        if (it.Windows.Count > 0) return WindowTracker.PinFor(it.Windows[0], it.Name);
        return string.IsNullOrEmpty(it.ExePath) ? null : new PinnedApp { Name = it.Name, Path = it.ExePath };
    }

    private void Click(Item it)
    {
        HidePreview();
        switch (it.Kind)
        {
            case Kind.Stack: OpenStack(it); return;
            case Kind.Trash: Launcher.Launch("shell:RecycleBinFolder"); return;
        }
        SetFan(false);
        if (it.Windows.Count == 0)
        {
            if (it.Pin != null) Launcher.Launch(it.Pin.Path, it.Pin.Args);
            else if (it.ExePath != null) Launcher.Launch(it.ExePath);
            it.BounceStart = DateTime.Now;
            _loop.Kick();
            return;
        }
        // Ask Windows directly instead of trusting the last snapshot: after a minimize, Windows often still
        // reports the minimized window as the active one. That made the next click "minimize" it again (nothing).
        var fg = GetForegroundWindow();
        int idx = it.Windows.FindIndex(w => w.Hwnd == fg);
        bool inFront = idx >= 0 && IsWindowVisible(fg) && !IsIconic(fg);
        if (!inFront)
        {
            // Bring back the window you used last; if it's minimized, that one is restored.
            Native.Activate(idx >= 0 ? fg : it.Windows[0].Hwnd);
        }
        else if (it.Windows.Count > 1) Native.Activate(it.Windows[(idx + 1) % it.Windows.Count].Hwnd);
        else { WindowSnapshots.CaptureNow(fg); Native.Minimize(fg); }
        _hub.Refresh();
    }

    private Item? _menuItem;

    // ───────────────────────── stacks: Grid and List ─────────────────────────

    private StackView? _view;
    private Item? _viewStack;
    private Item? _lidStack;            // the stack whose folder is open (or closing) for its Grid or List panel
    private double _lidU;               // how open that folder is, 0 to 1
    private DateTime _viewClosedAt = DateTime.MinValue;

    private StackFolder? StackOf(Item it) => _s.Stacks.FirstOrDefault(x => "stack:" + x.Path.ToLowerInvariant() == it.Key);
    private string IconOf(Item it) => it.Key == "downloads" ? _s.DownloadsIcon : StackOf(it)?.Icon ?? "folder";

    private bool _newestChecking;

    /// <summary>
    /// Stacks set to show their newest file: look for it (off the UI thread) and swap the icon when it
    /// changed. Runs with the Recycle Bin check; stacks showing the folder cost nothing.
    /// </summary>
    private async void CheckNewest()
    {
        if (_newestChecking) return;
        var stacks = _items.Where(i => i.Kind == Kind.Stack && i.Folder != null).ToList();
        var want = stacks.Where(i => IconOf(i) == "newest").ToList();
        foreach (var it in stacks.Except(want)) ShowStackIcon(it, null);
        if (want.Count == 0) return;
        _newestChecking = true;
        List<(Item it, string? path)> found;
        try
        {
            found = await System.Threading.Tasks.Task.Run(() => want.Select(i =>
                (i, Launcher.RecentFiles(i.Folder!, 1).FirstOrDefault()?.FullName)).ToList());
        }
        finally { _newestChecking = false; }
        foreach (var (it, path) in found) if (_items.Contains(it) && IconOf(it) == "newest") ShowStackIcon(it, path);
    }

    /// <summary>A stack's icon: its folder, or <paramref name="file"/> on top of a little pile of pages.</summary>
    private void ShowStackIcon(Item it, string? file)
    {
        if (file == it.NewestShown) return;
        it.NewestShown = file;
        if (file == null) { it.Tile.Child = it.FolderIcon; return; }
        var pile = new Grid { Width = 48, Height = 48 };
        foreach (var (angle, shade) in new[] { (-9.0, 0xC8), (7.0, 0xDD) })
            pile.Children.Add(new Border
            {
                Width = 30, Height = 38, CornerRadius = new CornerRadius(3), Background = Theme.Brush(Color.FromRgb((byte)shade, (byte)(shade + 6), (byte)(shade + 14))),
                RenderTransformOrigin = new Point(0.5, 0.5), RenderTransform = new RotateTransform(angle),
                HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
            });
        var front = new Border { Width = 38, Height = 38, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        SetIconLater(front, file, 128);
        pile.Children.Add(front);
        it.Tile.Child = new Viewbox { Child = pile };
    }

    private string ViewOf(Item it) => it.Key == "downloads" ? _s.DownloadsView : StackOf(it)?.View ?? "grid";
    private string SortOf(Item it) => it.Key == "downloads" ? _s.DownloadsSort : StackOf(it)?.Sort ?? "date";

    /// <summary>Click on a stack: open it the way it's set to (Fan, Grid or List), or close it if it's open.</summary>
    private void OpenStack(Item it)
    {
        string view = ViewOf(it);
        if (view is not ("grid" or "list"))
        {
            CloseView();
            SetFan(!(_fanOpen && _fanStack == it), it);
            return;
        }
        // Clicking the stack again closes it. Usually the press has already done that (it's a click outside
        // the panel), so a panel of this stack that closed a moment ago stays closed.
        if (_view != null && _viewStack == it) { CloseView(); return; }
        if (_viewStack == it && (DateTime.Now - _viewClosedAt).TotalMilliseconds < 400) return;
        if (it.Folder is not string folder || _hwnd == IntPtr.Zero) return;
        SetFan(false);
        CloseView();
        HidePreview();
        var v = new StackView(_t, _s.Blur, folder, SortOf(it), grid: view == "grid");
        _view = v;
        _viewStack = it;
        if (_lidStack != it)
        {
            if (_lidStack?.FolderIcon != null && _lidStack != _fanStack) _lidStack.FolderIcon.Open = 0;
            _lidStack = it;
            _lidU = 0;
        }
        _menuOpen = true;
        _menuItem = it;
        v.Menu.Closed += (_, _) =>
        {
            if (_view != v) return;
            _view = null;
            _viewClosedAt = DateTime.Now;
            _menuOpen = false;
            _menuItem = null;
            UpdateHidden();
            _loop.Kick();
        };
        GetWindowRect(_hwnd, out RECT wr);
        int cx = wr.Left + (int)Math.Round((it.X + it.Size / 2) * _scale);
        int edge = wr.Top + (int)Math.Round((Canvas.GetTop(it.Tile) - 12) * _scale);
        v.OpenAbove(cx, edge, _scale);
        _loop.Kick();
    }

    private void CloseView() => _view?.Menu.CloseMenu();

    /// <summary>The right-click menu for a dock item, in the glass style of mockup D4.</summary>
    private void ShowMenu(Item it)
    {
        if (it.Kind == Kind.Separator || _hwnd == IntPtr.Zero) return;
        HidePreview();
        CloseView();
        SetFan(false);
        var m = new GlassMenu(_t, _s.Blur);
        var icon = (it.Tile.Background as ImageBrush)?.ImageSource;
        if (it.Kind == Kind.App)
        {
            int n = it.Windows.Count;
            m.Header(icon, _t.Accent, null, it.Name, n == 0 ? "Not running" : n == 1 ? "1 window" : n + " windows");
            if (n > 0)
            {
                m.Separator();
                var front = GetForegroundWindow();
                foreach (var w in it.Windows.Take(12))
                {
                    var hwnd = w.Hwnd;
                    string title = w.Title.Length > 0 ? w.Title : it.Name;
                    m.Radio(w.Minimized ? title + " (minimized)" : title, hwnd == front, () => { Native.Activate(hwnd); _hub.Refresh(); });
                }
            }
            m.Separator();
            string? exe = it.Pin?.Path ?? it.ExePath;
            if (exe != null)
                m.Item(n > 0 ? "New window" : "Open", n > 0 ? MenuIcons.Plus : MenuIcons.Open, () => { Launcher.Launch(exe, it.Pin?.Args); it.BounceStart = DateTime.Now; _loop.Kick(); });
            if (it.Pin != null || it.ExePath is { Length: > 0 })
            {
                var pin = it.Pin;
                m.Toggle("Keep in Dock", MenuIcons.Pin, pin != null, on =>
                {
                    if (!on && pin != null) _s.Pinned.Remove(pin);
                    else if (on && pin != null && !_s.Pinned.Contains(pin)) _s.Pinned.Add(pin);
                    else if (on && pin == null && NewPin(it) is PinnedApp np) { pin = np; _s.Pinned.Add(pin); }
                    _s.Save();
                    _itemsKey = "";
                    OnHubChanged();
                    SyncOthers();
                });
            }
            if (it.Key.StartsWith("recent:") && it.ExePath is string gone)
                m.Item("Remove from recent apps", MenuIcons.Close, () =>
                {
                    _s.RecentApps.RemoveAll(r => string.Equals(r.Path, gone, StringComparison.OrdinalIgnoreCase));
                    _s.Save();
                    _itemsKey = "";
                    OnHubChanged();
                    SyncOthers();
                });
            var target = it.ExePath ?? (it.Pin != null ? Launcher.Target(it.Pin.Path) : null);
            if (target != null && File.Exists(target)) m.Item("Show in File Explorer", MenuIcons.Folder, () => Launcher.ShowInExplorer(target));
            if (n > 0)
            {
                m.Separator();
                var wins = it.Windows.ToList();
                m.Item(n > 1 ? $"Close all {n} windows" : "Close window", MenuIcons.Close,
                    () => { foreach (var w in wins) PostMessage(w.Hwnd, WM_SYSCOMMAND, new IntPtr(SC_CLOSE), IntPtr.Zero); });
            }
        }
        else if (it.Kind == Kind.Stack && it.Folder is string folder)
        {
            int count = Launcher.CountItems(folder);
            bool downloads = it.Key == "downloads";
            var st = _s.Stacks.FirstOrDefault(x => "stack:" + x.Path.ToLowerInvariant() == it.Key);
            m.Header(icon, _t.Accent, MenuIcons.Folder, it.Name, count == 1 ? "1 item" : count + " items");
            m.Separator();
            m.Item("Open " + it.Name, MenuIcons.Open, () => Launcher.Launch(folder));
            m.Separator();
            m.Caption("View as");
            string view = ViewOf(it);
            foreach (var (key, label) in new[] { ("fan", "Fan"), ("grid", "Grid"), ("list", "List") })
                m.Radio(label, view == key, () =>
                {
                    if (downloads) _s.DownloadsView = key;
                    else if (st != null) st.View = key;
                    _s.Save();
                });
            m.Separator();
            m.Caption("Dock icon");
            string shows = IconOf(it);
            foreach (var (key, label) in new[] { ("folder", "Folder"), ("newest", "Newest file") })
                m.Radio(label, shows == key, () =>
                {
                    if (downloads) _s.DownloadsIcon = key;
                    else if (st != null) st.Icon = key;
                    _s.Save();
                    CheckNewest();
                    SyncOthers(stacks: true);
                });
            m.Separator();
            m.Caption("Sort by");
            string sort = downloads ? _s.DownloadsSort : st?.Sort ?? "date";
            foreach (var (key, label) in new[] { ("date", "Date added"), ("name", "Name"), ("kind", "Kind") })
                m.Radio(label, sort == key, () =>
                {
                    if (downloads) _s.DownloadsSort = key;
                    else if (st != null) st.Sort = key;
                    _s.Save();
                });
            if (st != null || downloads)
            {
                m.Separator();
                m.Item("Remove from Dock", MenuIcons.Close, () =>
                {
                    if (downloads) _s.DockDownloads = false;
                    else _s.Stacks.Remove(st!);
                    _s.Pinned.RemoveAll(p => p.Stack && (downloads ? p.Path == PinnedApp.DownloadsPath : SamePath(p.Path, st!.Path)));
                    _s.Save();
                    PinsChanged();
                    SyncOthers();
                }, note: downloads ? "Settings \u2192 Dock brings it back" : "The folder itself stays where it is");
            }
        }
        else if (it.Kind == Kind.Trash)
        {
            var (items, bytes) = Launcher.RecycleBinInfo();
            string note = items < 0 ? "" : items == 0 ? "Empty" : (items == 1 ? "1 item" : items + " items") + " · " + Launcher.FormatSize(bytes);
            m.Header(icon, Color.FromRgb(0xE2, 0xE8, 0xF0), MenuIcons.Trash, "Recycle Bin", note, Color.FromRgb(0x33, 0x41, 0x55));
            m.Separator();
            m.Item("Open Recycle Bin", MenuIcons.Open, () => Launcher.Launch("shell:RecycleBinFolder"));
            m.Separator();
            bool any = items != 0;
            m.Item("Empty Recycle Bin…", MenuIcons.Trash, () => { Launcher.EmptyRecycleBin(); CheckBin(); },
                note: any ? "Asks first. Files can\u2019t be brought back." : "Nothing to empty", danger: true, enabled: any);
        }

        _menuOpen = true;
        _menuItem = it;
        m.Closed += (_, _) => { _menuOpen = false; _menuItem = null; UpdateHidden(); _loop.Kick(); };
        GetWindowRect(_hwnd, out RECT wr);
        int cx = wr.Left + (int)Math.Round((it.X + it.Size / 2) * _scale);
        int edge = wr.Top + (int)Math.Round((Canvas.GetTop(it.Tile) - 12) * _scale);
        m.Open(cx, edge, above: true, _scale);
        _loop.Kick();
    }

    // ───────────────────────── window previews ─────────────────────────

    private void OnHoverChanged()
    {
        var it = _hoverItem;
        if (!_s.DockPreviews || it == null || it.Kind != Kind.App || it.Windows.Count == 0 || _fanOpen || _menuOpen || _drag != null || _press != null)
        {
            _previewTimer.Stop();
            return;
        }
        if (_preview != null) { if (_previewItem != it) ShowPreview(it, false); return; } // already open: switch straight away
        _previewTimer.Stop();
        _previewTimer.Start();
    }

    private void MaybeShowPreview()
    {
        var it = _hoverItem;
        if (it == null || it.Kind != Kind.App || it.Windows.Count == 0 || _fanOpen || _menuOpen || _slide.Value > 0.5) return;
        ShowPreview(it, false);
    }

    private void ShowPreview(Item it, bool onlyIfChanged)
    {
        if (_hwnd == IntPtr.Zero) return;
        if (onlyIfChanged && _preview != null && _previewItem == it && _preview.Key == WindowPreview.KeyOf(it.Windows)) return;
        if (_preview == null)
        {
            _preview = new WindowPreview(_t, _s.Blur);
            _preview.Picked += hwnd => { HidePreview(); Native.Activate(hwnd); _hub.Refresh(); };
            _preview.CloseRequested += hwnd =>
            {
                // Ask the window to close, like its own × (an app can still ask to save first).
                PostMessage(hwnd, WM_SYSCOMMAND, new IntPtr(SC_CLOSE), IntPtr.Zero);
                if (GetCursorPos(out POINT at)) _previewHoldAt = at;
                foreach (int ms in new[] { 300, 1000 })
                {
                    var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(ms) };
                    t.Tick += (_, _) => { t.Stop(); _hub.Refresh(); };
                    t.Start();
                }
            };
        }
        _previewItem = it;
        _previewLeave = DateTime.MaxValue;
        GetWindowRect(_hwnd, out RECT wr);
        int P(double v) => (int)Math.Round(v * _scale);
        // Above the icon at full magnification, so the card never covers it.
        double iconTop = _winH - BottomMargin - Pad - S * MaxScale;
        var icon = (it.Tile.Background as ImageBrush)?.ImageSource;
        try
        {
            _preview.Present(it.Name, it.Windows, icon, wr.Left + P(it.X + it.Size / 2), wr.Top + P(iconTop - 8), _scale);
        }
        catch (Exception ex) { Log.Write("preview: " + ex.Message); HidePreview(); }
        _loop.Kick();
    }

    private void HidePreview()
    {
        _previewTimer.Stop();
        if (_preview == null) return;
        _preview.Dismiss();
        _preview = null;
        _previewItem = null;
        _previewLeave = DateTime.MaxValue;
        _previewHoldAt = null;
        _loop.Kick();
    }

    /// <summary>Keep the preview open while the mouse is on the icon, on the card, or crossing the gap between them.</summary>
    private void CheckPreviewHover(POINT p)
    {
        if (_preview == null || _previewItem == null) return;
        var it = _previewItem;
        GetWindowRect(_hwnd, out RECT wr);
        int P(double v) => (int)Math.Round(v * _scale);
        var card = _preview.CardPx;
        int l = wr.Left + P(it.X) - 4, r = wr.Left + P(it.X + it.Size) + 4;
        bool overBridge = p.X >= l && p.X <= r && p.Y >= card.Bottom - 2 && p.Y <= wr.Bottom;
        bool over = _preview.Contains(p) || overBridge || _hoverItem == it;
        if (_previewHoldAt is POINT h)
        {
            if (Math.Abs(p.X - h.X) <= 4 && Math.Abs(p.Y - h.Y) <= 4) over = true;
            else _previewHoldAt = null;
        }
        if (over) _previewLeave = DateTime.MaxValue;
        else if (_previewLeave == DateTime.MaxValue) _previewLeave = DateTime.Now;
        else if ((DateTime.Now - _previewLeave).TotalMilliseconds > 250) HidePreview();
    }

    // ───────────────────────── stacks: the fan ─────────────────────────

    /// <param name="stack">Which stack to open; when another one's fan is open it closes straight away.</param>
    private void SetFan(bool open, Item? stack = null)
    {
        if (open && stack != null && _fanStack != null && stack != _fanStack)
        {
            // Another stack is open (or still closing): put it away at once and open this one fresh.
            _fanOpen = false;
            ClearFan();
        }
        if (open == _fanOpen) return;
        _fanOpen = open;
        if (open)
        {
            HidePreview();
            _fanStack = stack ?? _fanStack ?? _items.FirstOrDefault(i => i.Kind == Kind.Stack);
            string folder = _fanStack?.Folder ?? Launcher.Downloads;
            string sort = _fanStack?.Key == "downloads" ? _s.DownloadsSort
                : _s.Stacks.FirstOrDefault(x => string.Equals(x.Path, folder, StringComparison.OrdinalIgnoreCase))?.Sort ?? "date";
            _fanOpenedOver = _hub.Foreground?.Hwnd ?? IntPtr.Zero;
            foreach (var f in _fan) _root.Children.Remove(f.Root);
            _fan.Clear();
            // As many files as fit between the dock and the top bar (at most 10).
            double step = S + 10, panelH = S + 2 * Pad;
            int count = (int)Math.Clamp(Math.Floor((_maxH - panelH - BottomMargin - 14 - 40) / step) - 1, 2, 10);
            var sw = System.Diagnostics.Stopwatch.StartNew();
            var files = Launcher.RecentFiles(folder, count, sort);
            if (sw.ElapsedMilliseconds > 300) Log.Write($"stack: reading the folder took {sw.ElapsedMilliseconds} ms");
            foreach (var file in files) _fan.Add(NewFanItem(file, folder));
            _fan.Add(NewFanItem(null, folder)); // "Open in File Explorer" at the top
            foreach (var f in _fan) _root.Children.Add(f.Root);
            // Close when you click anywhere that isn't the fan or the dock.
            _fanHook ??= MouseHook.Listen(pt => { if (_fanOpen && !OnDock(pt) && !InMenu(pt)) SetFan(false); });
        }
        else
        {
            _fanHook?.Dispose();
            _fanHook = null;
        }
        UpdateHidden();
        _loop.Kick();
    }

    /// <summary>Take the fan's files away at once and close its folder.</summary>
    private void ClearFan()
    {
        foreach (var f in _fan) _root.Children.Remove(f.Root);
        _fan.Clear();
        if (_fanStack?.FolderIcon != null) _fanStack.FolderIcon.Open = 0;
        _fanStack = null;
        _fanU = 0;
    }

    /// <summary>
    /// A file's icon as <paramref name="b"/>'s background: at once when it's been loaded before, else when the icon
    /// thread has it, so the dock never stops while Windows looks for an icon.
    /// </summary>
    private static async void SetIconLater(Border b, string path, int px)
    {
        if (IconCache.TryCached(path, px, out var img)) { if (img != null) b.Background = IconCache.Brush(img); return; }
        img = await IconCache.GetAsync(path, px);
        if (img != null) b.Background = IconCache.Brush(img);
    }

    private FanItem NewFanItem(FileSystemInfo? file, string folder)
    {
        var f = new FanItem { File = file! };
        double size = S * 1.0;
        f.Icon.Width = size; f.Icon.Height = size;
        if (file == null) f.Icon.Child = new FolderIcon(FolderIcon.GlyphFor(folder));
        else SetIconLater(f.Icon, file.FullName, 128);
        string text = file?.Name ?? "Open in File Explorer";
        if (text.Length > 34) text = text[..22] + "…" + text[^10..];
        var tb = Ui.Text(text, _fg, 12, FontWeights.SemiBold);
        f.Label.Child = tb;
        f.Label.Background = Theme.Brush(_t.Tooltip);
        f.Label.BorderBrush = Theme.Brush(_t.Edge);
        f.Label.BorderThickness = new Thickness(1);
        f.Label.CornerRadius = new CornerRadius(8);
        f.Label.Padding = new Thickness(9, 3, 9, 4);
        f.Label.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        f.LabelW = f.Label.DesiredSize.Width;
        f.Root.Children.Add(f.Label);
        f.Root.Children.Add(f.Icon);
        Canvas.SetLeft(f.Label, -f.LabelW - 8);
        Canvas.SetTop(f.Label, (size - f.Label.DesiredSize.Height) / 2);
        f.Root.Width = size; f.Root.Height = size;
        f.Root.Background = Brushes.Transparent;
        f.Root.Cursor = Cursors.Arrow;
        f.Root.RenderTransformOrigin = new Point(0.5, 0.5);
        Panel.SetZIndex(f.Root, 4); // over the folder: the files rise out of its top
        Ui.AutomationName(f.Root, text);
        // Click to open; drag to put the file somewhere else (a folder, the Recycle Bin, an app).
        f.Root.MouseLeftButtonDown += (_, e) =>
        {
            e.Handled = true;
            _fanPress = f;
            _fanPressPt = e.GetPosition(_root);
        };
        f.Root.MouseMove += (_, e) =>
        {
            if (_fanPress != f || file == null || e.LeftButton != MouseButtonState.Pressed) return;
            var d = e.GetPosition(_root) - _fanPressPt;
            if (Math.Abs(d.X) < 5 && Math.Abs(d.Y) < 5) return;
            _fanPress = null;
            f.Root.Opacity = 0.5;
            bool dropped = FileDrag.Drag(f.Root, _hwnd, file.FullName);
            f.Root.Opacity = 1;
            _dropItem = null;
            // Close the fan after a drop, or if the file went anywhere (it's no longer what the fan shows).
            if (dropped || !File.Exists(file.FullName) && !Directory.Exists(file.FullName)) SetFan(false);
            _loop.Kick();
        };
        f.Root.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            if (_fanPress != f) return;
            _fanPress = null;
            Launcher.Launch(file?.FullName ?? folder);
            SetFan(false);
        };
        f.Root.MouseRightButtonDown += (_, e) => e.Handled = true;
        f.Root.MouseRightButtonUp += (_, e) => { e.Handled = true; if (file != null) ShowFileMenu(f, file); };
        var hover = Theme.Brush(Theme.Lerp(_t.Tooltip, _t.Accent, 0.55));
        f.Root.MouseEnter += (_, _) => f.Label.Background = hover;
        f.Root.MouseLeave += (_, _) => f.Label.Background = Theme.Brush(_t.Tooltip);
        return f;
    }

    private static bool InMenu(POINT pt)
    {
        var m = GlassMenu.Current;
        if (m == null) return false;
        var r = m.CardPx;
        return pt.X >= r.Left && pt.X < r.Right && pt.Y >= r.Top && pt.Y < r.Bottom;
    }

    /// <summary>The right-click menu for a file in a stack's fan.</summary>
    private void ShowFileMenu(FanItem f, FileSystemInfo file)
    {
        if (_hwnd == IntPtr.Zero) return;
        GlassMenu.Current?.CloseMenu();
        string path = file.FullName;
        bool isDir = file is DirectoryInfo;
        var m = new GlassMenu(_t, _s.Blur);
        string note;
        try
        {
            file.Refresh();
            note = (isDir ? "Folder" : Launcher.FormatSize(((FileInfo)file).Length)) + " · " + file.LastWriteTime.ToString("d MMM, HH:mm");
        }
        catch { note = ""; }
        m.Header(IconCache.Get(path, 64), null, null, file.Name, note);
        m.Separator();
        m.Item("Open", MenuIcons.Open, () => { Launcher.Launch(path); SetFan(false); });
        if (!isDir) m.Item("Open with…", MenuIcons.Open, () => { FileDrag.OpenWith(path); SetFan(false); });
        m.Item("Show in File Explorer", MenuIcons.Folder, () => { Launcher.ShowInExplorer(path); SetFan(false); });
        m.Separator();
        m.Item("Copy", MenuIcons.Copy, () => FileDrag.Copy(path), note: "Paste it in a folder or an app");
        m.Item("Copy as path", MenuIcons.Copy, () => FileDrag.CopyPath(path));
        m.Separator();
        m.Item("Move to Recycle Bin", MenuIcons.Trash, () => { FileDrag.Recycle(new[] { path }); SetFan(false); CheckBin(); }, danger: true);

        // Next to the file, on the side away from its name.
        GetWindowRect(_hwnd, out RECT wr);
        double left = Canvas.GetLeft(f.Root), top = Canvas.GetTop(f.Root);
        int ax = wr.Left + (int)Math.Round((left + f.Root.Width + 12 + 24) * _scale);
        int ay = wr.Top + (int)Math.Round(top * _scale);
        m.Open(ax, ay, above: false, _scale);
    }

    /// <summary>The dock icon at a point in the window that takes dropped files (an app, a stack or the Recycle Bin).</summary>
    private Item? DropTarget(Point p)
    {
        if (p.Y < _panelTop - S * 0.7) return null;
        foreach (var it in _items)
            if (it.Kind is Kind.App or Kind.Stack or Kind.Trash && p.X >= it.X - Gap / 2 && p.X < it.X + it.Size + Gap / 2) return it;
        return null;
    }

    /// <summary>
    /// Folders dragged to the right of the divider become stacks (except onto the Recycle Bin, or onto a stack
    /// with Shift held, which moves them into it). Returns where among the added stacks they'd go, or -1.
    /// </summary>
    private int StackDropIndex(Point p, string[] files, DragDropKeyStates keys)
    {
        if (p.Y < _panelTop - S * 0.7) return -1;
        if (!files.All(Directory.Exists)) return -1;
        var sep = _items.FirstOrDefault(i => i.Key == "sep2");
        if (sep == null || p.X < sep.X) return -1;
        var on = DropTarget(p);
        if (on?.Kind == Kind.Trash) return -1;
        if (on?.Kind == Kind.Stack && (keys & DragDropKeyStates.ShiftKey) != 0) return -1;
        // Only folders that aren't in the dock already.
        string dl = Launcher.Downloads.TrimEnd('\\');
        if (files.All(f => string.Equals(f.TrimEnd('\\'), dl, StringComparison.OrdinalIgnoreCase)
                        || _s.Stacks.Any(x => string.Equals(x.Path.TrimEnd('\\'), f.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))))
            return -1;
        // Between the stacks on the right, by where the mouse is (but after Downloads, which stays first there).
        // Returns the index in the dock's items that the gap opens before.
        var right = _items.Where(i => i.Kind == Kind.Stack && i.Pin == null).ToList();
        int c = right.Count(i => i.X + i.Size / 2 < p.X);
        if (right.Count > 0 && right[0].Key == "downloads") c = Math.Max(c, 1);
        return c < right.Count ? _items.IndexOf(right[c]) : right.Count > 0 ? _items.IndexOf(right[^1]) + 1 : _items.IndexOf(sep) + 1;
    }

    /// <summary>Where in the stacks list a folder dropped at that gap goes.</summary>
    private int StackListIndex(int gapAt) =>
        gapAt < _items.Count && StackOf(_items[gapAt]) is StackFolder st ? _s.Stacks.IndexOf(st) : _s.Stacks.Count;

    private void OnDragOver(object sender, DragEventArgs e)
    {
        var p = e.GetPosition(_root);
        _mouseX = p.X; _mouseY = p.Y;
        var files = FileDrag.Files(e.Data);
        int at = files is { Length: > 0 } ? StackDropIndex(p, files, e.KeyStates) : -1;
        var it = files is { Length: > 0 } && at < 0 ? DropTarget(p) : null;
        if (it != null && it.Kind == Kind.App && (it.ExePath ?? it.Pin?.Path) == null) it = null;
        _dropItem = it;
        _dropStackAt = at;
        _dropStackName = at >= 0 ? (files!.Length == 1 ? "\u201C" + Launcher.FolderName(files[0]) + "\u201D" : files.Length + " folders") : "";
        e.Effects = at >= 0 ? DragDropEffects.Link
            : it == null ? DragDropEffects.None
            : it.Kind is Kind.Trash or Kind.Stack ? DragDropEffects.Move : DragDropEffects.Copy;
        e.Handled = true;
        _loop.Kick();
    }

    private void OnDrop(object sender, DragEventArgs e)
    {
        var files = FileDrag.Files(e.Data);
        var p = e.GetPosition(_root);
        int at = files is { Length: > 0 } ? StackDropIndex(p, files, e.KeyStates) : -1;
        var it = files is { Length: > 0 } && at < 0 ? DropTarget(p) : null;
        _dropItem = null;
        _dropStackAt = -1;
        e.Handled = true;
        if (at >= 0 && files != null)
        {
            // Keep the folders in the dock as stacks, where the gap opened.
            int stackAt = StackListIndex(at);
            string dl = Launcher.Downloads.TrimEnd('\\');
            foreach (var f in files)
            {
                string path = f.TrimEnd('\\');
                if (path.Length == 2 && path[1] == ':') path += "\\"; // a drive's root
                if (string.Equals(path, dl, StringComparison.OrdinalIgnoreCase)
                    || _s.Stacks.Any(x => string.Equals(x.Path.TrimEnd('\\'), path.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))) continue;
                _s.Stacks.Insert(Math.Min(stackAt++, _s.Stacks.Count), new StackFolder { Path = path });
            }
            _s.Save();
            _dropGap.Target = 0; _dropGap.Snap(); // the new stack takes the gap's place
            PinsChanged();
            SyncOthers();
            e.Effects = DragDropEffects.Link;
            _loop.Kick();
            return;
        }
        if (it == null || files == null) { e.Effects = DragDropEffects.None; return; }
        if (it.Kind == Kind.Trash)
        {
            FileDrag.Recycle(files);
            e.Effects = DragDropEffects.Move;
            CheckBin();
        }
        else if (it.Kind == Kind.Stack && it.Folder is string folder)
        {
            // Into the folder, like dropping on it in Explorer. Windows shows the progress and any questions,
            // so it runs on its own thread and the dock carries on meanwhile.
            var list = files.ToArray();
            var t = new System.Threading.Thread(() => Launcher.MoveInto(list, folder)) { IsBackground = true };
            t.SetApartmentState(System.Threading.ApartmentState.STA);
            t.Start();
            it.BounceStart = DateTime.Now;
            e.Effects = DragDropEffects.Move;
        }
        else
        {
            string? exe = it.ExePath ?? (it.Pin != null ? Launcher.Target(it.Pin.Path) ?? it.Pin.Path : null);
            if (exe == null) { e.Effects = DragDropEffects.None; return; }
            Launcher.Launch(exe, string.Join(" ", files.Select(f => "\"" + f + "\"")));
            it.BounceStart = DateTime.Now;
            e.Effects = DragDropEffects.Copy;
        }
        _loop.Kick();
    }

    /// <summary>True when a screen point is on something of the dock's (an icon, the panel, a fan item).</summary>
    private bool OnDock(POINT pt)
    {
        if (_hwnd == IntPtr.Zero) return false;
        GetWindowRect(_hwnd, out RECT wr);
        if (pt.X < wr.Left || pt.X >= wr.Right || pt.Y < wr.Top || pt.Y >= wr.Bottom) return false;
        var p = new Point((pt.X - wr.Left) / _scale, (pt.Y - wr.Top) / _scale);
        // Only what you can see counts: the name label and the fan's files stay in the tree, faded out and
        // not clickable, once they're gone, and a plain hit test would still find them there.
        DependencyObject? hit = null;
        VisualTreeHelper.HitTest(_root,
            o => o is UIElement u && (!u.IsHitTestVisible || !u.IsVisible || u.Opacity < 0.05)
                ? HitTestFilterBehavior.ContinueSkipSelfAndChildren : HitTestFilterBehavior.Continue,
            r => { hit = r.VisualHit; return HitTestResultBehavior.Stop; },
            new PointHitTestParameters(p));
        return hit != null && hit != _root;
    }

    // ───────────────────────── hiding ─────────────────────────

    private void CheckCursor()
    {
        if (_hwnd == IntPtr.Zero) return;
        GetCursorPos(out POINT p);
        var mon = Mon().rcMonitor;
        bool atEdge = p.Y >= mon.Bottom - 2 && p.X >= _panelPx.Left - 40 && p.X <= _panelPx.Right + 40 && p.X >= mon.Left && p.X < mon.Right;
        // Still on the dock: over the panel (and the strip below it to the screen edge), or over something the
        // dock draws above it, such as a magnified icon. Not a fixed band above it: leaving the dock upward
        // should hide it as soon as the mouse is clear of what you can see.
        int pad = (int)(6 * _scale);
        bool overDock = (p.X >= _panelPx.Left - pad && p.X <= _panelPx.Right + pad && p.Y >= _panelPx.Top - pad && p.Y <= mon.Bottom) || OnDock(p);
        if (atEdge && !_revealed) { _revealed = true; UpdateHidden(); }
        CheckPreviewHover(p);
        if (_revealed)
        {
            if (overDock || _menuOpen || _fanOpen || _preview != null) _outsideSince = DateTime.MaxValue;
            else if (_outsideSince == DateTime.MaxValue) _outsideSince = DateTime.Now;
            else if ((DateTime.Now - _outsideSince).TotalMilliseconds > 400) { _revealed = false; _outsideSince = DateTime.MaxValue; UpdateHidden(); }
        }
    }

    private void UpdateHidden()
    {
        bool hide = _s.DockHide switch
        {
            "never" => false,
            "always" => !_revealed && !_fanOpen && !_menuOpen,
            _ => Covered() && !_revealed && !_fanOpen && !_menuOpen,
        };
        double target = hide ? 1 : 0;
        if (Math.Abs(_slide.Target - target) > 0.001) { _slide.Target = target; _loop.Kick(); }
    }

    /// <summary>
    /// True when the dock would sit on top of something: the active window overlaps it, or any window on this
    /// screen is maximized or full screen. Looking at every window (not just the active one) keeps the dock
    /// hidden when you click a small window, such as a picture-in-picture video, over a maximized one.
    /// </summary>
    private bool Covered()
    {
        if (_hub.DesktopInFront) return false;
        var mon = Mon().rcMonitor;
        int h = (int)((S + 2 * Pad + BottomMargin) * _scale);
        var zone = new RECT(_panelPx.Left, mon.Bottom - h, _panelPx.Right, mon.Bottom);
        if (zone.Width <= 0) return false;
        var fg = _hub.Foreground;
        if (fg != null && !fg.Minimized && fg.Frame.Intersects(zone)) return true;
        var primary = MonitorFromPoint(new POINT(), MONITOR_DEFAULTTOPRIMARY);
        foreach (var w in _hub.Windows)
        {
            if (w.Minimized || !w.Frame.Intersects(zone)) continue;
            if (MonitorFromWindow(w.Hwnd, MONITOR_DEFAULTTONEAREST) != primary) continue;
            bool fullScreen = w.Frame.Left <= mon.Left && w.Frame.Right >= mon.Right && w.Frame.Bottom >= mon.Bottom;
            if (fullScreen || IsZoomed(w.Hwnd)) return true;
        }
        return false;
    }

    // ───────────────────────── per-frame layout ─────────────────────────

    private bool Frame(double dt)
    {
        bool moving = _slide.Step(dt);
        if (_fanOpen ? _fanU < 1 : _fanU > 0)
        {
            _fanU = Math.Clamp(_fanU + (_fanOpen ? dt / FanOpenSec : -dt / FanCloseSec), 0, 1);
            moving = true;
        }
        if (_fanStack?.FolderIcon != null) _fanStack.FolderIcon.Open = _fanU;
        // A Grid or List panel opens its stack's folder the same way the fan does.
        bool lidOpen = _view != null && _lidStack != null && _lidStack == _viewStack;
        if (lidOpen ? _lidU < 1 : _lidU > 0)
        {
            _lidU = Math.Clamp(_lidU + (lidOpen ? dt / FanOpenSec : -dt / FanCloseSec), 0, 1);
            moving = true;
        }
        if (_lidStack?.FolderIcon != null && _lidStack != _fanStack) _lidStack.FolderIcon.Open = _lidU;
        if (!lidOpen && _lidU <= 0) _lidStack = null;
        double WinH = _winH;

        double winW = _winW;
        double panelH = S + 2 * Pad;
        double slideY = _slide.Value * (panelH + BottomMargin + 6);
        double panelBottom = WinH - BottomMargin + slideY;

        // Base layout (no magnification) to find where the mouse is relative to each icon.
        double baseW = BaseWidth();
        double x0 = winW / 2 - baseW / 2 + SidePad;
        double x = x0;
        foreach (var it in _items)
        {
            double w = it.Kind == Kind.Separator ? 1 + 2 * Gap : S;
            it.Center = x + w / 2;
            x += w + Gap;
        }

        // Magnification: a smooth bump around the mouse.
        // While a preview or a menu is open the icon under it stays magnified.
        double mouseX = !double.IsNaN(_mouseX) ? _mouseX : (_previewItem ?? _menuItem)?.Center ?? double.NaN;
        // While a stack's fan is open, keep the dock still: the stack stays magnified unless the mouse is
        // on the dock itself. (Between the fan's files the window is see-through, so the mouse "leaves" it
        // there; that mustn't shrink the stack either.)
        if (_fanOpen && (double.IsNaN(_mouseX) || _mouseY < panelBottom - panelH - 4))
            mouseX = _fanStack?.Center ?? mouseX;
        bool near = !double.IsNaN(mouseX) && _slide.Value < 0.5;
        bool hovering = near && _s.DockMagnify;
        // With magnify off the icons keep their size; instead a gentle wave follows the mouse: the icon under
        // it rises most and its neighbours a little, so nothing shifts sideways.
        // Or, picked in Settings, "lift" (only the icon under the mouse rises) or "springy" (it grows a little,
        // overshoots and settles).
        bool wave = near && !_s.DockMagnify && _drag == null;
        string motion = _s.DockMotion;
        foreach (var it in _items)
        {
            double target = 1, rise = 0, spring = 1;
            if (it.Kind != Kind.Separator)
            {
                double d = Math.Abs(mouseX - it.Center);
                if (hovering)
                {
                    double range = S * 2.6;
                    if (d < range) target = 1 + (MaxScale - 1) * Math.Cos(d / range * Math.PI / 2);
                }
                else if (wave)
                {
                    bool under = d <= (S + Gap) / 2;
                    if (motion == "lift") rise = under ? S * 0.24 : 0;
                    else if (motion == "springy") spring = under ? 1.2 : 1;
                    else
                    {
                        double r = d / (S * 1.05);
                        rise = S * 0.2 * Math.Exp(-r * r);
                        if (rise < 0.3) rise = 0;
                    }
                }
            }
            it.Scale.Target = target;
            moving |= it.Scale.Step(dt);
            it.Rise.Target = rise;
            moving |= it.Rise.Step(dt);
            // A lightly damped spring, so it bounces past its size once before settling.
            double h = Math.Min(dt, 1 / 30.0);
            it.SpringV += (260 * (spring - it.Spring) - 13 * it.SpringV) * h;
            it.Spring += it.SpringV * h;
            if (Math.Abs(spring - it.Spring) < 0.001 && Math.Abs(it.SpringV) < 0.01) { it.Spring = spring; it.SpringV = 0; }
            else moving = true;
        }

        // Room for folders about to be dropped as a stack.
        _dropGap.Target = _dropStackAt >= 0 ? S + Gap : 0;
        moving |= _dropGap.Step(dt);
        int gapBefore = -1;
        if (_dropGap.Value > 0.01)
        {
            if (_dropStackAt >= 0) _lastGapAt = _dropStackAt;
            gapBefore = Math.Min(_lastGapAt, _items.Count - 1);
        }

        // Real layout with magnified sizes, centred.
        double total = 2 * SidePad - Gap + _dropGap.Value;
        foreach (var it in _items) total += (it.Kind == Kind.Separator ? 1 + 2 * Gap : S * it.Scale.Value) + Gap;
        double panelX = Math.Round(winW / 2 - total / 2);
        Canvas.SetLeft(_panel, panelX);
        Canvas.SetTop(_panel, panelBottom - panelH);
        _panelTop = panelBottom - panelH;
        _panel.Width = total; _panel.Height = panelH;

        x = panelX + SidePad;
        var now = DateTime.Now;
        bool sliding = _drag != null || now < _slideUntil;
        if (sliding) moving = true;
        double gapX = double.NaN;
        for (int ii = 0; ii < _items.Count; ii++)
        {
            var it = _items[ii];
            if (ii == gapBefore) { gapX = x; x += _dropGap.Value; }
            if (it.Kind == Kind.Separator)
            {
                it.X = x; it.Size = 1 + 2 * Gap;
                Canvas.SetLeft(it.Tile, x + Gap); Canvas.SetTop(it.Tile, panelBottom - panelH + 10);
                it.Tile.Height = panelH - 20;
                x += 1 + 2 * Gap + Gap;
                continue;
            }
            double size = S * it.Scale.Value;
            double bounce = 0;
            double bt = (now - it.BounceStart).TotalSeconds;
            if (bt < 1.6)
            {
                bounce = Math.Abs(Math.Sin(bt * Math.PI * 2.5)) * S * 0.4 * (1 - bt / 1.6);
                moving = true;
            }
            // Asking for attention: three tall hops, each a little lower.
            double at = (now - it.AttnStart).TotalSeconds;
            if (at < 1.5)
            {
                bounce = Math.Max(bounce, Math.Abs(Math.Sin(at * Math.PI * 2)) * S * 0.6 * (1 - at / 2.2));
                moving = true;
            }
            it.X = x; it.Size = size;
            // Icons slide to their new places while one is dragged (and just after it's dropped).
            double drawX = x, lift = 0;
            if (it == _drag)
            {
                drawX = _dragX - size / 2;
                lift = S * 0.18;
                it.DrawX.Value = it.DrawX.Target = drawX;
            }
            else if (sliding && it.Placed)
            {
                it.DrawX.Target = x;
                if (it.DrawX.Step(dt)) moving = true;
                drawX = it.DrawX.Value;
            }
            else it.DrawX.Value = it.DrawX.Target = x;
            it.Placed = true;
            // The springy motion draws the icon bigger around its middle without moving its neighbours.
            double drawn = size * it.Spring;
            Canvas.SetLeft(it.Tile, drawX - (drawn - size) / 2); Canvas.SetTop(it.Tile, panelBottom - Pad - drawn - bounce - lift - it.Rise.Value);
            it.Tile.Width = drawn; it.Tile.Height = drawn;
            it.Tile.Opacity = it == _drag ? 0.9 : 1;
            Canvas.SetLeft(it.Dot, drawX + size / 2 - 2); Canvas.SetTop(it.Dot, panelBottom - 5);
            if (it.Deco != null)
            {
                Canvas.SetLeft(it.Deco, drawX - (drawn - size) / 2); Canvas.SetTop(it.Deco, panelBottom - Pad - drawn - bounce - lift - it.Rise.Value);
                it.Deco.Width = drawn; it.Deco.Height = drawn;
                it.Deco.Opacity = it.Tile.Opacity;
                PlaceBadge(it, drawX - (drawn - size) / 2, panelBottom - Pad - drawn - bounce - lift - it.Rise.Value, drawn);
            }
            x += size + Gap;
        }

        // Name label above the hovered icon
        // (or above the icon files are being dragged onto, so you can see where they'll go)
        var hi = _dropItem ?? _hoverItem;
        bool showLabel = hi != null && _drag == null && hi.Kind != Kind.Separator && _slide.Value < 0.5
            && (hi == _dropItem || (!_fanOpen && !_menuOpen && _preview == null));
        if (_dropStackAt >= 0 && !double.IsNaN(gapX))
        {
            // "Keep “Documents” in the Dock", over the gap that opened for it.
            string text = "Keep " + _dropStackName + " in the Dock";
            if (_labelText.Text != text) _labelText.Text = text;
            _label.Opacity = 1;
            _label.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Canvas.SetLeft(_label, Math.Round(gapX + _dropGap.Value / 2 - Gap / 2 - _label.DesiredSize.Width / 2));
            Canvas.SetTop(_label, Math.Round(panelBottom - Pad - S - 12 - _label.DesiredSize.Height));
            showLabel = false;
        }
        else
        {
            if (showLabel && _labelText.Text != hi!.Name) _labelText.Text = hi.Name;
            _label.Opacity = showLabel ? 1 : 0;
        }
        if (showLabel)
        {
            _label.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            Canvas.SetLeft(_label, Math.Round(hi!.X + hi.Size / 2 - _label.DesiredSize.Width / 2));
            Canvas.SetTop(_label, Math.Round(panelBottom - Pad - hi.Size - hi.Rise.Value - 12 - _label.DesiredSize.Height));
        }

        // A stack's fan: the folder's front tips open and the papers lift, then the files rise out of its top
        // one after another onto a gentle curve to the right. Closing runs the same clock backwards: the files
        // gather back into the folder, then the front shuts.
        var stack = _fanStack;
        if (stack != null)
        {
            double u = _fanU;
            int n = _fan.Count;
            double gap = n > 1 ? Math.Min(0.07, 0.3 / (n - 1)) : 0;
            double step = S + 10;
            // Where a file starts: small and see-through, at the top of the folder's opening.
            double inX = stack.X + stack.Size / 2 - S / 2;
            double inY = panelBottom - Pad - stack.Size / 2 - S / 2 - stack.Size * 10 / 48;
            for (int i = 0; i < n; i++)
            {
                var f = _fan[i];
                double a = 0.22 + i * gap;
                double k = FolderIcon.Seg(u, a, a + 0.4);
                double e = FolderIcon.EaseBack(k);
                double outX = stack.X + stack.Size / 2 - S / 2 + Math.Pow(i + 1, 1.6) * 2.4;
                double outY = panelBottom - panelH - 14 - (i + 1) * step;
                Canvas.SetLeft(f.Root, inX + (outX - inX) * e);
                Canvas.SetTop(f.Root, inY + (outY - inY) * e);
                double sc = 0.35 + 0.65 * e;
                f.Root.Opacity = Math.Min(1, k * 3);
                var tg = new TransformGroup();
                tg.Children.Add(new ScaleTransform(sc, sc));
                tg.Children.Add(new RotateTransform(-(i + 1) * 1.1 * e));
                f.Root.RenderTransform = tg;
                f.Label.Opacity = FolderIcon.Seg(u, a + 0.24, a + 0.4);
                f.Root.Visibility = u > 0.001 ? Visibility.Visible : Visibility.Hidden;
                f.Root.IsHitTestVisible = _fanOpen && u > 0.95;
            }
            if (!_fanOpen && u <= 0) ClearFan();
        }

        // Remember where the panel is on screen (for the edge reveal and the overlap test), then blur behind it.
        if (_hwnd != IntPtr.Zero)
        {
            GetWindowRect(_hwnd, out RECT wr);
            int P(double v) => (int)Math.Round(v * _scale);
            if (_slide.Target < 0.5 || _panelPx.Width == 0)
                _panelPx = new RECT(wr.Left + P(panelX), wr.Top + P(WinH - BottomMargin - panelH), wr.Left + P(panelX + total), wr.Top + P(WinH - BottomMargin));
            if (_backdrop != null)
            {
                int top = P(panelBottom - panelH);
                var shapes = new List<BlurShape>();
                if (top < P(WinH)) shapes.Add(new BlurShape(P(panelX), top, P(total), P(panelH), P(_panel.CornerRadius.TopLeft), P(_panel.CornerRadius.TopLeft)));
                _backdrop.Update(wr, _hwnd, shapes);
            }
        }
        return moving;
    }

    private TaskSignals? _signals;

    private void OnSignal(IntPtr _)
    {
        if (_signalsDue) return;
        _signalsDue = true;
        Dispatcher.BeginInvoke(new Action(UpdateSignals), DispatcherPriority.Background);
    }

    protected override void OnClosed(EventArgs e)
    {
        // Let go of everything shared, so a dock that's closed (a screen unplugged, the look changed) stops for good.
        _hub.Changed -= OnHubChanged;
        if (_signals != null) _signals.Changed -= OnSignal;
        _cursor.Stop(); _previewTimer.Stop();
        CloseView();
        HidePreview();
        _binTimer.Stop();
        _fanHook?.Dispose();
        _backdrop?.Close();
        base.OnClosed(e);
    }
}
