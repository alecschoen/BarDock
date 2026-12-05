using System;
using System.Collections.Generic;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Tells us about mouse clicks anywhere on screen, but only while something is listening
/// (the Downloads fan or a menu is open), so it can close when you click somewhere else.
/// The hook only notes the click and hands it to the UI later, so it never slows the mouse down.
/// </summary>
internal static class MouseHook
{
    private static readonly List<Action<POINT>> Listeners = new();
    private static IntPtr _hook;
    private static LowLevelProc? _proc;

    /// <summary>Call <paramref name="onDown"/> with the screen position of every button press until disposed.</summary>
    public static IDisposable Listen(Action<POINT> onDown)
    {
        Listeners.Add(onDown);
        if (_hook == IntPtr.Zero)
        {
            _proc = Proc;
            _hook = SetWindowsHookEx(WH_MOUSE_LL, _proc, GetModuleHandle(null), 0);
            if (_hook == IntPtr.Zero) Log.Write("mouse hook failed: " + System.Runtime.InteropServices.Marshal.GetLastWin32Error());
        }
        return new Subscription(onDown);
    }

    private static IntPtr Proc(int code, IntPtr wParam, IntPtr lParam)
    {
        if (code >= 0)
        {
            int msg = wParam.ToInt32();
            if (msg is WM_LBUTTONDOWN or WM_RBUTTONDOWN or WM_MBUTTONDOWN or WM_XBUTTONDOWN)
            {
                var info = System.Runtime.InteropServices.Marshal.PtrToStructure<MSLLHOOKSTRUCT>(lParam);
                var pt = info.pt;
                var copy = Listeners.ToArray();
                Dispatcher.CurrentDispatcher.BeginInvoke(new Action(() => { foreach (var l in copy) l(pt); }), DispatcherPriority.Input);
            }
        }
        return CallNextHookEx(_hook, code, wParam, lParam);
    }

    private sealed class Subscription : IDisposable
    {
        private Action<POINT>? _a;
        public Subscription(Action<POINT> a) { _a = a; }
        public void Dispose()
        {
            if (_a == null) return;
            Listeners.Remove(_a);
            _a = null;
            if (Listeners.Count == 0 && _hook != IntPtr.Zero)
            {
                UnhookWindowsHookEx(_hook);
                _hook = IntPtr.Zero;
            }
        }
    }
}
