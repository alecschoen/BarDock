using System;
using System.Collections.Generic;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// A stack's Grid and List views (the other two of Fan, Grid and List), drawn in the menus' glass card.
/// Grid: a panel of big icons with the whole folder; click a folder to go into it, the arrow brings you back.
/// List: a menu with small icons, names and dates; point at a folder and its contents open beside it.
/// Click a file to open it, drag it out to put it somewhere else, right-click it for its menu.
/// </summary>
internal sealed class StackView
{
    private const int MaxItems = 400;
    private const double TileW = 86, TileH = 96, GridCols = 5, RowH = 28, ListW = 300;
    private static double GridW => GridCols * TileW + 24;
    private static readonly string Chevron = "M9 5l7 7l-7 7", Back = "M15 5l-7 7l7 7";

    private readonly Theme _t;
    private readonly bool _blur, _grid;
    private readonly string _sort;
    private readonly Brush _fg, _dim, _hover, _openRow, _line;
    private readonly GlassMenu _menu;
    private readonly StackView? _owner;
    private readonly StackPanel _content = new();
    private readonly Stack<string> _back = new();
    private string _folder;
    private double _maxBody;
    private double _scale = 1;
    private bool _closed;

    // List: the folder open beside this one
    private StackView? _sub;
    private string? _subPath;
    private Border? _subRow;
    private readonly DispatcherTimer _hoverTimer = new() { Interval = TimeSpan.FromMilliseconds(140) };
    private (Border row, FileSystemInfo item)? _pending;

    // A file the mouse went down on (it may turn into a drag)
    private Border? _press;
    private Point _pressPt;

    public GlassMenu Menu => _menu;
    private StackView Root => _owner?.Root ?? this;

    public StackView(Theme t, bool blur, string folder, string sort, bool grid, StackView? owner = null)
    {
        _t = t; _blur = blur; _folder = folder; _sort = sort; _grid = grid; _owner = owner;
        _fg = Theme.Brush(t.Fg);
        _dim = Theme.Brush(t.Sub);
        _hover = Theme.Brush(Theme.WithAlpha(t.Fg, 0.10));
        _openRow = Theme.Brush(Theme.WithAlpha(t.Accent, 0.45));
        _line = Theme.Brush(t.Line);
        // Folders opened beside a list don't take the keyboard, so the list under them stays put.
        _menu = new GlassMenu(t, blur, grid ? GridW : ListW) { Quiet = owner != null, HostsMenus = true };
        _menu.AddContent(_content);
        _menu.Closed += (_, _) => { _closed = true; _hoverTimer.Stop(); };
        _hoverTimer.Tick += (_, _) => { _hoverTimer.Stop(); HoverSettled(); };
    }

    /// <summary>Open above a dock icon: centred on <paramref name="anchorX"/>, bottom at <paramref name="edgeY"/> (screen pixels).</summary>
    public void OpenAbove(int anchorX, int edgeY, double scale)
    {
        _scale = scale;
        var mon = Monitor(anchorX, edgeY);
        // Room between the top bar and the dock, less the header and footer.
        double room = (edgeY - mon.Top) / scale - 44 - 96;
        _maxBody = Math.Max(TileH, Math.Min(_grid ? TileH * 3.5 : RowH * 14.5, room));
        Build();
        _menu.Open(anchorX, edgeY, above: true, scale);
    }

    private void OpenBeside(StackView parent, Border row)
    {
        _scale = parent._scale;
        var card = parent._menu.CardPx;
        var top = row.PointToScreen(new Point(0, 0));
        int y = (int)Math.Round(top.Y) - P(6);
        var mon = Monitor(card.Right, y);
        double room = (mon.Bottom - y) / _scale - 70;
        _maxBody = Math.Max(RowH * 6, Math.Min(RowH * 14.5, room));
        Build();
        int gap = P(3), w = P(ListW);
        if (card.Right + gap + w <= mon.Right - P(8)) _menu.Open(card.Right + gap + P(24), y, above: false, _scale, parent: parent._menu);
        else _menu.Open(card.Left - gap, y, above: false, _scale, alignRight: true, parent: parent._menu);
    }

    private int P(double v) => (int)Math.Round(v * _scale);

