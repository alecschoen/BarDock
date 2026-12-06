using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Xml.Linq;
using static BarDock.Native;

namespace BarDock;

internal sealed class AppWindow
{
    public IntPtr Hwnd;
    public uint Pid;
    public string ExePath = "";
    public string Title = "";
    public RECT Frame;
    public bool Minimized;
    /// <summary>Key used to group windows into one dock icon: the lower-case exe path, or "uwp:Title".</summary>
    public string AppKey = "";
}

/// <summary>Lists the normal app windows (the ones Alt+Tab would show) and answers questions about them.</summary>
internal static class WindowTracker
{
    private static readonly uint OwnPid = (uint)Environment.ProcessId;
    private static readonly Dictionary<uint, string> PathCache = new();
    // Store app windows: which app's exe each frame window belongs to. Windows hides that while one is minimized,
    // so it's remembered from when the window was last open.
    private static readonly Dictionary<IntPtr, string> FrameApps = new();
    private static readonly Dictionary<string, string?> AumidExe = new(StringComparer.OrdinalIgnoreCase);
    private static readonly Dictionary<string, string> NameCache = new(StringComparer.OrdinalIgnoreCase);
    private static readonly HashSet<string> SkipClasses = new()
    {
        "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow",
        "XamlExplorerHostIslandWindow", "TopLevelWindowForOverflowXamlIsland", "Shell_InputSwitchTopLevelWindow",
    };

    public static List<AppWindow> Snapshot()
    {
        var list = new List<AppWindow>();
        var seenPids = new HashSet<uint>();
        EnumWindows((h, _) =>
        {
            var w = Describe(h);
            if (w != null) { list.Add(w); seenPids.Add(w.Pid); }
            return true;
        }, IntPtr.Zero);
        // Forget paths of processes that are gone (pids get reused).
        foreach (var pid in PathCache.Keys.Where(p => !seenPids.Contains(p)).ToList())
            PathCache.Remove(pid);
        var seenHwnds = list.Select(w => w.Hwnd).ToHashSet();
        foreach (var h in FrameApps.Keys.Where(h => !seenHwnds.Contains(h)).ToList())
            FrameApps.Remove(h);
        return list;
    }

    public static AppWindow? Describe(IntPtr h)
    {
        if (!IsWindowVisible(h) || IsCloaked(h)) return null;
        if (GetWindow(h, GW_OWNER) != IntPtr.Zero) return null;
        long ex = GetWindowLongPtr(h, GWL_EXSTYLE).ToInt64();
        if ((ex & WS_EX_TOOLWINDOW) != 0 && (ex & WS_EX_APPWINDOW) == 0) return null;
        if ((ex & WS_EX_NOACTIVATE) != 0 && (ex & WS_EX_APPWINDOW) == 0) return null;
        string cls = GetClass(h);
        if (SkipClasses.Contains(cls)) return null;
        string title = GetTitle(h);
        if (title.Length == 0) return null;
        GetWindowThreadProcessId(h, out uint pid);
        if (pid == OwnPid) return null;

        string path = PathOf(pid);
        string key = path.ToLowerInvariant();
        if (cls == "ApplicationFrameWindow")
        {
            // A Store app: the real process owns a child CoreWindow (only while not minimized).
            IntPtr core = FindWindowEx(h, IntPtr.Zero, "Windows.UI.Core.CoreWindow", null);
            string? appPath = null;
            if (core != IntPtr.Zero)
            {
                GetWindowThreadProcessId(core, out uint corePid);
                string corePath = PathOf(corePid);
                if (corePath.Length > 0) appPath = FrameApps[h] = corePath;
            }
            if (appPath == null && !FrameApps.TryGetValue(h, out appPath))
            {
                // Minimized since before BarDock started: ask the window which app it is.
                appPath = ExeOfAumid(AumidOf(h));
                if (appPath != null) FrameApps[h] = appPath;
            }
            if (appPath != null) { path = appPath; key = appPath.ToLowerInvariant(); }
            else key = "uwp:" + title;
        }

        return new AppWindow
        {
            Hwnd = h, Pid = pid, ExePath = path, Title = title, AppKey = key,
            Frame = GetFrame(h), Minimized = IsIconic(h),
        };
    }

    // ── Store app identity ──

    [StructLayout(LayoutKind.Sequential)]
    private struct PROPERTYKEY { public Guid fmtid; public int pid; }

