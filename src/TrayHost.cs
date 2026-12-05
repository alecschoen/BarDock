using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows.Input;
using System.Windows.Threading;
using ManagedShell.WindowsTray;
using Microsoft.Win32;
using static BarDock.Native;
using MsRect = ManagedShell.Interop.NativeMethods.Rect;

namespace BarDock;

/// <summary>
/// The background apps (the Windows notification area, or "tray").
/// Windows only hands tray icons to the window that acts as the taskbar's tray, so BarDock hosts one of its own
/// with ManagedShell (the library RetroBar and Cairo use). Messages it doesn't handle itself, such as the ones
/// that keep the top bar's space reserved, go on to Explorer. When BarDock quits, apps are told to give their
/// icons back to Explorer.
///
/// Which icons sit in the bar, and in what order, is kept in settings.json (trayPinned, trayOrder).
/// Until you change it, the bar shows the icons you had showing on the Windows taskbar.
/// </summary>
internal sealed class TrayHost : IDisposable
{
    // Network, volume and battery: the bar has its own buttons for those.
    private static readonly HashSet<string> Skip = new(StringComparer.OrdinalIgnoreCase)
    {
        NotificationArea.NETWORK_GUID, NotificationArea.VOLUME_GUID, NotificationArea.POWER_GUID,
    };

    private readonly Settings _s;
    private readonly Dispatcher _ui;
    private NotificationArea? _area;
    private TrayService? _trayService;
    private readonly HashSet<string> _promoted = LoadPromoted();
    private readonly List<string> _arrival = new();
    private bool _queued;

    /// <summary>The icons changed: one came or went, or its picture or name changed.</summary>
    public event Action? Changed;

    private TrayHost(Settings s, Dispatcher ui) { _s = s; _ui = ui; }

    /// <summary>The handle of BarDock's tray window (Explorer's must be told apart from it).</summary>
    public static IntPtr Handle { get; private set; }

    public static TrayHost? TryStart(Settings s, Dispatcher ui)
    {
        var t = new TrayHost(s, ui);
        try
        {
            t._trayService = new TrayService();
            t._area = new NotificationArea(Array.Empty<string>(), t._trayService, new ExplorerTrayService());
            t._area.SetAppBarMessageCallback(OnAppBarMessage);
            t._area.Initialize();
            if (t._area.IsFailed) { Log.Write("tray: could not start"); t.Dispose(); return null; }
            Handle = t._area.Handle;
            t._area.TrayIcons.CollectionChanged += t.OnIconsChanged;
            foreach (var i in t._area.TrayIcons) t.Watch(i);
            Log.Write($"tray: hosting, {t._area.TrayIcons.Count} icons so far");
            return t;
        }
        catch (Exception ex)
        {
            Log.Write("tray: " + ex.Message);
            t.Dispose();
            return null;
        }
    }

    private void OnIconsChanged(object? sender, NotifyCollectionChangedEventArgs e)
    {
        if (e.NewItems != null) foreach (NotifyIcon i in e.NewItems) Watch(i);
        if (e.OldItems != null) foreach (NotifyIcon i in e.OldItems) i.PropertyChanged -= OnIconChanged;
        Queue();
    }

    private void Watch(NotifyIcon i)
    {
        i.PropertyChanged -= OnIconChanged;
        i.PropertyChanged += OnIconChanged;
        string k = Key(i);
        if (!_arrival.Contains(k)) _arrival.Add(k);
    }

