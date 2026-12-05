using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Hides the Windows taskbar: switch it to auto-hide (so maximized windows use the full height),
/// then hide its windows, and keep them hidden because Explorer shows them again now and then.
/// The original auto-hide setting is written to a file first, so it can be restored even after a crash.
/// </summary>
internal sealed class TaskbarHider
{
    private static string StateFile => Path.Combine(Settings.Folder, "taskbar-state.txt");
    private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromMilliseconds(800) };
    private bool _active;

    /// <summary>Explorer's taskbar window. BarDock hosts a tray window with the same class name, so skip our own.</summary>
    public static IntPtr ExplorerTray()
    {
        uint me = (uint)Environment.ProcessId;
        IntPtr h = IntPtr.Zero;
        while ((h = FindWindowEx(IntPtr.Zero, h, "Shell_TrayWnd", null)) != IntPtr.Zero)
        {
            GetWindowThreadProcessId(h, out uint pid);
            if (pid != me) return h;
        }
        return IntPtr.Zero;
    }

    /// <summary>The taskbar this hider is hiding (a new one means Explorer restarted).</summary>
    public IntPtr Tray { get; private set; }

    public void Start()
    {
        IntPtr tray = ExplorerTray();
        Tray = tray;
        if (tray == IntPtr.Zero) { Log.Write("taskbar: Shell_TrayWnd not found"); return; }

        int state = GetState(tray);
        if (!File.Exists(StateFile))
        {
            Directory.CreateDirectory(Settings.Folder);
            File.WriteAllText(StateFile, state.ToString());
        }
        SetState(tray, state | ABS_AUTOHIDE);
        _active = true;
        HideAll();
        _timer.Tick += (_, _) => HideAll();
        _timer.Start();
    }

    /// <summary>True when an earlier run hid the taskbar and never put it back.</summary>
    public static bool HasSavedState => File.Exists(StateFile);

    public void Stop()
    {
        if (!_active) return;
        _active = false;
        _timer.Stop();
        Restore();
    }

    /// <summary>Show the taskbar again and put back the auto-hide setting it had before.</summary>
    public static void Restore()
    {
        // If BarDock was hosting the tray icons, ask every app to give its icon back to Explorer.
        try { SendNotifyMessage(HWND_BROADCAST, RegisterWindowMessage("TaskbarCreated"), IntPtr.Zero, IntPtr.Zero); } catch { }
        IntPtr tray = ExplorerTray();
        if (tray == IntPtr.Zero) return;
        int original = 0;
        bool known = false;
        try
        {
            if (File.Exists(StateFile) && int.TryParse(File.ReadAllText(StateFile).Trim(), out original))
                known = true;
        }
        catch { }
        SetState(tray, known ? original : GetState(tray) & ~ABS_AUTOHIDE);
        foreach (var h in TaskbarWindows()) ShowWindowAsync(h, SW_SHOWNOACTIVATE);
        try { File.Delete(StateFile); } catch { }
    }

    private static void HideAll()
    {
        foreach (var h in TaskbarWindows())
            if (IsWindowVisible(h)) ShowWindowAsync(h, SW_HIDE);
    }

    private static IEnumerable<IntPtr> TaskbarWindows()
    {
        IntPtr tray = ExplorerTray();
        if (tray != IntPtr.Zero) yield return tray;
        IntPtr after = IntPtr.Zero;
        while ((after = FindWindowEx(IntPtr.Zero, after, "Shell_SecondaryTrayWnd", null)) != IntPtr.Zero)
            yield return after;
    }

    private static int GetState(IntPtr tray)
    {
        var abd = new APPBARDATA { cbSize = Marshal.SizeOf<APPBARDATA>(), hWnd = tray };
        return (int)SHAppBarMessage(ABM_GETSTATE, ref abd).ToInt64();
    }

    private static void SetState(IntPtr tray, int state)
    {
        var abd = new APPBARDATA { cbSize = Marshal.SizeOf<APPBARDATA>(), hWnd = tray, lParam = new IntPtr(state) };
        SHAppBarMessage(ABM_SETSTATE, ref abd);
    }
}
