using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Input;
using System.Windows.Threading;
using ManagedShell.WindowsTray;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Shows a background app's own menu in BarDock's glass style.
///
/// Most tray menus are ordinary Windows menus. When one opens, it's moved out of sight, its items are read,
/// it's closed, and the same items are shown in a glass menu. When you pick one, the app's menu is opened
/// again out of sight and that item is chosen in it, so the app does exactly what its own menu would do.
///
/// Menus an app draws itself (OneDrive, Steam and others) can't be read: those stay as they are, and are
/// only moved below the bar. So are Windows menus whose items are drawn by the app (no text to read).
/// </summary>
internal sealed class TrayMenu
{
    // ── Windows menus ──
    private const uint EVENT_SYSTEM_MENUPOPUPSTART = 0x0006, WINEVENT_OUTOFCONTEXT = 0;
    private const int MN_GETHMENU = 0x01E1, MN_SELECTITEM = 0x01E5;
    private const int WM_KEYDOWN = 0x0100, WM_KEYUP = 0x0101, VK_RETURN = 0x0D, VK_ESCAPE = 0x1B, VK_RIGHT = 0x27;
    private const uint MIIM_STATE = 0x1, MIIM_ID = 0x2, MIIM_SUBMENU = 0x4, MIIM_STRING = 0x40, MIIM_FTYPE = 0x100;
    private const uint MFT_SEPARATOR = 0x800, MFT_OWNERDRAW = 0x100, MFT_BITMAP = 0x4;
    private const uint MFS_GRAYED = 0x3, MFS_CHECKED = 0x8;

    private delegate void WinEventProc(IntPtr hook, uint ev, IntPtr hwnd, int idObject, int idChild, uint thread, uint time);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct MENUITEMINFO
    {
        public int cbSize;
        public uint fMask, fType, fState, wID;
        public IntPtr hSubMenu, hbmpChecked, hbmpUnchecked, dwItemData, dwTypeData;
        public uint cch;
        public IntPtr hbmpItem;
    }

