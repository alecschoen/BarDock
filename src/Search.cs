using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// One search box for apps, settings, files and sums. A glass card in the middle of the main screen, a little
/// above centre. Type to filter, Up/Down to choose, Enter to open (or copy the answer), Esc to close.
/// It also closes when you click anywhere else or switch to another window.
/// </summary>
internal sealed class SearchWindow : Window
{
    private static SearchWindow? _open;
    private static DateTime _closedByClickAt;

    public static bool IsOpen => _open != null;

    /// <summary>Open the search box, or close it if it's open.</summary>
    public static void Toggle(Hub hub)
    {
        if (_open != null) { _open.CloseSearch(); return; }
        // The click that just closed it may have been on the button that opens it: leave it closed.
        if ((DateTime.UtcNow - _closedByClickAt).TotalMilliseconds < 400) return;
        try
        {
            _open = new SearchWindow(hub);
            _open.ShowSearch();
        }
        catch (Exception ex)
        {
            Log.Write("search: " + ex.Message);
            _open?.CloseSearch();
            _open = null;
        }
    }

    /// <summary>Open the search with something already typed (the Start launcher hands over its box this way).</summary>
    public static void OpenWith(Hub hub, string text)
    {
        try
        {
            if (_open == null)
            {
                _open = new SearchWindow(hub);
                _open.ShowSearch();
            }
            _open._box.Text = text;
            _open._box.CaretIndex = text.Length;
        }
        catch (Exception ex)
        {
            Log.Write("search: " + ex.Message);
            _open?.CloseSearch();
            _open = null;
        }
    }

    private const double CardWidth = 560;
    private const double Margin_ = 28;   // room around the card for its shadow
    private const double Radius = 16;
    private const int MaxRows = 8;

    private readonly Theme _t;
    private readonly bool _blur;
    private readonly Brush _fg, _sub, _white, _whiteSub, _accent, _tile, _hintOn;
    private readonly Border _card = new();
    private readonly Border _shadow = new();
    private readonly Grid _root = new();
    private readonly TextBox _box;
    private readonly TextBlock _placeholder;
    private readonly Border _divider;
    private readonly StackPanel _results = new();
    private readonly DispatcherTimer _debounce = new() { Interval = TimeSpan.FromMilliseconds(150) };
    private readonly FileSearch _files;

    private IntPtr _hwnd;
    private Backdrop? _backdrop;
    private IDisposable? _hook;
    private bool _closing, _cleaned;
    private double _scale = 1;
    private RECT _cardPx;

    private string _query = "";
    private int _gen;
    private int _fileGenDone = -1;
    private List<SearchItem> _fileItems = new();

    private sealed class Entry
    {
        public Border Box = null!;
        public SearchItem? Item;
        public bool IsCalc;
        public Action Invoke = null!;
        public Action? InvokeAsAdmin;          // only for what can run as administrator
        public Action<bool> Paint = null!;
    }

    private readonly List<Entry> _entries = new();
    private int _sel = -1;
    private Point _lastMouse = new(double.NaN, double.NaN);

    /// <summary>Icons already looked up, by path (files share one per type, see FileSearch).</summary>
    private static readonly Dictionary<string, ImageSource?> IconMemo = new(StringComparer.OrdinalIgnoreCase);

    private SearchWindow(Hub hub)
    {
        _t = hub.Theme;
        _blur = hub.Settings.Blur;
        bool dark = _t.Fg.R > 128;
        _fg = Theme.Brush(_t.Fg);
        _sub = Theme.Brush(_t.Sub);
        _white = Brushes.White;
        _whiteSub = Theme.Brush(Color.FromArgb(200, 255, 255, 255));
        _accent = Theme.Brush(_t.Accent);
        _tile = Theme.Brush(Theme.WithAlpha(_t.Fg, dark ? 0.10 : 0.07));
        _hintOn = Theme.Brush(Color.FromArgb(56, 255, 255, 255));

        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        FontFamily = Ui.Font;
        FontSize = 13;
        UseLayoutRounding = true;
        Title = "BarDock search";
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);

        // Same glass as the menus.
        var bg = _t.CardBg;
        _card.Width = CardWidth;
        _card.CornerRadius = new CornerRadius(Radius);
        _card.Background = Theme.Brush(bg);
        _card.BorderBrush = Theme.Brush(_t.Edge);
        _card.BorderThickness = new Thickness(1);
        _card.Margin = new Thickness(Margin_);

