using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// The bar's optional extras (each off until turned on in Settings): system info, weather and Control Center on
/// the right; File Explorer buttons, window tabs and the app menu on the left; the calendar and 3D prints in the
/// island; and hiding the bar with a shortcut.
/// </summary>
internal sealed partial class TopBar
{
    private readonly StackPanel _extrasRight = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
    private readonly StackPanel _extrasLeft = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
    private readonly StackPanel _explorerRow = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };
    private readonly List<IntPtr> _tabOrder = new();
    private readonly StackPanel _tabsRow = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed };
    private readonly TextBlock _crumb = new() { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(8, 0, 8, 0), MaxWidth = 260, TextTrimming = TextTrimming.CharacterEllipsis };
    private readonly DispatcherTimer _explorerTimer = new() { Interval = TimeSpan.FromMilliseconds(700) };
    private IntPtr _explorerHwnd;
    private string? _explorerFolder;
    private string _tabsKey = "";
    private FrameworkElement? _appRow;
    private ExplorerButtons? _explorerButtons;
    private TextBlock? _moreTabs;
    private string _fitKey = "";

    private void InitExtras(int rightIndex)
    {
        _rightContent.Children.Insert(rightIndex, _extrasRight);
        _crumb.Foreground = _sub;
        _explorerRow.Children.Add(_crumb);
        _extrasLeft.Children.Add(_explorerRow);
        _extrasLeft.Children.Add(_tabsRow);
        _leftContent.Children.Add(_extrasLeft);
        _explorerTimer.Tick += (_, _) => UpdateExplorer();
        _peekTimer.Tick += (_, _) => PeekTick();
        _hub.ExtrasChanged += BuildExtras;
        // The first BuildExtras comes at the end of the constructor, once the island exists.
    }

    /// <summary>Put in the bar the extras that are on, and take out the ones that are off.</summary>
    private void BuildExtras()
    {
        _extrasRight.Children.Clear();
        if (_hub.SysMon is { } sys)
        {
            var pills = SysMonitor.Pills(sys, _t, () =>
                ToggleCard(() => SysMonitor.Open_ != null, () => SysMonitor.Open_?.CloseMenu(), () => SysMonitor.ClosedAt,
                    (right, top) => SysMonitor.ShowCard(sys, _t, _s.Blur, right, top, _scale)));
            pills.Margin = new Thickness(0, 0, 6, 0);
            _extrasRight.Children.Add(pills);
        }
        if (_hub.Weather is { } w)
        {
            var pill = WeatherService.Pill(w, _t, () =>
                ToggleCard(() => WeatherCard.Open_ != null, () => WeatherCard.Open_?.CloseMenu(), () => WeatherCard.ClosedAt,
                    (right, top) => WeatherCard.Show(w, _s, _t, _s.Blur, right, top, _scale)));
            pill.Margin = new Thickness(0, 0, 4, 0);
            _extrasRight.Children.Add(pill);
        }
        if (_s.ControlCenter)
            _extrasRight.Children.Add(Ui.Button(ControlCenter.BarIcon(_t), _t, () => ToggleControlCenter(false), "Control Center"));

        if (_appRow != null) _appRow.Cursor = Cursors.Arrow;
        if (!_s.ExplorerActions) { _explorerTimer.Stop(); _explorerRow.Visibility = Visibility.Collapsed; _explorerHwnd = IntPtr.Zero; }
        else if (_explorerRow.Children.Count == 1)
        {
            _explorerButtons = ExplorerActions.Buttons(_t, () => _explorerHwnd, (anchor, items) =>
            {
                if (_hwnd == IntPtr.Zero || items.Count == 0) return;
                var m = new GlassMenu(_t, _s.Blur, 200);
                foreach (var (label, act) in items) m.Item(label, null, act);
                var at = anchor.PointToScreen(new Point(0, 0));
                _menuOpen = true;
                m.Closed += (_, _) => _menuOpen = false;
                m.Open((int)at.X, CardTopPx(), above: false, _scale);
            });
            _explorerRow.Children.Add(_explorerButtons);
        }
        if (!_s.WindowTabs) { _tabsRow.Children.Clear(); _tabsRow.Visibility = Visibility.Collapsed; _tabsKey = ""; }
        if (!IsLoaded) return; // the first time, Loaded does the rest
        UpdateLeftExtras();
        UpdateIsland();
        _loop.Kick();
    }

    /// <summary>Open one of the cards that hang under the right end of the bar, or close it if it's open.</summary>
    private void ToggleControlCenter(bool wifiList) =>
        ToggleCard(() => ControlCenter.Open_ != null, () => ControlCenter.Open_?.Close(), () => ControlCenter.ClosedAt,
            (right, top) => ControlCenter.Show(_hub, _s.Blur, right, top, _scale, wifiList));

    private void ToggleBatteryCard() =>
        ToggleCard(() => BatteryCard.Open_ != null, () => BatteryCard.Open_?.CloseMenu(), () => BatteryCard.ClosedAt,
            (right, top) => BatteryCard.Show(_t, _s.Blur, right, top, _scale));

    /// <summary>The network and volume icons: BarDock's Control Center when it's on, else Windows' quick settings (Win+A).</summary>
    private void QuickSettings(bool wifiList)
    {
        if (_s.ControlCenter) ToggleControlCenter(wifiList);
        else SendKeys(VK_LWIN, 0x41);
    }

    private void ToggleCard(Func<bool> isOpen, Action close, Func<DateTime> closedAt, Func<int, int, Window> show)
    {
        if (_hwnd == IntPtr.Zero) return;
        if (isOpen()) { close(); return; }
        if ((DateTime.Now - closedAt()).TotalMilliseconds < 300) return; // this click is what just closed it
        var card = show(RightEdgePx(), CardTopPx());
        _menuOpen = true;
        card.Closed += (_, _) => _menuOpen = false;
    }

    /// <summary>The right end of the bar, where cards line up (screen pixels).</summary>
    private int RightEdgePx()
    {
        int right = (int)Math.Round(_right.PointToScreen(new Point(_right.ActualWidth, 0)).X);
        if (_attach.Target > 0.5) right -= (int)Math.Round(8 * _scale);
        return right;
    }

    /// <summary>Just under the bar (screen pixels).</summary>
    private int CardTopPx()
    {
        double bottom = _attach.Target > 0.5 ? BarH : FloatTop + FloatH;
        return Mon().rcMonitor.Top + (int)Math.Round((bottom + 6) * _scale);
    }

    // ───────────────────────── left side: Explorer, tabs, app menu ─────────────────────────

    /// <summary>The front app changed: File Explorer's buttons, or the app's windows as tabs.</summary>
    private void UpdateLeftExtras()
    {
        var fg = _hub.Foreground;
        bool explorer = _s.ExplorerActions && fg != null && ExplorerActions.IsExplorer(fg.Hwnd);
        if (explorer)
        {
            if (_explorerHwnd != fg!.Hwnd) { _explorerHwnd = fg.Hwnd; _explorerFolder = null; UpdateExplorer(); }
            if (!_explorerTimer.IsEnabled) _explorerTimer.Start();
        }
        else if (_explorerTimer.IsEnabled || _explorerRow.Visibility == Visibility.Visible)
        {
            _explorerTimer.Stop();
            _explorerHwnd = IntPtr.Zero;
            _explorerRow.Visibility = Visibility.Collapsed;
            _loop.Kick();
        }

        // Window tabs: the front app's windows on this desktop, when it has more than one.
        if (_s.WindowTabs && !explorer && fg != null)
        {
            // In the order they were first seen, so a tab stays put when you click it (Windows' own order is front-to-back).
            var wins = _hub.Windows.Where(w => w.AppKey == fg.AppKey).ToList();
            foreach (var w in wins) if (!_tabOrder.Contains(w.Hwnd)) _tabOrder.Add(w.Hwnd);
            if (_tabOrder.Count > 64) _tabOrder.RemoveAll(h => _hub.Windows.All(w => w.Hwnd != h));
            wins = wins.OrderBy(w => _tabOrder.IndexOf(w.Hwnd)).ToList();
            string key = wins.Count < 2 ? "" : string.Join("\n", wins.Select(w => w.Hwnd + "\t" + w.Title)) + "\n" + fg.Hwnd;
            if (key != _tabsKey)
            {
                _tabsKey = key;
                _tabsRow.Children.Clear();
                if (wins.Count >= 2) foreach (var w in wins.Take(8)) _tabsRow.Children.Add(Tab(w, w.Hwnd == fg.Hwnd));
                // Tabs that don't fit are counted here; clicking it opens the app's menu, which lists every window.
                _moreTabs = ExplorerActions.Word("", "More windows", _sub, _fg, 6, _ => ShowAppMenu());
                _moreTabs.Visibility = Visibility.Collapsed;
                if (wins.Count >= 2) _tabsRow.Children.Add(_moreTabs);
                _fitKey = "";
                _tabsRow.Visibility = wins.Count >= 2 ? Visibility.Visible : Visibility.Collapsed;
                _loop.Kick();
            }
        }
        else if (_tabsKey.Length > 0)
        {
            _tabsKey = "";
            _tabsRow.Children.Clear();
            _tabsRow.Visibility = Visibility.Collapsed;
            _loop.Kick();
        }
        // With tabs showing, the window title after the name would only say the same again.
        if (_tabsRow.Visibility == Visibility.Visible || _explorerRow.Visibility == Visibility.Visible)
            _chevron.Visibility = _appTitle.Visibility = Visibility.Collapsed;
    }

    /// <summary>
    /// Keep the left side clear of the island in the middle: when it needs more than <paramref name="room"/>, it
    /// gives way a step at a time (shorter names and path, then File Explorer's buttons fold into "•••" and tabs
    /// into "+N") until it fits. Worked out again only when the room or what's shown changes.
    /// </summary>
    private void FitLeft(double room)
    {
        int bucket = (int)Math.Max(0, room / 8);
        string key = bucket + "|" + _crumb.Text + "|" + _explorerRow.Visibility + "|" + _tabsKey + "|" + _appName.Text + "|"
            + _appTitle.Text + "|" + _appTitle.Visibility + "|" + _extrasLeft.Visibility + "|" + _leftContent.Children.Count;
        if (key == _fitKey) return;
        _fitKey = key;
        room = bucket * 8;
        var inf = new Size(double.PositiveInfinity, double.PositiveInfinity);
        var tabs = _tabsRow.Children.OfType<Border>().ToList();
        int buttons = _explorerButtons?.Buttons.Count ?? 0;
        for (int level = 0; ; level++)
        {
            bool more = Squeeze(level, tabs, buttons);
            // A child's new MaxWidth only reaches its parents in the next layout pass: mark them all to be measured now.
            Remeasure(_leftContent);
            _leftContent.Measure(inf);
            if (!more || _leftContent.DesiredSize.Width <= room) break;
        }
    }

    private static void Remeasure(DependencyObject e)
    {
        if (e is UIElement u) u.InvalidateMeasure();
        for (int i = 0, n = VisualTreeHelper.GetChildrenCount(e); i < n; i++) Remeasure(VisualTreeHelper.GetChild(e, i));
    }

    /// <summary>Set the left side to give way by <paramref name="level"/> steps (0: not at all). False past the last step.</summary>
    private bool Squeeze(int level, List<Border> tabs, int buttons)
    {
        // First the window title, then the path and the tabs' names get shorter.
        _appTitle.MaxWidth = level switch { 0 => 340, 1 => 200, 2 => 120, _ => 70 };
        _crumb.MaxWidth = level switch { <= 1 => 260, 2 => 160, _ => 110 };
        foreach (var t in tabs) if (t.Child is TextBlock tb) tb.MaxWidth = level switch { <= 1 => 150, 2 => 110, _ => 80 };
        _appName.MaxWidth = level <= 3 ? 220 : 120;
        // Then File Explorer's buttons fold away from the end, and the tabs too.
        int fold = Math.Max(0, level - 3);
        _explorerButtons?.Show(Math.Max(0, buttons - fold));
        int tabsShown = Math.Max(1, tabs.Count - fold);
        for (int i = 0; i < tabs.Count; i++) tabs[i].Visibility = i < tabsShown ? Visibility.Visible : Visibility.Collapsed;
        if (_moreTabs != null)
        {
            _moreTabs.Text = "+" + (tabs.Count - tabsShown);
            _moreTabs.Visibility = tabsShown < tabs.Count ? Visibility.Visible : Visibility.Collapsed;
        }
        // Last, the path itself goes; past that it's as small as it gets.
        int last = 3 + Math.Max(buttons, tabs.Count - 1) + 1;
        _crumb.Visibility = level >= last ? Visibility.Collapsed : Visibility.Visible;
        return level < last;
    }

    private void UpdateExplorer()
    {
        if (_explorerHwnd == IntPtr.Zero) return;
        string? folder = null;
        try { folder = ExplorerActions.CurrentFolder(_explorerHwnd); } catch (Exception ex) { Log.Write("explorer folder: " + ex.Message); }
        if (folder == _explorerFolder && _explorerRow.Visibility == Visibility.Visible) return;
        _explorerFolder = folder;
        _crumb.Text = folder != null ? ExplorerActions.Crumb(folder) : "";
        _explorerRow.Visibility = folder != null ? Visibility.Visible : Visibility.Collapsed;
        _chevron.Visibility = _appTitle.Visibility = folder != null || _appTitle.Text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        _loop.Kick();
    }

    private Border Tab(AppWindow w, bool active)
    {
        var text = Ui.Text(w.Title.Length > 0 ? w.Title : WindowTracker.DisplayName(w), active ? _fg : _sub, 12, active ? FontWeights.SemiBold : FontWeights.Normal);
        text.MaxWidth = 150;
        text.TextTrimming = TextTrimming.CharacterEllipsis;
        var on = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.16));
        var hover = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.10));
        var b = new Border
        {
            Child = text, Height = 22, Padding = new Thickness(9, 0, 9, 0), CornerRadius = new CornerRadius(8), Margin = new Thickness(2, 0, 0, 0),
            Background = active ? on : Brushes.Transparent, VerticalAlignment = VerticalAlignment.Center, ToolTip = w.Title + "\nMiddle-click to close",
        };
        text.VerticalAlignment = VerticalAlignment.Center;
        Ui.AutomationName(b, w.Title);
        b.MouseEnter += (_, _) => { if (!active) b.Background = hover; };
        b.MouseLeave += (_, _) => { if (!active) b.Background = Brushes.Transparent; };
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; Native.Activate(w.Hwnd); };
        b.MouseDown += (_, e) => { if (e.ChangedButton == MouseButton.Middle) e.Handled = true; };
        b.MouseUp += (_, e) =>
        {
            if (e.ChangedButton != MouseButton.Middle) return;
            e.Handled = true;
            PostMessage(w.Hwnd, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
        };
        return b;
    }

    /// <summary>Clicking the app's name: its windows, and minimise, zoom, close and quit, for any app.</summary>
    private void ShowAppMenu()
    {
        var fg = _hub.Foreground;
        if (fg == null || _hwnd == IntPtr.Zero || _appRow == null) return;
        string name = WindowTracker.DisplayName(fg);
        var wins = _hub.Windows.Where(w => w.AppKey == fg.AppKey).ToList();
        if (wins.Count == 0) wins.Add(fg);
        var m = new GlassMenu(_t, _s.Blur, 280);
        m.Header(fg.ExePath.Length > 0 ? IconCache.Get(fg.ExePath, 32) : null, null, null, name, fg.ExePath.Length > 0 ? System.IO.Path.GetFileName(fg.ExePath) : "");
        m.Separator();
        m.Caption("Windows");
        foreach (var w in wins.Take(12))
            m.Radio(w.Title.Length > 0 ? w.Title : name, w.Hwnd == fg.Hwnd, () => Native.Activate(w.Hwnd));
        m.Separator();
        m.Item("Minimise", null, () => ShowWindow(fg.Hwnd, 6 /* SW_MINIMIZE */));
        m.Item(IsZoomed(fg.Hwnd) ? "Restore size" : "Zoom", null, () => ShowWindow(fg.Hwnd, IsZoomed(fg.Hwnd) ? 9 /* SW_RESTORE */ : 3 /* SW_MAXIMIZE */));
        m.Item("Close window", MenuIcons.Close, () => PostMessage(fg.Hwnd, WM_CLOSE, IntPtr.Zero, IntPtr.Zero));
        if (fg.ExePath.Length > 0)
            m.Item("Show in File Explorer", MenuIcons.Folder, () => Launcher.Launch("explorer.exe", "/select,\"" + fg.ExePath + "\""));
        m.Separator();
        m.Item("Quit " + name, MenuIcons.Power, () => { foreach (var w in wins) PostMessage(w.Hwnd, WM_CLOSE, IntPtr.Zero, IntPtr.Zero); });
        m.Item("Force quit", null, () =>
        {
            try { using var p = Process.GetProcessById((int)fg.Pid); p.Kill(); }
            catch (Exception ex) { Log.Write("force quit: " + ex.Message); }
        }, note: "Ends it at once; unsaved work is lost", danger: true);
        var a = _appRow.PointToScreen(new Point(0, 0));
        _menuOpen = true;
        m.Closed += (_, _) => _menuOpen = false;
        m.Open((int)a.X, CardTopPx(), above: false, _scale);
    }

    // ───────────────────────── island: calendar and 3D prints ─────────────────────────

    private bool CalendarOpen => CalendarCard.Open_ != null;

    private void ToggleCalendar()
    {
        if (CalendarCard.Open_ is { } open) { open.CloseMenu(); return; }
        if ((DateTime.Now - CalendarCard.ClosedAt).TotalMilliseconds < 300) return;
        _expanded = false;
        var mon = Mon().rcMonitor;
        var card = CalendarCard.Show(_hub.Calendar, _t, _s.Blur, mon.Left + mon.Width / 2, CardTopPx(), _scale, _s.Use24Hour);
        _menuOpen = true;
        card.Closed += (_, _) => { _menuOpen = false; UpdateIsland(); };
        UpdateIsland();
    }

    private readonly TextBlock _printText = new(), _printName = new(), _printState = new(), _printLayer = new(), _printNozzle = new(), _printBed = new();
    private readonly Path _printRing = new() { StrokeThickness = 3, Width = 16, Height = 16 };
    private readonly Border _printBar = new() { Height = 6, CornerRadius = new CornerRadius(3), HorizontalAlignment = HorizontalAlignment.Left };
    private TextBlock? _pauseText, _stopText;
    private FrameworkElement? _printC, _printE;
    private PrintStatus? _lastPrint;
    private DateTime _printEndedAt = DateTime.MinValue;
    private DateTime _stopAskedAt = DateTime.MinValue;
    private static readonly Color PrintGreen = Color.FromRgb(0x10, 0xB9, 0x81);
    private const double PrintDoneMinutes = 10;

    /// <summary>Whether the island has a print to show: one running, or one that just ended (for a while).</summary>
    private bool PrintShowing(out PrintStatus st)
    {
        st = _hub.Printer?.Status ?? new PrintStatus();
        if (_hub.Printer == null || !st.Connected) return false;
        if (st.Printing) return true;
        return (st.Finished || st.Failed) && (DateTime.Now - _printEndedAt).TotalMinutes < PrintDoneMinutes;
    }

    private void OnPrinterChanged()
    {
        var st = _hub.Printer?.Status;
        // Only a print seen ending counts as "just done" (one that was already done at start doesn't).
        if (st != null && _lastPrint is { Printing: true } && !st.Printing && (st.Finished || st.Failed)) _printEndedAt = DateTime.Now;
        _lastPrint = st;
        UpdateIsland();
    }

    private PrinterWatcher? _watchedPrinter;

    /// <summary>Follow the printer that's set up now (it's made afresh when its settings change).</summary>
    private void WatchPrinter()
    {
        if (_watchedPrinter == _hub.Printer) return;
        if (_watchedPrinter != null) _watchedPrinter.Changed -= OnPrinterChanged;
        _watchedPrinter = _hub.Printer;
        _lastPrint = null;
        if (_watchedPrinter != null) _watchedPrinter.Changed += OnPrinterChanged;
    }

    private (FrameworkElement compact, FrameworkElement expanded) BuildPrintPanels()
    {
        var track = new Ellipse { Width = 16, Height = 16, StrokeThickness = 3, Stroke = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.25)) };
        _printRing.Stroke = Theme.Brush(PrintGreen);
        var ring = new Grid { Width = 16, Height = 16, Children = { track, _printRing }, VerticalAlignment = VerticalAlignment.Center };
        _printText.FontWeight = FontWeights.SemiBold; _printText.Foreground = _fg; _printText.Margin = new Thickness(8, 0, 0, 0); _printText.VerticalAlignment = VerticalAlignment.Center;
        System.Windows.Documents.Typography.SetNumeralAlignment(_printText, FontNumeralAlignment.Tabular);
        var compact = Ui.Row(0, ring, _printText);

        _printName.FontWeight = FontWeights.Bold; _printName.Foreground = _fg; _printName.TextTrimming = TextTrimming.CharacterEllipsis;
        _printState.Foreground = Theme.Brush(PrintGreen); _printState.HorizontalAlignment = HorizontalAlignment.Right;
        var head = new Grid { Children = { _printName, _printState } };
        _printBar.Background = Theme.Brush(PrintGreen);
        var barTrack = new Border { Height = 6, CornerRadius = new CornerRadius(3), Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12)), Child = _printBar, Margin = new Thickness(0, 10, 0, 10) };
        var facts = new UniformGrid3(_printLayer, _printNozzle, _printBed);
        foreach (var tb in new[] { _printLayer, _printNozzle, _printBed }) tb.Foreground = _sub;
        _pauseText = Ui.Text("Pause", _fg, 13);
        _stopText = Ui.Text("Stop", Theme.Brush(Color.FromRgb(0xFC, 0xA5, 0xA5)), 13);
        var pause = CardButton(_pauseText, () =>
        {
            var p = _hub.Printer;
            if (p == null) return;
            _ = p.Status.Paused ? p.ResumeAsync() : p.PauseAsync();
        });
        var stop = CardButton(_stopText, () =>
        {
            var p = _hub.Printer;
            if (p == null) return;
            // Stopping can't be undone: the first click asks, a second one within a few seconds stops it.
            if ((DateTime.Now - _stopAskedAt).TotalSeconds > 4) { _stopAskedAt = DateTime.Now; _stopText.Text = "Stop print?"; return; }
            _stopAskedAt = DateTime.MinValue;
            _stopText.Text = "Stop";
            _ = p.StopAsync();
        });
        var buttons = new Grid { Margin = new Thickness(0, 12, 0, 0) };
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        buttons.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
        buttons.ColumnDefinitions.Add(new ColumnDefinition());
        Grid.SetColumn(stop, 2);
        buttons.Children.Add(pause); buttons.Children.Add(stop);
        var col = new StackPanel { Margin = new Thickness(16, 14, 16, 12), Children = { head, barTrack, facts, buttons } };
        var expanded = new Grid { Width = 340 - 2, Height = 150 - 2, Children = { col } };
        return (compact, expanded);
    }

    private Border CardButton(TextBlock text, Action click)
    {
        var bg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.14));
        var hover = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.22));
        text.HorizontalAlignment = HorizontalAlignment.Center; text.VerticalAlignment = VerticalAlignment.Center;
        var b = new Border { Height = 32, CornerRadius = new CornerRadius(8), Background = bg, Child = text, Cursor = Cursors.Arrow };
        b.MouseEnter += (_, _) => b.Background = hover;
        b.MouseLeave += (_, _) => b.Background = bg;
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; click(); };
        return b;
    }

    /// <summary>Three facts side by side (layer, nozzle, bed).</summary>
    private sealed class UniformGrid3 : Grid
    {
        public UniformGrid3(params UIElement[] items)
        {
            for (int i = 0; i < items.Length; i++)
            {
                ColumnDefinitions.Add(new ColumnDefinition());
                SetColumn(items[i], i);
                Children.Add(items[i]);
            }
        }
    }

    private void FillPrint(PrintStatus st)
    {
        var c = CultureInfo.CurrentCulture;
        string name = st.JobName.Length > 0 ? st.JobName : _s.Printer.DisplayName;
        string what = st.Failed ? "Failed" : st.Finished ? "Done"
            : st.Paused ? "Paused · " + Math.Round(st.Percent) + "%"
            : Math.Round(st.Percent) + "%" + (st.Remaining is { } left ? " · " + TimeLeft(left) + " left" : "");
        _printText.Text = Trim(name, 22) + " · " + what;
        double frac = st.Finished ? 1 : Math.Clamp(st.Percent / 100, 0, 1);
        _printRing.Data = Arc(frac, 6.5);
        var color = st.Failed ? Color.FromRgb(0xEF, 0x44, 0x44) : st.Paused ? Color.FromRgb(0xFA, 0xCC, 0x15) : PrintGreen;
        _printRing.Stroke = Theme.Brush(color);
        _printBar.Background = Theme.Brush(color);
        _printState.Foreground = Theme.Brush(color);
        _printName.Text = _s.Printer.DisplayName + (st.JobName.Length > 0 ? " · " + st.JobName : "");
        _printState.Text = st.Failed ? "Failed" : st.Finished ? "Done" : st.Paused ? "Paused" : "Printing";
        _printBar.Width = (340 - 2 - 32) * frac;
        _printLayer.Text = st.Layer is { } l ? $"Layer {l}" + (st.TotalLayers is { } tl ? "/" + tl : "") : "";
        _printNozzle.Text = st.Nozzle is { } n ? $"Nozzle {Math.Round(n)}°" : "";
        _printBed.Text = st.Bed is { } b ? $"Bed {Math.Round(b)}°" : "";
        if (_pauseText != null) _pauseText.Text = st.Paused ? "Resume" : "Pause";
        if (_stopText != null && (DateTime.Now - _stopAskedAt).TotalSeconds > 4) _stopText.Text = "Stop";
        _ = c;
    }

    private static string TimeLeft(TimeSpan t) =>
        t.TotalMinutes < 1 ? "<1 min" : t.TotalHours < 1 ? $"{(int)Math.Ceiling(t.TotalMinutes)} min" : $"{(int)t.TotalHours} h {t.Minutes:00} min";

    private static string Trim(string s, int max) => s.Length <= max ? s : s[..(max - 1)] + "…";

    /// <summary>A ring from the top, clockwise, for this much of a whole turn.</summary>
    private static Geometry Arc(double frac, double r)
    {
        frac = Math.Clamp(frac, 0, 1);
        if (frac >= 0.999) return new EllipseGeometry(new Point(8, 8), r, r);
        if (frac <= 0.001) return Geometry.Empty;
        double a = frac * 2 * Math.PI;
        var end = new Point(8 + r * Math.Sin(a), 8 - r * Math.Cos(a));
        var g = new StreamGeometry();
        using (var ctx = g.Open())
        {
            ctx.BeginFigure(new Point(8, 8 - r), false, false);
            ctx.ArcTo(end, new Size(r, r), 0, frac > 0.5, SweepDirection.Clockwise, true, false);
        }
        g.Freeze();
        return g;
    }

    // ───────────────────────── hiding the bar, shortcuts ─────────────────────────

    private const int HotkeyHideBar = 1, HotkeySearch = 2;
    private readonly DispatcherTimer _peekTimer = new() { Interval = TimeSpan.FromMilliseconds(80) };
    private bool _peeking;
    private DateTime _peekAt;
    /// <summary>Hidden the "dodge" way, and a window reaches into the bar's strip right now.</summary>
    private bool _dodged;

    /// <summary>Register the shortcuts that are on.</summary>
    /// <summary>This bar registers the shortcuts (one bar does, so they fire once).</summary>
    public bool OwnsShortcuts { get; set; }

    public void ApplyShortcuts()
    {
        if (_hwnd == IntPtr.Zero) return;
        if (!OwnsShortcuts) { Hotkeys.Unregister(_hwnd, HotkeyHideBar); Hotkeys.Unregister(_hwnd, HotkeySearch); return; }
        if (_s.BarHideKey) Hotkeys.Register(_hwnd, HotkeyHideBar, _s.BarHideShortcut); else Hotkeys.Unregister(_hwnd, HotkeyHideBar);
        if (_s.Search) Hotkeys.Register(_hwnd, HotkeySearch, _s.SearchShortcut); else Hotkeys.Unregister(_hwnd, HotkeySearch);
        if (!_s.BarHideKey && _s.BarHidden) App.Current_.SetBarsHidden(false);
    }

    private void OnHotkey(int id)
    {
        if (id == HotkeyHideBar) App.Current_.SetBarsHidden(!_s.BarHidden);
        else if (id == HotkeySearch) SearchWindow.Toggle(_hub);
    }

    /// <summary>Hide the bar and give its strip back to windows, or bring it back. While hidden, pushing the
    /// mouse against the top edge slides it in over the windows until the mouse moves away.</summary>
    public void SetHidden(bool hidden)
    {
        if (_hwnd == IntPtr.Zero) return;
        _peeking = false;
        _dodged = hidden && DodgeMode && Covered();
        if (hidden)
        {
            _appBar?.Dispose();
            _appBar = null;
            _peekTimer.Start();
        }
        else
        {
            _peekTimer.Stop();
            if (_appBar == null) { CreateAppBar(); Reposition(); }
        }
        ApplyVisibility();
    }

    private bool UserHidden => _s.BarHidden && _s.BarHideKey;
    private bool DodgeMode => _s.BarHideMode != "always";
    /// <summary>Out of sight right now: hidden by the shortcut, fully or (dodging) under a window, and not peeking.</summary>
    private bool HiddenNow => UserHidden && !_peeking && (!DodgeMode || _dodged);

    /// <summary>Settings changed between dodging and fully hidden.</summary>
    public void ApplyHideMode()
    {
        if (_hwnd == IntPtr.Zero || !UserHidden) return;
        _peeking = false;
        _dodged = DodgeMode && Covered();
        ApplyVisibility();
    }

    /// <summary>
    /// Hidden the dodge way, the bar steps aside while a window would sit under it, the way the dock does: the
    /// active window reaches into the bar's strip, or any window there is maximized or full screen. With the top
    /// clear (or only the desktop in front) it comes back. A bar you're using stays until the mouse leaves it.
    /// </summary>
    private void UpdateDodge()
    {
        if (!UserHidden || !DodgeMode) { _dodged = false; return; }
        bool covered = Covered();
        if (covered == _dodged) return;
        if (covered && !_peeking && (_menuOpen || GlassMenu.Current != null || MouseOnBar())) _peeking = true;
        _dodged = covered;
        ApplyVisibility();
    }

    private bool Covered()
    {
        if (_hub.DesktopInFront) return false;
        var mon = Mon().rcMonitor;
        var zone = new RECT(mon.Left, mon.Top, mon.Right, mon.Top + (int)Math.Round(BarH * _scale));
        var fg = _hub.Foreground;
        if (fg != null && !fg.Minimized && fg.Frame.Intersects(zone)) return true;
        foreach (var w in _hub.Windows)
        {
            if (w.Minimized || !w.Frame.Intersects(zone)) continue;
            bool fullScreen = w.Frame.Left <= mon.Left && w.Frame.Right >= mon.Right && w.Frame.Top <= mon.Top;
            if (fullScreen || IsZoomed(w.Hwnd)) return true;
        }
        return false;
    }

    private bool MouseOnBar()
    {
        GetCursorPos(out POINT p);
        var mon = Mon().rcMonitor;
        double reach = Math.Max(BarH, _islH.Value) + 24;
        return p.X >= mon.Left && p.X < mon.Right && p.Y >= mon.Top && p.Y < mon.Top + reach * _scale;
    }

    private void ApplyVisibility()
    {
        bool show = !_hiddenForFullscreen && !HiddenNow;
        ShowWindow(_hwnd, show ? SW_SHOWNOACTIVATE : SW_HIDE);
        _backdrop?.Hide(!show);
        if (show)
        {
            SetWindowPos(_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            _loop.Kick();
        }
    }

    private void PeekTick()
    {
        if (!UserHidden) { _peekTimer.Stop(); return; }
        GetCursorPos(out POINT p);
        var mon = Mon().rcMonitor;
        bool onScreen = p.X >= mon.Left && p.X < mon.Right;
        if (!_peeking)
        {
            // Dodging with nothing in the way: the bar is already there.
            if (DodgeMode && !_dodged) { _peekAt = default; return; }
            // Pressed against the top edge for a moment (so it doesn't pop in while you reach for a tab).
            if (onScreen && p.Y <= mon.Top + 1)
            {
                if (_peekAt == default) _peekAt = DateTime.Now;
                else if ((DateTime.Now - _peekAt).TotalMilliseconds > 150) { _peeking = true; _peekAt = default; ApplyVisibility(); }
            }
            else _peekAt = default;
            return;
        }
        // Away again once the mouse leaves the bar (and the open island) and nothing of the bar is open.
        if (!MouseOnBar() && !_menuOpen && GlassMenu.Current == null) { _peeking = false; ApplyVisibility(); }
    }
}
