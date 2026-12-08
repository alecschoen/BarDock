using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using M = BarDock.ControlCenterModules;
using TileSize = BarDock.ControlCenterModules.Size;

namespace BarDock;

/// <summary>
/// The Control Center as a grid of tiles (Settings › Control Center › Edit mode): each tile in a size of its own,
/// S (one column) to XL (the full width), Now playing up to 3 rows tall. Edit mode, from the Edit button at the
/// bottom or a tile's right-click menu, moves tiles by dragging, resizes the selected one (its Size buttons, or
/// dragging its corner), and hides tiles or brings them back from the Hidden tray.
/// </summary>
internal sealed partial class ControlCenter
{
    private const string PencilIcon = "M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z";
    private const string MinusIcon = "M6 12h12";

    private readonly bool _grid, _hasBattery, _blur;
    private double _scale = 1;
    private bool _editing;
    private string? _selected;
    private TileGrid? _tiles;
    private Border? _tray;
    private readonly DispatcherTimer _mediaTimer = new() { Interval = TimeSpan.FromSeconds(1) };

    // Now playing's parts in the grid (the classic layout has its own title and artist).
    private Marquee? _mTitle, _mArtist;
    private Border? _prevBtn, _progressFill;
    private FrameworkElement? _progressBar;
    private TextBlock? _timeNow, _timeLeft, _mediaSource;
    private double _playSize = 16;
    private Brush? _playFg;

    // ───────────────────────── laying out the grid ─────────────────────────

    /// <summary>Make every tile again and lay them out: after Edit mode changes something, or going in or out of it.</summary>
    private void Rebuild()
    {
        if (_closed) return;
        MakeParts(true);
        LayGrid();
        ShowLast();
        ShowMedia();
        ShowBattery();
        _m.Relayout();
        if (!_editing) Refresh();
    }

    private void LayGrid()
    {
        var s = _hub.Settings;
        _main.Children.Clear();
        _mediaTimer.Stop();
        _cover = null; _mediaTitle = _mediaArtist = null; _mTitle = _mArtist = null;
        _playBtn = _nextBtn = _prevBtn = null; _progressFill = null; _progressBar = null;
        _timeNow = _timeLeft = _mediaSource = null;
        _batteryIcon = null; _displayBox = null;
        _tiles = null; _tray = null;

        var ids = M.Visible(s);
        if (!_hasBattery) ids.Remove("battery");
        _shown.Clear();
        foreach (var id in ids) _shown.Add(id);

        if (_editing) _main.Children.Add(EditHeader());

        var grid = new TileGrid { Radius = _radius };
        _tiles = grid;
        if (_editing)
        {
            grid.EmptyPen = new Pen(Theme.Brush(Theme.WithAlpha(_t.Fg, 0.24)), 1) { DashStyle = new DashStyle(new[] { 4.0, 3.0 }, 0) };
            grid.Background = Brushes.Transparent;
            grid.MouseMove += EditMove;
            grid.MouseLeftButtonUp += EditUp;
            grid.LostMouseCapture += (_, _) => EditCancel();
        }
        foreach (var id in ids)
        {
            var z = M.SizeOf(s, id);
            var tile = BuildTile(id, z);
            var child = _editing ? EditWrap(id, tile) : tile;
            if (!_editing) TileMenu(tile, id);
            child.Tag = id;
            TileGrid.SetSpan(child, z);
            grid.Children.Add(child);
        }
        if (ids.Count > 0 || _editing) _main.Children.Add(grid);

        if (_editing) _main.Children.Add(HiddenTray());
        else if (ids.Count == 0)
        {
            var none = Ui.Text("Nothing to show: click Edit to bring tiles back.", _sub, 12);
            none.TextWrapping = TextWrapping.Wrap;
            none.Margin = new Thickness(6, 4, 6, 4);
            _main.Children.Add(none);
        }
        if (!_editing) _main.Children.Add(EditButton());

        // How far along the song is, every second, where a tall Now playing shows it.
        if (_progressBar != null && !_editing) _mediaTimer.Start();
    }

    private FrameworkElement BuildTile(string id, TileSize z)
    {
        switch (id)
        {
            case "wifi": return _wifi.Box;
            case "bluetooth": return _bt.Box;
            case "airplane": return _air.Box;
            case "dnd": return _dnd.Box;
            case "dark": return _dark.Box;
            case "night": return _night.Box;
            case "power": return _power.Box;
            case "display":
            {
                var b = SliderTile("Display", _display, z.Cols);
                b.Visibility = _editing ? Visibility.Visible : Visibility.Collapsed; // until a brightness to set is found
                _displayBox = b;
                return b;
            }
            case "sound": return z.Cols <= 2 ? SliderTile(null, _sound, z.Cols) : SoundModule(z.Cols == 3 ? 96 : 170, grid: true);
            case "media": return MediaTile(z);
            case "battery": return z.Cols == 1 ? BatteryIconTile() : BatteryModule();
            default: return z.Cols == 1 ? SettingsIconTile() : SettingsModule();
        }
    }

