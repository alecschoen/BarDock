using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Hot corners: hold the mouse in a corner of the main screen for a moment to show the desktop, open Task
/// view, search, lock or turn the screen off. Nothing runs unless a corner has something to do.
/// </summary>
internal sealed class HotCorners : IDisposable
{
    /// <summary>The choices for each corner, for the Settings dropdown.</summary>
    public static readonly IReadOnlyList<(string Value, string Label)> Choices = new[]
    {
        ("none", "Nothing"),
        ("desktop", "Show desktop"),
        ("taskview", "Task view"),
        ("search", "Search"),
        ("lock", "Lock screen"),
        ("screenoff", "Screen off"),
    };

    private const int Reach = 2;        // how close to the corner pixel counts as in it
    private const int Rearm = 20;       // how far to move away before the corner works again
    private static readonly TimeSpan Hold = TimeSpan.FromMilliseconds(250);

    private readonly Settings _s;
    private readonly Action _openSearch;
    private readonly DispatcherTimer _timer;
    private readonly string[] _actions = new string[4];   // top-left, top-right, bottom-left, bottom-right
    private readonly bool[] _armed = { true, true, true, true };
    private int _in = -1;
    private DateTime _since;
    private bool _logged;

    public HotCorners(Settings s, Dispatcher dispatcher, Action openSearch)
    {
        _s = s;
        _openSearch = openSearch;
        _timer = new DispatcherTimer(DispatcherPriority.Background, dispatcher) { Interval = TimeSpan.FromMilliseconds(100) };
        _timer.Tick += (_, _) => Tick();
        Apply();
    }

    /// <summary>Read the corner settings again; the mouse is only watched while a corner is in use.</summary>
    public void Apply()
    {
        _actions[0] = Norm(_s.CornerTopLeft);
        _actions[1] = Norm(_s.CornerTopRight);
        _actions[2] = Norm(_s.CornerBottomLeft);
        _actions[3] = Norm(_s.CornerBottomRight);
        bool any = Array.Exists(_actions, a => a != "none");
        if (any && !_timer.IsEnabled) { _in = -1; for (int i = 0; i < 4; i++) _armed[i] = true; _timer.Start(); }
        else if (!any) _timer.Stop();
    }

    private static string Norm(string? v)
    {
        v = (v ?? "").Trim().ToLowerInvariant();
        foreach (var (value, _) in Choices) if (value == v) return v;
        return "none";
    }

    public void Dispose() => _timer.Stop();

    private void Tick()
    {
        try
        {
            if (!GetCursorPos(out var pt)) return; // e.g. the screen is locked
            var r = PrimaryMonitor().rcMonitor;
            if (r.Width <= 0 || r.Height <= 0) return;
            Span<(int x, int y)> corners = stackalloc (int, int)[]
            {
                (r.Left, r.Top), (r.Right - 1, r.Top), (r.Left, r.Bottom - 1), (r.Right - 1, r.Bottom - 1),
            };

            int hit = -1;
            for (int i = 0; i < 4; i++)
            {
                var (cx, cy) = corners[i];
                int dx = Math.Abs(pt.X - cx), dy = Math.Abs(pt.Y - cy);
                if (dx <= Reach && dy <= Reach) hit = i;
                // Works again once the mouse has moved well away.
                else if (!_armed[i] && Math.Max(dx, dy) >= Rearm) _armed[i] = true;
            }

            if (hit < 0 || _actions[hit] == "none" || !_armed[hit]) { _in = -1; return; }
            // Dragging something (a window, a file) into a corner isn't asking for it: start counting after.
            if (ButtonDown()) { _in = -1; return; }
            var now = DateTime.UtcNow;
            if (_in != hit) { _in = hit; _since = now; return; }
            if (now - _since < Hold) return;

            _armed[hit] = false;
            _in = -1;
            if (FullScreenInFront()) return;
            Run(_actions[hit]);
        }
        catch (Exception ex)
        {
            if (!_logged) { _logged = true; Log.Write("hot corners: " + ex.Message); }
        }
    }

    private static bool ButtonDown() =>
        (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0 || (GetAsyncKeyState(VK_RBUTTON) & 0x8000) != 0 || (GetAsyncKeyState(VK_MBUTTON) & 0x8000) != 0;

    /// <summary>A game, video or presentation is full screen (or Focus/busy mode is on): leave it alone.</summary>
    private static bool FullScreenInFront()
    {
        try
        {
            if (SHQueryUserNotificationState(out int state) != 0) return false;
            return state is QUNS_BUSY or QUNS_RUNNING_D3D_FULL_SCREEN or QUNS_PRESENTATION_MODE;
        }
        catch { return false; }
    }

    private void Run(string action)
    {
        try
        {
            switch (action)
            {
                case "desktop": SendKeys(VK_LWIN, VK_D); break;
                case "taskview": SendKeys(VK_LWIN, VK_TAB); break;
                case "search": _openSearch(); break;
                case "lock": LockWorkStation(); break;
                // Posted, not sent: a hung window mustn't stall the bar.
                case "screenoff": PostMessage(HWND_BROADCAST, WM_SYSCOMMAND, new IntPtr(SC_MONITORPOWER), new IntPtr(2)); break;
            }
        }
        catch (Exception ex) { Log.Write("hot corner " + action + ": " + ex.Message); }
    }

    private const int VK_LBUTTON = 0x01, VK_RBUTTON = 0x02, VK_MBUTTON = 0x04;
    private const ushort VK_TAB = 0x09, VK_D = 0x44;
    private const int SC_MONITORPOWER = 0xF170;
    private const int QUNS_BUSY = 2, QUNS_RUNNING_D3D_FULL_SCREEN = 3, QUNS_PRESENTATION_MODE = 4;

    [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int vk);
    [DllImport("user32.dll")] private static extern bool LockWorkStation();
    [DllImport("shell32.dll")] private static extern int SHQueryUserNotificationState(out int state);
}
