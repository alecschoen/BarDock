using System;
using System.Collections.Generic;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Shared state for the bar and the dock: the open windows, the foreground app, media and volume.
/// Refreshed on a short timer and right away when the foreground window changes or a window moves.
/// </summary>
internal sealed class Hub : IDisposable
{
    public Settings Settings { get; }
    /// <summary>The colours; made afresh when the look changes (the bars and docks are then made again).</summary>
    public Theme Theme { get; set; }
    public MediaWatcher Media { get; }
    public AudioVolume Audio { get; } = new();
    /// <summary>The background apps (tray icons); null when hosting them failed or is turned off.</summary>
    public TrayHost? Tray { get; set; }
    /// <summary>Badges, progress and attention requests from apps; null unless a dock setting shows them.</summary>
    public TaskSignals? Signals { get; set; }

    // The bar's optional extras, shared by the bars on every screen. Null while turned off (then they cost nothing).
    public WeatherService? Weather { get; private set; }
    public CalendarFeed? Calendar { get; private set; }
    public SysMonitor? SysMon { get; private set; }
    public PrinterWatcher? Printer { get; private set; }
    /// <summary>One of the extras was turned on or off, or set up differently.</summary>
    public event Action? ExtrasChanged;
    private readonly Dispatcher _ui;

    public List<AppWindow> Windows { get; private set; } = new();
    public AppWindow? Foreground { get; private set; }
    public bool DesktopInFront { get; private set; }

    public event Action? Changed;

    private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromMilliseconds(400) };
    private readonly DispatcherTimer _soon = new() { Interval = TimeSpan.FromMilliseconds(40) };
    private readonly List<IntPtr> _hooks = new();
    private readonly WinEventDelegate _onEvent; // kept alive so the hook callback isn't collected

    public Hub(Settings settings, Dispatcher ui)
    {
        Settings = settings;
        Theme = new Theme(settings);
        Media = new MediaWatcher(ui);
        _ui = ui;
        _onEvent = OnWinEvent;
        _timer.Tick += (_, _) => Refresh();
        _soon.Tick += (_, _) => { _soon.Stop(); Refresh(); };
    }

    public void Start()
    {
        Refresh();
        _timer.Start();
        _hooks.Add(SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, IntPtr.Zero, _onEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS));
        _hooks.Add(SetWinEventHook(EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND, IntPtr.Zero, _onEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS));
        _hooks.Add(SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, IntPtr.Zero, _onEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS));
        _ = Media.StartAsync();
    }

    private void OnWinEvent(IntPtr hook, uint evt, IntPtr hwnd, int idObject, int idChild, uint thread, uint time)
    {
        if (evt == EVENT_OBJECT_LOCATIONCHANGE)
        {
            // Only whole windows moving or resizing, not the caret or the cursor.
            if (idObject != 0 || idChild != 0 || hwnd == IntPtr.Zero) return;
            if (GetAncestor(hwnd, 2 /* GA_ROOT */) != hwnd) return;
        }
        if (!_soon.IsEnabled) _soon.Start();
    }

    public void Refresh()
    {
        try
        {
            Windows = WindowTracker.Snapshot();
            DesktopInFront = WindowTracker.IsDesktopForeground();
            var fg = WindowTracker.Foreground();
            // Minimizing a window can leave it, or a hidden shell window, in front: then no app is, as with the
            // desktop. An app kept from before (our own bar was clicked, say) only while its window is still up.
            if (fg is { Minimized: true }) fg = null;
            if (fg != null) Foreground = fg;
            else if (DesktopInFront || WindowTracker.MinimizedInFront()) Foreground = null;
            else if (Foreground != null && (!IsWindow(Foreground.Hwnd) || IsIconic(Foreground.Hwnd) || !IsWindowVisible(Foreground.Hwnd))) Foreground = null;
            Changed?.Invoke();
        }
        catch (Exception ex) { Log.Write("refresh: " + ex); }
    }

    /// <summary>Start or stop the bar's extras to match the settings. <paramref name="restart"/> starts the named
    /// ones afresh (weather, calendar, printer), for when their place, links or printer changed.</summary>
    public void ApplyExtras(params string[] restart)
    {
        var s = Settings;
        bool Again(string n) => Array.IndexOf(restart, n) >= 0;

        bool weather = s.Weather && s.WeatherLat.HasValue && s.WeatherLon.HasValue;
        if (Weather != null && (!weather || Again("weather"))) { Weather.Dispose(); Weather = null; }
        if (weather && Weather == null) { Weather = new WeatherService(s, _ui); Weather.Start(); }

        bool cal = s.Calendar && s.CalendarFeedsProtected.Count > 0;
        if (Calendar != null && (!cal || Again("calendar"))) { Calendar.Dispose(); Calendar = null; }
        if (cal && Calendar == null) { Calendar = new CalendarFeed(s, _ui); Calendar.Start(); }

        if (SysMon != null && !s.SystemMonitor) { SysMon.Dispose(); SysMon = null; }
        if (s.SystemMonitor && SysMon == null) { SysMon = new SysMonitor(_ui); SysMon.Start(); }

        bool printer = s.Printer3D && s.Printer.Host.Trim().Length > 0;
        if (Printer != null && (!printer || Again("printer"))) { Printer.Dispose(); Printer = null; }
        if (printer && Printer == null) { Printer = new PrinterWatcher(s.Printer, _ui); Printer.Start(); }

        ExtrasChanged?.Invoke();
    }

    public void Dispose()
    {
        Weather?.Dispose(); Calendar?.Dispose(); SysMon?.Dispose(); Printer?.Dispose();
        Weather = null; Calendar = null; SysMon = null; Printer = null;
        _timer.Stop();
        foreach (var h in _hooks) if (h != IntPtr.Zero) UnhookWinEvent(h);
        _hooks.Clear();
    }
}
