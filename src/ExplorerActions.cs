using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Microsoft.Win32;

namespace BarDock;

/// <summary>
/// Handy buttons for File Explorer (setting ExplorerActions): new folder, copy path, terminal here and
/// show/hide hidden files, acting on the folder open in the Explorer window in front.
/// </summary>
internal static class ExplorerActions
{
    public const string ExplorerClass = "CabinetWClass";

    // Kept between calls: making it is the slow part. Only used from the UI thread.
    private static object? _shell;
    private static bool _logged;

    private static void LogOnce(string what, Exception ex)
    {
        if (_logged) return;
        _logged = true;
        Log.Write("explorer actions " + what + ": " + ex.Message);
    }

    /// <summary>Whether this window is a File Explorer window.</summary>
    public static bool IsExplorer(IntPtr hwnd)
    {
        if (hwnd == IntPtr.Zero) return false;
        var sb = new StringBuilder(64);
        GetClassName(hwnd, sb, sb.Capacity);
        return sb.ToString() == ExplorerClass;
    }

    /// <summary>
    /// The folder open in this Explorer window (its active tab), or null for places that aren't folders
    /// on disk, such as This PC or a library.
    /// </summary>
    public static string? CurrentFolder(IntPtr explorerHwnd)
    {
        try
        {
            var tab = ActiveTab(explorerHwnd);
            if (tab == null) return null;
            try
            {
                string? path = (string?)tab.Value.item.Document.Folder.Self.Path;
                return IsFolderPath(path) ? path : null;
            }
            finally { Release(tab.Value.view); }
        }
        catch (Exception ex) { LogOnce("folder", ex); return null; }
    }

    private static bool IsFolderPath(string? path)
    {
        if (string.IsNullOrEmpty(path) || path.StartsWith("::", StringComparison.Ordinal)) return false;
        try { return System.IO.Path.IsPathFullyQualified(path); } catch { return false; }
    }

    /// <summary>The last two parts of a path, for showing in the bar: "Documents › Projects".</summary>
    public static string Crumb(string path)
    {
        if (string.IsNullOrEmpty(path)) return "";
        var parts = path.Split(new[] { '\\', '/' }, StringSplitOptions.RemoveEmptyEntries);
        if (parts.Length == 0) return path;
        if (parts.Length == 1) return parts[0];
        return parts[^2] + " › " + parts[^1];
    }

    /// <summary>
    /// The Shell's object for the tab showing in this window. Windows 11 puts several tabs in one window
    /// (they share its handle): the one in front is the one whose view is visible.
    /// </summary>
    private static (dynamic item, IShellView? view)? ActiveTab(IntPtr hwnd)
    {
        if (!IsExplorer(hwnd)) return null;
        if (_shell == null)
        {
            var type = Type.GetTypeFromProgID("Shell.Application");
            if (type == null) return null;
            _shell = Activator.CreateInstance(type);
            if (_shell == null) return null;
        }
        dynamic windows = ((dynamic)_shell).Windows();
        int count = windows.Count;
        dynamic? first = null;
        long want = hwnd.ToInt64();
        for (int i = 0; i < count; i++)
        {
            dynamic? w;
            try { w = windows.Item(i); } catch { continue; }
            if (w == null) continue;
            long h;
            try { h = (long)w.HWND; } catch { continue; }
            if (h != want) continue;
            first ??= w;
            var view = ShellViewOf((object)w);
            if (view == null) continue;
            try
            {
                if (view.GetWindow(out var viewHwnd) == 0 && IsWindowVisible(viewHwnd)) return (w, view);
            }
            catch { }
            Release(view);
        }
        return first == null ? null : (first, ShellViewOf((object)first));
    }

    private static IShellView? ShellViewOf(object item)
    {
        try
        {
            if (item is not IServiceProvider sp) return null;
            var sid = SID_STopLevelBrowser;
            var iid = typeof(IShellBrowser).GUID;
            if (sp.QueryService(ref sid, ref iid, out var obj) != 0 || obj is not IShellBrowser browser) return null;
            try { return browser.QueryActiveShellView(out var view) == 0 ? view : null; }
            finally { Release(browser); }
        }
        catch { return null; }
    }