    private void OnIconChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName is "Icon" or "Title" or "IsHidden" or null or "") Queue();
    }

    /// <summary>Apps often change several things at once; tell the bar once.</summary>
    private void Queue()
    {
        if (_queued) return;
        _queued = true;
        _ui.BeginInvoke(new Action(() => { _queued = false; Changed?.Invoke(); }), DispatcherPriority.Background);
    }

    // ───────────────────────── app bars (the strip the top bar keeps free) ─────────────────────────

    private const int ABM_QUERYPOS = 2, ABM_SETPOS = 3, ABM_GETTASKBARPOS = 5, WM_COPYDATA = 0x4A;

    [StructLayout(LayoutKind.Sequential)]
    private struct COPYDATA { public IntPtr dwData; public int cbData; public IntPtr lpData; }

    // These live in shlwapi.dll (shell32 only exports them by number).
    [DllImport("shlwapi.dll")] private static extern IntPtr SHAllocShared(IntPtr data, uint size, uint pid);
    [DllImport("shlwapi.dll")] private static extern IntPtr SHLockShared(IntPtr h, uint pid);
    [DllImport("shlwapi.dll")] private static extern bool SHUnlockShared(IntPtr p);
    [DllImport("shlwapi.dll")] private static extern IntPtr SHFreeShared(IntPtr h, uint pid);
    [DllImport("user32.dll")] private static extern IntPtr SendMessage(IntPtr hWnd, int msg, IntPtr wParam, IntPtr lParam);

    /// <summary>
    /// Windows sends app bar requests (such as the top bar's "keep this strip free") to whichever window is the
    /// taskbar, which is now BarDock's tray window. Passed on as they are, Explorer can't read the ones that carry
    /// their data in shared memory, and the strip stops being kept free. So copy that data into memory Explorer can
    /// read, hand the request to Explorer, and copy its answer back (the same as ManagedShell's own AppBarManager).
    /// Every other app bar request goes on to Explorer unchanged.
    /// </summary>
    private static IntPtr OnAppBarMessage(ManagedShell.Interop.NativeMethods.APPBARMSGDATAV3 amd, ref bool handled)
    {
        // Runs inside a Windows callback: an exception escaping here would end BarDock.
        try { return PassToExplorer(amd, ref handled); }
        catch (Exception ex) { Log.Write("app bar message: " + ex); handled = false; return IntPtr.Zero; }
    }

    private static IntPtr PassToExplorer(ManagedShell.Interop.NativeMethods.APPBARMSGDATAV3 amd, ref bool handled)
    {
        if (amd.dwMessage is not (ABM_QUERYPOS or ABM_SETPOS or ABM_GETTASKBARPOS)) return IntPtr.Zero;
        IntPtr explorer = TaskbarHider.ExplorerTray();
        if (explorer == IntPtr.Zero) return IntPtr.Zero;
        GetWindowThreadProcessId(explorer, out uint explorerPid);
        int size = Marshal.SizeOf<ManagedShell.Interop.NativeMethods.APPBARDATAV2>();

        IntPtr oldData = SHLockShared((IntPtr)amd.hSharedMemory, (uint)amd.dwSourceProcessId);
        if (oldData == IntPtr.Zero) return IntPtr.Zero;
        IntPtr shared = SHAllocShared(IntPtr.Zero, (uint)size, explorerPid);
        IntPtr hAmd = IntPtr.Zero, hCopy = IntPtr.Zero;
        try
        {
            if (shared == IntPtr.Zero) return IntPtr.Zero;
            IntPtr data = SHLockShared(shared, explorerPid);
            if (data == IntPtr.Zero) return IntPtr.Zero;
            unsafe { Buffer.MemoryCopy((void*)oldData, (void*)data, size, size); }
            SHUnlockShared(data);

            amd.hSharedMemory = (long)shared;
            amd.dwSourceProcessId = (int)explorerPid;
            int amdSize = Marshal.SizeOf<ManagedShell.Interop.NativeMethods.APPBARMSGDATAV3>();
            hAmd = Marshal.AllocHGlobal(amdSize);
            Marshal.StructureToPtr(amd, hAmd, false);
            hCopy = Marshal.AllocHGlobal(Marshal.SizeOf<COPYDATA>());
            Marshal.StructureToPtr(new COPYDATA { dwData = IntPtr.Zero, cbData = amdSize, lpData = hAmd }, hCopy, false);

            IntPtr result = SendMessage(explorer, WM_COPYDATA, (IntPtr)amd.abd.hWnd, hCopy);
            handled = true;

            // Explorer may have changed the rectangle (that's what "query" is for): pass its answer back.
            IntPtr answer = SHLockShared(shared, explorerPid);
            if (answer != IntPtr.Zero)
            {
                unsafe { Buffer.MemoryCopy((void*)answer, (void*)oldData, size, size); }
                SHUnlockShared(answer);
            }
            return result;
        }
        catch (Exception ex)
        {
            Log.Write("app bar message: " + ex.Message);
            return IntPtr.Zero;
        }
        finally
        {
            SHUnlockShared(oldData);
            if (shared != IntPtr.Zero) SHFreeShared(shared, explorerPid);
            if (hAmd != IntPtr.Zero) Marshal.FreeHGlobal(hAmd);
            if (hCopy != IntPtr.Zero) Marshal.FreeHGlobal(hCopy);
        }
    }

    // ───────────────────────── which icons, in what order ─────────────────────────

    /// <summary>Stays the same while the app runs and across restarts (unlike the tooltip, which changes).</summary>
    public static string Key(NotifyIcon i) => i.GUID != Guid.Empty ? i.GUID.ToString().ToLowerInvariant() : (i.Path ?? "").ToLowerInvariant() + ":" + i.UID;

    public static string Name(NotifyIcon i)
    {
        string t = (i.Title ?? "").Trim();
        if (t.Length > 0)
        {
            // Tooltips are often "App name - status" or have the status on a second line.
            int nl = t.IndexOfAny(new[] { '\r', '\n' });
            return nl > 0 ? t[..nl].Trim() : t;
        }
        try { if (!string.IsNullOrEmpty(i.Path)) return System.Diagnostics.FileVersionInfo.GetVersionInfo(i.Path).FileDescription is { Length: > 0 } d ? d : Path.GetFileNameWithoutExtension(i.Path); }
        catch { }
        return "Background app";
    }

    private IEnumerable<NotifyIcon> Visible()
    {
        if (_area == null) yield break;
        foreach (var i in _area.TrayIcons.ToList())
        {
            if (i.IsHidden || i.Icon == null) continue;
            if (i.GUID != Guid.Empty && Skip.Contains(i.GUID.ToString())) continue;
            yield return i;
        }
    }

    private bool PromotedByWindows(NotifyIcon i)
    {
        if (string.IsNullOrEmpty(i.Path)) return false;
        return _promoted.Contains(Path.GetFileName(i.Path));
    }

    public bool IsPinned(NotifyIcon i) => _s.TrayPinned != null ? _s.TrayPinned.Contains(Key(i)) : PromotedByWindows(i);

    /// <summary>The icons that sit in the bar, in your order.</summary>
    public List<NotifyIcon> Pinned()
    {
        var all = Visible().ToList();
        if (_s.TrayPinned == null)
            return all.Where(PromotedByWindows).OrderBy(i => _arrival.IndexOf(Key(i))).ToList();
        var order = _s.TrayPinned;
        return all.Where(i => order.Contains(Key(i))).OrderBy(i => order.IndexOf(Key(i))).ToList();
    }

    /// <summary>The rest, shown only in the card, in your order; new ones go at the end.</summary>
    public List<NotifyIcon> Others()
    {
        var order = _s.TrayOrder;
        return Visible().Where(i => !IsPinned(i))
            .OrderBy(i => { int n = order.IndexOf(Key(i)); return n < 0 ? 100000 + _arrival.IndexOf(Key(i)) : n; })
            .ToList();
    }

    /// <summary>Put an icon in the bar or the card, at a position in that group (or at the end).</summary>
    public void Place(NotifyIcon icon, bool pinned, int index = int.MaxValue)
    {
        string k = Key(icon);
        // The first change takes over from "whatever Windows showed": write the current list down.
        var pins = _s.TrayPinned ?? Pinned().Select(Key).ToList();
        var others = Others().Select(Key).ToList();
        foreach (var o in _s.TrayOrder) if (!others.Contains(o)) others.Add(o); // keep the order of apps that aren't running now
        pins.Remove(k);
        others.Remove(k);
        var list = pinned ? pins : others;
        if (!pinned)
        {
            // index counts only the icons in the card right now, not remembered ones that aren't running
            var shown = Others().Select(Key).Where(x => x != k).ToList();
            index = index >= shown.Count ? (shown.Count > 0 ? others.IndexOf(shown[^1]) + 1 : others.Count) : others.IndexOf(shown[Math.Max(0, index)]);
        }
        else
        {
            var shown = Pinned().Select(Key).Where(x => x != k).ToList();
            index = index >= shown.Count ? (shown.Count > 0 ? pins.IndexOf(shown[^1]) + 1 : pins.Count) : pins.IndexOf(shown[Math.Max(0, index)]);
        }
        list.Insert(Math.Clamp(index, 0, list.Count), k);
        _s.TrayPinned = pins;
        _s.TrayOrder = others;
        _s.Save();
        Queue();
    }

    // ───────────────────────── talking to the apps ─────────────────────────

    private static uint CursorParam()
    {
        GetCursorPos(out POINT p);
        return (uint)((p.Y & 0xFFFF) << 16 | (p.X & 0xFFFF));
    }

    /// <summary>Tell the app where its icon is on screen (some open their panel next to it).</summary>
    private static void Place(NotifyIcon icon, RECT px) => icon.Placement = new MsRect(px.Left, px.Top, px.Right, px.Bottom);

    /// <summary>A click on an icon: the app gets the same messages the Windows taskbar would send it.</summary>
    /// <param name="barBottomPx">Where the top bar ends: the app's menu opens below it.</param>
    public void Click(NotifyIcon icon, MouseButton button, RECT px, int barBottomPx, Theme t, double scale)
    {
        try
        {
            // Apps written for current Windows open their menu at the point they're given: give them the spot just
            // under the icon, so the menu hangs below the bar. Older apps use the mouse position.
            int below = Math.Max(px.Bottom, barBottomPx);
            uint m = button == MouseButton.Right
                ? (uint)((below & 0xFFFF) << 16 | ((px.Left + px.Right) / 2 & 0xFFFF))
                : CursorParam();
            int dbl = (int)GetDoubleClickTime();
            int anchorX = (px.Left + px.Right) / 2 + (int)Math.Round(16 * scale), edgeY = below + (int)Math.Round(6 * scale);
            if (icon.CallbackMessage == 0)
            {
                // Windows Security only tells the tray it started with (Explorer's, at sign-in) how its clicks come;
                // to us it says nothing, so clicks can't reach it. Do what its icon does instead.
                if (IsWindowsSecurity(icon))
                {
                    if (button == MouseButton.Right) SecurityMenu(icon, t, scale, anchorX, edgeY);
                    else OpenWindowsSecurity();
                }
                else Log.Write($"tray click: {Name(icon)} didn't say how to click it");
                return;
            }
            Log.Write($"tray click: {button} on {Name(icon)} (window {icon.HWnd}, version {icon.Version}, message {icon.CallbackMessage}, id {icon.UID}, guid {icon.GUID})");
            void Send()
            {
                try
                {
                    Place(icon, px);
                    icon.IconMouseDown(button, m, dbl);
                    icon.IconMouseUp(button, m, dbl);
                }
                catch (Exception ex) { Log.Write("tray click: " + ex.Message); }
            }
            if (_s.TrayGlassMenus)
                TrayMenu.Click(icon, button, Send, t, _s.Blur, scale, anchorX, edgeY, barBottomPx);
            else
            {
                Send();
                KeepMenuBelow(barBottomPx);
            }
        }
        catch (Exception ex) { Log.Write("tray click: " + ex.Message); }
    }

    private static bool IsWindowsSecurity(NotifyIcon icon) =>
        (icon.Path ?? "").EndsWith("SecurityHealthSystray.exe", StringComparison.OrdinalIgnoreCase);

    private static void OpenWindowsSecurity()
    {
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("windowsdefender:") { UseShellExecute = true }); }
        catch (Exception ex) { Log.Write("windows security: " + ex.Message); }
    }

    private void SecurityMenu(NotifyIcon icon, Theme t, double scale, int anchorX, int edgeY)
    {
        var m = new GlassMenu(t, _s.Blur);
        m.Header(icon.Icon, null, MenuIcons.Tray, Name(icon), "");
        m.Separator();
        m.Item("Open Windows Security", null, OpenWindowsSecurity);
        m.Open(anchorX, edgeY, above: false, scale);
    }

    private DispatcherTimer? _menuWatch;

    /// <summary>
    /// Apps place tray menus as if the taskbar were at the bottom of the screen, so at the top they open upward
    /// into the bar. For a moment after a click, move a Windows menu that does that down below the bar.
    /// </summary>
    private void KeepMenuBelow(int barBottomPx)
    {
        _menuWatch?.Stop();
        var until = DateTime.Now.AddMilliseconds(1500);
        var t = new DispatcherTimer(DispatcherPriority.Normal, _ui) { Interval = TimeSpan.FromMilliseconds(15) };
        t.Tick += (_, _) =>
        {
            if (DateTime.Now > until) { t.Stop(); return; }
            IntPtr menu = FindWindow("#32768", null);
            if (menu == IntPtr.Zero || !IsWindowVisible(menu) || !GetWindowRect(menu, out RECT r)) return;
            if (r.Top < barBottomPx + 2)
                SetWindowPos(menu, IntPtr.Zero, r.Left, barBottomPx + 4, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            t.Stop();
        };
        _menuWatch = t;
        t.Start();
    }

    public void Hover(NotifyIcon icon, bool enter, RECT px)
    {
        try
        {
            Place(icon, px);
            if (enter) icon.IconMouseEnter(CursorParam());
            else icon.IconMouseLeave(CursorParam());
        }
        catch { }
    }

    public void Move(NotifyIcon icon)
    {
        try { icon.IconMouseMove(CursorParam()); } catch { }
    }

    /// <summary>
    /// The apps whose icons you had showing on the Windows taskbar (Settings › Personalization › Taskbar ›
    /// Other system tray icons), by exe file name.
    /// </summary>
    private static HashSet<string> LoadPromoted()
    {
        var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            using var root = Registry.CurrentUser.OpenSubKey(@"Control Panel\NotifyIconSettings");
            if (root == null) return set;
            foreach (var name in root.GetSubKeyNames())
            {
                using var k = root.OpenSubKey(name);
                if (k?.GetValue("IsPromoted") is int p && p != 0 && k.GetValue("ExecutablePath") is string exe && exe.Length > 0)
                    set.Add(Path.GetFileName(exe));
            }
        }
        catch (Exception ex) { Log.Write("tray settings: " + ex.Message); }
        return set;
    }

    public void Dispose()
    {
        try
        {
            if (_area != null) _area.TrayIcons.CollectionChanged -= OnIconsChanged;
            // Hands the icons back: ManagedShell closes its tray window and tells every app to re-add its icon.
            _area?.Dispose();
        }
        catch (Exception ex) { Log.Write("tray stop: " + ex.Message); }
        _area = null;
        Handle = IntPtr.Zero;
    }
}
