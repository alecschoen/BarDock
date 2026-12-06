using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Threading;
using Microsoft.Win32;

namespace BarDock;

public static class Program
{
    private static Mutex? _single;

    [STAThread]
    public static int Main(string[] args)
    {
        if (args.Contains("--restore-taskbar", StringComparer.OrdinalIgnoreCase))
        {
            TaskbarHider.Restore();
            return 0;
        }

        _single = new Mutex(false, "BarDock.SingleInstance");
        bool restarted = args.Contains("--restarted");
        try
        {
            if (!_single.WaitOne(restarted ? TimeSpan.FromSeconds(10) : TimeSpan.Zero))
                return 0; // already running
        }
        catch (AbandonedMutexException) { /* the previous copy crashed; we own it now */ }

        AppDomain.CurrentDomain.UnhandledException += (_, e) =>
        {
            Log.Write("crash: " + e.ExceptionObject);
            TaskbarHider.Restore();
        };

        var app = new App();
        int code = app.Run();
        try { _single.ReleaseMutex(); } catch { }
        return code;
    }
}

public sealed class App : Application
{
    internal static App Current_ => (App)Current;

    private Hub? _hub;
    // One bar and one dock per screen they're set to show on (Settings → Screens). Null id = the main screen.
    private readonly List<TopBar> _bars = new();
    private readonly List<Dock> _docks = new();
    private TopBar? _bar => _bars.FirstOrDefault(b => b.IsMain) ?? _bars.FirstOrDefault();
    internal Dock? DockWindow => _docks.FirstOrDefault(d => d.IsMain) ?? _docks.FirstOrDefault();
    internal Hub? HubRef => _hub;
    private HotCorners? _corners;

    /// <summary>Do something to the dock on every screen.</summary>
    internal void ForDocks(Action<Dock> act) { foreach (var d in _docks.ToList()) act(d); }
    internal void ForBars(Action<TopBar> act) { foreach (var b in _bars.ToList()) act(b); }

    /// <summary>Where cards that come up on their own hang from: under the bar's left pill (screen pixels).</summary>
    internal (int x, int y, double scale) CardAnchor() => _bar?.CardAnchor() ?? (40, 52, 1);
    private TaskbarHider? _hider;
    private bool _startedDark;
    private string _startedAccentSource = "custom";
    // Windows sends several "settings changed" messages while it switches modes; act once they've settled.
    private readonly DispatcherTimer _themeCheck = new() { Interval = TimeSpan.FromSeconds(1.2) };

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        ShutdownMode = ShutdownMode.OnExplicitShutdown;
        DispatcherUnhandledException += (_, ex) =>
        {
            Log.Write("error: " + ex.Exception);
            ex.Handled = true; // keep the bar alive; details go to the log
        };

        Settings settings;
        try
        {
            settings = Settings.Load();
            SettingsWindow.StartedWith = SettingsWindow.RestartKey(settings);
            _hub = new Hub(settings, Dispatcher);
            // The tray goes first: it tells every app to send its icon again, and the bar shouldn't take
            // that announcement for an Explorer restart.
            if (settings.Tray) _hub.Tray = TrayHost.TryStart(settings, Dispatcher);
            if (settings.ShowDock && (settings.DockBadges || settings.DockProgress || settings.DockBounce || settings.DockAttentionDot))
            {
                try { _hub.Signals = new TaskSignals(); }
                catch (Exception ex) { Log.Write("task signals: " + ex.Message); }
            }
            ReconcileScreens();
            _hub.Start();
            _hub.ApplyExtras();
            _corners = new HotCorners(settings, Dispatcher, () => SearchWindow.Toggle(_hub));
            _corners.Apply();
        }
        catch (Exception ex)
        {
            // Never stay running without a bar: put the taskbar back and quit.
            Log.Write("startup failed: " + ex);
            TaskbarHider.Restore();
            Shutdown(1);
            return;
        }

        // Hide the taskbar only once the bar is up.
        if (settings.HideTaskbar)
        {
            _hider = new TaskbarHider();
            try { _hider.Start(); } catch (Exception ex) { Log.Write("hide taskbar: " + ex.Message); }
        }
        else if (TaskbarHider.HasSavedState)
        {
            TaskbarHider.Restore(); // left over from an earlier run that was killed
        }