    private static void Release(object? com)
    {
        try { if (com != null && Marshal.IsComObject(com)) Marshal.ReleaseComObject(com); } catch { }
    }

    // ───────────────────────── actions ─────────────────────────

    /// <summary>
    /// Make "New folder" (or "New folder (2)"…) in <paramref name="folder"/>, then select it in the Explorer
    /// window ready to type its name, like Ctrl+Shift+N.
    /// </summary>
    public static void NewFolder(IntPtr explorerHwnd, string folder)
    {
        string path;
        try
        {
            path = System.IO.Path.Combine(folder, "New folder");
            for (int n = 2; Directory.Exists(path) || File.Exists(path); n++)
                path = System.IO.Path.Combine(folder, $"New folder ({n})");
            Directory.CreateDirectory(path);
        }
        catch (Exception ex) { Log.Write("explorer new folder: " + ex.Message); return; }

        // Explorer shows the new folder a moment later: try to select it a few times.
        int tries = 0;
        var timer = new DispatcherTimer(DispatcherPriority.Normal) { Interval = TimeSpan.FromMilliseconds(120) };
        timer.Tick += (_, _) =>
        {
            tries++;
            bool done = false;
            try { done = SelectForRename(explorerHwnd, path); } catch (Exception ex) { LogOnce("rename", ex); }
            if (done || tries >= 8) timer.Stop();
            else timer.Interval = TimeSpan.FromMilliseconds(200);
        };
        timer.Start();
    }

    private static bool SelectForRename(IntPtr hwnd, string path)
    {
        if (!IsWindow(hwnd)) return true; // the window has gone: nothing more to do
        var tab = ActiveTab(hwnd);
        if (tab == null) return false;
        var view = tab.Value.view;
        try
        {
            SetForegroundWindow(hwnd);
            if (view != null)
            {
                if (SHParseDisplayName(path, IntPtr.Zero, out var pidl, 0, out _) == 0 && pidl != IntPtr.Zero)
                {
                    try
                    {
                        var child = ILFindLastID(pidl);
                        const uint flags = SVSI_EDIT | SVSI_SELECT | SVSI_DESELECTOTHERS | SVSI_ENSUREVISIBLE | SVSI_FOCUSED;
                        if (child != IntPtr.Zero && view.SelectItem(child, flags) == 0) return true;
                    }
                    finally { Marshal.FreeCoTaskMem(pidl); }
                }
            }
            // The other way in: the folder view's scripting object.
            try
            {
                dynamic doc = tab.Value.item.Document;
                dynamic? it = doc.Folder.ParseName(System.IO.Path.GetFileName(path));
                if (it == null) return false;
                doc.SelectItem(it, (int)(SVSI_EDIT | SVSI_DESELECTOTHERS | SVSI_ENSUREVISIBLE | SVSI_FOCUSED));
                return true;
            }
            catch { return false; }
        }
        finally { Release(view); }
    }

    /// <summary>
    /// Put the selected items' paths on the clipboard (one per line), or the folder's path if nothing is
    /// selected. False if it couldn't.
    /// </summary>
    public static bool CopyPath(IntPtr explorerHwnd, string? folder)
    {
        var paths = new List<string>();
        try
        {
            var tab = ActiveTab(explorerHwnd);
            if (tab != null)
            {
                try
                {
                    dynamic items = tab.Value.item.Document.SelectedItems();
                    int n = items.Count;
                    for (int i = 0; i < n; i++)
                    {
                        string? p = (string?)items.Item(i).Path;
                        if (!string.IsNullOrEmpty(p) && !p.StartsWith("::", StringComparison.Ordinal)) paths.Add(p);
                    }
                }
                finally { Release(tab.Value.view); }
            }
        }
        catch (Exception ex) { LogOnce("selection", ex); }
        if (paths.Count == 0 && !string.IsNullOrEmpty(folder)) paths.Add(folder);
        if (paths.Count == 0) return false;

        string text = string.Join(Environment.NewLine, paths);
        // Another app may have the clipboard open for a moment.
        for (int i = 0; i < 4; i++)
        {
            try { Clipboard.SetDataObject(text, true); return true; }
            catch (ExternalException ex)
            {
                if (i == 3) Log.Write("explorer copy path: " + ex.Message);
                System.Threading.Thread.Sleep(40);
            }
            catch (Exception ex) { Log.Write("explorer copy path: " + ex.Message); return false; }
        }
        return false;
    }