    private static RECT Monitor(int x, int y)
    {
        var mi = new MONITORINFO { cbSize = System.Runtime.InteropServices.Marshal.SizeOf<MONITORINFO>() };
        GetMonitorInfo(MonitorFromPoint(new POINT { X = x, Y = y }, MONITOR_DEFAULTTONEAREST), ref mi);
        return mi.rcMonitor;
    }

    private void CloseAll() => Root._menu.CloseMenu();

    // ───────────────────────── building ─────────────────────────

    private void Build()
    {
        _content.Children.Clear();
        _press = null;
        var sw = System.Diagnostics.Stopwatch.StartNew();
        var items = Launcher.FolderItems(_folder, _sort, MaxItems, out int total);
        if (sw.ElapsedMilliseconds > 300) Log.Write($"stack: reading the folder took {sw.ElapsedMilliseconds} ms");

        // Header: (back) name … count
        var head = new DockPanel { Height = 30, Margin = new Thickness(6, 1, 8, 3), LastChildFill = true };
        if (_grid && _back.Count > 0)
        {
            var back = Ui.Button(Icons.Line(Back, 14, _fg, 2), _t, GoBack, "Back", 26);
            back.Width = 26;
            back.CornerRadius = new CornerRadius(7);
            back.Margin = new Thickness(0, 0, 8, 0);
            DockPanel.SetDock(back, System.Windows.Controls.Dock.Left);
            head.Children.Add(back);
        }
        var count = Ui.Text(total == 1 ? "1 item" : total + " items", _dim, 11.5);
        count.VerticalAlignment = VerticalAlignment.Center;
        DockPanel.SetDock(count, System.Windows.Controls.Dock.Right);
        head.Children.Add(count);
        var title = Ui.Text(Launcher.FolderName(_folder), _fg, 13, FontWeights.SemiBold);
        title.VerticalAlignment = VerticalAlignment.Center;
        title.TextTrimming = TextTrimming.CharacterEllipsis;
        title.Margin = new Thickness(_grid && _back.Count > 0 ? 0 : 4, 0, 10, 0);
        head.Children.Add(title);
        _content.Children.Add(head);
        _content.Children.Add(Line());

        Panel body = _grid ? new WrapPanel { ItemWidth = TileW, Margin = new Thickness(6, 6, 6, 4) } : new StackPanel { Margin = new Thickness(0, 4, 0, 4) };
        foreach (var f in items) body.Children.Add(_grid ? Tile(f) : Row(f));
        if (items.Count == 0)
        {
            var empty = Ui.Text("This folder is empty", _dim, 12);
            empty.Margin = new Thickness(10, 14, 10, 14);
            body.Children.Add(empty);
        }
        _content.Children.Add(Scroller(body, _maxBody));

        // Footer: open the folder in Explorer
        _content.Children.Add(Line());
        var foot = new DockPanel { Height = 30, Margin = new Thickness(4, 2, 8, 0) };
        if (total > items.Count)
        {
            var more = Ui.Text("First " + items.Count + " shown", _dim, 11.5);
            more.VerticalAlignment = VerticalAlignment.Center;
            DockPanel.SetDock(more, System.Windows.Controls.Dock.Right);
            foot.Children.Add(more);
        }
        var open = Ui.Button(Ui.Row(6, Icons.Line(MenuIcons.Folder, 13, _fg, 1.7), Ui.Text("Open in File Explorer", _fg, 12)), _t,
            () => { Launcher.Launch(_folder); CloseAll(); }, null, 26);
        open.Padding = new Thickness(8, 0, 10, 0);
        open.CornerRadius = new CornerRadius(7);
        open.HorizontalAlignment = HorizontalAlignment.Left;
        foot.Children.Add(open);
        _content.Children.Add(foot);
    }

    private Border Line() => new() { Height = 1, Background = _line, Margin = new Thickness(4, 0, 4, 0) };