        SystemEvents.DisplaySettingsChanged += (_, _) => Dispatcher.BeginInvoke(new Action(() =>
        {
            ReconcileScreens();
            ForBars(b => { b.RefreshScreen(); b.Reposition(); });
            ForDocks(d => { d.RefreshScreen(); d.Reposition(); });
        }), DispatcherPriority.Background);
        SystemEvents.SessionEnding += (_, _) => _hider?.Stop();
        // Theme "Automatic": when Windows switches between light and dark, so does BarDock. The colours are
        // set when the bar and dock are made, so it restarts, keeping the Windows taskbar hidden meanwhile.
        _startedDark = settings.Dark;
        _startedAccentSource = settings.AccentSource;
        _themeCheck.Tick += (_, _) =>
        {
            _themeCheck.Stop();
            if (_hub?.Settings is { AutoTheme: true } s && s.Dark != _startedDark)
            {
                Log.Write("windows switched to " + (s.Dark ? "dark" : "light") + " mode");
                Restart(keepTaskbarHidden: true);
                return;
            }
            // The accent follows Windows' accent or the wallpaper: a new one means fresh colours.
            // (Only when it already did at start: choosing the source in Settings applies at the next restart.)
            if (_hub?.Settings is { AccentSource: "windows" or "wallpaper" } a && a.AccentSource == _startedAccentSource
                && WallpaperAccent.Resolve(a, _hub.Theme.Accent) != _hub.Theme.Accent)
            {
                Log.Write("accent changed");
                Restart(keepTaskbarHidden: true);
            }
        };
        SystemEvents.UserPreferenceChanged += (_, e) =>
        {
            if (e.Category is not (UserPreferenceCategory.General or UserPreferenceCategory.Desktop or UserPreferenceCategory.Color)) return;
            if (e.Category != UserPreferenceCategory.General && _hub?.Settings.AccentSource is not ("windows" or "wallpaper")) return;
            Dispatcher.BeginInvoke(new Action(() => { _themeCheck.Stop(); _themeCheck.Start(); }));
        };
        Log.Write("started " + typeof(App).Assembly.GetName().Version);
        Updater.Start(settings);
        // The first-run setup, once. People updating see it once too: everything new in it starts off.
        if (!settings.SetupDone && _hub != null)
            Dispatcher.BeginInvoke(new Action(() => SettingsWindow.OpenSetup(_hub)), DispatcherPriority.ApplicationIdle);
    }

    /// <summary>Explorer was restarted: hide the new taskbar and reserve the top strip again.</summary>
    internal void OnExplorerRestarted()
    {
        // BarDock's own tray sends the same announcement; only act when Explorer's taskbar is really new.
        if (_hider != null && _hider.Tray != IntPtr.Zero && _hider.Tray == TaskbarHider.ExplorerTray()) return;
        if (_hider != null)
        {
            _hider.Stop();
            _hider = new TaskbarHider();
            try { _hider.Start(); } catch { }
        }
        ForBars(b => b.ResetAppBar());
    }

    /// <summary>The screen ids a bar or dock goes on: null for the main screen, then the other chosen ones.</summary>
    private static List<string?> Wanted(string mode, List<string> picked)
    {
        var res = new List<string?>();
        if (mode is not ("all" or "pick")) { res.Add(null); return res; }
        foreach (var sc in Screens.Chosen(mode, picked))
            res.Add(sc.Primary ? null : sc.Id);
        return res;
    }

    /// <summary>Make or close bars and docks so they're on exactly the screens chosen (also after plugging a
    /// screen in or out). The first bar owns the shortcuts.</summary>
    internal void ReconcileScreens()
    {
        if (_hub == null) return;
        var s = _hub.Settings;
        var barIds = Wanted(s.BarScreens, s.BarScreenIds);
        foreach (var b in _bars.Where(b => !barIds.Contains(b.ScreenId)).ToList()) { _bars.Remove(b); b.Close(); }
        foreach (var id in barIds.Where(id => _bars.All(b => b.ScreenId != id)))
        {
            var b = new TopBar(_hub, id);
            _bars.Add(b);
            b.Show();
        }
        var owner = _bar;
        foreach (var b in _bars) b.OwnsShortcuts = b == owner;
        owner?.ApplyShortcuts();

        var dockIds = s.ShowDock ? Wanted(s.DockScreens, s.DockScreenIds) : new List<string?>();
        foreach (var d in _docks.Where(d => !dockIds.Contains(d.ScreenId)).ToList()) { _docks.Remove(d); d.Close(); }
        foreach (var id in dockIds.Where(id => _docks.All(d => d.ScreenId != id)))
        {
            var d = new Dock(_hub, id);
            _docks.Add(d);
            d.Show();
        }
    }

    /// <summary>Hide every bar (the shortcut), or bring them back.</summary>
    internal void SetBarsHidden(bool hidden)
    {
        if (_hub == null) return;
        _hub.Settings.BarHidden = hidden;
        _hub.Settings.Save();
        ForBars(b => b.SetHidden(hidden));
    }

    internal void ApplyCorners() => _corners?.Apply();

    protected override void OnExit(ExitEventArgs e)
    {
        _corners?.Dispose();
        _hub?.Tray?.Dispose();
        _hub?.Signals?.Dispose();   // after the tray, or Explorer's taskbar stops getting progress and badges
        _hider?.Stop();
        _hub?.Dispose();
        base.OnExit(e);
    }

    /// <param name="keepTaskbarHidden">
    /// Leave the Windows taskbar hidden, for a restart that will hide it again straight away. Its saved
    /// setting stays on disk, so the next start (or --restore-taskbar) still puts it back properly.
    /// </param>
    internal void Quit(bool keepTaskbarHidden = false)
    {
        ForBars(b => b.Close());
        ForDocks(d => d.Close());
        _corners?.Dispose();
        _hub?.Tray?.Dispose();
        _hub?.Signals?.Dispose();
        if (_hub != null) { _hub.Tray = null; _hub.Signals = null; }
        if (!keepTaskbarHidden) _hider?.Stop();
        _hider = null;
        Shutdown();
    }

    /// <param name="exe">Which exe to start; after an update the running one has been renamed.</param>
    internal void Restart(string? exe = null, bool keepTaskbarHidden = false)
    {
        exe ??= Environment.ProcessPath;
        Quit(keepTaskbarHidden && _hub?.Settings.HideTaskbar == true);
        if (exe != null) Process.Start(new ProcessStartInfo(exe, "--restarted") { UseShellExecute = false });
    }

    private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";

    internal static bool StartsWithWindows
    {
        get
        {
            using var k = Registry.CurrentUser.OpenSubKey(RunKey);
            return k?.GetValue("BarDock") != null;
        }
        set
        {
            using var k = Registry.CurrentUser.CreateSubKey(RunKey);
            if (value && Environment.ProcessPath != null) k.SetValue("BarDock", "\"" + Environment.ProcessPath + "\"");
            else k.DeleteValue("BarDock", false);
        }
    }

    /// <summary>The menu you get by right-clicking the bar (mockup D4 style).</summary>
    internal static GlassMenu BuildMenu()
    {
        var hub = Current_._hub!;
        var s = hub.Settings;
        var m = new GlassMenu(hub.Theme, s.Blur, 288);
        string version = typeof(App).Assembly.GetName().Version is { } v ? $"{v.Major}.{v.Minor}" : "";
        m.Header(Ui.Logo(30), "BarDock", "Top bar and dock · " + version);
        m.Separator();
        if (Updater.Available is { } update && s.CheckForUpdates)
        {
            m.Item($"Update to {Updater.Show(update.Version)}", MenuIcons.Update, () => Updater.Install(update), note: "Downloads it and restarts BarDock");
            m.Separator();
        }
        bool startup = false;
        try { startup = StartsWithWindows; } catch { }
        m.Toggle("Start with Windows", MenuIcons.Boot, startup, on =>
        {
            try { StartsWithWindows = on; } catch (Exception ex) { Log.Write("run key: " + ex.Message); }
        });
        if (s.ShowDock)
        {
            m.Toggle("Magnify dock icons", MenuIcons.Magnify, s.DockMagnify, on => { s.DockMagnify = on; s.Save(); });
            m.Caption("Hide the dock");
            foreach (var (key, label) in new[] { ("dodge", "When a window covers it"), ("always", "Always (push to the bottom edge)"), ("never", "Never") })
                m.Radio(label, s.DockHide == key, () => { s.DockHide = key; s.Save(); Current_.ForDocks(d => d.SettingsChanged()); });
        }
        m.Toggle("Background apps in the bar", MenuIcons.Tray, s.Tray, on =>
        {
            s.Tray = on; s.Save();
            // Taking over (or handing back) the tray icons needs a fresh start.
            Current_.Dispatcher.BeginInvoke(new Action(() => Current_.Restart()), DispatcherPriority.Background);
        });
        m.Separator();
        m.Item("Settings…", MenuIcons.Gear, () => { if (Current_._hub is Hub h) SettingsWindow.Open(h); });
        m.Item("Restart BarDock", MenuIcons.Restart, () => Current_.Restart());
        m.Separator();
        m.Item("Quit BarDock", MenuIcons.Power, () => Current_.Quit(), note: "Brings back the Windows taskbar");
        return m;
    }
}