    /// <summary>Open Windows Terminal in the folder, or PowerShell if Terminal isn't installed.</summary>
    public static void TerminalHere(string folder)
    {
        try
        {
            string wt = System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"Microsoft\WindowsApps\wt.exe");
            if (File.Exists(wt))
            {
                var psi = new ProcessStartInfo(wt) { UseShellExecute = false, WorkingDirectory = folder };
                psi.ArgumentList.Add("-d");
                // Terminal reads ";" as "next command": a folder with one in its name needs it escaped.
                psi.ArgumentList.Add(folder.Replace(";", "\\;"));
                Process.Start(psi)?.Dispose();
            }
            else
            {
                Process.Start(new ProcessStartInfo("powershell.exe") { UseShellExecute = true, WorkingDirectory = folder })?.Dispose();
            }
        }
        catch (Exception ex) { Log.Write("explorer terminal here: " + ex.Message); }
    }

    private const string AdvancedKey = @"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

    /// <summary>Whether Explorer shows hidden files.</summary>
    public static bool HiddenShown
    {
        get
        {
            try
            {
                using var k = Registry.CurrentUser.OpenSubKey(AdvancedKey);
                return k?.GetValue("Hidden") is int v && v == 1;
            }
            catch { return false; }
        }
    }

    /// <summary>Show hidden files if they're hidden, hide them if they show, and refresh open Explorer windows.</summary>
    public static void ToggleHidden()
    {
        try
        {
            bool show = !HiddenShown;
            using (var k = Registry.CurrentUser.CreateSubKey(AdvancedKey))
                k.SetValue("Hidden", show ? 1 : 2, RegistryValueKind.DWord);
        }
        catch (Exception ex) { Log.Write("explorer hidden files: " + ex.Message); return; }

        try { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, IntPtr.Zero, IntPtr.Zero); } catch { }
        try
        {
            // Explorer reads the setting again when a folder view refreshes (F5): refresh every view in every window.
            var views = new List<IntPtr>();
            EnumWindows((top, _) =>
            {
                if (IsExplorer(top))
                {
                    EnumChildWindows(top, (child, _) =>
                    {
                        var sb = new StringBuilder(32);
                        GetClassName(child, sb, sb.Capacity);
                        if (sb.ToString() == "SHELLDLL_DefView") views.Add(child);
                        return true;
                    }, IntPtr.Zero);
                }
                return true;
            }, IntPtr.Zero);
            foreach (var v in views) PostMessage(v, WM_COMMAND, new IntPtr(CmdRefresh), IntPtr.Zero);
        }
        catch (Exception ex) { Log.Write("explorer refresh: " + ex.Message); }
    }

    // ───────────────────────── the bar's buttons ─────────────────────────

    /// <summary>
    /// The row of buttons for the bar: New folder, Copy path, Terminal here, Show/Hide hidden, as plain words. Each
    /// acts on the folder of the window <paramref name="currentHwnd"/> gives when it's clicked. When the bar is short
    /// of room the last ones fold into "•••", which hands them to <paramref name="more"/> to show as a menu.
    /// </summary>
    public static ExplorerButtons Buttons(Theme t, Func<IntPtr> currentHwnd, Action<FrameworkElement, List<(string Label, Action Act)>> more)
    {
        var fg = Theme.Brush(Theme.WithAlpha(t.Fg, 0.78));
        var hover = Theme.Brush(t.Fg);
        var row = new ExplorerButtons();

        IntPtr Hwnd()
        {
            try { var h = currentHwnd(); return IsExplorer(h) ? h : IntPtr.Zero; } catch { return IntPtr.Zero; }
        }

        string? Folder(IntPtr h) => h == IntPtr.Zero ? null : CurrentFolder(h);

        DispatcherTimer? copied = null;
        TextBlock? copyText = null;
        void Restore(object? s, EventArgs e) { copied?.Stop(); if (copyText != null) copyText.Text = "Copy path"; }

        row.Add(() => "New folder", "Make a new folder here", fg, hover, _ =>
        {
            var h = Hwnd();
            var f = Folder(h);
            if (f != null) NewFolder(h, f);
        });
        row.Add(() => "Copy path", "Copy the path of the selected items, or of this folder", fg, hover, tb =>
        {
            copyText = tb;
            var h = Hwnd();
            if (h == IntPtr.Zero || !CopyPath(h, Folder(h))) return;
            // A moment of "Copied" so you know it worked; keep the button's width.
            tb.MinWidth = Math.Max(tb.MinWidth, tb.ActualWidth);
            tb.Text = "Copied";
            copied ??= new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(1200) };
            copied.Stop();
            copied.Tick -= Restore;
            copied.Tick += Restore;
            copied.Start();
        });
        row.Add(() => "Terminal here", "Open a terminal in this folder", fg, hover, _ =>
        {
            var f = Folder(Hwnd());
            if (f != null) TerminalHere(f);
        });
        var hidden = row.Add(HiddenLabel, "Show or hide hidden files in File Explorer", fg, hover, tb =>
        {
            ToggleHidden();
            tb.Text = HiddenLabel();
        });
        // The setting can change in Explorer too: catch up whenever the buttons show up again.
        row.IsVisibleChanged += (_, _) => { if (row.IsVisible) hidden.Text = HiddenLabel(); };
        hidden.MouseEnter += (_, _) => hidden.Text = HiddenLabel();

        row.More = Word("•••", "More", fg, hover, 14, tb =>
            more(tb, row.Buttons.Where(x => x.Word.Visibility != Visibility.Visible)
                .Select(x => (x.Label(), (Action)(() => x.Click(x.Word)))).ToList()));
        row.More.Visibility = Visibility.Collapsed;
        row.Children.Add(row.More);
        return row;
    }

    private static string HiddenLabel() => HiddenShown ? "Hide hidden" : "Show hidden";

    /// <summary>A word that does something when clicked: no box around it, it just brightens under the mouse.</summary>
    internal static TextBlock Word(string text, string tip, Brush fg, Brush hover, double gap, Action<TextBlock> click)
    {
        var tb = Ui.Text(text, fg, 12.5);
        tb.TextTrimming = TextTrimming.None;
        tb.TextAlignment = TextAlignment.Center;
        tb.VerticalAlignment = VerticalAlignment.Center;
        // A little padding all round (through an invisible background) so the word is easy to hit.
        tb.Padding = new Thickness(3, 4, 3, 4);
        tb.Background = Brushes.Transparent;
        tb.Margin = new Thickness(gap, 0, 0, 0);
        tb.Cursor = Cursors.Arrow;
        tb.ToolTip = tip;
        Ui.AutomationName(tb, text);
        tb.MouseEnter += (_, _) => tb.Foreground = hover;
        tb.MouseLeave += (_, _) => tb.Foreground = fg;
        tb.MouseLeftButtonDown += (_, e) => e.Handled = true;
        tb.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            try { click(tb); } catch (Exception ex) { Log.Write("explorer actions: " + ex.Message); }
        };
        return tb;
    }

    // ───────────────────────── Windows ─────────────────────────

    private const uint SVSI_SELECT = 0x1, SVSI_EDIT = 0x3, SVSI_DESELECTOTHERS = 0x4, SVSI_ENSUREVISIBLE = 0x8, SVSI_FOCUSED = 0x10;
    private const int SHCNE_ASSOCCHANGED = 0x08000000;
    private const uint SHCNF_IDLIST = 0;
    private const int WM_COMMAND = 0x0111, CmdRefresh = 0x7103;
    private static readonly Guid SID_STopLevelBrowser = new("4C96BE40-915C-11CF-99D3-00AA004AE837");

    private delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool EnumChildWindows(IntPtr parent, EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll")] private static extern bool PostMessage(IntPtr hWnd, int msg, IntPtr wParam, IntPtr lParam);
    [DllImport("shell32.dll")] private static extern void SHChangeNotify(int eventId, uint flags, IntPtr item1, IntPtr item2);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] private static extern int SHParseDisplayName(string name, IntPtr bindCtx, out IntPtr pidl, uint sfgaoIn, out uint sfgaoOut);
    [DllImport("shell32.dll")] private static extern IntPtr ILFindLastID(IntPtr pidl);

    [ComImport, Guid("6D5140C1-7436-11CE-8034-00AA006009FA"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IServiceProvider
    {
        [PreserveSig] int QueryService(ref Guid service, ref Guid riid, [MarshalAs(UnmanagedType.Interface)] out object? obj);
    }

    // Only the methods up to the ones used are spelled out properly; the order is what matters.
    [ComImport, Guid("000214E2-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellBrowser
    {
        [PreserveSig] int GetWindow(out IntPtr hwnd);
        [PreserveSig] int ContextSensitiveHelp(bool enterMode);
        [PreserveSig] int InsertMenusSB(IntPtr hmenuShared, IntPtr menuWidths);
        [PreserveSig] int SetMenuSB(IntPtr hmenuShared, IntPtr holemenuRes, IntPtr hwndActiveObject);
        [PreserveSig] int RemoveMenusSB(IntPtr hmenuShared);
        [PreserveSig] int SetStatusTextSB(IntPtr text);
        [PreserveSig] int EnableModelessSB(bool enable);
        [PreserveSig] int TranslateAcceleratorSB(IntPtr msg, ushort id);
        [PreserveSig] int BrowseObject(IntPtr pidl, uint flags);
        [PreserveSig] int GetViewStateStream(uint mode, out IntPtr stream);
        [PreserveSig] int GetControlWindow(uint id, out IntPtr hwnd);
        [PreserveSig] int SendControlMsg(uint id, uint msg, IntPtr wParam, IntPtr lParam, out IntPtr ret);
        [PreserveSig] int QueryActiveShellView(out IShellView? view);
    }

    [ComImport, Guid("000214E3-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellView
    {
        [PreserveSig] int GetWindow(out IntPtr hwnd);
        [PreserveSig] int ContextSensitiveHelp(bool enterMode);
        [PreserveSig] int TranslateAccelerator(IntPtr msg);
        [PreserveSig] int EnableModeless(bool enable);
        [PreserveSig] int UIActivate(uint state);
        [PreserveSig] int Refresh();
        [PreserveSig] int CreateViewWindow(IntPtr previous, IntPtr folderSettings, IntPtr browser, IntPtr rect, out IntPtr hwnd);
        [PreserveSig] int DestroyViewWindow();
        [PreserveSig] int GetCurrentInfo(IntPtr folderSettings);
        [PreserveSig] int AddPropertySheetPages(uint reserved, IntPtr addPage, IntPtr lParam);
        [PreserveSig] int SaveViewState();
        [PreserveSig] int SelectItem(IntPtr pidlItem, uint flags);
    }
}

/// <summary>File Explorer's buttons in the bar. <see cref="Show"/> says how many fit; the rest wait under "•••".</summary>
internal sealed class ExplorerButtons : StackPanel
{
    public readonly List<(TextBlock Word, Func<string> Label, Action<TextBlock> Click)> Buttons = new();
    public TextBlock More = null!;

    public ExplorerButtons()
    {
        Orientation = Orientation.Horizontal;
        VerticalAlignment = VerticalAlignment.Center;
    }

    public TextBlock Add(Func<string> label, string tip, Brush fg, Brush hover, Action<TextBlock> click)
    {
        var w = ExplorerActions.Word(label(), tip, fg, hover, Buttons.Count == 0 ? 0 : 12, click);
        Buttons.Add((w, label, click));
        Children.Add(w);
        return w;
    }

    /// <summary>Show the first <paramref name="n"/> buttons and put the others under "•••".</summary>
    public void Show(int n)
    {
        for (int i = 0; i < Buttons.Count; i++) Buttons[i].Word.Visibility = i < n ? Visibility.Visible : Visibility.Collapsed;
        More.Visibility = n < Buttons.Count ? Visibility.Visible : Visibility.Collapsed;
        More.Margin = new Thickness(n == 0 ? 0 : 12, 0, 0, 0);
    }
}