    /// <summary>Display's (or, 2 wide, Sound's) tile: its name over the slider, or just the slider when it's 2 wide.</summary>
    private Border SliderTile(string? title, Slider slider, int cols)
    {
        slider.Track.Margin = new Thickness(0);
        if (cols <= 2 || title == null)
        {
            slider.Track.VerticalAlignment = VerticalAlignment.Center;
            return Module(slider.Track, new Thickness(10, 8, 10, 8));
        }
        var sp = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        sp.Children.Add(Title(title));
        slider.Track.Margin = new Thickness(0, 6, 0, 0);
        sp.Children.Add(slider.Track);
        return Module(sp, new Thickness(12, 8, 12, 8));
    }

    private FrameworkElement BatteryIconTile()
    {
        _batteryIcon = new Border { HorizontalAlignment = HorizontalAlignment.Center };
        _batteryPct = Ui.Text("…", _fg, 11, FontWeights.SemiBold);
        _batteryPct.HorizontalAlignment = HorizontalAlignment.Center;
        _batteryPct.Margin = new Thickness(0, 4, 0, 0);
        _batteryLeft = Ui.Text("", _sub, 11);
        var sp = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        sp.Children.Add(_batteryIcon);
        sp.Children.Add(_batteryPct);
        ShowBattery();
        var b = Clickable(Module(sp, new Thickness(6)), "Battery", () => { Close(); SystemControls.OpenUri("ms-settings:batterysaver"); });
        b.ToolTip = "Battery";
        return b;
    }

    private FrameworkElement SettingsIconTile()
    {
        var icon = Icons.Line(MenuIcons.Gear, 18, _fg, 1.8);
        icon.HorizontalAlignment = HorizontalAlignment.Center;
        icon.VerticalAlignment = VerticalAlignment.Center;
        var b = Clickable(Module(icon, new Thickness(6)), "Windows Settings", () => { Close(); SystemControls.OpenUri("ms-settings:"); });
        b.ToolTip = "Windows Settings";
        return b;
    }

    // ───────────────────────── Now playing, at any size ─────────────────────────

