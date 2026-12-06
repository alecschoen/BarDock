using System;
using System.Runtime.InteropServices;

namespace BarDock;

/// <summary>Which virtual desktop a window is on, from Windows' public IVirtualDesktopManager.</summary>
internal static class VirtualDesktop
{
    [ComImport, Guid("a5cd92ff-29be-454c-8d04-d82879fb3f1b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IVirtualDesktopManager
    {
        [PreserveSig] int IsWindowOnCurrentVirtualDesktop(IntPtr hwnd, out int onCurrent);
        [PreserveSig] int GetWindowDesktopId(IntPtr hwnd, out Guid id);
        [PreserveSig] int MoveWindowToDesktop(IntPtr hwnd, ref Guid id);
    }

    [ComImport, Guid("aa509086-5ca9-4c25-8f95-589d3c07b48a")]
    private class VirtualDesktopManagerClass { }

    private static IVirtualDesktopManager? _mgr;
    private static bool _failed;

    /// <summary>True when the window is on the desktop you're looking at (or when Windows can't say).</summary>
    public static bool IsOnCurrent(IntPtr hwnd)
    {
        if (_failed) return true;
        try
        {
            _mgr ??= (IVirtualDesktopManager)new VirtualDesktopManagerClass();
            return _mgr.IsWindowOnCurrentVirtualDesktop(hwnd, out int on) != 0 || on != 0;
        }
        catch (Exception ex)
        {
            _failed = true;
            Log.Write("virtual desktops: " + ex.Message);
            return true;
        }
    }
}
