using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// BarDock's own Start: the button at the top left opens a short menu like the Apple menu (this PC, settings,
/// recent items, power), and with "Menu + launcher" a lone press of the Windows key opens a launcher with a
/// search box, the dock's pinned apps and recent files. Off by default: the button opens Windows' Start.
/// </summary>
internal static class StartMenu
{
    private static DateTime _menuClosedAt = DateTime.MinValue;
    private static GlassMenu? _menu;

    // ───────────────────────── A: the menu ─────────────────────────

    /// <summary>Open the menu under the Start button (screen pixels), or close it if it's open.</summary>
    public static void ToggleMenu(Hub hub, int anchorX, int edgeY, double scale)
    {
        if (_menu != null) { _menu.CloseMenu(); return; }
        // The click that just closed it was on the button: leave it closed.
        if ((DateTime.Now - _menuClosedAt).TotalMilliseconds < 350) return;
        var s = hub.Settings;
        var m = new GlassMenu(hub.Theme, s.Blur, 250);
        m.Item("About this PC", null, () => SystemControls.OpenUri("ms-settings:about"));
        m.Separator();
        m.Item("Settings…", null, () => SystemControls.OpenUri("ms-settings:"), key: "Win+I");
        m.Item("Microsoft Store…", null, () => SystemControls.OpenUri("ms-windows-store:"));
        m.Separator();
        m.Submenu("Recent items", null, sub => FillRecent(hub, sub), 270);
        m.Separator();
        m.Item("Force quit…", null, () => Launcher.Launch("taskmgr.exe"), key: "Ctrl+Shift+Esc");
        m.Separator();
        PowerItems(hub, m, anchorX, edgeY, scale);
        _menu = m;
        m.Closed += (_, _) => { if (_menu == m) { _menu = null; _menuClosedAt = DateTime.Now; } };
        m.Open(anchorX, edgeY, above: false, scale);
    }

    private static void PowerItems(Hub hub, GlassMenu m, int x, int y, double scale)
    {
        m.Item("Sleep", null, Sleep);
        m.Item("Restart…", null, () => Confirm(hub, x, y, scale, "Restart now?", "Apps that are open will close.", "Restart", () => Shutdown("/r")));
        m.Item("Shut down…", null, () => Confirm(hub, x, y, scale, "Shut down now?", "Apps that are open will close.", "Shut down", () => Shutdown("/s")));
        m.Separator();
        m.Item("Lock screen", null, () => LockWorkStation(), key: "Win+L");
        m.Item("Sign out…", null, () => Confirm(hub, x, y, scale, "Sign out of " + AccountName() + "?", "Apps that are open will close.", "Sign out", () => ExitWindowsEx(0 /* EWX_LOGOFF */, 0)));
    }

    /// <summary>A small card asking before something that closes every app.</summary>
    private static void Confirm(Hub hub, int x, int y, double scale, string title, string note, string action, Action act)
    {
        var m = new GlassMenu(hub.Theme, hub.Settings.Blur, 250);
        m.Header(null, null, MenuIcons.Power, title, note);
        m.Separator();
        m.Item(action, null, act, danger: true);
        m.Item("Cancel", null, () => { });
        m.Open(x, y, above: false, scale);
    }

    private static void FillRecent(Hub hub, GlassMenu m)
    {
        var s = hub.Settings;
        var cleared = s.RecentClearedAt ?? DateTime.MinValue;
        var apps = s.DockRecent ? s.RecentApps.Take(3).ToList() : new List<PinnedApp>();
        if (apps.Count > 0)
        {
            m.Caption("Apps");
            foreach (var a in apps)
            {
                var app = a;
                m.ImageItem(app.Name, IconCache.Get(app.Path, 32), () => Launcher.Launch(app.Path, app.Args));
            }
        }
        var docs = RecentFiles.Read(6, cleared);
        m.Caption("Documents");
        if (docs.Count == 0) m.Item("Nothing yet", null, () => { }, enabled: false);
        foreach (var d in docs)
        {
            var doc = d;
            m.ImageItem(doc.Name, IconCache.Get(doc.Link, 32), () => Launcher.Launch(doc.Target));
        }
        m.Separator();
        m.Item("Clear menu", null, () =>
        {
            // Only hides what's there now; Windows' own recent list is left alone.
            s.RecentClearedAt = DateTime.Now;
            s.RecentApps.Clear();
            s.Save();
            App.Current_.ForDocks(dk => dk.PinsChanged());
        }, enabled: apps.Count > 0 || docs.Count > 0);
    }