    [DllImport("user32.dll")] private static extern IntPtr SetWinEventHook(uint min, uint max, IntPtr mod, WinEventProc proc, uint pid, uint thread, uint flags);
    [DllImport("user32.dll")] private static extern bool UnhookWinEvent(IntPtr hook);
    [DllImport("user32.dll")] private static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool GetMenuItemInfo(IntPtr menu, uint item, bool byPosition, ref MENUITEMINFO info);
    [DllImport("user32.dll", EntryPoint = "SendMessageW")] private static extern IntPtr Send(IntPtr hWnd, int msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", EntryPoint = "PostMessageW")] private static extern bool Post(IntPtr hWnd, int msg, IntPtr wParam, IntPtr lParam);

    /// <summary>One item of an app's menu, as read.</summary>
    private sealed class Entry
    {
        public string Text = "", Key = "";
        public bool Separator, Disabled, Checked;
        public int Position;
        public List<Entry>? Sub;
    }

    private static TrayMenu? _active;

    private readonly NotifyIcon _icon;
    private readonly MouseButton _button;
    private readonly Action _click;       // sends the click to the app again
    private readonly Theme _t;
    private readonly bool _blur;
    private readonly double _scale;
    private readonly int _anchorX, _edgeY, _barBottom;
    private readonly WinEventProc _proc;   // kept alive while hooked
    private IntPtr _hook;
    private readonly DispatcherTimer _timeout = new() { Interval = TimeSpan.FromMilliseconds(1500) };

    // Picking: the path of positions to choose once the app's menu is open again.
    private int[]? _pick;
    private string[]? _pickText;
    private int _pickDepth;

    private TrayMenu(NotifyIcon icon, MouseButton button, Action click, Theme t, bool blur, double scale, int anchorX, int edgeY, int barBottom)
    {
        _icon = icon; _button = button; _click = click; _t = t; _blur = blur; _scale = scale;
        _anchorX = anchorX; _edgeY = edgeY; _barBottom = barBottom;
        _proc = OnPopup;
        _timeout.Tick += (_, _) => { if (_hook != IntPtr.Zero) Log.Write("tray menu: no Windows menu came"); _pick = null; Stop(); };
    }

    /// <summary>
    /// Send a click to a tray icon and, if the app answers with a Windows menu, show it as a glass menu instead.
    /// <paramref name="click"/> sends the click; it's used again when an item is picked.
    /// </summary>
    public static void Click(NotifyIcon icon, MouseButton button, Action click, Theme t, bool blur, double scale, int anchorX, int edgeY, int barBottom)
    {
        _active?.Stop();
        var m = new TrayMenu(icon, button, click, t, blur, scale, anchorX, edgeY, barBottom);
        _active = m;
        m.Listen();
        click();
    }

    private void Listen()
    {
        uint pid = 0;
        try { GetWindowThreadProcessId(_icon.HWnd, out pid); } catch { }
        if (pid == 0) { Log.Write("tray menu: no process for " + TrayHost.Name(_icon)); return; }
        _hook = SetWinEventHook(EVENT_SYSTEM_MENUPOPUPSTART, EVENT_SYSTEM_MENUPOPUPSTART, IntPtr.Zero, _proc, pid, 0, WINEVENT_OUTOFCONTEXT);
        Log.Write($"tray menu: watching {TrayHost.Name(_icon)} (pid {pid}, hook {_hook}, picking {_pick != null})");
        _timeout.Stop();
        _timeout.Start();
    }

    private void Stop()
    {
        _timeout.Stop();
        if (_hook != IntPtr.Zero) { UnhookWinEvent(_hook); _hook = IntPtr.Zero; }
        if (_active == this && _pick == null) _active = null;
    }

    private static void Hide(IntPtr menuWnd) =>
        SetWindowPos(menuWnd, IntPtr.Zero, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);

    private void OnPopup(IntPtr hook, uint ev, IntPtr hwnd, int idObject, int idChild, uint thread, uint time)
    {
        try
        {
            if (hwnd == IntPtr.Zero) return;
            GetWindowRect(hwnd, out RECT where);
            Hide(hwnd); // before it has faded in
            IntPtr hmenu = Send(hwnd, MN_GETHMENU, IntPtr.Zero, IntPtr.Zero);
            Log.Write($"tray menu: popup {hwnd} menu {hmenu} at {where.Left},{where.Top}");

            if (_pick != null) { Choose(hwnd, hmenu); return; }

            Stop();
            var items = hmenu != IntPtr.Zero ? Read(hmenu, 0) : null;
            if (items == null || !items.Any(e => !e.Separator))
            {
                // Can't be read (the app draws its items): show the app's own menu, below the bar.
                int y = where.Top < _barBottom + 2 ? _barBottom + 4 : where.Top;
                SetWindowPos(hwnd, IntPtr.Zero, where.Left, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                return;
            }
            Log.Write($"tray menu: {items.Count} items read");
            Escape(hwnd);
            Show(items);
        }
        catch (Exception ex) { Log.Write("tray menu: " + ex.Message); }
    }

    private static void Escape(IntPtr menuWnd)
    {
        Post(menuWnd, WM_KEYDOWN, (IntPtr)VK_ESCAPE, (IntPtr)0x00010001);
        Post(menuWnd, WM_KEYUP, (IntPtr)VK_ESCAPE, unchecked((IntPtr)0xC0010001));
    }

    private static void Key(IntPtr menuWnd, int vk)
    {
        Post(menuWnd, WM_KEYDOWN, (IntPtr)vk, (IntPtr)0x00010001);
        Post(menuWnd, WM_KEYUP, (IntPtr)vk, unchecked((IntPtr)0xC0010001));
    }

    /// <summary>Read a menu's items (and those of its submenus, two levels deep). Null if any can't be read.</summary>
    private static List<Entry>? Read(IntPtr hmenu, int depth)
    {
        int n = GetMenuItemCount(hmenu);
        if (n <= 0) return new List<Entry>();
        var list = new List<Entry>();
        var buf = Marshal.AllocHGlobal(1024 * 2);
        try
        {
            for (int i = 0; i < Math.Min(n, 60); i++)
            {
                var mi = new MENUITEMINFO { cbSize = Marshal.SizeOf<MENUITEMINFO>(), fMask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING, dwTypeData = buf, cch = 1023 };
                if (!GetMenuItemInfo(hmenu, (uint)i, true, ref mi)) return null;
                var e = new Entry { Position = i };
                if ((mi.fType & MFT_SEPARATOR) != 0) { e.Separator = true; list.Add(e); continue; }
                string raw = mi.cch > 0 ? Marshal.PtrToStringUni(buf, (int)Math.Min(mi.cch, 1023)) ?? "" : "";
                if (raw.Length == 0) return null; // drawn by the app, or a picture: can't show it faithfully
                Log.Write($"tray menu:   {new string(' ', depth * 2)}[{i}] \"{raw}\" type {mi.fType:x} state {mi.fState:x}{(mi.hSubMenu != IntPtr.Zero ? " (submenu)" : "")}");
                int tab = raw.IndexOf('\t');
                e.Text = Clean(tab >= 0 ? raw[..tab] : raw);
                if (e.Text.Length == 0) continue; // only spaces: nothing to show
                e.Key = tab >= 0 ? Clean(raw[(tab + 1)..]) : "";
                e.Disabled = (mi.fState & MFS_GRAYED) != 0;
                e.Checked = (mi.fState & MFS_CHECKED) != 0;
                if (mi.hSubMenu != IntPtr.Zero)
                {
                    if (depth >= 2) continue;
                    e.Sub = Read(mi.hSubMenu, depth + 1);
                    if (e.Sub == null) return null;
                    if (e.Sub.Count == 0) continue; // filled in only when opened: leave it out
                }
                list.Add(e);
            }
        }
        finally { Marshal.FreeHGlobal(buf); }
        return list;
    }

    /// <summary>"&amp;Open" → "Open", "Save &amp;&amp; quit" → "Save &amp; quit".</summary>
    private static string Clean(string s)
    {
        var sb = new StringBuilder(s.Length);
        for (int i = 0; i < s.Length; i++)
        {
            if (s[i] == '&') { if (i + 1 < s.Length && s[i + 1] == '&') { sb.Append('&'); i++; } continue; }
            sb.Append(s[i]);
        }
        return sb.ToString().Trim();
    }

    // ───────────────────────── the glass menu ─────────────────────────

    private void Show(List<Entry> items)
    {
        var m = new GlassMenu(_t, _blur);
        m.Header(_icon.Icon, null, MenuIcons.Tray, TrayHost.Name(_icon), "");
        m.Separator();
        Add(m, items, Array.Empty<int>(), Array.Empty<string>());
        m.Open(_anchorX, _edgeY, above: false, _scale);
    }

    private void Add(GlassMenu m, List<Entry> items, int[] path, string[] texts)
    {
        bool lastSep = true;
        foreach (var e in items)
        {
            if (e.Separator) { if (!lastSep) m.Separator(); lastSep = true; continue; }
            lastSep = false;
            var p = path.Append(e.Position).ToArray();
            var tx = texts.Append(e.Text).ToArray();
            if (e.Sub != null)
            {
                // Submenus are shown in place, under their name.
                m.Caption(e.Text);
                Add(m, e.Sub, p, tx);
                m.Separator();
                lastSep = true;
                continue;
            }
            Action act = () => Pick(p, tx);
            // Some apps fake indenting with "   -   Item": show the item plainly (picking still uses the real text).
            string shown = e.Text.StartsWith("- ") || e.Text.StartsWith("– ") ? e.Text[2..].Trim() : e.Text;
            if (e.Checked && !e.Disabled) m.Radio(shown, true, act);
            else m.Item(shown, e.Checked ? MenuIcons.Check : null, act, key: e.Key.Length > 0 ? e.Key : null, enabled: !e.Disabled);
        }
    }

    // ───────────────────────── picking ─────────────────────────

    /// <summary>Open the app's menu again, out of sight, and choose the item there.</summary>
    private void Pick(int[] path, string[] texts)
    {
        _active?.Stop();
        _active = this;
        _pick = path; _pickText = texts; _pickDepth = 0;
        Listen();
        _click();
    }

    private void Choose(IntPtr menuWnd, IntPtr hmenu)
    {
        if (_pick == null || _pickText == null) return;
        int pos = _pick[_pickDepth];
        // The menu may have changed since it was read: find the item by its name if it moved.
        var items = hmenu != IntPtr.Zero ? ReadFlat(hmenu) : null;
        if (items != null && (pos >= items.Count || items[pos] != _pickText[_pickDepth]))
        {
            int found = items.IndexOf(_pickText[_pickDepth]);
            if (found < 0) { Log.Write("tray menu: item gone: " + _pickText[_pickDepth]); Escape(menuWnd); Done(); return; }
            pos = found;
        }
        Send(menuWnd, MN_SELECTITEM, (IntPtr)pos, IntPtr.Zero);
        if (_pickDepth < _pick.Length - 1)
        {
            _pickDepth++;
            Key(menuWnd, VK_RIGHT); // opens the submenu; its popup comes back here
            return;
        }
        Key(menuWnd, VK_RETURN);
        Done();
    }

    private void Done()
    {
        _pick = null;
        Stop();
        if (_active == this) _active = null;
    }

    /// <summary>Just the names, by position ("" for separators and unreadable items).</summary>
    private static List<string>? ReadFlat(IntPtr hmenu)
    {
        int n = GetMenuItemCount(hmenu);
        if (n < 0) return null;
        var list = new List<string>();
        var buf = Marshal.AllocHGlobal(1024 * 2);
        try
        {
            for (int i = 0; i < n; i++)
            {
                var mi = new MENUITEMINFO { cbSize = Marshal.SizeOf<MENUITEMINFO>(), fMask = MIIM_FTYPE | MIIM_STRING, dwTypeData = buf, cch = 1023 };
                string s = "";
                if (GetMenuItemInfo(hmenu, (uint)i, true, ref mi) && (mi.fType & MFT_SEPARATOR) == 0 && mi.cch > 0)
                {
                    string raw = Marshal.PtrToStringUni(buf, (int)Math.Min(mi.cch, 1023)) ?? "";
                    int tab = raw.IndexOf('\t');
                    s = Clean(tab >= 0 ? raw[..tab] : raw);
                }
                list.Add(s);
            }
        }
        finally { Marshal.FreeHGlobal(buf); }
        return list;
    }
}
