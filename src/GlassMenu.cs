using System;
using System.Collections.Generic;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Shapes;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>Line icons used in the menus (24×24 grid, same drawings as the mockup).</summary>
internal static class MenuIcons
{
    public const string Plus = "M12 5v14M5 12h14";
    public const string Pin = "M9 4h6l-1 6 3 3H7l3-3zM12 13v7";
    public const string Folder = "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z";
    public const string Close = "M6 6l12 12M18 6L6 18";
    public const string Open = "M7 17L17 7M9 7h8v8";
    public const string Trash = "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6";
    /// <summary>An eight-tooth cog (the same as Settings' General), so it isn't mistaken for the brightness sun.</summary>
    public const string Gear = "M10.02 5.08L10.55 2.31L13.45 2.31L13.98 5.08L15.49 5.70L17.83 4.12L19.88 6.17L18.30 8.51L18.92 10.02L21.69 10.55L21.69 13.45L18.92 13.98L18.30 15.49L19.88 17.83L17.83 19.88L15.49 18.30L13.98 18.92L13.45 21.69L10.55 21.69L10.02 18.92L8.51 18.30L6.17 19.88L4.12 17.83L5.70 15.49L5.08 13.98L2.31 13.45L2.31 10.55L5.08 10.02L5.70 8.51L4.12 6.17L6.17 4.12L8.51 5.70Z M12 8.8a3.2 3.2 0 1 0 0 6.4a3.2 3.2 0 1 0 0-6.4z";
    public const string Update = "M12 4v11M7 10l5 5l5-5M5 20h14";
    public const string Restart = "M20 12a8 8 0 1 1-2.4-5.7M20 4v5h-5";
    public const string Power = "M12 3v8M6.3 6.8a8 8 0 1 0 11.4 0";
    public const string Boot = "M4 6h16v12H4zM8 10l3 2-3 2M13 14h3";
    public const string Magnify = "M10 4a6 6 0 1 0 0 12a6 6 0 1 0 0-12zM14.5 14.5L20 20M10 7v6M7 10h6";
    public const string Check = "M5 12.5l4.5 4.5L19 7.5";
    public const string Bar = "M4 5h16v3H4zM7 19h10";
    public const string Download = "M12 10v6M9 13l3 3 3-3";
    public const string Tray = "M6 15l6-6 6 6M4 20h16";
    public const string Copy = "M9 9h10v11H9zM5 15V4h10";
}

/// <summary>
/// The right-click menu from mockup D4: the same dark glass as the bar, a header with the app's icon,
/// rows that light up in the accent colour, switches for on/off settings, ticks for choices,
/// and dimmed shortcuts on the right. It closes on a click anywhere else, on Esc, or when you pick something.
/// </summary>
internal sealed class GlassMenu : Window
{
    public static GlassMenu? Current { get; private set; }

    private const double Margin_ = 24;   // room around the card for its shadow
    private double Radius => _t.CardRadius;

    private readonly Theme _t;
    private readonly bool _blur;
    private readonly double _width;
    private readonly StackPanel _list = new();
    private readonly Border _card = new();
    private readonly Border _shadow = new();
    private readonly Grid _root = new();
    private readonly Brush _fg, _sub, _white, _whiteSub, _red;
    private readonly List<Row> _rows = new();
    private int _hi = -1;
    private IntPtr _hwnd;
    private Backdrop? _backdrop;
    private IDisposable? _hook;
    private bool _closing;
    private RECT _cardPx;

    /// <summary>
    /// A menu that stays open under menus opened from it (the Background apps card: right-click an app there
    /// and its menu opens on top, with the card still behind it).
    /// </summary>
    public bool HostsMenus { get; set; }
    private GlassMenu? _parent, _child;
    private DateTime _holdUntil;

    /// <summary>Stay open for a moment even if another window takes the focus (an app's own menu opening).</summary>
    public void HoldOpen(TimeSpan time) => _holdUntil = DateTime.Now + time;

    private sealed class Row
    {
        public Border Box = null!;
        public bool Enabled;
        public bool Danger;
        public Action? Invoke;
        public readonly List<(TextBlock tb, Brush normal, Brush hover)> Texts = new();
        public readonly List<(Shape s, Brush normal, Brush hover)> Shapes = new();
        public Border? Switch;
        public bool Sub;
    }

    public GlassMenu(Theme t, bool blur, double width = 264)
    {
        _t = t; _blur = blur; _width = width;
        _fg = Theme.Brush(t.Fg);
        _sub = Theme.Brush(t.Sub);
        _white = Brushes.White;
        _whiteSub = Theme.Brush(Color.FromArgb(200, 255, 255, 255));
        bool dark = t.Fg.R > 128;
        _red = Theme.Brush(dark ? Color.FromRgb(0xF8, 0x71, 0x71) : Color.FromRgb(0xDC, 0x26, 0x26));

        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        FontFamily = Ui.Font;
        FontSize = 13;
        UseLayoutRounding = true;
        Title = "BarDock menu";
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);