    // ───────────────────────── power ─────────────────────────

    [DllImport("powrprof.dll")] private static extern bool SetSuspendState(bool hibernate, bool force, bool disableWake);
    [DllImport("user32.dll")] private static extern bool LockWorkStation();
    [DllImport("user32.dll")] private static extern bool ExitWindowsEx(uint flags, uint reason);
    [DllImport("secur32.dll", CharSet = CharSet.Unicode)] private static extern bool GetUserNameEx(int format, StringBuilder name, ref uint size);

    private static void Sleep()
    {
        // A moment first, so the menu is gone and the click is done before the PC sleeps.
        var t = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromMilliseconds(400) };
        t.Tick += (_, _) => { t.Stop(); if (!SetSuspendState(false, false, false)) Log.Write("sleep: " + Marshal.GetLastWin32Error()); };
        t.Start();
    }

    private static void Shutdown(string how)
    {
        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("shutdown.exe", how + " /t 0") { UseShellExecute = false, CreateNoWindow = true });
        }
        catch (Exception ex) { Log.Write("shutdown: " + ex.Message); }
    }

    /// <summary>The account's display name ("Alex Smith"), or its user name.</summary>
    public static string AccountName()
    {
        try
        {
            uint size = 256;
            var sb = new StringBuilder((int)size);
            if (GetUserNameEx(3 /* NameDisplay */, sb, ref size) && sb.Length > 0) return sb.ToString();
        }
        catch { }
        return Environment.UserName;
    }

    // ───────────────────────── B: the launcher ─────────────────────────

    private static GlassMenu? _launcher;
    private static DateTime _launcherClosedAt = DateTime.MinValue;

    public static bool LauncherOpen => _launcher != null;

    /// <summary>Open the launcher at the top left, or close it.</summary>
    public static void ToggleLauncher(Hub hub, int anchorX, int edgeY, double scale)
    {
        if (_launcher != null) { _launcher.CloseMenu(); return; }
        if ((DateTime.Now - _launcherClosedAt).TotalMilliseconds < 250) return;
        var t = hub.Theme;
        var s = hub.Settings;
        var fg = Theme.Brush(t.Fg);
        var sub = Theme.Brush(t.Sub);
        var hoverBg = Theme.Brush(Theme.WithAlpha(t.Fg, 0.10));
        var m = new GlassMenu(t, s.Blur, 452);
        var col = new StackPanel { Margin = new Thickness(10, 8, 10, 4) };

        // ── search ──
        var box = new TextBox
        {
            Background = Brushes.Transparent, BorderThickness = new Thickness(0), Foreground = fg, CaretBrush = fg,
            FontSize = 14, FontFamily = Ui.Font, VerticalContentAlignment = VerticalAlignment.Center, Padding = new Thickness(0),
        };
        System.Windows.Automation.AutomationProperties.SetName(box, "Search apps, files and settings");
        var hint = Ui.Text("Search apps, files and settings", sub, 14);
        hint.IsHitTestVisible = false;
        var field = new Grid { Margin = new Thickness(8, 0, 0, 0) };
        field.Children.Add(hint);
        field.Children.Add(box);
        var glass = Icons.Line(Icons.Search, 16, sub, 1.9);
        var searchRow = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(glass, System.Windows.Controls.Dock.Left);
        searchRow.Children.Add(glass);
        searchRow.Children.Add(field);
        col.Children.Add(new Border
        {
            CornerRadius = new CornerRadius(10), Height = 38, Padding = new Thickness(12, 0, 12, 0), Child = searchRow,
            Background = Theme.Brush(Theme.WithAlpha(t.Fg, 0.08)), BorderBrush = Theme.Brush(Theme.WithAlpha(t.Fg, 0.14)), BorderThickness = new Thickness(1),
        });
        box.TextChanged += (_, _) =>
        {
            if (box.Text.Length == 0) return;
            // Typing hands over to BarDock's search, with what was typed.
            string text = box.Text;
            if (s.Search) { m.CloseMenu(); SearchWindow.OpenWith(hub, text); }
            else hint.Visibility = Visibility.Collapsed;
        };
        box.KeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter && !s.Search && box.Text.Length > 0) { m.CloseMenu(); SystemControls.OpenUri("search-ms:query=" + Uri.EscapeDataString(box.Text)); }
        };
        box.Loaded += (_, _) => { box.Focus(); Keyboard.Focus(box); };

        // ── pinned apps ──
        col.Children.Add(Heading("Pinned", "All apps ›", () => { m.CloseMenu(); SendKeys(VK_LWIN); }, sub, fg));
        var grid = new UniformGrid { Columns = 6 };
        var pins = s.Pinned.Where(p => !p.Stack).Take(12).ToList();
        foreach (var p in pins)
        {
            var pin = p;
            var icon = new Border { Width = 36, Height = 36, HorizontalAlignment = HorizontalAlignment.Center };
            if (IconCache.Get(pin.Path, 64) is ImageSource img) icon.Background = IconCache.Brush(img);
            var name = Ui.Text(pin.Name, fg, 11);
            name.HorizontalAlignment = HorizontalAlignment.Center;
            name.Margin = new Thickness(0, 5, 0, 0);
            var cell = new StackPanel();
            cell.Children.Add(icon);
            cell.Children.Add(name);
            var b = new Border { CornerRadius = new CornerRadius(10), Padding = new Thickness(4, 8, 4, 6), Margin = new Thickness(1), Background = Brushes.Transparent, Child = cell, ToolTip = pin.Name };
            b.MouseEnter += (_, _) => b.Background = hoverBg;
            b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
            Clickable(b, () => { m.CloseMenu(); Launcher.Launch(pin.Path, pin.Args); });
            Ui.AutomationName(b, pin.Name);
            grid.Children.Add(b);
        }
        if (pins.Count == 0)
        {
            var none = Ui.Text("Pin apps to the dock to see them here.", sub, 12);
            none.Margin = new Thickness(6, 4, 6, 8);
            col.Children.Add(none);
        }
        else col.Children.Add(grid);

        // ── recent files ──
        var files = RecentFiles.Read(4, s.RecentClearedAt ?? DateTime.MinValue);
        col.Children.Add(Heading("Recent files", "More ›", () => { m.CloseMenu(); Launcher.Launch("shell:recent"); }, sub, fg));
        if (files.Count == 0)
        {
            var none = Ui.Text("Files you open show here.", sub, 12);
            none.Margin = new Thickness(6, 4, 6, 8);
            col.Children.Add(none);
        }
        foreach (var f in files)
        {
            var file = f;
            var pic = new Border { Width = 24, Height = 24, VerticalAlignment = VerticalAlignment.Center };
            if (IconCache.Get(file.Link, 48) is ImageSource img) pic.Background = IconCache.Brush(img);
            var lines = new StackPanel { Margin = new Thickness(10, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center };
            lines.Children.Add(Ui.Text(file.Name, fg, 12.5));
            lines.Children.Add(Ui.Text(file.Where, sub, 11));
            var when = Ui.Text(When(file.When), sub, 11);
            var d = new DockPanel { LastChildFill = true };
            DockPanel.SetDock(pic, System.Windows.Controls.Dock.Left);
            DockPanel.SetDock(when, System.Windows.Controls.Dock.Right);
            d.Children.Add(pic);
            d.Children.Add(when);
            d.Children.Add(lines);
            var row = new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(8, 5, 10, 5), Background = Brushes.Transparent, Child = d };
            row.MouseEnter += (_, _) => row.Background = hoverBg;
            row.MouseLeave += (_, _) => row.Background = Brushes.Transparent;
            Clickable(row, () => { m.CloseMenu(); Launcher.Launch(file.Target); });
            Ui.AutomationName(row, file.Name + ", " + file.Where);
            col.Children.Add(row);
        }

        // ── account and power ──
        string account = AccountName();
        var avatar = new Border
        {
            Width = 28, Height = 28, CornerRadius = new CornerRadius(14), Background = Theme.Brush(t.Accent),
            Child = new TextBlock { Text = account.Length > 0 ? account[..1].ToUpperInvariant() : "?", Foreground = Brushes.White, FontSize = 13, FontWeight = FontWeights.SemiBold, FontFamily = Ui.Font, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
        };
        var who = Ui.Text(account, fg, 12.5, FontWeights.SemiBold);
        who.Margin = new Thickness(10, 0, 0, 0);
        var gear = Ui.Button(Icons.Line(MenuIcons.Gear, 16, fg, 1.7), t, () => { m.CloseMenu(); SystemControls.OpenUri("ms-settings:"); }, "Settings", 30);
        Border? power = null;
        power = Ui.Button(Icons.Line(MenuIcons.Power, 16, fg, 1.7), t, () =>
        {
            var pm = new GlassMenu(t, s.Blur, 200);
            var size = power!.PointToScreen(new Point(power.ActualWidth, power.ActualHeight));
            PowerItems(hub, pm, anchorX, edgeY, scale);
            // Opens under the button, its right edge on the card's.
            pm.Open((int)size.X, (int)size.Y + 4, above: false, scale, alignRight: true, parent: m);
        }, "Power", 30);
        power.Margin = new Thickness(4, 0, 0, 0);
        var foot = new DockPanel { LastChildFill = true, Margin = new Thickness(6, 8, 0, 4) };
        DockPanel.SetDock(avatar, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(power, System.Windows.Controls.Dock.Right);
        DockPanel.SetDock(gear, System.Windows.Controls.Dock.Right);
        foot.Children.Add(avatar);
        foot.Children.Add(power);
        foot.Children.Add(gear);
        foot.Children.Add(who);
        col.Children.Add(new Border { Height = 1, Margin = new Thickness(0, 8, 0, 0), Background = Theme.Brush(t.Line) });
        col.Children.Add(foot);

        m.AddContent(col);
        _launcher = m;
        m.Closed += (_, _) => { if (_launcher == m) { _launcher = null; _launcherClosedAt = DateTime.Now; } };
        m.Open(anchorX, edgeY, above: false, scale);
    }

    private static FrameworkElement Heading(string text, string link, Action click, Brush sub, Brush fg)
    {
        var cap = Ui.Text(text.ToUpperInvariant(), sub, 10.5, FontWeights.SemiBold);
        var l = Ui.Text(link, sub, 12);
        l.Cursor = Cursors.Arrow;
        l.MouseEnter += (_, _) => l.Foreground = fg;
        l.MouseLeave += (_, _) => l.Foreground = sub;
        Clickable(l, click);
        Ui.AutomationName(l, link.TrimEnd('›', ' '));
        var d = new DockPanel { Margin = new Thickness(6, 14, 6, 6) };
        DockPanel.SetDock(l, System.Windows.Controls.Dock.Right);
        d.Children.Add(l);
        d.Children.Add(cap);
        return d;
    }

    private static void Clickable(UIElement e, Action act)
    {
        e.MouseLeftButtonDown += (_, a) => a.Handled = true;
        e.MouseLeftButtonUp += (_, a) =>
        {
            a.Handled = true;
            try { act(); } catch (Exception ex) { Log.Write("start: " + ex.Message); }
        };
    }

    private static string When(DateTime t)
    {
        var today = DateTime.Today;
        if (t >= today) return t.ToString("t");
        if (t >= today.AddDays(-1)) return "Yesterday";
        if (t >= today.AddDays(-6)) return t.ToString("dddd");
        return t.ToString("d MMM");
    }
}