        // The search line: a magnifier and the text box, with a grey hint while it's empty.
        _box = new TextBox
        {
            Background = Brushes.Transparent, BorderThickness = new Thickness(0), BorderBrush = Brushes.Transparent,
            Foreground = _fg, CaretBrush = _fg, SelectionBrush = _accent, FontSize = 20, FontFamily = Ui.Font,
            VerticalAlignment = VerticalAlignment.Center, VerticalContentAlignment = VerticalAlignment.Center,
            Padding = new Thickness(0), FocusVisualStyle = null, AcceptsReturn = false, AcceptsTab = false,
        };
        Ui.AutomationName(_box, "Search");
        _placeholder = Ui.Text("Search apps, files and settings", _sub, 20);
        _placeholder.IsHitTestVisible = false;
        _placeholder.Margin = new Thickness(3, 0, 0, 0);
        var field = new Grid { Margin = new Thickness(12, 0, 18, 0) };
        field.Children.Add(_placeholder);
        field.Children.Add(_box);
        var top = new Grid { Height = 56 };
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var glass = Icons.Line(Icons.Search, 22, _sub, 1.8);
        glass.Margin = new Thickness(18, 0, 0, 0);
        glass.VerticalAlignment = VerticalAlignment.Center;
        top.Children.Add(glass);
        Grid.SetColumn(field, 1);
        top.Children.Add(field);

        _divider = new Border { Height = 1, Background = Theme.Brush(_t.Line), Visibility = Visibility.Collapsed };
        _results.Margin = new Thickness(6);
        _results.Visibility = Visibility.Collapsed;

        var stack = new StackPanel();
        stack.Children.Add(top);
        stack.Children.Add(_divider);
        stack.Children.Add(_results);
        _card.Child = stack;

        // The shadow is its own shape behind the card, so the text stays crisp.
        _shadow.CornerRadius = new CornerRadius(Radius);
        _shadow.Background = Brushes.Black;
        _shadow.Opacity = 0.45;
        _shadow.Effect = new DropShadowEffect { BlurRadius = 40, ShadowDepth = 12, Direction = 270, Opacity = 1, Color = Colors.Black };
        _shadow.Margin = new Thickness(Margin_ + 6, Margin_ + 6, Margin_ + 6, Margin_ + 2);

        _root.Children.Add(_shadow);
        _root.Children.Add(_card);
        _root.Opacity = 0;
        Content = _root;

