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
    public Theme Theme { get; }
    public MediaWatcher Media { get; }
    public AudioVolume Audio { get; } = new();
    /// <summary>The background apps (tray icons); null when hosting them failed or is turned off.</summary>
    public TrayHost? Tray { get; set; }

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
            if (fg != null) Foreground = fg;
            else if (DesktopInFront) Foreground = null;
            else if (Foreground != null && !IsWindow(Foreground.Hwnd)) Foreground = null;
            Changed?.Invoke();
        }
        catch (Exception ex) { Log.Write("refresh: " + ex); }
    }

    public void Dispose()
    {
        _timer.Stop();
        foreach (var h in _hooks) if (h != IntPtr.Zero) UnhookWinEvent(h);
        _hooks.Clear();
    }
}