/// <summary>Windows' own list of recent files and folders (the shortcuts in the Recent folder).</summary>
internal static class RecentFiles
{
    public sealed record Entry(string Link, string Target, string Name, string Where, DateTime When);

    /// <summary>The newest <paramref name="count"/> that still exist, opened after <paramref name="after"/>.</summary>
    public static List<Entry> Read(int count, DateTime after)
    {
        var list = new List<Entry>();
        try
        {
            var dir = new DirectoryInfo(Environment.GetFolderPath(Environment.SpecialFolder.Recent));
            if (!dir.Exists) return list;
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var f in dir.GetFiles("*.lnk").OrderByDescending(f => f.LastWriteTime).Take(count * 5))
            {
                if (f.LastWriteTime <= after) break;
                var target = Launcher.Target(f.FullName);
                if (string.IsNullOrEmpty(target) || !seen.Add(target)) continue;
                bool folder = Directory.Exists(target);
                if (!folder && !File.Exists(target)) continue;
                string name = Path.GetFileName(target.TrimEnd('\\'));
                if (name.Length == 0) name = target;
                string where = Path.GetFileName(Path.GetDirectoryName(target.TrimEnd('\\')) ?? "") ?? "";
                list.Add(new Entry(f.FullName, target, name, where, f.LastWriteTime));
                if (list.Count >= count) break;
            }
        }
        catch (Exception ex) { SystemControls.LogOnce("recent files", ex); }
        return list;
    }
}

