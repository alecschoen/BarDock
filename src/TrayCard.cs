using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using ManagedShell.WindowsTray;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// The Background apps card from mockup D4: drops from the chevron in the bar's right pill.
/// Two groups, "In the bar" and "Only here". Click an icon for what it does in the Windows tray,
/// right-click for the app's own menu, use the pin (or drag between the groups) to choose what sits in the bar,
/// and drag to change the order.
/// </summary>
internal sealed class TrayCard
{
    private const double Width = 300, TileW = 70, TileH = 66;

    public static TrayCard? Open_ { get; private set; }
    public static DateTime ClosedAt { get; private set; } = DateTime.MinValue;

    private readonly TrayHost _tray;
    private readonly Theme _t;
    private readonly GlassMenu _m;
    private readonly Brush _fg, _sub, _tileBg, _hoverBg, _accent, _pinOff;
    private readonly WrapPanel _pinned = new() { ItemWidth = TileW, ItemHeight = TileH };
    private readonly WrapPanel _others = new() { ItemWidth = TileW, ItemHeight = TileH };
    private readonly TextBlock _count;
    private readonly TextBlock _pinnedHint, _othersHint;
    private readonly Dictionary<NotifyIcon, Grid> _tiles = new();

    // dragging
    private NotifyIcon? _press, _drag;
    private Point _pressPt, _grab;

    private TrayCard(TrayHost tray, Theme t, bool blur)
    {
        _tray = tray; _t = t;
        _fg = Theme.Brush(t.Fg); _sub = Theme.Brush(t.Sub); _accent = Theme.Brush(t.Accent);
        _tileBg = Theme.Brush(Theme.WithAlpha(t.Fg, 0.08));
        _hoverBg = Theme.Brush(Theme.WithAlpha(t.Fg, 0.12));
        _pinOff = Theme.Brush(Theme.WithAlpha(t.Fg, 0.18));
        _m = new GlassMenu(t, blur, Width) { HostsMenus = true };

        var title = Ui.Text("Background apps", _fg, 13, FontWeights.SemiBold);
        _count = Ui.Text("", _sub, 11);
        var head = new DockPanel { Margin = new Thickness(8, 5, 8, 8) };
        DockPanel.SetDock(_count, System.Windows.Controls.Dock.Right);
        head.Children.Add(_count);
        head.Children.Add(title);
        _m.AddContent(head);

        _m.AddContent(Caption("In the bar"));
        _pinnedHint = Hint("Nothing yet. Pin an icon, or drag one up here.");
        _m.AddContent(Group(_pinned, _pinnedHint));
        _m.AddContent(Caption("Only here"));
        _othersHint = Hint("Every background app is in the bar.");
        _m.AddContent(Group(_others, _othersHint));
        _m.Separator();
        var foot = Ui.Text("Click an icon to do what it does in the Windows tray. Right-click for the app's own menu (the card stays open behind it). Drag to reorder; the pin keeps it in the bar.", _sub, 11);
        foot.TextWrapping = TextWrapping.Wrap;
        foot.TextTrimming = TextTrimming.None;
        foot.LineHeight = 15;
        foot.Margin = new Thickness(8, 2, 8, 4);
        _m.AddContent(foot);

        Fill();
        _tray.Changed += OnTrayChanged;
        _m.Closed += (_, _) =>
        {
            _tray.Changed -= OnTrayChanged;
            if (Open_ == this) Open_ = null;
            ClosedAt = DateTime.Now;
            Closed?.Invoke();
        };
    }

    public event Action? Closed;

    private int _barBottom;
    private double _scale = 1;

    /// <summary>Open the card under the bar, its right edge at <paramref name="rightPx"/>.</summary>
    public static TrayCard Show(TrayHost tray, Theme t, bool blur, int rightPx, int topPx, double scale)
    {
        var c = new TrayCard(tray, t, blur);
        c._barBottom = topPx - (int)Math.Round(6 * scale);
        c._scale = scale;
        Open_ = c;
        c._m.Open(rightPx, topPx, above: false, scale, alignRight: true);
        return c;
    }

    public void Close() => _m.CloseMenu();

    private UIElement Caption(string text)
    {
        var tb = Ui.Text(text, _sub, 11, FontWeights.SemiBold);
        tb.Margin = new Thickness(8, 2, 8, 4);
        return tb;
    }

    private TextBlock Hint(string text)
    {
        var tb = Ui.Text(text, _sub, 12);
        tb.TextWrapping = TextWrapping.Wrap;
        tb.TextTrimming = TextTrimming.None;
        tb.Margin = new Thickness(10, 0, 10, 0);
        tb.IsHitTestVisible = false;
        return tb;
    }