    [StructLayout(LayoutKind.Explicit, Size = 24)]
    private struct PROPVARIANT { [FieldOffset(0)] public ushort vt; [FieldOffset(8)] public IntPtr p; }

    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPropertyStore
    {
        [PreserveSig] int GetCount(out uint count);
        [PreserveSig] int GetAt(uint i, out PROPERTYKEY key);
        [PreserveSig] int GetValue(ref PROPERTYKEY key, out PROPVARIANT value);
        [PreserveSig] int SetValue(ref PROPERTYKEY key, ref PROPVARIANT value);
        [PreserveSig] int Commit();
    }

    [DllImport("shell32.dll")]
    private static extern int SHGetPropertyStoreForWindow(IntPtr hwnd, ref Guid iid, [MarshalAs(UnmanagedType.Interface)] out IPropertyStore? store);

    [DllImport("ole32.dll")] private static extern int PropVariantClear(ref PROPVARIANT pv);

    /// <summary>The app id Windows groups a window under (e.g. windows.immersivecontrolpanel_…!microsoft.windows.immersivecontrolpanel).</summary>
    private static string? AumidOf(IntPtr h)
    {
        try
        {
            var iid = typeof(IPropertyStore).GUID;
            if (SHGetPropertyStoreForWindow(h, ref iid, out var store) != 0 || store == null) return null;
            try
            {
                var key = new PROPERTYKEY { fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), pid = 5 }; // PKEY_AppUserModel_ID
                if (store.GetValue(ref key, out var v) != 0) return null;
                string? id = v.vt == 31 /* VT_LPWSTR */ ? Marshal.PtrToStringUni(v.p) : null;
                PropVariantClear(ref v);
                return id;
            }
            finally { Marshal.ReleaseComObject(store); }
        }
        catch { return null; }
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    private static extern int GetApplicationUserModelId(IntPtr process, ref uint length, System.Text.StringBuilder? id);