        _files = new FileSearch(OnFiles);
        _debounce.Tick += (_, _) =>
        {
            _debounce.Stop();
            if (!_closing && _query.Length >= 2) _files.Query(_query, _gen);
        };
        _box.TextChanged += (_, _) => OnQueryChanged();
        PreviewKeyDown += OnKey;
        PreviewKeyDown += OnModifiers;
        PreviewKeyUp += OnModifiers;
        Deactivated += (_, _) =>
        {
            if (_closing) return;
            _closedByClickAt = DateTime.UtcNow;
            CloseSearch();
        };
        SourceInitialized += (_, _) =>
        {
            _hwnd = new WindowInteropHelper(this).Handle;
            MakeToolWindow(_hwnd, noActivate: false);
            int pref = 1; // no Windows rounding: the card draws its own corners
            DwmSetWindowAttribute(_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref pref, sizeof(int));
        };
    }

    // ───────────────────────── showing and closing ─────────────────────────

    private void ShowSearch()
    {
        Layout();
        var slide = new TranslateTransform(0, -8);
        _root.RenderTransform = slide;
        ShowActivated = true;
        Show();
        Layout(); // again now the window exists: its exact pixel size and the blur
        _lastMouse = Mouse.GetPosition(this);
        TakeFocus();

        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        var level = Motion.Current;
        _root.BeginAnimation(OpacityProperty, new DoubleAnimation(level == Motion.Level.Off ? 1 : 0, 1, TimeSpan.FromMilliseconds(level == Motion.Level.Off ? 0 : 120)) { EasingFunction = ease });
        slide.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(0, TimeSpan.FromMilliseconds(level == Motion.Level.Full ? 160 : 0)) { EasingFunction = ease });

        _hook = MouseHook.Listen(pt =>
        {
            if (_closing) return;
            bool inside = pt.X >= _cardPx.Left && pt.X < _cardPx.Right && pt.Y >= _cardPx.Top && pt.Y < _cardPx.Bottom;
            if (inside) return;
            _closedByClickAt = DateTime.UtcNow;
            CloseSearch();
        });

        // The app list is read in the background the first time (and every 10 minutes); show it when ready.
        var apps = AppIndex.Refresh();
        if (!apps.IsCompleted)
            apps.ContinueWith(_ => Dispatcher.BeginInvoke(new Action(() => { if (!_closing && _query.Length > 0) Render(keepSelection: true); })));
    }

    /// <summary>
    /// The bar and dock never take the keyboard, so Windows may not hand it over on its own: ask, and if it
    /// refuses, borrow the active window's input for a moment (Native.Activate).
    /// </summary>
    private void TakeFocus()
    {
        Activate();
        if (!SetForegroundWindow(_hwnd) || GetForegroundWindow() != _hwnd) Native.Activate(_hwnd);
        _box.Focus();
        Keyboard.Focus(_box);
    }

    private void CloseSearch()
    {
        if (_closing) return;
        _closing = true;
        Cleanup();
        try { Close(); } catch (InvalidOperationException) { Dispatcher.BeginInvoke(new Action(Close)); }
    }

    protected override void OnClosed(EventArgs e)
    {
        _closing = true;
        Cleanup();
        base.OnClosed(e);
    }

    /// <summary>Stop everything: the typing pause timer, file searches, the click watcher and the blur.</summary>
    private void Cleanup()
    {
        if (_cleaned) return;
        _cleaned = true;
        _gen++;
        _debounce.Stop();
        _files.Stop();
        _hook?.Dispose();
        _hook = null;
        _backdrop?.Close();
        _backdrop = null;
        if (_open == this) _open = null;
    }

    // ───────────────────────── searching ─────────────────────────

    private void OnQueryChanged()
    {
        if (_closing) return;
        _query = _box.Text.Trim();
        _gen++;
        _placeholder.Visibility = _box.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        _debounce.Stop();

        // Files found for the last few letters that still fit stay put until the new search answers, so the list doesn't flicker.
        bool files = _query.Length >= 2 && !Calc.TryEvaluate(_query, out _);
        _fileItems = files
            ? _fileItems.Where(f => f.Name.Contains(_query, StringComparison.OrdinalIgnoreCase)).ToList()
            : new List<SearchItem>();
        if (files) _debounce.Start();
        Render(keepSelection: false);
    }

    /// <summary>Files from the index (on its own thread): show them if nothing was typed since.</summary>
    private void OnFiles(int gen, List<SearchItem> items)
    {
        Dispatcher.BeginInvoke(new Action(() =>
        {
            if (_closing || gen != _gen) return;
            _fileItems = items;
            _fileGenDone = gen;
            Render(keepSelection: true);
        }));
    }

    private void Render(bool keepSelection)
    {
        if (_closing) return;
        var keep = keepSelection && _sel >= 0 && _sel < _entries.Count ? _entries[_sel] : null;
        _results.Children.Clear();
        _entries.Clear();
        _sel = -1;
        string q = _query;

        if (q.Length > 0)
        {
            int left = MaxRows;
            bool isSum = Calc.TryEvaluate(q, out double answer);
            if (isSum)
            {
                AddSum(answer);
                left -= 2;
            }

            var apps = SearchMatch.Rank(AppIndex.Items, q);
            var sets = SearchMatch.Rank(SettingsIndex.Items, q);
            // A tool that's also in the Start menu (Task Manager) shows once, as the tool.
            apps.RemoveAll(a => sets.Any(s => s.item.Name.Equals(a.item.Name, StringComparison.OrdinalIgnoreCase)));
            var files = _fileItems.ToList();

            SearchItem? top = null;
            if (!isSum)
            {
                if (apps.Count > 0 && (sets.Count == 0 || apps[0].score >= sets[0].score)) { top = apps[0].item; apps.RemoveAt(0); }
                else if (sets.Count > 0) { top = sets[0].item; sets.RemoveAt(0); }
                else if (files.Count > 0) { top = files[0]; files.RemoveAt(0); }
            }
            if (top != null) { Caption("Top hit"); AddRow(top); left--; }

            // Share the remaining rows out evenly, one at a time, so every kind gets a look in.
            var groups = new List<SearchItem>[] { apps.Select(a => a.item).ToList(), sets.Select(s => s.item).ToList(), files };
            var take = new int[3];
            while (left > 0)
            {
                bool any = false;
                for (int g = 0; g < 3 && left > 0; g++)
                    if (take[g] < groups[g].Count) { take[g]++; left--; any = true; }
                if (!any) break;
            }
            string[] names = { "Apps", "Settings", "Files" };
            for (int g = 0; g < 3; g++)
            {
                if (take[g] == 0) continue;
                Caption(names[g]);
                foreach (var it in groups[g].Take(take[g])) AddRow(it);
            }

            if (_entries.Count == 0 && (q.Length < 2 || _fileGenDone == _gen))
            {
                var none = Ui.Text("No results for “" + q + "”", _sub, 13);
                none.Margin = new Thickness(12, 10, 12, 10);
                _results.Children.Add(none);
            }
        }

        bool show = _results.Children.Count > 0;
        _results.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        _divider.Visibility = show ? Visibility.Visible : Visibility.Collapsed;

        int sel = 0;
        if (keep != null)
        {
            int i = _entries.FindIndex(e => keep.IsCalc ? e.IsCalc : e.Item != null && e.Item == keep.Item);
            if (i >= 0) sel = i;
        }
        Select(_entries.Count > 0 ? sel : -1);
        Relayout();
    }

    private void Caption(string text)
    {
        var tb = Ui.Text(text.ToUpperInvariant(), _sub, 10.5, FontWeights.SemiBold);
        tb.Margin = new Thickness(10, _results.Children.Count == 0 ? 4 : 10, 10, 4);
        _results.Children.Add(tb);
    }

    /// <summary>The answer to a sum: big, with a note that Enter copies it.</summary>
    private void AddSum(double answer)
    {
        var big = Ui.Text("= " + Calc.Format(answer), _fg, 30, FontWeights.SemiBold);
        big.FontFamily = Ui.FontDisplay;
        var note = Ui.Text("Enter copies the answer", _sub, 12);
        note.Margin = new Thickness(0, 2, 0, 0);
        var col = new StackPanel();
        col.Children.Add(big);
        col.Children.Add(note);
        var box = new Border
        {
            CornerRadius = new CornerRadius(10), Padding = new Thickness(14, 8, 14, 10), Margin = new Thickness(0, 0, 0, 2),
            Background = _tile, BorderThickness = new Thickness(1.5), BorderBrush = Brushes.Transparent, Child = col,
        };
        Ui.AutomationName(box, "= " + Calc.Format(answer));
        var e = new Entry
        {
            Box = box, IsCalc = true,
            Paint = on => box.BorderBrush = on ? _accent : Brushes.Transparent,
            Invoke = () =>
            {
                try { Clipboard.SetText(Calc.Plain(answer)); }
                catch (Exception ex) { Log.Write("search copy: " + ex.Message); }
                CloseSearch();
            },
        };
        Hook(e);
        _results.Children.Add(box);
    }

    private void AddRow(SearchItem item)
    {
        var box = new Border
        {
            Height = 40, CornerRadius = new CornerRadius(8), Padding = new Thickness(8, 0, 10, 0),
            Background = Brushes.Transparent,
        };
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(28) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var icon = new Border { Width = 28, Height = 28, CornerRadius = new CornerRadius(6), VerticalAlignment = VerticalAlignment.Center };
        SetIcon(icon, item);
        grid.Children.Add(icon);

        var name = Ui.Text(item.Name, _fg, 14);
        name.Margin = new Thickness(12, 0, 0, 0);
        Grid.SetColumn(name, 1);
        grid.Children.Add(name);

        var detail = Ui.Text(item.Detail, _sub, 12);
        detail.Margin = new Thickness(12, 0, 0, 0);
        detail.MaxWidth = 230;
        Grid.SetColumn(detail, 2);
        grid.Children.Add(detail);

        var hintText = Ui.Text("Enter", _white, 11);
        var hint = new Border
        {
            CornerRadius = new CornerRadius(4), Padding = new Thickness(6, 1, 6, 2), Margin = new Thickness(10, 0, 0, 0),
            Background = _hintOn, Child = hintText, VerticalAlignment = VerticalAlignment.Center, Visibility = Visibility.Collapsed,
        };
        Grid.SetColumn(hint, 3);
        grid.Children.Add(hint);

        box.Child = grid;
        Ui.AutomationName(box, item.Name);
        var e = new Entry
        {
            Box = box, Item = item,
            Paint = on =>
            {
                box.Background = on ? _accent : Brushes.Transparent;
                name.Foreground = on ? _white : _fg;
                detail.Foreground = on ? _whiteSub : _sub;
                hint.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
                hintText.Text = on && item.CanRunAsAdmin && AdminKeys() ? "As administrator" : "Enter";
            },
            Invoke = () =>
            {
                CloseSearch();
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    try { item.Open(); } catch (Exception ex) { Log.Write("search open: " + ex.Message); }
                }));
            },
            InvokeAsAdmin = !item.CanRunAsAdmin ? null : () =>
            {
                CloseSearch();
                Dispatcher.BeginInvoke(new Action(() =>
                {
                    try { item.OpenAsAdmin(); } catch (Exception ex) { Log.Write("search open as admin: " + ex.Message); }
                }));
            },
        };
        Hook(e);
        _results.Children.Add(box);
    }

    /// <summary>Mouse: moving over a row chooses it, clicking opens it. Rows appearing under a still mouse don't steal the choice.</summary>
    private void Hook(Entry e)
    {
        int index = _entries.Count;
        _entries.Add(e);
        e.Box.MouseMove += (_, ev) =>
        {
            var p = ev.GetPosition(this);
            if (p == _lastMouse) return;
            _lastMouse = p;
            Select(index);
        };
        e.Box.MouseLeftButtonDown += (_, ev) => ev.Handled = true;
        e.Box.MouseLeftButtonUp += (_, ev) =>
        {
            ev.Handled = true;
            if (_closing) return;
            Select(index);
            if (AdminKeys() && e.InvokeAsAdmin != null) e.InvokeAsAdmin(); else e.Invoke();
        };
    }

    /// <summary>Ctrl+Shift held: Enter or a click runs the chosen app as administrator, as in Windows' search.</summary>
    private static bool AdminKeys() => (Keyboard.Modifiers & (ModifierKeys.Control | ModifierKeys.Shift)) == (ModifierKeys.Control | ModifierKeys.Shift);

    /// <summary>The chosen row's hint follows Ctrl and Shift as they're pressed and let go.</summary>
    private void OnModifiers(object sender, KeyEventArgs e)
    {
        var k = e.Key == Key.System ? e.SystemKey : e.Key;
        if (k is Key.LeftCtrl or Key.RightCtrl or Key.LeftShift or Key.RightShift && _sel >= 0 && _sel < _entries.Count)
            _entries[_sel].Paint(true);
    }

    private void Select(int index)
    {
        if (_sel >= 0 && _sel < _entries.Count) _entries[_sel].Paint(false);
        _sel = index;
        if (_sel >= 0 && _sel < _entries.Count) _entries[_sel].Paint(true);
    }

    /// <summary>
    /// The row's icon. Already-known icons show straight away; new ones load just after the list is drawn,
    /// so typing never waits on the disk.
    /// </summary>
    private void SetIcon(Border holder, SearchItem item)
    {
        string key = item.IconKey, path = key;
        int bar = key.IndexOf('|');
        if (bar >= 0) { path = key[(bar + 1)..]; key = key[..bar]; }
        if (IconMemo.TryGetValue(key, out var known)) { ApplyIcon(holder, known, item.Kind); return; }
        holder.Background = _tile;
        LoadIcon(holder, item.Kind, key, path);
    }

    /// <summary>A new icon, from the icon thread: the search box never stops while Windows looks for one.</summary>
    private async void LoadIcon(Border holder, SearchKind kind, string key, string path)
    {
        var img = await IconCache.GetAsync(path, 64);
        IconMemo[key] = img;
        if (!_closing) ApplyIcon(holder, img, kind);
    }

    private void ApplyIcon(Border holder, ImageSource? img, SearchKind kind)
    {
        if (img != null)
        {
            holder.Child = null;
            holder.Background = IconCache.Brush(img);
            return;
        }
        holder.Background = _tile;
        string glyph = kind switch { SearchKind.Setting => MenuIcons.Gear, SearchKind.File => Icons.Folder, _ => Icons.Grid };
        var g = Icons.Line(glyph, 16, _sub, 1.6);
        g.HorizontalAlignment = HorizontalAlignment.Center;
        g.VerticalAlignment = VerticalAlignment.Center;
        holder.Child = g;
    }

    // ───────────────────────── keyboard ─────────────────────────

    private void OnKey(object sender, KeyEventArgs e)
    {
        switch (e.Key)
        {
            case Key.Escape:
                CloseSearch();
                e.Handled = true;
                break;
            case Key.Down:
                if (_entries.Count > 0) Select(Math.Min(_entries.Count - 1, _sel + 1));
                e.Handled = true;
                break;
            case Key.Up:
                if (_entries.Count > 0) Select(Math.Max(0, _sel - 1));
                e.Handled = true;
                break;
            case Key.Enter:
                if (_sel >= 0 && _sel < _entries.Count)
                {
                    var en = _entries[_sel];
                    if (AdminKeys() && en.InvokeAsAdmin != null) en.InvokeAsAdmin(); else en.Invoke();
                }
                e.Handled = true;
                break;
            case Key.Tab:
                e.Handled = true; // the box is the only thing to type in
                break;
        }
    }

    // ───────────────────────── size and place ─────────────────────────

    [DllImport("shcore.dll")]
    private static extern int GetDpiForMonitor(IntPtr hmonitor, int dpiType, out uint dpiX, out uint dpiY);

    private void Relayout()
    {
        if (_closing || _hwnd == IntPtr.Zero) return;
        // Changed content only marks itself dirty; a layout pass carries that up to the card first.
        UpdateLayout();
        Layout();
    }

    /// <summary>Centred across the main screen, its top about a fifth of the way down; it grows downwards.</summary>
    private void Layout()
    {
        IntPtr mon = MonitorFromPoint(new POINT { X = 0, Y = 0 }, MONITOR_DEFAULTTOPRIMARY);
        var mi = new MONITORINFO { cbSize = Marshal.SizeOf<MONITORINFO>() };
        GetMonitorInfo(mon, ref mi);
        var r = mi.rcMonitor;
        _scale = 1;
        try { if (GetDpiForMonitor(mon, 0, out uint dx, out _) == 0 && dx > 0) _scale = dx / 96.0; } catch { }
        double scale = _scale;

        // The card's own margin (room for the shadow) is part of what Measure reports: take it off.
        _card.Measure(new Size(CardWidth + 2 * Margin_, double.PositiveInfinity));
        double cw = CardWidth, ch = Math.Ceiling(_card.DesiredSize.Height - 2 * Margin_);
        double W = cw + 2 * Margin_, H = ch + 2 * Margin_;
        int wpx = (int)Math.Ceiling(W * scale), hpx = (int)Math.Ceiling(H * scale), m = (int)Math.Round(Margin_ * scale);
        int cwpx = (int)Math.Round(cw * scale), chpx = (int)Math.Round(ch * scale);

        int cardX = r.Left + (r.Width - cwpx) / 2;
        int cardY = r.Top + (int)Math.Round(r.Height * 0.22);
        int x = cardX - m, y = cardY - m;
        _cardPx = new RECT(cardX, cardY, cardX + cwpx, cardY + chpx);

        // Only the soft shadow may show, never the black shape itself (it would darken the glass):
        // cut the card's outline out of the shadow. Shadow coordinates start 6 px inside the card's corner.
        var hole = new RectangleGeometry(new Rect(-6, -6, cw, ch), Radius, Radius);
        var all = new RectangleGeometry(new Rect(-Margin_ * 2, -Margin_ * 2, W + Margin_ * 2, H + Margin_ * 2));
        _shadow.Clip = new CombinedGeometry(GeometryCombineMode.Exclude, all, hole);

        Left = x / scale; Top = y / scale; Width = W; Height = H;
        if (_hwnd == IntPtr.Zero || !IsVisible) return;
        SetWindowPos(_hwnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        if (_blur)
        {
            _backdrop ??= new Backdrop();
            int rad = (int)Math.Round(Radius * scale);
            _backdrop.Update(new RECT(x, y, x + wpx, y + hpx), _hwnd, new[] { new BlurShape(m, m, cwpx, chpx, rad, rad) });
        }
    }
}
