using System;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;

namespace BarDock;

/// <summary>Settings › Bar › Control Center: which modules the card shows, and in what order.</summary>
internal sealed partial class SettingsWindow
{
    private StackPanel? _ccList;
    private string? _ccPress, _ccDrag;
    private Point _ccPressPt, _ccGrab;

    private FrameworkElement ControlCenterEditor()
    {
        var box = new StackPanel();
        box.Children.Add(Ui.Text("Modules", _fg, 13));
        var note = Ui.Text(_s.ControlCenterGrid
            ? "Drag to change the order; switch off what you don’t use. Sizes are picked in the card: click Edit at its bottom."
            : "Drag to change the order; switch off what you don’t use. Half-width modules pair up side by side.", _sub, 11.5);
        note.TextWrapping = TextWrapping.Wrap;
        note.Margin = new Thickness(0, 2, 0, 8);
        box.Children.Add(note);
        _ccList = new StackPanel();
        foreach (var id in ControlCenterModules.Order(_s)) _ccList.Children.Add(ModuleItem(id));
        box.Children.Add(_ccList);
        if (!ControlCenterModules.IsDefault(_s))
        {
            var reset = TextButton("Back to the default layout", () => Change(() =>
            {
                _s.ControlCenterOrder = null;
                _s.ControlCenterHidden.Clear();
                _s.ControlCenterSizes.Clear();
            }));
            reset.HorizontalAlignment = HorizontalAlignment.Left;
            reset.Margin = new Thickness(0, 6, 0, 0);
            box.Children.Add(reset);
        }
        return box;
    }

    private Border ModuleItem(string id)
    {
        var m = ControlCenterModules.Find(id)!;
        bool on = ControlCenterModules.Shown(_s, id);
        var grip = Icons.Line("M9 6h.01M9 12h.01M9 18h.01M15 6h.01M15 12h.01M15 18h.01", 14, _sub, 2.8);
        var icon = Icons.Line(m.Icon, 16, on ? _fg : _sub, 1.8);
        icon.Margin = new Thickness(10, 0, 10, 0);
        icon.VerticalAlignment = VerticalAlignment.Center;
        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        text.Children.Add(Ui.Text(m.Name, on ? _fg : _sub, 13));
        var blurb = Ui.Text(m.Blurb, _sub, 11);
        blurb.TextTrimming = TextTrimming.CharacterEllipsis;
        text.Children.Add(blurb);

        // A small switch of its own (the row itself is for dragging).
        var knob = new Ellipse { Width = 14, Height = 14, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, Margin = new Thickness(on ? 15 : 3, 0, 0, 0) };
        var sw = new Border
        {
            Width = 32, Height = 20, CornerRadius = new CornerRadius(10), Background = on ? Theme.Brush(Accent) : _trackOff,
            Child = new Grid { Children = { knob } }, Cursor = Cursors.Hand, Focusable = true, VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(10, 0, 4, 0),
        };
        void Flip() => Change(() =>
        {
            if (on) _s.ControlCenterHidden.Add(id);
            else _s.ControlCenterHidden.RemoveAll(x => x == id);
        });
        sw.MouseLeftButtonDown += (_, e) => e.Handled = true;
        sw.MouseLeftButtonUp += (_, e) => { e.Handled = true; Flip(); };
        sw.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) Flip(); };
        Ui.AutomationName(sw, m.Name + (on ? ", shown" : ", hidden"));

        var d = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(grip, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(sw, System.Windows.Controls.Dock.Right);
        d.Children.Add(grip);
        d.Children.Add(icon);
        d.Children.Add(sw);
        d.Children.Add(text);
        var item = new Border
        {
            Child = d, Padding = new Thickness(8, 5, 6, 5), Margin = new Thickness(0, 0, 0, 4), CornerRadius = new CornerRadius(8),
            Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.04)), Cursor = Cursors.SizeAll, Tag = id,
        };

        // Drag to reorder, like the dock's apps above.
        item.MouseLeftButtonDown += (_, e) =>
        {
            _ccPress = id;
            _ccPressPt = e.GetPosition(_ccList);
            _ccGrab = e.GetPosition(item);
        };
        item.MouseMove += (_, e) =>
        {
            if (_ccPress != id || _ccList == null || e.LeftButton != MouseButtonState.Pressed) return;
            var p = e.GetPosition(_ccList);
            if (_ccDrag == null && Math.Abs(p.Y - _ccPressPt.Y) > 4) { _ccDrag = id; Panel.SetZIndex(item, 10); item.Opacity = 0.92; item.CaptureMouse(); }
            if (_ccDrag != id) return;
            int index = 0;
            foreach (FrameworkElement c in _ccList.Children)
            {
                if (c == item) continue;
                if (Slide.Slot(c, _ccList).Y + c.ActualHeight / 2 < p.Y) index++;
            }
            if (_ccList.Children.IndexOf(item) != index)
                Slide.Reorder(_ccList.Children.Cast<UIElement>().ToList(), _ccList, item, () =>
                {
                    _ccList.Children.Remove(item);
                    _ccList.Children.Insert(index, item);
                });
            var slot = Slide.Slot(item, _ccList);
            Slide.Hold(item, 0, p.Y - _ccGrab.Y - slot.Y);
        };
        item.MouseLeftButtonUp += (_, _) =>
        {
            bool dragged = _ccDrag == id;
            _ccPress = null;
            _ccDrag = null;
            if (item.IsMouseCaptured) item.ReleaseMouseCapture();
            if (!dragged || _ccList == null) return;
            item.Opacity = 1;
            Panel.SetZIndex(item, 0);
            Slide.Settle(item);
            var order = _ccList.Children.OfType<Border>().Select(b => b.Tag).OfType<string>().ToList();
            _s.ControlCenterOrder = order.SequenceEqual(ControlCenterModules.All.Select(x => x.Id)) ? null : order;
            _s.Save();
            // Re-drawn a moment later, so the item settles first (the reset button may come or go).
            Dispatcher.BeginInvoke(new Action(Render), System.Windows.Threading.DispatcherPriority.Background);
        };
        return item;
    }
}