    private UIElement Group(WrapPanel wrap, TextBlock hint)
    {
        // At least one row tall, so there's always somewhere to drop an icon.
        var g = new Grid { MinHeight = TileH, Margin = new Thickness(2, 0, 2, 6), Background = Brushes.Transparent };
        g.Children.Add(hint);
        g.Children.Add(wrap);
        return g;
    }

    private void OnTrayChanged()
    {
        if (_drag != null) return; // catch up when the drag ends
        Fill();
        _m.Relayout();
    }

    private void Fill()
    {
        var pinned = _tray.Pinned();
        var others = _tray.Others();
        int n = pinned.Count + others.Count;
        _count.Text = n == 1 ? "1 running" : n + " running";
        Put(_pinned, pinned);
        Put(_others, others);
        _pinnedHint.Visibility = pinned.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        _othersHint.Visibility = others.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        foreach (var gone in _tiles.Keys.Except(pinned).Except(others).ToList()) _tiles.Remove(gone);
    }

    private void Put(WrapPanel wrap, List<NotifyIcon> icons)
    {
        wrap.Children.Clear();
        foreach (var i in icons)
        {
            var tile = Tile(i);
            if (tile.Parent is Panel p) p.Children.Remove(tile);
            wrap.Children.Add(tile);
        }
    }

    // ───────────────────────── one icon ─────────────────────────

    private Grid Tile(NotifyIcon icon)
    {
        bool pinned = _tray.IsPinned(icon);
        if (_tiles.TryGetValue(icon, out var old))
        {
            Refresh(old, icon, pinned);
            return old;
        }

        var img = new Image { Width = 20, Height = 20, Stretch = Stretch.Uniform };
        RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
        var plate = new Border { Width = 36, Height = 36, CornerRadius = new CornerRadius(9), Background = _tileBg, Child = img, HorizontalAlignment = HorizontalAlignment.Center };
        var name = Ui.Text("", _fg, 11);
        name.HorizontalAlignment = HorizontalAlignment.Center;
        name.MaxWidth = TileW - 8;
        name.Margin = new Thickness(0, 5, 0, 0);
        var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        col.Children.Add(plate);
        col.Children.Add(name);
        var box = new Border { CornerRadius = new CornerRadius(9), Background = Brushes.Transparent, Margin = new Thickness(2), Child = col };

        var pinGlyph = Icons.Line(MenuIcons.Pin, 10, _fg, 2.4);
        var pin = new Border
        {
            Width = 20, Height = 20, CornerRadius = new CornerRadius(10), Child = pinGlyph,
            HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top,
            Margin = new Thickness(0, 1, 6, 0), Cursor = Cursors.Arrow,
        };
        var g = new Grid { Tag = icon, Background = Brushes.Transparent };
        g.Children.Add(box);
        g.Children.Add(pin);
        Refresh(g, icon, pinned);

        g.MouseEnter += (_, _) => { box.Background = _hoverBg; pin.Visibility = Visibility.Visible; _tray.Hover(icon, true, PxOf(plate)); };
        g.MouseLeave += (_, _) =>
        {
            box.Background = Brushes.Transparent;
            if (!_tray.IsPinned(icon)) pin.Visibility = Visibility.Hidden;
            _tray.Hover(icon, false, PxOf(plate));
        };

        pin.MouseLeftButtonDown += (_, e) => e.Handled = true;
        pin.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            _tray.Place(icon, !_tray.IsPinned(icon)); // the card refreshes from the Changed event
        };