    private static readonly Dictionary<string, string?> ExeAppIds = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>True for an exe that belongs to a Store (packaged) app: it can't be started from the exe itself.</summary>
    public static bool IsPackaged(string exe) => exe.Contains(@"\WindowsApps\", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// The id a Store app is started by ("family!app", as in shell:AppsFolder\family!app), or null. Asked of the window
    /// first (Store apps in a frame), then of its process (packaged desktop apps such as Notepad or the new Outlook).
    /// Remembered per exe, so it can still be told after the app has closed.
    /// </summary>
    public static string? AppIdOf(AppWindow w)
    {
        if (w.ExePath.Length > 0 && ExeAppIds.TryGetValue(w.ExePath, out var known)) return known;
        string? id = AumidOf(w.Hwnd);
        if (id == null || !id.Contains('!'))
        {
            id = null;
            GetWindowThreadProcessId(w.Hwnd, out uint pid);
            IntPtr h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
            if (h != IntPtr.Zero)
            {
                try
                {
                    uint len = 512;
                    var sb = new System.Text.StringBuilder((int)len);
                    if (GetApplicationUserModelId(h, ref len, sb) == 0 && sb.ToString().Contains('!')) id = sb.ToString();
                }
                catch { }
                finally { CloseHandle(h); }
            }
        }
        if (w.ExePath.Length > 0 && (id != null || !w.AppKey.StartsWith("uwp:"))) ExeAppIds[w.ExePath] = id;
        return id;
    }

    /// <summary>What to keep in the dock for an open app: its exe, or for a Store app its id (and the exe's
    /// name, so its windows are still recognised as this app).</summary>
    public static PinnedApp? PinFor(AppWindow w, string name)
    {
        if (w.ExePath.Length == 0) return null;
        if (!IsPackaged(w.ExePath)) return new PinnedApp { Name = name, Path = w.ExePath };
        string? id = AppIdOf(w);
        return id == null ? null : new PinnedApp { Name = name, Path = @"shell:AppsFolder\" + id, Match = Path.GetFileName(w.ExePath) };
    }

    /// <summary>The exe of a Store app, from its package's manifest.</summary>
    private static string? ExeOfAumid(string? aumid)
    {
        if (string.IsNullOrEmpty(aumid) || !aumid.Contains('!')) return null;
        if (AumidExe.TryGetValue(aumid, out var cached)) return cached;
        string? exe = null;
        try
        {
            string family = aumid[..aumid.IndexOf('!')], appId = aumid[(aumid.IndexOf('!') + 1)..];
            var pkg = new Windows.Management.Deployment.PackageManager().FindPackagesForUser("", family).FirstOrDefault();
            string? folder = pkg?.InstalledLocation?.Path;
            string manifest = folder == null ? "" : Path.Combine(folder, "AppxManifest.xml");
            if (File.Exists(manifest))
            {
                var app = XDocument.Load(manifest).Descendants()
                    .FirstOrDefault(e => e.Name.LocalName == "Application" && string.Equals((string?)e.Attribute("Id"), appId, StringComparison.OrdinalIgnoreCase));
                string? rel = (string?)app?.Attribute("Executable");
                if (rel != null && File.Exists(Path.Combine(folder!, rel))) exe = Path.Combine(folder!, rel);
            }
        }
        catch (Exception ex) { Log.Write("app id " + aumid + ": " + ex.Message); }
        AumidExe[aumid] = exe;
        return exe;
    }

    private static string PathOf(uint pid)
    {
        if (PathCache.TryGetValue(pid, out var p)) return p;
        p = GetProcessPath(pid) ?? "";
        PathCache[pid] = p;
        return p;
    }

    /// <summary>A friendly app name: "File Explorer", "Microsoft Edge", "Notepad"…</summary>
    public static string DisplayName(AppWindow w)
    {
        if (w.AppKey.StartsWith("uwp:")) return w.Title;
        string file = Path.GetFileName(w.ExePath);
        if (file.Equals("explorer.exe", StringComparison.OrdinalIgnoreCase)) return "File Explorer";
        if (file.Equals("ApplicationFrameHost.exe", StringComparison.OrdinalIgnoreCase)) return w.Title;
        return NameOfExe(w.ExePath);
    }

    public static string NameOfExe(string exePath)
    {
        if (exePath.Length == 0) return "App";
        if (NameCache.TryGetValue(exePath, out var n)) return n;
        try
        {
            var info = FileVersionInfo.GetVersionInfo(exePath);
            n = !string.IsNullOrWhiteSpace(info.FileDescription) ? info.FileDescription!.Trim()
              : !string.IsNullOrWhiteSpace(info.ProductName) ? info.ProductName!.Trim()
              : Path.GetFileNameWithoutExtension(exePath);
        }
        catch { n = Path.GetFileNameWithoutExtension(exePath); }
        // The new Notepad describes itself as "Notepad.exe".
        if (n.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) n = n[..^4];
        // Some descriptions are long ("Microsoft Edge Browser Process"…); keep them short.
        if (n.Length > 28) n = Path.GetFileNameWithoutExtension(exePath);
        NameCache[exePath] = n;
        return n;
    }

    /// <summary>True when any app window on the primary monitor reaches the top of the work area.</summary>
    public static bool AnyTouchesTop(List<AppWindow> windows, MONITORINFO mon, int tolerancePx)
    {
        foreach (var w in windows)
        {
            if (w.Minimized) continue;
            var f = w.Frame;
            if (f.Right <= mon.rcMonitor.Left || f.Left >= mon.rcMonitor.Right) continue;
            if (f.Bottom <= mon.rcMonitor.Top || f.Top >= mon.rcMonitor.Bottom) continue;
            if (f.Top <= mon.rcWork.Top + tolerancePx) return true;
        }
        return false;
    }

    /// <summary>The foreground app window, skipping our own bar and dock.</summary>
    public static AppWindow? Foreground()
    {
        IntPtr fg = GetForegroundWindow();
        if (fg == IntPtr.Zero) return null;
        GetWindowThreadProcessId(fg, out uint pid);
        if (pid == OwnPid) return null;
        // Dialogs: use their top-level owner.
        IntPtr root = GetAncestor(fg, 3 /* GA_ROOTOWNER */);
        if (root != IntPtr.Zero) fg = root;
        return Describe(fg);
    }

    /// <summary>The window in front is a minimized one (the last window was just minimized).</summary>
    public static bool MinimizedInFront()
    {
        IntPtr fg = GetForegroundWindow();
        if (fg == IntPtr.Zero) return false;
        IntPtr root = GetAncestor(fg, 3 /* GA_ROOTOWNER */);
        return IsIconic(root != IntPtr.Zero ? root : fg);
    }

    public static bool IsDesktopForeground()
    {
        IntPtr fg = GetForegroundWindow();
        if (fg == IntPtr.Zero) return true;
        string cls = GetClass(fg);
        return cls is "Progman" or "WorkerW" or "Shell_TrayWnd";
    }
}
