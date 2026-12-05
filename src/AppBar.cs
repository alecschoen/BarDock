using System;
using System.Runtime.InteropServices;
using System.Windows.Interop;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Registers the top bar as a Windows "app bar" so the system keeps a strip at the top of the
/// primary screen free: maximized windows start below it, like they do below the macOS menu bar.
/// </summary>
internal sealed class AppBar : IDisposable
{
    private readonly IntPtr _hwnd;
    private readonly uint _callback;
    private bool _registered;
    private int _heightPx;
    private DateTime _lastReserve = DateTime.MinValue;

    public event Action<bool>? FullscreenChanged;
    public event Action? PositionChanged;

    public AppBar(IntPtr hwnd)
    {
        _hwnd = hwnd;
        _callback = RegisterWindowMessage("BarDock.AppBarMessage");
        HwndSource.FromHwnd(hwnd)?.AddHook(WndProc);
    }

    /// <summary>Reserve <paramref name="heightPx"/> physical pixels at the top of the primary monitor.</summary>
    public void Reserve(int heightPx)
    {
        _heightPx = heightPx;
        _lastReserve = DateTime.Now;
        var abd = new APPBARDATA { cbSize = Marshal.SizeOf<APPBARDATA>(), hWnd = _hwnd, uCallbackMessage = _callback };
        if (!_registered)
        {
            SHAppBarMessage(ABM_NEW, ref abd);
            _registered = true;
        }
        var mon = PrimaryMonitor().rcMonitor;
        abd.uEdge = ABE_TOP;
        abd.rc = new RECT(mon.Left, mon.Top, mon.Right, mon.Top + heightPx);
        SHAppBarMessage(ABM_QUERYPOS, ref abd);
        abd.rc.Bottom = abd.rc.Top + heightPx;
        SHAppBarMessage(ABM_SETPOS, ref abd);
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (_registered && msg == _callback)
        {
            switch (wParam.ToInt32())
            {
                case ABN_POSCHANGED:
                    // Ignore the echo of our own change, so we never loop.
                    if ((DateTime.Now - _lastReserve).TotalMilliseconds > 300) PositionChanged?.Invoke();
                    break;
                case ABN_FULLSCREENAPP:
                    FullscreenChanged?.Invoke(lParam != IntPtr.Zero);
                    break;
            }
            handled = true;
        }
        return IntPtr.Zero;
    }

    public void Dispose()
    {
        if (!_registered) return;
        var abd = new APPBARDATA { cbSize = Marshal.SizeOf<APPBARDATA>(), hWnd = _hwnd };
        SHAppBarMessage(ABM_REMOVE, ref abd);
        _registered = false;
    }
}