    /// <summary>A scroll area with a thin bar of its own (the standard one looks out of place on the glass).</summary>
    private FrameworkElement Scroller(FrameworkElement content, double maxH)
    {
        var sv = new ScrollViewer
        {
            Content = content, MaxHeight = maxH, Focusable = false,
            VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
        };
        var thumb = new Border
        {
            Width = 4, CornerRadius = new CornerRadius(2), HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top,
            Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.35)), IsHitTestVisible = false, Visibility = Visibility.Collapsed,
        };
        sv.ScrollChanged += (_, _) =>
        {
            double vp = sv.ViewportHeight, ext = sv.ExtentHeight;
            bool scrolls = ext > vp + 1;
            // While it scrolls, keep the rows (and their folder chevrons) clear of the bar.
            var room = new Thickness(0, 0, scrolls ? 9 : 0, 0);
            if (content.Margin != room) content.Margin = room;
            if (!scrolls) { thumb.Visibility = Visibility.Collapsed; return; }
            thumb.Visibility = Visibility.Visible;
            double h = Math.Max(24, vp * vp / ext);
            thumb.Height = h;
            thumb.Margin = new Thickness(0, 2 + sv.VerticalOffset / (ext - vp) * (vp - h - 4), 1, 0);
        };
        var g = new Grid();
        g.Children.Add(sv);
        g.Children.Add(thumb);
        return g;
    }

    private Border Tile(FileSystemInfo f)
    {
        var icon = new Border { Width = 48, Height = 48, HorizontalAlignment = HorizontalAlignment.Center };
        LoadIcon(icon, f.FullName, 96);
        var name = new TextBlock
        {
            Text = f.Name, Foreground = _fg, FontSize = 11.5, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis,
            TextAlignment = TextAlignment.Center, LineHeight = 14, LineStackingStrategy = LineStackingStrategy.BlockLineHeight,
            MaxHeight = 28, Margin = new Thickness(0, 6, 0, 0),
        };
        var sp = new StackPanel();
        sp.Children.Add(icon);
        sp.Children.Add(name);
        var b = new Border
        {
            Height = TileH - 4, Margin = new Thickness(2), Padding = new Thickness(4, 8, 4, 4), CornerRadius = new CornerRadius(8),
            Background = Brushes.Transparent, Child = sp, Cursor = Cursors.Arrow,
        };
        Wire(b, f);
        return b;
    }

    private Border Row(FileSystemInfo f)
    {
        bool dir = f is DirectoryInfo;
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(16) });
        var icon = new Border { Width = 18, Height = 18, Margin = new Thickness(0, 0, 9, 0) };
        LoadIcon(icon, f.FullName, 32);
        var name = Ui.Text(f.Name, _fg, 13);
        name.TextTrimming = TextTrimming.CharacterEllipsis;
        name.VerticalAlignment = VerticalAlignment.Center;
        var date = Ui.Text(When(f.LastWriteTime), _dim, 11.5);
        date.VerticalAlignment = VerticalAlignment.Center;
        date.Margin = new Thickness(10, 0, 0, 0);
        Grid.SetColumn(name, 1); Grid.SetColumn(date, 2);
        g.Children.Add(icon); g.Children.Add(name); g.Children.Add(date);
        if (dir)
        {
            var chev = Icons.Line(Chevron, 11, _dim, 2.2);
            chev.HorizontalAlignment = HorizontalAlignment.Right;
            chev.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(chev, 3);
            g.Children.Add(chev);
        }
        var b = new Border
        {
            Height = RowH, Padding = new Thickness(8, 0, 6, 0), Margin = new Thickness(0, 0, 0, 0), CornerRadius = new CornerRadius(6),
            Background = Brushes.Transparent, Child = g, Cursor = Cursors.Arrow,
        };
        Wire(b, f);
        return b;
    }

    private static string When(DateTime t)
    {
        var d = t.Date;
        if (d == DateTime.Today) return t.ToString("HH:mm");
        if (d == DateTime.Today.AddDays(-1)) return "Yesterday";
        return d.Year == DateTime.Today.Year ? t.ToString("d MMM") : t.ToString("d MMM yyyy");
    }

    /// <summary>
    /// Icons come in after the panel is up, from the icon thread, so a big folder opens straight away and the
    /// panel never stops while Windows looks for an icon.
    /// </summary>
    private async void LoadIcon(Border b, string path, int px)
    {
        if (IconCache.TryCached(path, px, out var img)) { if (img != null) b.Background = IconCache.Brush(img); return; }
        img = await IconCache.GetAsync(path, px);
        if (!_closed && img != null) b.Background = IconCache.Brush(img);
    }

    // ───────────────────────── using it ─────────────────────────

    private void Wire(Border b, FileSystemInfo f)
    {
        Ui.AutomationName(b, f.Name);
        b.MouseEnter += (_, _) =>
        {
            if (b != _subRow) b.Background = _hover;
            if (!_grid) { _pending = (b, f); _hoverTimer.Stop(); _hoverTimer.Start(); }
        };
        b.MouseLeave += (_, _) => { if (b != _subRow) b.Background = Brushes.Transparent; };
        b.MouseLeftButtonDown += (_, e) => { e.Handled = true; _press = b; _pressPt = e.GetPosition(b); };
        b.MouseMove += (_, e) =>
        {
            if (_press != b || e.LeftButton != MouseButtonState.Pressed) return;
            var d = e.GetPosition(b) - _pressPt;
            if (Math.Abs(d.X) < 5 && Math.Abs(d.Y) < 5) return;
            _press = null;
            b.Opacity = 0.5;
            bool dropped = FileDrag.Drag(b, new WindowInteropHelper(_menu).Handle, f.FullName);
            b.Opacity = 1;
            if (dropped) CloseAll();
        };
        b.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            if (_press != b) return;
            _press = null;
            Pick(f);
        };
        b.MouseRightButtonDown += (_, e) => e.Handled = true;
        b.MouseRightButtonUp += (_, e) => { e.Handled = true; FileMenu(b, f); };
    }

    private void Pick(FileSystemInfo f)
    {
        if (f is DirectoryInfo && _grid)
        {
            _back.Push(_folder);
            _folder = f.FullName;
            Build();
            _menu.Relayout();
            return;
        }
        Launcher.Launch(f.FullName);
        CloseAll();
    }

    private void GoBack()
    {
        if (_back.Count == 0) return;
        _folder = _back.Pop();
        Build();
        _menu.Relayout();
    }

    /// <summary>List: the mouse rested on a row. A folder opens beside the list; anything else closes what's open.</summary>
    private void HoverSettled()
    {
        if (_closed || _pending == null) return;
        var (row, item) = _pending.Value;
        if (!row.IsMouseOver) return;
        if (item is DirectoryInfo)
        {
            if (_subPath == item.FullName && _sub != null) return;
            OpenSub(row, item.FullName);
        }
        else CloseSub();
    }

    private void OpenSub(Border row, string path)
    {
        CloseSub();
        var sub = new StackView(_t, _blur, path, _sort, grid: false, owner: this);
        _sub = sub; _subPath = path; _subRow = row;
        row.Background = _openRow;
        sub._menu.Closed += (_, _) =>
        {
            if (_sub != sub) return;
            _sub = null; _subPath = null;
            if (_subRow != null) _subRow.Background = _subRow.IsMouseOver ? _hover : Brushes.Transparent;
            _subRow = null;
        };
        sub.OpenBeside(this, row);
    }

    private void CloseSub() => _sub?._menu.CloseMenu();

    /// <summary>The right-click menu for a file, beside it, on top of the stack.</summary>
    private void FileMenu(Border b, FileSystemInfo f)
    {
        CloseSub();
        string path = f.FullName;
        bool isDir = f is DirectoryInfo;
        var m = new GlassMenu(_t, _blur);
        string note;
        try
        {
            f.Refresh();
            note = (isDir ? "Folder" : Launcher.FormatSize(((FileInfo)f).Length)) + " · " + f.LastWriteTime.ToString("d MMM, HH:mm");
        }
        catch { note = ""; }
        m.Header(IconCache.Get(path, 64), null, null, f.Name, note);
        m.Separator();
        m.Item("Open", MenuIcons.Open, () => { Launcher.Launch(path); CloseAll(); });
        if (!isDir) m.Item("Open with…", MenuIcons.Open, () => { FileDrag.OpenWith(path); CloseAll(); });
        m.Item("Show in File Explorer", MenuIcons.Folder, () => { Launcher.ShowInExplorer(path); CloseAll(); });
        m.Separator();
        m.Item("Copy", MenuIcons.Copy, () => FileDrag.Copy(path), note: "Paste it in a folder or an app");
        m.Item("Copy as path", MenuIcons.Copy, () => FileDrag.CopyPath(path));
        m.Separator();
        m.Item("Move to Recycle Bin", MenuIcons.Trash, () => { FileDrag.Recycle(new[] { path }); if (!_closed) { Build(); _menu.Relayout(); } }, danger: true);

        var tr = b.PointToScreen(new Point(b.ActualWidth, 0));
        m.Open((int)Math.Round(tr.X) + P(4 + 24), (int)Math.Round(tr.Y), above: false, _scale, parent: _menu);
    }
}