        var bg = t.CardBg;
        _card.Width = width;
        _card.Padding = new Thickness(5);
        _card.CornerRadius = new CornerRadius(Radius);
        _card.Background = Theme.Brush(bg);
        _card.BorderBrush = Theme.Brush(t.Edge);
        _card.BorderThickness = new Thickness(1);
        _card.Child = _list;

        // The shadow is its own shape behind the card, so the text stays crisp.
        _shadow.CornerRadius = new CornerRadius(Radius);
        _shadow.Background = Theme.Brush(Color.FromArgb(255, 0, 0, 0));
        _shadow.Opacity = 0.42;
        _shadow.Effect = new DropShadowEffect { BlurRadius = 34, ShadowDepth = 10, Direction = 270, Opacity = 1, Color = Colors.Black };
        _shadow.Margin = new Thickness(Margin_ + 6, Margin_ + 6, Margin_ + 6, Margin_ + 2);

        _card.Margin = new Thickness(Margin_);
        _root.Children.Add(_shadow);
        _root.Children.Add(_card);
        _root.Opacity = 0;
        Content = _root;

        PreviewKeyDown += OnKey;
        Deactivated += (_, _) =>
        {
            if (_child != null || DateTime.Now < _holdUntil) return;
            CloseMenu();
        };
        SourceInitialized += (_, _) =>
        {
            _hwnd = new WindowInteropHelper(this).Handle;
            MakeToolWindow(_hwnd, noActivate: Quiet);
            int pref = 1;
            DwmSetWindowAttribute(_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref pref, sizeof(int));
        };
    }

    // ───────────────────────── building ─────────────────────────

    /// <summary>The top of the menu: the app's icon (or a coloured tile with a drawing), its name and a short status.</summary>
    public void Header(ImageSource? icon, Color? tile, string? glyph, string title, string note, Color? glyphColor = null)
    {
        UIElement pic;
        if (icon != null)
        {
            pic = new Border { Width = 30, Height = 30, Background = IconCache.Brush(icon) };
        }
        else
        {
            var b = new Border { Width = 30, Height = 30, CornerRadius = new CornerRadius(8), Background = Theme.Brush(tile ?? _t.Accent) };
            if (glyph != null) b.Child = Icons.Line(glyph, 18, Theme.Brush(glyphColor ?? Colors.White), 1.9);
            pic = b;
        }
        Header(pic, title, note);
    }

    /// <summary>The top of the menu with a picture of its own, such as the BarDock logo.</summary>
    public void Header(UIElement pic, string title, string note)
    {
        var name = Ui.Text(title, _fg, 13, FontWeights.SemiBold);
        var sub = Ui.Text(note, _sub, 11);
        var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 0, 0) };
        col.Children.Add(name);
        if (note.Length > 0) { sub.Margin = new Thickness(0, 1, 0, 0); col.Children.Add(sub); }
        var row = new DockPanel { Margin = new Thickness(8, 6, 8, 8), LastChildFill = true };
        DockPanel.SetDock(pic, System.Windows.Controls.Dock.Left);
        row.Children.Add(pic);
        row.Children.Add(col);
        _list.Children.Add(row);
    }

    public void Separator()
    {
        if (_list.Children.Count == 0) return;
        _list.Children.Add(new Border { Height = 1, Margin = new Thickness(8, 4, 8, 4), Background = Theme.Brush(_t.Line) });
    }

    /// <summary>A small grey heading over a group of choices.</summary>
    public void Caption(string text)
    {
        var tb = Ui.Text(text, _sub, 11, FontWeights.SemiBold);
        tb.Margin = new Thickness(36, 6, 10, 3);
        _list.Children.Add(tb);
    }

    /// <summary>A normal row. The menu closes, then <paramref name="act"/> runs.</summary>
    public void Item(string text, string? icon, Action act, string? key = null, string? note = null, bool danger = false, bool enabled = true)
    {
        var row = NewRow(enabled, danger);
        var fg = danger ? _red : _fg;
        UIElement? lead = icon != null ? Track(row, Icons.Line(icon, 16, fg, 1.7), fg) : null;
        UIElement? trail = key != null ? Track(row, Ui.Text(key, _sub, 12), _sub, _whiteSub) : null;
        Build(row, lead, text, fg, note, trail);
        row.Invoke = () => Pick(act);
    }

    /// <summary>A row with a picture (an app's or a file's icon) instead of a line icon.</summary>
    public void ImageItem(string text, ImageSource? image, Action act, string? note = null)
    {
        var row = NewRow(true, false);
        UIElement? lead = image != null ? new Border { Width = 16, Height = 16, Background = IconCache.Brush(image) } : null;
        Build(row, lead, text, _fg, note, null);
        row.Invoke = () => Pick(act);
    }

    /// <summary>A row that opens a menu beside it, under the mouse after a moment or on a click.</summary>
    public void Submenu(string text, string? icon, Action<GlassMenu> fill, double width = 264)
    {
        var row = NewRow(true, false);
        UIElement? lead = icon != null ? Track(row, Icons.Line(icon, 16, _fg, 1.7), _fg) : null;
        var arrow = Track(row, Icons.Line("M9 6l6 6-6 6", 12, _sub, 2), _sub, _white);
        Build(row, lead, text, _fg, null, arrow);
        row.Sub = true;
        void OpenSub()
        {
            if (_closing || _child != null && _child._fromRow == row.Box && !_child._closing) return;
            _child?.CloseMenu();
            var sub = new GlassMenu(_t, _blur, width) { _fromRow = row.Box };
            fill(sub);
            var at = row.Box.TransformToAncestor(_card).Transform(new Point(0, 0));
            // Its first row level with this one, just right of this card (Open starts a card 24 px left of the anchor).
            int x = _cardPx.Right + (int)Math.Round((24 + 3) * _scale);
            int y = _cardPx.Top + (int)Math.Round((at.Y - 6) * _scale);
            sub.Open(x, y, above: false, _scale, parent: this);
        }
        row.Invoke = OpenSub;
        DispatcherTimer? wait = null;
        row.Box.MouseEnter += (_, _) =>
        {
            wait?.Stop();
            wait = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(200) };
            wait.Tick += (_, _) => { wait.Stop(); if (row.Box.IsMouseOver) OpenSub(); };
            wait.Start();
        };
    }

    private Border? _fromRow;

    /// <summary>One of several choices; the current one gets a tick.</summary>
    public void Radio(string text, bool on, Action act)
    {
        var row = NewRow(true, false);
        UIElement? lead = on ? Track(row, Icons.Line(MenuIcons.Check, 14, _fg, 2.4), _fg) : null;
        Build(row, lead, text, _fg, null, null);
        row.Invoke = () => Pick(act);
        if (on) AutomationSetChecked(row.Box, true);
    }

    /// <summary>An on/off setting with a switch. It flips in place and the menu stays open.</summary>
    public void Toggle(string text, string? icon, bool on, Action<bool> set)
    {
        var row = NewRow(true, false);
        UIElement? lead = icon != null ? Track(row, Icons.Line(icon, 16, _fg, 1.7), _fg) : null;
        var knob = new Ellipse { Width = 12, Height = 12, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(2, 0, 0, 0) };
        var tx = new TranslateTransform(on ? 12 : 0, 0);
        knob.RenderTransform = tx;
        var offBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.25));
        var onBg = Theme.Brush(_t.Accent);
        var sw = new Border
        {
            Width = 28, Height = 16, CornerRadius = new CornerRadius(8), Background = on ? onBg : offBg,
            BorderThickness = new Thickness(1), BorderBrush = Brushes.Transparent, Child = knob,
        };
        row.Switch = sw;
        Build(row, lead, text, _fg, null, sw);
        bool state = on;
        AutomationSetChecked(row.Box, on);
        row.Invoke = () =>
        {
            state = !state;
            sw.Background = state ? onBg : offBg;
            tx.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(state ? 12 : 0, TimeSpan.FromMilliseconds(160)) { EasingFunction = new CubicEase() });
            AutomationSetChecked(row.Box, state);
            try { set(state); } catch (Exception ex) { Log.Write("menu toggle: " + ex.Message); }
        };
    }

    private static void AutomationSetChecked(UIElement e, bool on)
    {
        System.Windows.Automation.AutomationProperties.SetItemStatus(e, on ? "on" : "off");
    }

    private Row NewRow(bool enabled, bool danger)
    {
        var row = new Row { Enabled = enabled, Danger = danger };
        row.Box = new Border { MinHeight = 28, CornerRadius = new CornerRadius(7), Padding = new Thickness(8, 4, 10, 4), Background = Brushes.Transparent };
        if (!enabled) row.Box.Opacity = 0.45;
        int index = _rows.Count;
        _rows.Add(row);
        row.Box.MouseEnter += (_, _) => SetHighlight(enabled ? index : -1);
        row.Box.MouseLeave += (_, _) => { if (_hi == index) SetHighlight(-1); };
        row.Box.MouseLeftButtonDown += (_, e) => e.Handled = true;
        row.Box.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (enabled) row.Invoke?.Invoke(); };
        _list.Children.Add(row.Box);
        return row;
    }

    private UIElement Track(Row row, UIElement e, Brush normal, Brush? hover = null)
    {
        if (e is TextBlock tb) row.Texts.Add((tb, normal, hover ?? _white));
        else if (e is Shape s) row.Shapes.Add((s, normal, hover ?? _white));
        return e;
    }

    private void Build(Row row, UIElement? lead, string text, Brush fg, string? note, UIElement? trailing)
    {
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        if (lead != null)
        {
            var holder = new Grid { Width = 18, Height = 18, VerticalAlignment = VerticalAlignment.Center };
            if (lead is FrameworkElement fe) { fe.HorizontalAlignment = HorizontalAlignment.Center; fe.VerticalAlignment = VerticalAlignment.Center; }
            holder.Children.Add(lead);
            grid.Children.Add(holder);
        }
        var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 10, 0) };
        var label = Ui.Text(text, fg, 13);
        row.Texts.Add((label, fg, _white));
        col.Children.Add(label);
        if (!string.IsNullOrEmpty(note))
        {
            var n = Ui.Text(note!, _sub, 11);
            n.Margin = new Thickness(0, 1, 0, 0);
            row.Texts.Add((n, _sub, _whiteSub));
            col.Children.Add(n);
        }
        Grid.SetColumn(col, 1);
        grid.Children.Add(col);
        if (trailing != null)
        {
            if (trailing is FrameworkElement fe) fe.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(trailing, 2);
            grid.Children.Add(trailing);
        }
        row.Box.Child = grid;
        Ui.AutomationName(row.Box, text);
    }

    private void SetHighlight(int index)
    {
        if (_hi == index) return;
        // On to another row: a submenu opened from a different row goes.
        if (index >= 0 && index < _rows.Count && _child is { _fromRow: not null } c && c._fromRow != _rows[index].Box) c.CloseMenu();
        if (_hi >= 0 && _hi < _rows.Count) Paint(_rows[_hi], false);
        _hi = index;
        if (_hi >= 0 && _hi < _rows.Count) Paint(_rows[_hi], true);
    }

    private void Paint(Row r, bool on)
    {
        r.Box.Background = on ? Theme.Brush(r.Danger ? Color.FromRgb(0xDC, 0x26, 0x26) : _t.Accent) : Brushes.Transparent;
        foreach (var (tb, normal, hover) in r.Texts) tb.Foreground = on ? hover : normal;
        foreach (var (s, normal, hover) in r.Shapes) s.Stroke = on ? hover : normal;
        if (r.Switch != null) r.Switch.BorderBrush = on ? Theme.Brush(Color.FromArgb(140, 255, 255, 255)) : Brushes.Transparent;
    }

    private void Pick(Action act)
    {
        var parent = _parent;
        CloseMenu();
        if (!KeepsParent) parent?.CloseMenu(); // choosing something is the end of it: the card behind goes too
        Dispatcher.BeginInvoke(new Action(() =>
        {
            try { act(); } catch (Exception ex) { Log.Write("menu: " + ex.Message); }
        }));
    }

    private void OnKey(object sender, KeyEventArgs e)
    {
        // Typing in a box (the Control Center's Wi-Fi password): the keys are the box's, except Escape.
        if (e.Key != Key.Escape && Keyboard.FocusedElement is TextBox or PasswordBox or CheckBox) return;
        switch (e.Key)
        {
            case Key.Escape: CloseMenu(); e.Handled = true; break;
            case Key.Down: Move(1); e.Handled = true; break;
            case Key.Up: Move(-1); e.Handled = true; break;
            case Key.Right:
                if (_hi >= 0 && _rows[_hi].Sub) _rows[_hi].Invoke?.Invoke();
                e.Handled = true;
                break;
            case Key.Left:
                if (_parent != null && _fromRow != null) CloseMenu();
                e.Handled = true;
                break;
            case Key.Enter:
            case Key.Space:
                if (_hi >= 0) _rows[_hi].Invoke?.Invoke();
                e.Handled = true;
                break;
        }
    }

    private void Move(int dir)
    {
        if (_rows.Count == 0) return;
        int i = _hi;
        for (int n = 0; n < _rows.Count; n++)
        {
            i = (i + dir + _rows.Count) % _rows.Count;
            if (_hi < 0 && dir < 0 && n == 0) i = _rows.Count - 1;
            if (_rows[i].Enabled) { SetHighlight(i); return; }
        }
    }

    // ───────────────────────── showing ─────────────────────────

    /// <summary>
    /// Open the menu. <paramref name="anchorX"/> and <paramref name="edgeY"/> are screen pixels:
    /// above = the menu's bottom sits at edgeY, centred on anchorX (dock);
    /// below = its top sits at edgeY, starting a little left of anchorX (top bar).
    /// </summary>
    /// <param name="parent">Open as a submenu of this menu (a stack's List view opens its folders this way):
    /// the parent stays open under it, and clicks in either count as inside.</param>
    public void Open(int anchorX, int edgeY, bool above, double scale, bool alignRight = false, GlassMenu? parent = null)
    {
        if (parent != null && !parent._closing)
        {
            parent._child?.CloseMenu();
            _parent = parent;
            parent._child = this;
        }
        else if (Current != null && Current != this && Current.HostsMenus && !Current._closing)
        {
            Current._child?.CloseMenu();
            _parent = Current;
            _parent._child = this;
        }
        else Current?.CloseMenu();
        Current = this;
        _anchorX = anchorX; _edgeY = edgeY; _above = above; _scale = scale; _alignRight = alignRight;

        _level = Motion.Current;
        Layout();
        // Where it grows from: the button that was clicked (the pointer, kept to the card's edge).
        _origin = GrowOrigin();
        if (_level == Motion.Level.Full)
        {
            _grow = new ScaleTransform(Motion.GrowFrom, Motion.GrowFrom, _origin.X, _origin.Y);
            _root.RenderTransform = _grow;
            _gScale = Motion.GrowFrom;
        }
        _gOpacity = _level == Motion.Level.Off ? 1 : 0;
        _bOpacity = _gOpacity;
        _root.Opacity = _gOpacity;
        ShowActivated = !Quiet;
        Show();
        Layout(); // again now the window exists: sets its exact pixel size and the blur
        // Take the keyboard while open (Esc, arrows), like any menu.
        if (!Quiet)
        {
            Activate();
            SetForegroundWindow(_hwnd);
            Focus();
        }

        if (_level == Motion.Level.Full)
        {
            // The rows come in one after another from the side the card opens from (the bottom for dock menus).
            var rows = new List<UIElement>();
            foreach (UIElement c in _list.Children) rows.Add(c);
            if (_above) rows.Reverse();
            Ripple(rows, Motion.RowDelayMs, Motion.RowStepMs, _above ? Motion.RowDistance : -Motion.RowDistance, Motion.RowFadeMs, Motion.RowMoveMs);
        }
        if (_level != Motion.Level.Off) Animate(opening: true, null);

        _hook = MouseHook.Listen(pt =>
        {
            if (_closing) return;
            bool inside = false;
            for (var mm = this; mm != null && !inside; mm = mm._child) inside = Contains(mm._cardPx, pt);
            if (!inside) CloseMenu();
        });
    }

    private int _anchorX, _edgeY;
    private bool _above, _alignRight;
    private double _scale = 1;

    /// <summary>A card that appears on its own (the update offer): it doesn't take the keyboard from the app
    /// you're in, and clicking anywhere else puts it away.</summary>
    public bool Quiet { get; init; }

    /// <summary>A submenu whose choices act on the card it opened over (the Control Center's tile menu): picking one
    /// leaves that card open.</summary>
    public bool KeepsParent { get; init; }

    /// <summary>Put things in the menu that aren't rows (the Background apps card uses this).</summary>
    public void AddContent(UIElement e) => _list.Children.Add(e);

    /// <summary>The content changed size while open: resize the card, keeping it where it hangs from.</summary>
    public void Relayout()
    {
        if (_closing || _hwnd == IntPtr.Zero) return;
        if (_morphNow != null) { RelayoutSmooth(); return; } // gliding to a height: glide to the new one
        // Changed content only marks its own element dirty; a layout pass carries that up to the
        // card, so the Measure in Layout sees the new size instead of the last one.
        UpdateLayout();
        Layout();
    }

    /// <summary>The card's place on screen, in pixels.</summary>
    public RECT CardPx => _cardPx;

    private void Layout()
    {
        double scale = _scale;
        // The card's own margin (room for the shadow) is part of what Measure reports: take it off.
        double natural = NaturalHeight();
        double cw = _width, ch = natural, room = natural;
        if (_morphNow is { } now && _morphFrom is { } a && _morphTo is { } b)
        {
            // Gliding to a new height: the window keeps room for the taller of the two, the card shows this much.
            ch = Math.Ceiling(now);
            room = Math.Ceiling(Math.Max(a, b));
            _card.Height = ch;
            _shadow.Height = Math.Max(0, ch - 8);
        }
        _cwDip = cw; _chDip = ch;
        double W = cw + 2 * Margin_, H = room + 2 * Margin_;
        int wpx = (int)Math.Ceiling(W * scale), hpx = (int)Math.Ceiling(H * scale), m = (int)Math.Round(Margin_ * scale);
        int cwpx = (int)Math.Round(cw * scale), chpx = (int)Math.Round(ch * scale), roompx = (int)Math.Round(room * scale);

        var mi = new MONITORINFO { cbSize = System.Runtime.InteropServices.Marshal.SizeOf<MONITORINFO>() };
        GetMonitorInfo(MonitorFromPoint(new POINT { X = _anchorX, Y = _edgeY }, MONITOR_DEFAULTTONEAREST), ref mi);
        var mon = mi.rcMonitor;
        int gap = (int)Math.Round(8 * scale);
        int cardX = _above ? _anchorX - cwpx / 2 : _alignRight ? _anchorX - cwpx : _anchorX - (int)Math.Round(24 * scale);
        cardX = Math.Clamp(cardX, mon.Left + gap, Math.Max(mon.Left + gap, mon.Right - cwpx - gap));
        int cardY = _above ? _edgeY - chpx : _edgeY;
        cardY = Math.Clamp(cardY, mon.Top + gap, Math.Max(mon.Top + gap, mon.Bottom - roompx - gap));
        int x = cardX - m, y = cardY - m;
        _cardPx = new RECT(cardX, cardY, cardX + cwpx, cardY + chpx);

        // Only the soft shadow may show, never the black shape itself (it would darken the glass):
        // cut the card's outline out of the shadow. Shadow coordinates start 6 px inside the card's corner.
        var hole = new RectangleGeometry(new Rect(-6, -6, cw, ch), Radius, Radius);
        var all = new RectangleGeometry(new Rect(-Margin_ * 2, -Margin_ * 2, W + Margin_ * 2, H + Margin_ * 2));
        _shadow.Clip = new CombinedGeometry(GeometryCombineMode.Exclude, all, hole);

        Left = x / scale; Top = y / scale; Width = W; Height = H;
        _winPx = new RECT(x, y, x + wpx, y + hpx);
        if (_hwnd == IntPtr.Zero || !IsVisible) return;
        SetWindowPos(_hwnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        PushBlur();
    }

    private static bool Contains(RECT r, POINT pt) => pt.X >= r.Left && pt.X < r.Right && pt.Y >= r.Top && pt.Y < r.Bottom;

    public void CloseMenu()
    {
        if (_closing) return;
        _closing = true;
        _child?.CloseMenu();
        var parent = _parent;
        if (parent != null)
        {
            if (parent._child == this) parent._child = null;
            if (Current == this) Current = parent._closing ? null : parent;
            // Back to the card behind, unless the focus went to another app (then the card goes too).
            parent.Dispatcher.BeginInvoke(new Action(() =>
            {
                if (parent._closing) return;
                GetWindowThreadProcessId(GetForegroundWindow(), out uint pid);
                if (pid != (uint)Environment.ProcessId && DateTime.Now >= parent._holdUntil) parent.CloseMenu();
                else if (GetForegroundWindow() != parent._hwnd && !parent.Quiet) { parent.Activate(); SetForegroundWindow(parent._hwnd); }
            }));
        }
        else if (Current == this) Current = null;
        _hook?.Dispose();
        _hook = null;
        RaiseClosed();
        void Gone()
        {
            _backdrop?.Close();
            _backdrop = null;
            try { Close(); } catch (InvalidOperationException) { Dispatcher.BeginInvoke(new Action(Close)); }
        }
        if (_level == Motion.Level.Off || _hwnd == IntPtr.Zero || !IsVisible) { Gone(); return; }
        // Shrink back into the button. Clicks go through to what's behind while it does.
        _root.IsHitTestVisible = false;
        long ex = GetWindowLongPtr(_hwnd, GWL_EXSTYLE).ToInt64();
        SetWindowLongPtr(_hwnd, GWL_EXSTYLE, new IntPtr(ex | WS_EX_TRANSPARENT_ | WS_EX_NOACTIVATE));
        Animate(opening: false, Gone);
    }

    /// <summary>
    /// Raised as the menu starts to close (it may still be shrinking away for a moment after). Code that asks
    /// "did this click just close it?" counts from here, as it did when menus went at once.
    /// </summary>
    public new event EventHandler? Closed;
    private bool _raisedClosed;

    private void RaiseClosed()
    {
        if (_raisedClosed) return;
        _raisedClosed = true;
        try { Closed?.Invoke(this, EventArgs.Empty); } catch (Exception ex) { Log.Write("menu closed: " + ex.Message); }
    }

    protected override void OnClosed(EventArgs e)
    {
        base.OnClosed(e);
        _closing = true;
        _hook?.Dispose();
        _hook = null;
        RaiseClosed();
    }

    // ───────────────────────── motion ─────────────────────────

    private Motion.Level _level = Motion.Level.Off;
    private ScaleTransform? _grow;
    private Point _origin;                  // where the card grows from, in window units
    private double _gScale = 1, _gOpacity = 1, _bOpacity = 1;
    private FrameLoop? _anim;
    private double _animMs, _fromScale, _fromOpacity;
    private bool _animOpening;
    private Action? _animDone;
    private double _cwDip, _chDip;          // the card's size as shown (DIPs)
    private RECT _winPx;

    /// <summary>The point the card grows from and shrinks back into: the pointer (where the button was clicked),
    /// moved onto the card's edge that faces it. A card that pops up on its own grows from where it hangs.</summary>
    private Point GrowOrigin()
    {
        int x, y;
        if (Quiet || !GetCursorPos(out POINT p))
        {
            x = _alignRight ? _cardPx.Right : _above ? (_cardPx.Left + _cardPx.Right) / 2 : _anchorX;
            y = _above ? _cardPx.Bottom : _cardPx.Top;
        }
        else
        {
            x = p.X; y = p.Y;
            if (_parent == null) y = _above ? _cardPx.Bottom : _cardPx.Top; // from the edge next to the button
        }
        x = Math.Clamp(x, _cardPx.Left, _cardPx.Right);
        y = Math.Clamp(y, _cardPx.Top, _cardPx.Bottom);
        double m = Margin_ * _scale;
        return new Point((x - _cardPx.Left + m) / _scale, (y - _cardPx.Top + m) / _scale);
    }

    /// <summary>Grow in (or shrink out, then <paramref name="done"/>), from wherever it is now.</summary>
    private void Animate(bool opening, Action? done)
    {
        _animOpening = opening;
        _animDone = done;
        _animMs = 0;
        _fromScale = _gScale;
        _fromOpacity = _gOpacity;
        if (!opening && _level == Motion.Level.Full && _grow == null)
        {
            _grow = new ScaleTransform(1, 1, _origin.X, _origin.Y);
            _root.RenderTransform = _grow;
        }
        _anim ??= new FrameLoop(dt => StepAnim(dt * 1000));
        _anim.Kick();
    }

    private bool StepAnim(double dtMs)
    {
        _animMs += dtMs;
        double e = _animMs;
        bool full = _level == Motion.Level.Full;
        bool more;
        if (_animOpening)
        {
            if (full)
            {
                _gScale = _fromScale + (1 - _fromScale) * Motion.Grow(Motion.Progress(e, Motion.GrowMs));
                _gOpacity = _fromOpacity + (1 - _fromOpacity) * Motion.Ease(Motion.Progress(e, Motion.FadeInMs));
                more = e < Motion.GrowMs;
            }
            else
            {
                _gOpacity = _fromOpacity + (1 - _fromOpacity) * Motion.Ease(Motion.Progress(e, Motion.ReducedInMs));
                more = e < Motion.ReducedInMs;
            }
        }
        else
        {
            if (full)
            {
                _gScale = _fromScale - (_fromScale - Motion.GrowFrom) * Motion.Shrink(Motion.Progress(e, Motion.ShrinkMs));
                _gOpacity = _fromOpacity * (1 - Motion.Out(Motion.Progress(e, Motion.FadeOutMs, Motion.FadeOutDelayMs)));
                more = e < Math.Max(Motion.ShrinkMs, Motion.FadeOutDelayMs + Motion.FadeOutMs);
            }
            else
            {
                _gOpacity = _fromOpacity * (1 - Motion.Out(Motion.Progress(e, Motion.ReducedOutMs)));
                more = e < Motion.ReducedOutMs;
            }
        }
        if (_grow != null) _grow.ScaleX = _grow.ScaleY = _gScale;
        _root.Opacity = _gOpacity;
        // The blur is drawn by Windows a frame or two before the card is, so while the card changes size quickly
        // it would show around it: it comes in once the card is nearly full size, and goes first when closing.
        if (!full) _bOpacity = _gOpacity;
        else if (_animOpening) _bOpacity = _gOpacity * Motion.Ease(Motion.Progress(e, 140, Motion.GrowMs * 0.4));
        else _bOpacity = Math.Min(_bOpacity, _gOpacity * (1 - Motion.Progress(e, 70)));
        PushBlur();
        if (more) return true;

        if (_animOpening) _bOpacity = 1;
        if (_animOpening && _grow != null)
        {
            // Settled: drop the transform so the text is drawn at its own pixels again.
            _root.RenderTransform = Transform.Identity;
            _grow = null;
            _gScale = 1;
        }
        if (_animOpening) PushBlur();
        var done = _animDone;
        _animDone = null;
        done?.Invoke();
        return false;
    }

    /// <summary>The blur behind the card, the size the card is shown at right now.</summary>
    private void PushBlur()
    {
        if (!_blur || _hwnd == IntPtr.Zero || !IsVisible) return;
        _backdrop ??= new Backdrop();
        double s = _gScale, k = _scale;
        double x = _origin.X + (Margin_ - _origin.X) * s, y = _origin.Y + (Margin_ - _origin.Y) * s;
        int bx = (int)Math.Round(x * k), by = (int)Math.Round(y * k);
        int bw = (int)Math.Round(_cwDip * s * k), bh = (int)Math.Round(_chDip * s * k);
        int r = (int)Math.Round(Radius * s * k);
        _backdrop.Update(_winPx, _hwnd, new[] { new BlurShape(bx, by, bw, bh, r, r, _bOpacity) });
    }

    private sealed class RippleItem
    {
        public UIElement E = null!;
        public Transform? Was;
        public TranslateTransform? Move;
        public double Opacity, Delay, Dist, FadeMs, MoveMs;
    }

    private readonly List<RippleItem> _ripple = new();
    private FrameLoop? _rippleLoop;
    private double _rippleMs;

    /// <summary>
    /// Bring <paramref name="items"/> in one after another: each fades in and slides <paramref name="dist"/> px
    /// into place, <paramref name="step"/> ms after the one before. Only with Motion set to Full.
    /// </summary>
    public void Ripple(IReadOnlyList<UIElement> items, double delay, double step, double dist, double fadeMs = Motion.RowFadeMs, double moveMs = Motion.RowMoveMs)
    {
        if (_level != Motion.Level.Full || _closing) return;
        double start = _rippleLoop != null && _ripple.Count > 0 ? _rippleMs : 0;
        if (_ripple.Count == 0) _rippleMs = 0;
        for (int i = 0; i < items.Count; i++)
        {
            var e = items[i];
            if (e.Visibility != Visibility.Visible || _ripple.Exists(r => r.E == e)) continue;
            var it = new RippleItem { E = e, Opacity = e.Opacity, Delay = start + delay + i * step, Dist = dist, FadeMs = fadeMs, MoveMs = moveMs };
            // Only slide what isn't already moved by something else (the Control Center's tiles slide when dragged).
            if (e.RenderTransform == null || e.RenderTransform.Value.IsIdentity && e.RenderTransform is not TranslateTransform)
            {
                it.Was = e.RenderTransform;
                it.Move = new TranslateTransform(0, dist);
                e.RenderTransform = it.Move;
            }
            e.Opacity = 0;
            _ripple.Add(it);
        }
        if (_ripple.Count == 0) return;
        _rippleLoop ??= new FrameLoop(dt =>
        {
            _rippleMs += dt * 1000;
            bool more = false;
            foreach (var it in _ripple)
            {
                double f = Motion.Progress(_rippleMs, it.FadeMs, it.Delay), m = Motion.Progress(_rippleMs, it.MoveMs, it.Delay);
                it.E.Opacity = it.Opacity * Motion.Ease(f);
                if (it.Move != null) it.Move.Y = it.Dist * (1 - Motion.Ease(m));
                if (f < 1 || m < 1) more = true;
            }
            if (more) return true;
            foreach (var it in _ripple)
            {
                it.E.Opacity = it.Opacity;
                if (it.Move != null && it.E.RenderTransform == it.Move) it.E.RenderTransform = it.Was ?? Transform.Identity;
            }
            _ripple.Clear();
            return false;
        });
        _rippleLoop.Kick();
    }

    /// <summary>Ripple items in with the Control Center lists' timing (rows 40 ms apart, from 6 px up).</summary>
    public void RippleList(IReadOnlyList<UIElement> items) => Ripple(items, 60, 40, -6, 200, 260);

    // A change of height while open (the Control Center opening a list): the card's bottom glides to its new place.
    private double? _morphFrom, _morphTo, _morphNow;
    private double _morphMs;
    private FrameLoop? _morphLoop;

    /// <summary>
    /// Like <see cref="Relayout"/>, but the card's height glides from the old one to the new one (cards that hang
    /// down from the bar, with Motion set to Full). Used when the Control Center opens or closes one of its lists.
    /// </summary>
    public void RelayoutSmooth()
    {
        if (_closing || _hwnd == IntPtr.Zero) return;
        if (_level != Motion.Level.Full || _above) { Relayout(); return; }
        double from = _morphNow ?? _chDip;
        UpdateLayout();
        double to = NaturalHeight();
        if (Math.Abs(to - from) < 1) { _morphFrom = _morphTo = _morphNow = null; ClearMorph(); Layout(); return; }
        _morphFrom = from; _morphTo = to; _morphNow = from; _morphMs = 0;
        _card.ClipToBounds = true;
        _card.VerticalAlignment = VerticalAlignment.Top;
        _shadow.VerticalAlignment = VerticalAlignment.Top;
        Layout();
        _morphLoop ??= new FrameLoop(dt =>
        {
            if (_morphFrom is not { } a || _morphTo is not { } b || _closing) return false;
            _morphMs += dt * 1000;
            double p = Motion.Progress(_morphMs, 300);
            _morphNow = a + (b - a) * Motion.Ease(p);
            if (p >= 1) { _morphFrom = _morphTo = _morphNow = null; ClearMorph(); }
            Layout();
            return p < 1;
        });
        _morphLoop.Kick();
    }

    private void ClearMorph()
    {
        _card.Height = double.NaN;
        _shadow.Height = double.NaN;
        _card.ClipToBounds = false;
        _card.VerticalAlignment = VerticalAlignment.Stretch;
        _shadow.VerticalAlignment = VerticalAlignment.Stretch;
    }

    /// <summary>The card's height for what's in it now (DIPs, without the room for the shadow).</summary>
    private double NaturalHeight()
    {
        double was = _card.Height;
        _card.Height = double.NaN;
        _card.Measure(new Size(_width + 2 * Margin_, double.PositiveInfinity));
        double h = Math.Ceiling(_card.DesiredSize.Height - 2 * Margin_);
        _card.Height = was;
        return h;
    }
}