/// <summary>
/// With "Menu + launcher", a press of the Windows key on its own opens BarDock's launcher instead of Start.
/// Win plus any other key (Win+E, Win+L, Win+Shift+S…) still goes to Windows. The key's release is held back
/// and replaced by an unused key and a release, so Windows sees a combination and doesn't open Start.
/// </summary>
internal sealed class StartKey : IDisposable
{
    private const int WH_KEYBOARD_LL = 13, WM_KEYDOWN = 0x100, WM_KEYUP = 0x101, WM_SYSKEYDOWN = 0x104, WM_SYSKEYUP = 0x105;
    private const uint LLKHF_INJECTED = 0x10;
    private const ushort VK_LWIN_ = 0x5B, VK_RWIN = 0x5C, VK_MASK = 0xE8; // 0xE8: unassigned, does nothing

    [StructLayout(LayoutKind.Sequential)]
    private struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public IntPtr extra; }

    private readonly LowLevelProc _proc;
    private readonly Action _pressed;
    private IntPtr _hook;
    private bool _winDown, _combo;

    public StartKey(Action pressed)
    {
        _pressed = pressed;
        _proc = Proc;
        _hook = SetWindowsHookEx(WH_KEYBOARD_LL, _proc, GetModuleHandle(null), 0);
        if (_hook == IntPtr.Zero) Log.Write("start key: hook failed " + Marshal.GetLastWin32Error());
    }

    private IntPtr Proc(int code, IntPtr wParam, IntPtr lParam)
    {
        if (code >= 0)
        {
            var k = Marshal.PtrToStructure<KBDLLHOOKSTRUCT>(lParam);
            int msg = wParam.ToInt32();
            bool down = msg is WM_KEYDOWN or WM_SYSKEYDOWN, up = msg is WM_KEYUP or WM_SYSKEYUP;
            bool win = k.vkCode is VK_LWIN_ or VK_RWIN;
            if ((k.flags & LLKHF_INJECTED) != 0) return CallNextHookEx(_hook, code, wParam, lParam);
            if (win && down)
            {
                if (!_winDown) { _winDown = true; _combo = false; }
            }
            else if (down && _winDown) _combo = true;
            else if (win && up && _winDown)
            {
                _winDown = false;
                if (!_combo)
                {
                    // Windows would open Start now: show it a combination instead, then open ours.
                    var inputs = new[]
                    {
                        Key(VK_MASK, false), Key(VK_MASK, true), Key((ushort)k.vkCode, true),
                    };
                    SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<INPUT>());
                    try { System.Windows.Application.Current.Dispatcher.BeginInvoke(_pressed); }
                    catch (Exception ex) { Log.Write("start key: " + ex.Message); }
                    return new IntPtr(1);
                }
            }
        }
        return CallNextHookEx(_hook, code, wParam, lParam);
    }

    private static INPUT Key(ushort vk, bool up) =>
        new() { type = INPUT_KEYBOARD, u = new INPUTUNION { ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? KEYEVENTF_KEYUP | (vk is VK_LWIN_ or VK_RWIN ? KEYEVENTF_EXTENDEDKEY : 0) : 0 } } };

    public void Dispose()
    {
        if (_hook != IntPtr.Zero) UnhookWindowsHookEx(_hook);
        _hook = IntPtr.Zero;
    }
}