        g.MouseLeftButtonDown += (_, e) =>
        {
            e.Handled = true;
            _press = icon;
            _pressPt = e.GetPosition(null);
            _grab = e.GetPosition(g);
            g.CaptureMouse();
        };
        g.MouseMove += (_, e) =>
        {
            if (_press != icon || e.LeftButton != MouseButtonState.Pressed) { _tray.Move(icon); return; }
            var p = e.GetPosition(null);
            if (_drag == null && (Math.Abs(p.X - _pressPt.X) > 5 || Math.Abs(p.Y - _pressPt.Y) > 5))
            {
                _drag = icon;
                Panel.SetZIndex(g, 10);
                g.Opacity = 0.92;
                Slide.Lift(g.Children[0], true, 1.08);
            }
            if (_drag == icon) DragOver(g, e);
        };
        g.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            bool dragged = _drag == icon, pressed = _press == icon;
            _press = null;
            if (g.IsMouseCaptured) g.ReleaseMouseCapture();
            if (dragged) Drop(g);
            else if (pressed)
            {
                // Send the click while BarDock still has the focus (so the app may take it), then close,
                // like the Windows overflow: the app's own window or panel takes over.
                _tray.Click(icon, MouseButton.Left, PxOf(plate), _barBottom, _t, _scale);
                Close();
            }
        };
        g.LostMouseCapture += (_, _) => { if (_drag == icon) Drop(g); _press = null; };
        g.MouseRightButtonDown += (_, e) => e.Handled = true;
        g.MouseRightButtonUp += (_, e) =>
        {
            e.Handled = true;
            // The app's menu opens on top and the card stays behind it. The app's own menu may take the focus
            // for a moment first (BarDock reads it, then shows it in glass): don't let that close the card.
            _m.HoldOpen(TimeSpan.FromSeconds(2));
            _tray.Click(icon, MouseButton.Right, PxOf(plate), _barBottom, _t, _scale);
        };

        _tiles[icon] = g;
        return g;
    }

    private void Refresh(Grid g, NotifyIcon icon, bool pinned)
    {
        var box = (Border)g.Children[0];
        var col = (StackPanel)box.Child;
        var plate = (Border)col.Children[0];
        ((Image)plate.Child).Source = icon.Icon;
        string name = TrayHost.Name(icon);
        ((TextBlock)col.Children[1]).Text = name;
        g.ToolTip = string.IsNullOrWhiteSpace(icon.Title) ? name : icon.Title;
        Ui.AutomationName(g, name);
        var pin = (Border)g.Children[1];
        pin.Background = pinned ? _accent : _pinOff;
        if (pin.Child is System.Windows.Shapes.Shape s) s.Stroke = pinned ? Brushes.White : _fg;
        pin.ToolTip = pinned ? "Remove from the bar" : "Keep in the bar";
        Ui.AutomationName(pin, pinned ? "Remove " + name + " from the bar" : "Keep " + name + " in the bar");
        pin.Visibility = pinned || g.IsMouseOver ? Visibility.Visible : Visibility.Hidden;
    }

    private static RECT PxOf(FrameworkElement e)
    {
        try
        {
            var a = e.PointToScreen(new Point(0, 0));
            var b = e.PointToScreen(new Point(e.ActualWidth, e.ActualHeight));
            return new RECT((int)a.X, (int)a.Y, (int)b.X, (int)b.Y);
        }
        catch { return default; }
    }

    // ───────────────────────── drag to reorder / move between groups ─────────────────────────

    private void DragOver(Grid g, MouseEventArgs e)
    {
        var rel = Window.GetWindow(g);
        if (rel == null) return;

        // Which group: above the top of "Only here" means the bar's group.
        var othersBox = (FrameworkElement)_others.Parent;
        var target = e.GetPosition(othersBox).Y < -6 ? _pinned : _others;

        // Where in it: count the tiles before the mouse, reading order (rows, then left to right).
        var m = e.GetPosition(target);
        int index = 0;
        foreach (UIElement c in target.Children)
        {
            if (c == g) continue;
            var fe = (FrameworkElement)c;
            var p = Slide.Slot(fe, target);
            p.Offset(fe.ActualWidth / 2, fe.ActualHeight / 2);
            bool before = p.Y < m.Y - TileH / 2 || (Math.Abs(p.Y - m.Y) <= TileH / 2 && p.X < m.X);
            if (before) index++;
        }
        var from = (Panel)g.Parent;
        int cur = from.Children.IndexOf(g);
        if (from != target || cur != index)
        {
            int rowsBefore = Rows(_pinned) + Rows(_others);
            var all = _pinned.Children.Cast<UIElement>().Concat(_others.Children.Cast<UIElement>()).ToList();
            Slide.Reorder(all, rel, g, () =>
            {
                from.Children.Remove(g);
                target.Children.Insert(Math.Min(index, target.Children.Count), g);
                _pinnedHint.Visibility = _pinned.Children.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
                _othersHint.Visibility = _others.Children.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
            });
            if (Rows(_pinned) + Rows(_others) != rowsBefore) { _m.Relayout(); rel.UpdateLayout(); }
        }

        // The held tile stays under the mouse, wherever its place in the groups is now.
        var at = e.GetPosition(rel);
        var slot = Slide.Slot(g, rel);
        Slide.Hold(g, at.X - _grab.X - slot.X, at.Y - _grab.Y - slot.Y);
    }

    private static int Rows(WrapPanel w) => Math.Max(1, (int)Math.Ceiling(w.Children.Count / 4.0));

    private void Drop(Grid g)
    {
        var icon = _drag;
        _drag = null;
        g.Opacity = 1;
        Panel.SetZIndex(g, 0);
        Slide.Lift(g.Children[0], false, 1);
        Slide.Settle(g);
        if (icon == null || g.Parent is not Panel p) return;
        _tray.Place(icon, p == _pinned, p.Children.IndexOf(g));
    }
}