    private FrameworkElement MediaTile(TileSize z)
    {
        _coverBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12));
        bool big = z.Cols == 4 && z.Rows > 1;
        _playSize = 16; _playFg = _fg;
        _mTitle = new Marquee(_fg, big ? 13.5 : 12.5, FontWeights.SemiBold) { Text = "Not playing" };
        _mArtist = new Marquee(_sub, big ? 12 : 11);
        Border prev = RoundButton(Icons.Fill(Icons.Prev, 14, _fg), "Previous", () => _hub.Media.Previous(), 28);
        Border play = RoundButton(Icons.Fill(Icons.Pause, 16, _fg), "Play or pause", () => _hub.Media.PlayPause(), 28);
        Border next = RoundButton(Icons.Fill(Icons.Next, 14, _fg), "Next", () => _hub.Media.Next(), 28);
        _prevBtn = prev; _playBtn = play; _nextBtn = next;
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        words.Children.Add(_mTitle);
        words.Children.Add(_mArtist);
        StackPanel Buttons(params UIElement[] b)
        {
            var sp = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            foreach (var e in b) sp.Children.Add(e);
            return sp;
        }

        if (z.Rows == 1)
        {
            _cover = Ui.RoundImage(40, 6, _coverBg);
            if (z.Cols <= 2)
            {
                // 2 wide: the art and the three buttons.
                var d = new DockPanel { LastChildFill = false, VerticalAlignment = VerticalAlignment.Center };
                d.Children.Add(_cover);
                var bs = Buttons(prev, play, next);
                DockPanel.SetDock(bs, System.Windows.Controls.Dock.Right);
                d.Children.Add(bs);
                _mTitle = _mArtist = null;
                return Module(d, new Thickness(8));
            }
            // 3 wide: art, words, pause and next; full width adds previous.
            if (z.Cols == 3) _prevBtn = null; // 3 wide: pause and next only
            var g = new Grid { VerticalAlignment = VerticalAlignment.Center };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            words.Margin = new Thickness(10, 0, 6, 0);
            var row = z.Cols == 4 ? Buttons(prev, play, next) : Buttons(play, next);
            Grid.SetColumn(words, 1); Grid.SetColumn(row, 2);
            g.Children.Add(_cover); g.Children.Add(words); g.Children.Add(row);
            return Module(g, new Thickness(12, 10, 10, 10));
        }

        if (z.Cols <= 2)
        {
            // 2 wide, 2 tall: art and buttons on top, then the words and how far along it is.
            _cover = Ui.RoundImage(44, 6, _coverBg);
            var top = new DockPanel { LastChildFill = false };
            top.Children.Add(_cover);
            var bs = Buttons(prev, play, next);
            bs.VerticalAlignment = VerticalAlignment.Top;
            DockPanel.SetDock(bs, System.Windows.Controls.Dock.Right);
            top.Children.Add(bs);
            var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            col.Children.Add(top);
            words.Margin = new Thickness(0, 7, 0, 0);
            col.Children.Add(words);
            col.Children.Add(Progress(false, new Thickness(0, 7, 0, 0)));
            return Module(col, new Thickness(10, 8, 10, 8));
        }

        if (z.Cols == 3 || z.Rows == 2)
        {
            // Big art beside the words, how far along, and the buttons.
            bool full = z.Cols == 4;
            _cover = Ui.RoundImage(full ? 112 : 92, 9, _coverBg);
            var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(full ? 14 : 12, 0, 0, 0) };
            col.Children.Add(words);
            col.Children.Add(Progress(full, new Thickness(0, 8, 0, 0)));
            var bs = new Grid { Margin = new Thickness(-4, 6, -4, 0) };
            if (full)
            {
                var row = Buttons(prev, play, next);
                row.HorizontalAlignment = HorizontalAlignment.Center;
                prev.Margin = new Thickness(0, 0, 10, 0); next.Margin = new Thickness(10, 0, 0, 0);
                bs.Children.Add(row);
            }
            else
            {
                bs.ColumnDefinitions.Add(new ColumnDefinition());
                bs.ColumnDefinitions.Add(new ColumnDefinition());
                bs.ColumnDefinitions.Add(new ColumnDefinition());
                prev.HorizontalAlignment = HorizontalAlignment.Left;
                play.HorizontalAlignment = HorizontalAlignment.Center;
                next.HorizontalAlignment = HorizontalAlignment.Right;
                Grid.SetColumn(play, 1); Grid.SetColumn(next, 2);
                bs.Children.Add(prev); bs.Children.Add(play); bs.Children.Add(next);
            }
            col.Children.Add(bs);
            var d = new DockPanel { VerticalAlignment = VerticalAlignment.Center };
            d.Children.Add(_cover);
            d.Children.Add(col);
            return Module(d, new Thickness(12, 10, 12, 10));
        }

        // Full width, 3 tall: art beside the words and where it's playing, then how far along, then big buttons.
        _cover = Ui.RoundImage(96, 9, _coverBg);
        var info = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 0, 0) };
        info.Children.Add(words);
        var srcRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 6, 0, 0) };
        var spk = Icons.Line(Icons.VolumeLoud, 11, _sub, 1.8);
        spk.VerticalAlignment = VerticalAlignment.Center;
        spk.Margin = new Thickness(0, 0, 5, 0);
        _mediaSource = Ui.Text("", _sub, 10.5);
        _mediaSource.TextTrimming = TextTrimming.CharacterEllipsis;
        _mediaSource.MaxWidth = 170;
        srcRow.Children.Add(spk);
        srcRow.Children.Add(_mediaSource);
        info.Children.Add(srcRow);
        var head = new DockPanel();
        head.Children.Add(_cover);
        head.Children.Add(info);

        prev = RoundButton(Icons.Fill(Icons.Prev, 18, _fg), "Previous", () => _hub.Media.Previous(), 36);
        next = RoundButton(Icons.Fill(Icons.Next, 18, _fg), "Next", () => _hub.Media.Next(), 36);
        _playSize = 18;
        _playFg = Theme.Brush(Color.FromRgb(0x1E, 0x1E, 0x24));
        play = RoundButton(Icons.Fill(Icons.Pause, 18, _playFg), "Play or pause", () => _hub.Media.PlayPause(), 42, Brushes.White);
        _prevBtn = prev; _playBtn = play; _nextBtn = next;
        prev.Margin = new Thickness(0, 0, 22, 0); next.Margin = new Thickness(22, 0, 0, 0);
        var big3 = Buttons(prev, play, next);
        big3.HorizontalAlignment = HorizontalAlignment.Center;
        big3.Margin = new Thickness(0, 8, 0, 0);

        var all = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        all.Children.Add(head);
        all.Children.Add(Progress(true, new Thickness(0, 10, 0, 0)));
        all.Children.Add(big3);
        return Module(all, new Thickness(12, 10, 12, 10));
    }

    /// <summary>How far along the song is: a thin bar (click to jump, where the app allows it), with the times under it.</summary>
    private FrameworkElement Progress(bool times, Thickness margin)
    {
        var track = new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = _circleOff, VerticalAlignment = VerticalAlignment.Center };
        _progressFill = new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = _fg, HorizontalAlignment = HorizontalAlignment.Left, Width = 0, VerticalAlignment = VerticalAlignment.Center };
        var bar = new Grid { Height = 10, Background = Brushes.Transparent };
        bar.Children.Add(track);
        bar.Children.Add(_progressFill);
        bar.SizeChanged += (_, _) => ShowProgress();
        bar.MouseLeftButtonDown += (_, e) => e.Handled = true;
        bar.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            var w = _hub.Media;
            if (!w.HasMedia || !w.CanSeek || w.Duration <= TimeSpan.Zero || bar.ActualWidth <= 0) return;
            w.Seek(TimeSpan.FromSeconds(w.Duration.TotalSeconds * Math.Clamp(e.GetPosition(bar).X / bar.ActualWidth, 0, 1)));
            ShowProgress();
        };
        _progressBar = bar;
        if (!times) { bar.Margin = margin; return bar; }
        _timeNow = Ui.Text("", _sub, 10);
        _timeLeft = Ui.Text("", _sub, 10);
        _timeLeft.HorizontalAlignment = HorizontalAlignment.Right;
        var t = new Grid { Margin = new Thickness(0, 1, 0, 0) };
        t.Children.Add(_timeNow);
        t.Children.Add(_timeLeft);
        var sp = new StackPanel { Margin = margin };
        sp.Children.Add(bar);
        sp.Children.Add(t);
        return sp;
    }

    private void ShowProgress()
    {
        if (_closed || _progressFill == null || _progressBar == null) return;
        var w = _hub.Media;
        bool known = w.HasMedia && w.Duration > TimeSpan.Zero;
        var at = known ? w.LivePosition : TimeSpan.Zero;
        if (known && at > w.Duration) at = w.Duration;
        double frac = known ? at.TotalSeconds / w.Duration.TotalSeconds : 0;
        _progressFill.Width = Math.Max(0, _progressBar.ActualWidth * Math.Clamp(frac, 0, 1));
        _progressBar.Cursor = known && w.CanSeek ? Cursors.Hand : Cursors.Arrow;
        if (_timeNow != null) _timeNow.Text = known ? Clock(at) : "";
        if (_timeLeft != null) _timeLeft.Text = known ? "-" + Clock(w.Duration - at) : "";
    }

    private static string Clock(TimeSpan t) =>
        t.TotalHours >= 1 ? $"{(int)t.TotalHours}:{t.Minutes:00}:{t.Seconds:00}" : $"{(int)t.TotalMinutes}:{t.Seconds:00}";

    private void ShowSource()
    {
        if (_mediaSource == null) return;
        _mediaSource.Text = _hub.Media.HasMedia ? SourceLine() : "";
        if (_mediaSource.Parent is FrameworkElement row)
            row.Visibility = _mediaSource.Text.Length == 0 ? Visibility.Hidden : Visibility.Visible;
    }

    /// <summary>"Spotify · Headphones": the app that's playing, and where the sound goes.</summary>
    private string SourceLine()
    {
        string app = AppName(_hub.Media.Source);
        string? output = _lastOutputs.FirstOrDefault(d => d.Id == _lastDefault)?.Name;
        return string.Join(" · ", new[] { app, output }.Where(x => !string.IsNullOrWhiteSpace(x)));
    }

    /// <summary>A readable name from the app id Windows gives ("Spotify.exe", "SpotifyAB.SpotifyMusic_…!Spotify").</summary>
    internal static string AppName(string id)
    {
        if (string.IsNullOrWhiteSpace(id)) return "";
        string n = id.Contains('!') ? id[(id.LastIndexOf('!') + 1)..] : id;
        n = System.IO.Path.GetFileName(n.Replace('/', '\\'));
        if (n.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) n = n[..^4];
        if (n.Contains('.')) n = n[(n.LastIndexOf('.') + 1)..];
        return n.Length > 0 ? char.ToUpperInvariant(n[0]) + n[1..] : "";
    }

    // ───────────────────────── the way into Edit mode ─────────────────────────

    private FrameworkElement EditButton()
    {
        var icon = Icons.Line(PencilIcon, 12, _sub, 2);
        icon.VerticalAlignment = VerticalAlignment.Center;
        icon.Margin = new Thickness(0, 0, 5, 0);
        var text = Ui.Text("Edit", _sub, 11.5);
        text.VerticalAlignment = VerticalAlignment.Center;
        var row = new StackPanel { Orientation = Orientation.Horizontal };
        row.Children.Add(icon);
        row.Children.Add(text);
        var b = new Border
        {
            CornerRadius = new CornerRadius(10), Padding = new Thickness(9, 3, 10, 4), Background = Brushes.Transparent, Child = row,
            HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 6, 0, -1), Cursor = Cursors.Arrow,
        };
        b.MouseEnter += (_, _) => b.Background = _faint;
        b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
        Click(b, () => EnterEdit(null));
        Ui.AutomationName(b, "Edit Control Center");
        return b;
    }

    /// <summary>A tile's right-click menu: into Edit mode with it picked, or hide it straight away.</summary>
    private void TileMenu(FrameworkElement tile, string id)
    {
        tile.MouseRightButtonUp += (_, e) =>
        {
            e.Handled = true;
            var name = M.Find(id)?.Name ?? id;
            var m = new GlassMenu(_t, _blur, 220) { KeepsParent = true };
            m.Item("Edit Control Center", PencilIcon, () => EnterEdit(id));
            if (id == "wifi" && _hub.Settings.ControlCenterLists) m.Item("Wi-Fi networks…", null, OpenWifiList);
            if (id == "bluetooth" && _hub.Settings.ControlCenterLists) m.Item("Bluetooth devices…", null, OpenBluetoothList);
            m.Separator();
            m.Item("Hide " + name, MinusIcon, () => Hide(id));
            var p = tile.PointToScreen(e.GetPosition(tile));
            m.Open((int)Math.Round(p.X), (int)Math.Round(p.Y), above: false, _scale, parent: _m);
        };
    }

    private void EnterEdit(string? select)
    {
        if (_closed) return;
        LeavePage();
        _editing = true;
        _selected = select;
        Rebuild();
    }

    private void LeaveEdit()
    {
        _editing = false;
        _selected = null;
        _hub.Settings.Save();
        Rebuild();
    }

    private void Hide(string id)
    {
        var s = _hub.Settings;
        if (!s.ControlCenterHidden.Contains(id)) s.ControlCenterHidden.Add(id);
        if (_selected == id) _selected = null;
        s.Save();
        Rebuild();
    }

    // ───────────────────────── Edit mode ─────────────────────────

    private FrameworkElement EditHeader()
    {
        var box = new StackPanel { Margin = new Thickness(2, 0, 0, 12) };
        var title = Ui.Text("Edit Control Center", _fg, 13.5, FontWeights.SemiBold);
        title.VerticalAlignment = VerticalAlignment.Center;
        var done = new Border
        {
            CornerRadius = new CornerRadius(11), Padding = new Thickness(12, 3, 12, 4), Background = _accent, Cursor = Cursors.Arrow,
            Child = Ui.Text("Done", Brushes.White, 12, FontWeights.SemiBold), VerticalAlignment = VerticalAlignment.Center,
        };
        done.MouseEnter += (_, _) => done.Background = _onHover;
        done.MouseLeave += (_, _) => done.Background = _accent;
        Click(done, LeaveEdit);
        Ui.AutomationName(done, "Done");
        var reset = new Border
        {
            CornerRadius = new CornerRadius(11), Padding = new Thickness(10, 3, 10, 4), Background = Brushes.Transparent, Cursor = Cursors.Arrow,
            Child = Ui.Text("Reset", _sub, 12), VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 4, 0),
        };
        reset.MouseEnter += (_, _) => reset.Background = _faint;
        reset.MouseLeave += (_, _) => reset.Background = Brushes.Transparent;
        reset.ToolTip = "Back to the default tiles, sizes and order";
        Click(reset, () =>
        {
            var s = _hub.Settings;
            s.ControlCenterOrder = null;
            s.ControlCenterHidden.Clear();
            s.ControlCenterSizes.Clear();
            s.Save();
            _selected = null;
            Rebuild();
        });
        Ui.AutomationName(reset, "Reset to the default layout");
        var head = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(done, System.Windows.Controls.Dock.Right);
        DockPanel.SetDock(reset, System.Windows.Controls.Dock.Right);
        head.Children.Add(done);
        head.Children.Add(reset);
        head.Children.Add(title);
        box.Children.Add(head);
        box.Children.Add(SizeStrip());
        return box;
    }

    /// <summary>The picked tile's sizes (and, where it can be taller, its height); unpicked, how Edit mode works.</summary>
    private FrameworkElement SizeStrip()
    {
        var s = _hub.Settings;
        var strip = new StackPanel { Margin = new Thickness(0, 8, 0, 0), MinHeight = 24 };
        if (_selected == null || !_shown.Contains(_selected))
        {
            var hint = Ui.Text("Drag tiles to move them. Click one to change its size.", _sub, 11.5);
            hint.TextWrapping = TextWrapping.Wrap;
            strip.Children.Add(hint);
            return strip;
        }
        string id = _selected;
        var z = M.SizeOf(s, id);
        var widths = M.Widths(id);
        var row = new DockPanel { LastChildFill = true };
        var sizes = Segments(new[] { 1, 2, 3, 4 }, c => M.WidthName(c), c => c == z.Cols, c => widths.Contains(c),
            c => Resize(id, new TileSize(c, Math.Min(z.Rows, M.MaxRows(id, c)))), "Size");
        DockPanel.SetDock(sizes, System.Windows.Controls.Dock.Right);
        row.Children.Add(sizes);
        var name = Ui.Text(M.Find(id)?.Name ?? id, _fg, 12, FontWeights.SemiBold);
        name.VerticalAlignment = VerticalAlignment.Center;
        name.TextTrimming = TextTrimming.CharacterEllipsis;
        row.Children.Add(name);
        strip.Children.Add(row);
        int tallest = widths.Max(c => M.MaxRows(id, c));
        if (tallest > 1)
        {
            int max = M.MaxRows(id, z.Cols);
            var hrow = new DockPanel { LastChildFill = true, Margin = new Thickness(0, 6, 0, 0) };
            var heights = Segments(Enumerable.Range(1, tallest).ToArray(), r => r.ToString(), r => r == z.Rows, r => r <= max,
                r => Resize(id, new TileSize(z.Cols, r)), "Height");
            DockPanel.SetDock(heights, System.Windows.Controls.Dock.Right);
            hrow.Children.Add(heights);
            var lbl = Ui.Text("Height", _sub, 11.5);
            lbl.VerticalAlignment = VerticalAlignment.Center;
            hrow.Children.Add(lbl);
            strip.Children.Add(hrow);
        }
        return strip;
    }

    /// <summary>A pill of choices: the current one in the accent colour, ones this tile doesn't come in struck through.</summary>
    private FrameworkElement Segments(int[] values, Func<int, string> label, Func<int, bool> current, Func<int, bool> offered, Action<int> pick, string what)
    {
        var sp = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (int v in values)
        {
            bool cur = current(v), ok = offered(v);
            var t = Ui.Text(label(v), cur ? Brushes.White : ok ? _fg : _sub, 11.5, cur ? FontWeights.SemiBold : FontWeights.Normal);
            t.HorizontalAlignment = HorizontalAlignment.Center;
            if (!ok) { t.TextDecorations = TextDecorations.Strikethrough; t.Opacity = 0.55; }
            var b = new Border
            {
                MinWidth = 30, Padding = new Thickness(7, 2, 7, 3), CornerRadius = new CornerRadius(9), Child = t,
                Background = cur ? _accent : Brushes.Transparent, Cursor = ok && !cur ? Cursors.Arrow : null, Margin = new Thickness(1, 0, 1, 0),
            };
            if (ok && !cur)
            {
                b.MouseEnter += (_, _) => b.Background = _hoverBg;
                b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
                int pickV = v;
                Click(b, () => pick(pickV));
            }
            Ui.AutomationName(b, $"{what} {label(v)}{(cur ? ", chosen" : ok ? "" : ", not available")}");
            sp.Children.Add(b);
        }
        return new Border { CornerRadius = new CornerRadius(11), Background = _moduleBg, Padding = new Thickness(2), Child = sp };
    }

    private void Resize(string id, TileSize z)
    {
        M.SetSize(_hub.Settings, id, z);
        _hub.Settings.Save();
        Rebuild();
    }

    /// <summary>A tile in Edit mode: still, dashed round, with − to hide it; picked, an accent outline and a corner to drag.</summary>
    private FrameworkElement EditWrap(string id, FrameworkElement tile)
    {
        tile.IsHitTestVisible = false;
        tile.Opacity = 0.88;
        bool sel = id == _selected;
        var g = new Grid { Background = Brushes.Transparent, Cursor = Cursors.SizeAll };
        g.Children.Add(tile);
        var outline = new Rectangle
        {
            RadiusX = _radius + (sel ? 3 : 0), RadiusY = _radius + (sel ? 3 : 0), IsHitTestVisible = false,
            Stroke = sel ? _accent : Theme.Brush(Theme.WithAlpha(_t.Fg, 0.30)), StrokeThickness = sel ? 2 : 1,
            Margin = sel ? new Thickness(-3) : new Thickness(0),
        };
        if (!sel) outline.StrokeDashArray = new DoubleCollection { 4, 3 };
        g.Children.Add(outline);

        var name = M.Find(id)?.Name ?? id;
        var minus = new Border
        {
            Width = 20, Height = 20, CornerRadius = new CornerRadius(10), Background = Theme.Brush(Color.FromRgb(0x5A, 0x5A, 0x63)),
            HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(-7, -7, 0, 0),
            Child = Centered(Icons.Line(MinusIcon, 12, Brushes.White, 3)), Cursor = Cursors.Arrow, ToolTip = "Hide " + name,
        };
        Click(minus, () => Hide(id));
        Ui.AutomationName(minus, "Hide " + name);
        g.Children.Add(minus);

        if (sel)
        {
            var handle = new Ellipse
            {
                Width = 14, Height = 14, Fill = Brushes.White, Stroke = _accent, StrokeThickness = 3,
                HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(0, 0, -7, -7),
                Cursor = Cursors.SizeNWSE, ToolTip = "Drag to resize",
            };
            handle.MouseLeftButtonDown += (_, e) =>
            {
                e.Handled = true;
                if (_tiles == null) return;
                _resize = (g, id, M.SizeOf(_hub.Settings, id));
                _tiles.CaptureMouse();
            };
            g.Children.Add(handle);
        }

        g.MouseLeftButtonDown += (_, e) =>
        {
            e.Handled = true;
            if (_tiles == null) return;
            _press = (g, id, e.GetPosition(_tiles), e.GetPosition(g), tile);
            _tiles.CaptureMouse();
        };
        Ui.AutomationName(g, name + (sel ? ", picked" : ""));
        return g;
    }

    private static FrameworkElement Centered(FrameworkElement e)
    {
        e.HorizontalAlignment = HorizontalAlignment.Center;
        e.VerticalAlignment = VerticalAlignment.Center;
        return e;
    }

    // A press on a tile (it becomes a drag past a few pixels), or on the picked tile's corner.
    private (FrameworkElement el, string id, Point at, Point grab, FrameworkElement inner)? _press;
    private bool _dragging;
    private (FrameworkElement el, string id, TileSize from)? _resize;

    private void EditMove(object sender, MouseEventArgs e)
    {
        if (_tiles == null || !_tiles.IsMouseCaptured) return;
        var p = e.GetPosition(_tiles);
        if (_resize is { } rz)
        {
            // The corner snaps to the nearest width the tile comes in (and, for Now playing, height).
            var r = _tiles.RectOf(rz.el);
            if (r.IsEmpty) return;
            double step = _tiles.ColumnWidth + TileGrid.Gap;
            int want = (int)Math.Round((p.X - r.Left + TileGrid.Gap) / step);
            int cols = M.Widths(rz.id).OrderBy(c => Math.Abs(c - want)).ThenByDescending(c => c).First();
            int rows = Math.Clamp((int)Math.Round((p.Y - r.Top + TileGrid.Gap) / (TileGrid.RowH + TileGrid.Gap)), 1, M.MaxRows(rz.id, cols));
            var z = new TileSize(cols, rows);
            if (TileGrid.GetSpan(rz.el) != z)
                Slide.Reorder(_tiles.Children.Cast<UIElement>().ToList(), _tiles, null, () => TileGrid.SetSpan(rz.el, z));
            return;
        }
        if (_press is not { } pr) return;
        if (!_dragging)
        {
            if ((p - pr.at).Length < 4) return;
            _dragging = true;
            Panel.SetZIndex(pr.el, 10);
            Slide.Lift(pr.inner, true, 1.04);
        }
        bool overTray = OverTray(e);
        if (_tray != null) _tray.Background = overTray ? Theme.Brush(Theme.WithAlpha(_t.Accent, 0.18)) : _moduleBg;
        if (!overTray)
        {
            int to = _tiles.DropIndex(p, pr.el);
            if (to >= 0)
                Slide.Reorder(_tiles.Children.Cast<UIElement>().ToList(), _tiles, pr.el, () =>
                {
                    _tiles.Children.Remove(pr.el);
                    _tiles.Children.Insert(to, pr.el);
                });
        }
        var slot = Slide.Slot(pr.el, _tiles);
        Slide.Hold(pr.el, p.X - pr.grab.X - slot.X, p.Y - pr.grab.Y - slot.Y);
    }

    private void EditUp(object sender, MouseButtonEventArgs e)
    {
        e.Handled = true;
        var press = _press; var resize = _resize; bool dragged = _dragging;
        _press = null; _resize = null; _dragging = false;
        bool overTray = dragged && OverTray(e);
        if (_tiles?.IsMouseCaptured == true) _tiles.ReleaseMouseCapture();

        if (resize is { } rz)
        {
            var z = TileGrid.GetSpan(rz.el);
            if (z != rz.from) { _selected = rz.id; Resize(rz.id, z); }
            return;
        }
        if (press is not { } pr) return;
        if (!dragged)
        {
            _selected = _selected == pr.id ? null : pr.id;
            Rebuild();
            return;
        }
        if (overTray) { Hide(pr.id); return; }
        Slide.Lift(pr.inner, false, 1.04);
        Slide.Settle(pr.el);
        Panel.SetZIndex(pr.el, 0);
        SaveOrder();
    }

    /// <summary>The mouse was taken away mid-drag (another window, the card closing): put things back as they were saved.</summary>
    private void EditCancel()
    {
        if (_press == null && _resize == null) return;
        bool moved = _dragging || _resize != null;
        _press = null; _resize = null; _dragging = false;
        if (moved) _main.Dispatcher.BeginInvoke(new Action(Rebuild), DispatcherPriority.Background);
    }

    private bool OverTray(MouseEventArgs e)
    {
        if (_tray == null) return false;
        var q = e.GetPosition(_tray);
        return q.X >= 0 && q.Y >= 0 && q.X <= _tray.ActualWidth && q.Y <= _tray.ActualHeight;
    }

    /// <summary>The grid's order into the saved order; hidden tiles (and the battery on a desktop) keep their places.</summary>
    private void SaveOrder()
    {
        if (_tiles == null) return;
        var s = _hub.Settings;
        var inGrid = _tiles.Children.OfType<FrameworkElement>().Select(c => c.Tag as string).OfType<string>().ToList();
        var set = inGrid.ToHashSet();
        int k = 0;
        var order = M.Order(s).Select(id => set.Contains(id) ? inGrid[k++] : id).ToList();
        s.ControlCenterOrder = order.SequenceEqual(M.All.Select(m => m.Id)) ? null : order;
        s.Save();
    }

    /// <summary>The hidden tiles, to bring back with a click; a tile dropped here is hidden.</summary>
    private FrameworkElement HiddenTray()
    {
        var s = _hub.Settings;
        var box = new StackPanel { Margin = new Thickness(0, 12, 0, 0) };
        var cap = Ui.Text("Hidden", _sub, 11.5, FontWeights.SemiBold);
        cap.Margin = new Thickness(2, 0, 0, 6);
        box.Children.Add(cap);
        var wrap = new WrapPanel();
        var hidden = M.Order(s).Where(id => !M.Shown(s, id) && (id != "battery" || _hasBattery)).ToList();
        foreach (var id in hidden)
        {
            var m = M.Find(id)!;
            var row = new StackPanel { Orientation = Orientation.Horizontal };
            var plus = Icons.Line(MenuIcons.Plus, 11, _fg, 2.4);
            plus.VerticalAlignment = VerticalAlignment.Center;
            plus.Margin = new Thickness(0, 0, 6, 0);
            var ic = Icons.Line(m.Icon, 13, _fg, 1.8);
            ic.VerticalAlignment = VerticalAlignment.Center;
            ic.Margin = new Thickness(0, 0, 5, 0);
            var t = Ui.Text(m.Name, _fg, 11.5);
            t.VerticalAlignment = VerticalAlignment.Center;
            row.Children.Add(plus); row.Children.Add(ic); row.Children.Add(t);
            var chip = new Border
            {
                CornerRadius = new CornerRadius(12), Padding = new Thickness(8, 4, 10, 5), Margin = new Thickness(0, 0, 6, 6),
                Background = _circleOff, Child = row, Cursor = Cursors.Arrow,
            };
            chip.MouseEnter += (_, _) => chip.Background = _circleOffHover;
            chip.MouseLeave += (_, _) => chip.Background = _circleOff;
            string show = id;
            Click(chip, () =>
            {
                s.ControlCenterHidden.RemoveAll(x => x == show);
                s.Save();
                _selected = show;
                Rebuild();
            });
            Ui.AutomationName(chip, "Show " + m.Name);
            wrap.Children.Add(chip);
        }
        if (hidden.Count == 0)
        {
            var none = Ui.Text("Drag a tile here, or click its −, to hide it.", _sub, 11.5);
            none.TextWrapping = TextWrapping.Wrap;
            none.Margin = new Thickness(2, 2, 2, 8);
            wrap.Children.Add(none);
        }
        _tray = new Border { CornerRadius = new CornerRadius(_radius), Background = _moduleBg, Padding = new Thickness(8, 8, 2, 2), Child = wrap };
        box.Children.Add(_tray);
        return box;
    }
}
