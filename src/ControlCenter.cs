using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using M = BarDock.ControlCenterModules;

namespace BarDock;

/// <summary>
/// The Control Center card: drops from the right pill like the Background apps card. It's made of modules
/// (Wi-Fi, Bluetooth and Airplane mode as one block of rows, Do not disturb, Dark mode and Night light tiles,
/// the display's brightness, sound, what's playing, the battery and a way into Settings), in the order chosen in
/// Settings, two to a row where they're half width. It opens at once with what it knew last time, then reads the
/// real state in the background, and again every 2 seconds while it's open.
/// </summary>
internal sealed partial class ControlCenter
{
    private const double Width = 340, Gap = 8;

    public static ControlCenter? Open_ { get; private set; }
    public static DateTime ClosedAt { get; private set; } = DateTime.MinValue;

    private const string ChevronIcon = "M9 6l6 6-6 6";
    private const string ChevronDownIcon = "M6 9l6 6 6-6";
    private const string SlidersIcon = "M5 7h8M17 7h2M5 17h2M11 17h8M13 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M7 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0";

    // What the card knew when it last closed, so it opens showing that instead of dots.
    private static SwitchState _lastWifi, _lastBt, _lastAir, _lastDnd, _lastPower;
    private static string? _lastSsid;
    private static List<string> _lastBtNames = new();
    private static DateTime _btNamesAt = DateTime.MinValue;
    private static bool? _lastDark, _lastNight;
    private static int? _lastBright;
    private static List<AudioOutputs.Device> _lastOutputs = new();
    private static string? _lastDefault;

    private readonly Hub _hub;
    private readonly Theme _t;
    private readonly GlassMenu _m;
    private readonly Brush _fg, _sub, _accent, _onHover, _faint, _hoverBg, _moduleBg, _moduleHover, _circleOff, _circleOffHover;
    private readonly double _radius;
    private readonly HashSet<string> _shown;
    private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromSeconds(2) };
    // Made again when the grid is rebuilt (Edit mode), so not readonly.
    private Tile _wifi = null!, _bt = null!, _air = null!, _dnd = null!, _dark = null!, _night = null!, _power = null!;
    private Slider _display = null!, _sound = null!;
    private FrameworkElement? _displayBox;
    private TextBlock _outputName = null!;
    private readonly ContentControl _outputIcon = new() { Margin = new Thickness(0, 0, 5, 0), VerticalAlignment = VerticalAlignment.Center, Focusable = false, IsTabStop = false };
    private Path _outputChevron = null!;
    private StackPanel _outputList = null!;
    private readonly StackPanel _main = new() { Margin = new Thickness(5) };
    private readonly Border _page = new() { Visibility = Visibility.Collapsed };
    private bool _closed, _busy, _firstRead = true;
    private DateTime _brightSetAt = DateTime.MinValue, _volumeSetAt = DateTime.MinValue;

    private ControlCenter(Hub hub, bool blur)
    {
        _hub = hub; _t = hub.Theme;
        bool dark = _t.Fg.R > 128;
        _fg = Theme.Brush(_t.Fg); _sub = Theme.Brush(_t.Sub); _accent = Theme.Brush(_t.Accent);
        _onHover = Theme.Brush(Theme.Lerp(_t.Accent, Colors.White, 0.12));
        _faint = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.06));
        _hoverBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12));
        _moduleBg = Theme.Brush(Theme.WithAlpha(_t.Fg, dark ? 0.08 : 0.05));
        _moduleHover = Theme.Brush(Theme.WithAlpha(_t.Fg, dark ? 0.13 : 0.09));
        _circleOff = Theme.Brush(Theme.WithAlpha(_t.Fg, dark ? 0.14 : 0.09));
        _circleOffHover = Theme.Brush(Theme.WithAlpha(_t.Fg, dark ? 0.22 : 0.15));
        _radius = Math.Max(8, _t.CardRadius - 4);
        _m = new GlassMenu(_t, blur, Width);
        _blur = blur;
        var s = hub.Settings;
        _grid = s.ControlCenterGrid;
        _hasBattery = SystemStatus.Battery() != null;

        // Every switch exists (the lists and the bar's icons lean on Wi-Fi and Bluetooth); only the shown ones are placed.
        MakeParts(_grid);
        var ids = M.Visible(s);
        // A desktop PC has no battery to show.
        if (!_hasBattery) ids.Remove("battery");
        _shown = ids.ToHashSet();
        if (_grid) LayGrid();
        else Lay(ids);

        _m.AddContent(_main);
        _m.AddContent(_page);

        ShowLast();
        // Always listened to in the grid: Edit mode can bring Now playing back while the card is open.
        if (_grid || _shown.Contains("media")) { _hub.Media.Changed += ShowMedia; ShowMedia(); }
        _timer.Tick += (_, _) => Refresh();
        _mediaTimer.Tick += (_, _) => ShowProgress();
        _m.Closed += (_, _) =>
        {
            _closed = true;
            _timer.Stop();
            _mediaTimer.Stop();
            if (_editing) _hub.Settings.Save();
            _hub.Media.Changed -= ShowMedia;
            LeavePage();
            if (Open_ == this) Open_ = null;
            ClosedAt = DateTime.Now;
            Closed?.Invoke();
        };
    }

    public event Action? Closed;

    /// <summary>Make the switches, sliders and the sound output's chip, as tiles in the grid or as the classic layout's parts.</summary>
    private void MakeParts(bool grid)
    {
        bool lists = _hub.Settings.ControlCenterLists;
        TileKind Size(string id, TileKind classic)
        {
            if (!grid) return classic;
            var z = M.SizeOf(_hub.Settings, id);
            return z.Cols == 1 ? TileKind.Icon : z.Rows > 1 ? TileKind.Big : TileKind.Wide;
        }
        _wifi = new Tile(this, Size("wifi", TileKind.Row), "Wi-Fi", M.Find("wifi")!.Icon, null, ToggleWifi, lists ? OpenWifiList : null, "Show Wi-Fi networks");
        _bt = new Tile(this, Size("bluetooth", TileKind.Row), "Bluetooth", M.BluetoothIcon, null, ToggleBluetooth, lists ? OpenBluetoothList : null, "Show Bluetooth devices");
        _air = new Tile(this, Size("airplane", TileKind.Row), "Airplane mode", M.AirplaneIcon, null, ToggleAirplane);
        _dnd = new Tile(this, Size("dnd", TileKind.Wide), "Do not disturb", M.MoonIcon, null, ToggleDnd);
        _power = new Tile(this, Size("power", TileKind.Wide), "Low power mode", M.LowPowerIcon, null, ToggleLowPower);
        _dark = new Tile(this, Size("dark", TileKind.Small), "Dark mode", M.ContrastIcon, M.ContrastFill, ToggleDark);
        _night = new Tile(this, Size("night", TileKind.Small), "Night light", M.NightIcon, null, ToggleNight);
        _display = new Slider(this, M.SunIcon, v => { _brightSetAt = DateTime.Now; _lastBright = v; DisplayBrightness.Set(v); });
        _sound = new Slider(this, Icons.VolumeLoud, SetVolume);
        _outputName = Ui.Text("…", _sub, 11);
        _outputName.TextTrimming = TextTrimming.CharacterEllipsis;
        _outputName.MaxWidth = 170;
        _outputChevron = Icons.Line(ChevronDownIcon, 10, _sub, 2.4);
        _outputChevron.RenderTransformOrigin = new Point(0.5, 0.5);
        _outputChevron.RenderTransform = new RotateTransform(0);
        _outputChevron.Margin = new Thickness(5, 1, 0, 0);
        _outputList = new StackPanel { Visibility = Visibility.Collapsed, Margin = new Thickness(-4, 6, -4, 0) };
        _outputsKey = "";
    }

    /// <summary>Open the card under the bar, its right edge at <paramref name="rightPx"/> (screen pixels).</summary>
    /// <param name="wifiList">Open on the Wi-Fi networks (the bar's network icon), when the lists are on.</param>
    public static GlassMenu Show(Hub hub, bool blur, int rightPx, int topPx, double scale, bool wifiList = false)
    {
        var c = new ControlCenter(hub, blur);
        c._scale = scale;
        Open_ = c;
        c._m.Open(rightPx, topPx, above: false, scale, alignRight: true);
        c._timer.Start();
        c.Refresh();
        if (wifiList && hub.Settings.ControlCenterLists) c.OpenWifiList();
        return c._m;
    }

    public void Close() => _m.CloseMenu();

    /// <summary>The bar button's icon: two sliders.</summary>
    public static FrameworkElement BarIcon(Theme t) => Icons.Line(SlidersIcon, 16, Theme.Brush(t.Fg), 1.9);

    private static void Click(UIElement e, Action act)
    {
        e.MouseLeftButtonDown += (_, a) => a.Handled = true;
        e.MouseLeftButtonUp += (_, a) =>
        {
            a.Handled = true;
            try { act(); } catch (Exception ex) { Log.Write("control center: " + ex.Message); }
        };
    }

    // ───────────────────────── laying out the modules ─────────────────────────

    /// <summary>One piece of the layout: a full-width module, or a half-width block with its rough height.</summary>
    private sealed record Block(FrameworkElement El, bool Full, double H);

    private static bool IsRadio(string id) => id is "wifi" or "bluetooth" or "airplane";
    private static bool IsSmall(string id) => id is "dark" or "night";

    private void Lay(List<string> ids)
    {
        var blocks = new List<Block>();
        for (int i = 0; i < ids.Count; i++)
        {
            string id = ids[i];
            if (IsRadio(id))
            {
                // Radios next to each other share one block of rows.
                var rows = new List<Tile>();
                while (i < ids.Count && IsRadio(ids[i])) rows.Add(RadioTile(ids[i++]));
                i--;
                blocks.Add(new Block(ConnectBlock(rows), false, 20 + rows.Count * 30 + (rows.Count - 1) * 10));
            }
            else if (IsSmall(id))
            {
                // Two small tiles side by side make a half; one alone takes the half by itself.
                var a = SmallTile(id);
                if (i + 1 < ids.Count && IsSmall(ids[i + 1]))
                {
                    var b = SmallTile(ids[++i]);
                    var g = new Grid();
                    g.ColumnDefinitions.Add(new ColumnDefinition());
                    g.ColumnDefinitions.Add(new ColumnDefinition());
                    a.Box.Margin = new Thickness(0, 0, Gap / 2, 0);
                    b.Box.Margin = new Thickness(Gap / 2, 0, 0, 0);
                    Grid.SetColumn(b.Box, 1);
                    g.Children.Add(a.Box);
                    g.Children.Add(b.Box);
                    blocks.Add(new Block(g, false, 58));
                }
                else blocks.Add(new Block(a.Box, false, 58));
            }
            else
            {
                switch (id)
                {
                    case "dnd": blocks.Add(new Block(_dnd.Box, false, 50)); break;
                    case "power": blocks.Add(new Block(_power.Box, false, 50)); break;
                    case "display": blocks.Add(new Block(_displayBox = DisplayModule(), true, 0)); break;
                    case "sound": blocks.Add(new Block(SoundModule(), true, 0)); break;
                    case "media": blocks.Add(new Block(MediaModule(), true, 0)); break;
                    case "battery": blocks.Add(new Block(BatteryModule(), false, 48)); break;
                    case "settings": blocks.Add(new Block(SettingsModule(), false, 48)); break;
                }
            }
        }

        // Halves between full-width modules go into two columns, each into the shorter one, and the columns
        // stretch to the same height. A half on its own takes the whole width.
        var halves = new List<Block>();
        void Flush()
        {
            if (halves.Count == 1) Place(halves[0].El);
            else if (halves.Count > 1) Place(Columns(halves));
            halves.Clear();
        }
        foreach (var b in blocks)
        {
            if (b.Full) { Flush(); Place(b.El); }
            else halves.Add(b);
        }
        Flush();
        if (_main.Children.Count == 0)
        {
            var none = Ui.Text("Nothing to show: pick modules in BarDock’s settings.", _sub, 12);
            none.TextWrapping = TextWrapping.Wrap;
            none.Margin = new Thickness(6, 4, 6, 4);
            _main.Children.Add(none);
        }
    }

    private void Place(FrameworkElement el)
    {
        el.Margin = new Thickness(el.Margin.Left, _main.Children.Count == 0 ? 0 : Gap, el.Margin.Right, 0);
        _main.Children.Add(el);
    }

    private FrameworkElement Columns(List<Block> halves)
    {
        var cols = new[] { new List<Block>(), new List<Block>() };
        var h = new double[2];
        foreach (var b in halves)
        {
            int c = h[1] < h[0] ? 1 : 0;
            cols[c].Add(b);
            h[c] += b.H + Gap;
        }
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        for (int c = 0; c < 2; c++)
        {
            var col = new Grid { Margin = c == 0 ? new Thickness(0, 0, Gap / 2, 0) : new Thickness(Gap / 2, 0, 0, 0) };
            for (int r = 0; r < cols[c].Count; r++)
            {
                // The first stretches, so both columns end level.
                col.RowDefinitions.Add(new RowDefinition { Height = r == 0 ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
                var el = cols[c][r].El;
                el.Margin = new Thickness(el.Margin.Left, r == 0 ? 0 : Gap, el.Margin.Right, 0);
                el.VerticalAlignment = VerticalAlignment.Stretch;
                Grid.SetRow(el, r);
                col.Children.Add(el);
            }
            Grid.SetColumn(col, c);
            grid.Children.Add(col);
        }
        return grid;
    }

    private Tile RadioTile(string id) => id switch { "wifi" => _wifi, "bluetooth" => _bt, _ => _air };
    private Tile SmallTile(string id) => id == "dark" ? _dark : _night;

    private Border Module(UIElement child, Thickness pad) => new()
    {
        CornerRadius = new CornerRadius(_radius), Background = _moduleBg, Padding = pad, Child = child,
    };

    /// <summary>A module that does something when clicked: it lights up under the pointer.</summary>
    private Border Clickable(Border b, string name, Action act)
    {
        b.Cursor = Cursors.Arrow;
        b.MouseEnter += (_, _) => b.Background = _moduleHover;
        b.MouseLeave += (_, _) => b.Background = _moduleBg;
        Click(b, act);
        Ui.AutomationName(b, name);
        return b;
    }

    private TextBlock Title(string text) => Ui.Text(text, _fg, 12.5, FontWeights.SemiBold);

    private FrameworkElement ConnectBlock(List<Tile> rows)
    {
        var sp = new StackPanel();
        for (int i = 0; i < rows.Count; i++)
        {
            rows[i].Box.Margin = new Thickness(0, i == 0 ? 0 : 10, 0, 0);
            sp.Children.Add(rows[i].Box);
        }
        return Module(sp, new Thickness(10));
    }

    private FrameworkElement DisplayModule()
    {
        var sp = new StackPanel();
        sp.Children.Add(Title("Display"));
        _display.Track.Margin = new Thickness(0, 8, 0, 0);
        sp.Children.Add(_display.Track);
        var b = Module(sp, new Thickness(12, 10, 12, 12));
        b.Visibility = Visibility.Collapsed; // until a brightness to set is found
        return b;
    }

    private FrameworkElement SoundModule(double nameMax = 170, bool grid = false)
    {
        _outputName.MaxWidth = nameMax;
        var chipRow = new StackPanel { Orientation = Orientation.Horizontal };
        chipRow.Children.Add(_outputIcon);
        chipRow.Children.Add(_outputName);
        chipRow.Children.Add(_outputChevron);
        var normal = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.10));
        var hover = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.17));
        var chip = new Border
        {
            CornerRadius = new CornerRadius(10), Background = normal, Padding = grid ? new Thickness(8, 2, 7, 2) : new Thickness(8, 3, 7, 3), Child = chipRow,
            Cursor = Cursors.Arrow, VerticalAlignment = VerticalAlignment.Center,
        };
        chip.MouseEnter += (_, _) => chip.Background = hover;
        chip.MouseLeave += (_, _) => chip.Background = normal;
        Click(chip, ToggleOutputs);
        Ui.AutomationName(chip, "Sound output");
        var head = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(chip, System.Windows.Controls.Dock.Right);
        head.Children.Add(chip);
        var title = Title("Sound");
        title.VerticalAlignment = VerticalAlignment.Center;
        head.Children.Add(title);

        var sp = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        sp.Children.Add(head);
        _sound.Track.Margin = new Thickness(0, grid ? 6 : 8, 0, 0);
        sp.Children.Add(_sound.Track);
        sp.Children.Add(_outputList);
        return Module(sp, grid ? new Thickness(12, 8, 12, 8) : new Thickness(12, 10, 12, 12));
    }

    // ── now playing ──

    private Border? _cover;
    private TextBlock? _mediaTitle, _mediaArtist;
    private Border? _playBtn, _nextBtn;
    private Brush? _coverBg;

    private FrameworkElement MediaModule()
    {
        _coverBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12));
        _cover = Ui.RoundImage(44, 8, _coverBg);
        _mediaTitle = Ui.Text("Not playing", _fg, 12.5, FontWeights.SemiBold);
        _mediaTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        _mediaArtist = Ui.Text("", _sub, 11);
        _mediaArtist.TextTrimming = TextTrimming.CharacterEllipsis;
        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 6, 0) };
        text.Children.Add(_mediaTitle);
        text.Children.Add(_mediaArtist);
        _playBtn = RoundButton(Icons.Fill(Icons.Pause, 16, _fg), "Play or pause", () => _hub.Media.PlayPause());
        _nextBtn = RoundButton(Icons.Fill(Icons.Next, 15, _fg), "Next", () => _hub.Media.Next());

        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(text, 1); Grid.SetColumn(_playBtn, 2); Grid.SetColumn(_nextBtn, 3);
        g.Children.Add(_cover); g.Children.Add(text); g.Children.Add(_playBtn); g.Children.Add(_nextBtn);
        return Module(g, new Thickness(10));
    }

    private Border RoundButton(UIElement icon, string name, Action act, double size = 30, Brush? fill = null)
    {
        if (icon is FrameworkElement fe) { fe.HorizontalAlignment = HorizontalAlignment.Center; fe.VerticalAlignment = VerticalAlignment.Center; }
        var normal = fill ?? Brushes.Transparent;
        var b = new Border
        {
            Width = size, Height = size, CornerRadius = new CornerRadius(size / 2), Background = normal, Child = icon,
            Cursor = Cursors.Arrow, VerticalAlignment = VerticalAlignment.Center,
        };
        // A filled button (the big pause) dims a little under the pointer instead.
        b.MouseEnter += (_, _) => { if (fill == null) b.Background = _hoverBg; else b.Opacity = 0.85; };
        b.MouseLeave += (_, _) => { if (fill == null) b.Background = normal; else b.Opacity = 1; };
        Click(b, act);
        Ui.AutomationName(b, name);
        return b;
    }

    private void ShowMedia()
    {
        if (_closed || _cover == null) return;
        var w = _hub.Media;
        bool has = w.HasMedia;
        string title = has && !string.IsNullOrWhiteSpace(w.Title) ? w.Title : "Not playing", artist = has ? w.Artist : "";
        if (_mediaTitle != null) _mediaTitle.Text = title;
        if (_mTitle != null) _mTitle.Text = title;
        if (_mediaArtist != null)
        {
            _mediaArtist.Text = artist;
            _mediaArtist.Visibility = string.IsNullOrEmpty(artist) ? Visibility.Collapsed : Visibility.Visible;
        }
        if (_mArtist != null)
        {
            _mArtist.Text = artist;
            _mArtist.Visibility = string.IsNullOrEmpty(artist) ? Visibility.Collapsed : Visibility.Visible;
        }
        ShowSource();
        ShowProgress();
        var cover = has ? w.Cover : null;
        Ui.SetImage(_cover, cover, _coverBg!);
        if (cover == null)
        {
            var note = Icons.Line(Icons.Music, Math.Max(18, Math.Round(_cover.Width * 0.36)), _sub, 1.8);
            note.HorizontalAlignment = HorizontalAlignment.Center;
            note.VerticalAlignment = VerticalAlignment.Center;
            _cover.Child = note;
        }
        else _cover.Child = null;
        if (_playBtn == null) return;
        var play = Icons.Fill(has && w.IsPlaying ? Icons.Pause : Icons.Play, _playSize, _playFg ?? _fg);
        play.HorizontalAlignment = HorizontalAlignment.Center;
        play.VerticalAlignment = VerticalAlignment.Center;
        _playBtn.Child = play;
        Ui.AutomationName(_playBtn, has && w.IsPlaying ? "Pause" : "Play");
        foreach (var b in new[] { _playBtn, _nextBtn, _prevBtn })
        {
            if (b == null) continue;
            b.Opacity = has ? 1 : 0.35;
            b.IsHitTestVisible = has;
        }
    }

    // ── battery and settings ──

    private Border? _batteryIcon;
    private TextBlock? _batteryPct, _batteryLeft;

    private FrameworkElement BatteryModule()
    {
        _batteryIcon = new Border { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 9, 0) };
        _batteryPct = Ui.Text("…", _fg, 11.5, FontWeights.SemiBold);
        _batteryLeft = Ui.Text("", _sub, 11);
        _batteryLeft.TextTrimming = TextTrimming.CharacterEllipsis;
        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        text.Children.Add(_batteryPct);
        text.Children.Add(_batteryLeft);
        var row = new DockPanel { VerticalAlignment = VerticalAlignment.Center };
        row.Children.Add(_batteryIcon);
        row.Children.Add(text);
        ShowBattery();
        return Clickable(Module(row, new Thickness(10, 9, 10, 9)), "Battery", () => { Close(); SystemControls.OpenUri("ms-settings:batterysaver"); });
    }

    private void ShowBattery()
    {
        if (_batteryIcon == null || SystemStatus.Battery() is not { } battery) return;
        var (pct, plugged) = battery;
        _batteryIcon.Child = Icons.Battery(pct, plugged && pct < 100, _fg, _accent);
        _batteryPct!.Text = pct + "%";
        _batteryLeft!.Text = BatteryCard.Note(pct, plugged);
    }

    private FrameworkElement SettingsModule()
    {
        var icon = Icons.Line(MenuIcons.Gear, 17, _fg, 1.8);
        icon.VerticalAlignment = VerticalAlignment.Center;
        icon.Margin = new Thickness(0, 0, 9, 0);
        var text = Ui.Text("Settings", _fg, 11.5, FontWeights.SemiBold);
        text.VerticalAlignment = VerticalAlignment.Center;
        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        row.Children.Add(icon);
        row.Children.Add(text);
        var b = Clickable(Module(row, new Thickness(10, 9, 10, 9)), "Windows Settings", () => { Close(); SystemControls.OpenUri("ms-settings:"); });
        b.ToolTip = "Windows Settings";
        return b;
    }

    // ───────────────────────── reading the state ─────────────────────────

    private void ShowLast()
    {
        ShowWifi(_lastWifi, _lastSsid);
        ShowBluetooth(_lastBt);
        ShowSimple(_air, _lastAir);
        ShowSimple(_dnd, _lastDnd);
        ShowSimple(_power, _lastPower);
        ShowBool(_dark, _lastDark);
        ShowNight(_lastNight);
        if (_lastBright is int b && _displayBox != null && DisplayBrightness.Found is DisplayBrightness.Source.Laptop or DisplayBrightness.Source.Monitor)
        {
            _display.Value = b;
            _displayBox.Visibility = Visibility.Visible;
        }
        ShowVolume();
        ShowOutputs(_lastOutputs, _lastDefault);
    }

    private sealed record Reading(string? Ssid, bool? Dark, bool? Night, int? Bright, bool BrightRead, SwitchState Air, SwitchState Dnd, SwitchState Power);

    private async void Refresh()
    {
        if (_busy || _closed) return;
        _busy = true;
        try
        {
            ShowVolume();
            ShowBattery();
            bool probe = _firstRead;
            _firstRead = false;
            // An external monitor's brightness is read only when the card opens: DDC is slow, and nothing
            // else changes it behind our back the way a laptop's brightness keys do.
            bool readBright = _displayBox != null && (probe || DisplayBrightness.Found == DisplayBrightness.Source.Laptop)
                              && (DateTime.Now - _brightSetAt).TotalSeconds > 2 && !_display.Dragging;
            bool air = _shown.Contains("airplane") && !_air.Held, dnd = _shown.Contains("dnd") && !_dnd.Held, power = _shown.Contains("power") && !_power.Held;
            bool fake = WifiNetworks.Fake;
            // The test aid keeps whatever was last switched.
            SwitchState fakeAir = _lastAir == SwitchState.Unknown ? SwitchState.Off : _lastAir, fakeDnd = _lastDnd == SwitchState.Unknown ? SwitchState.Off : _lastDnd;
            var radios = SystemControls.RadiosAsync();
            // Which devices are connected, for the Bluetooth row: when the card opens, then every 6 seconds.
            var names = _shown.Contains("bluetooth") && !_bt.Held && (probe || (DateTime.Now - _btNamesAt).TotalSeconds >= 6)
                ? BtDevices.ConnectedNamesAsync() : null;
            var rest = Task.Run(() =>
            {
                string? ssid = SystemControls.WifiName();
                bool? dark = SystemControls.DarkMode();
                bool? night = SystemControls.NightLight();
                int? bright = readBright ? DisplayBrightness.Read(probe) : null;
                var a = !air ? SwitchState.Unknown : fake ? fakeAir : QuickToggles.Airplane();
                var d = !dnd ? SwitchState.Unknown : fake ? fakeDnd : QuickToggles.DoNotDisturb();
                var p = !power ? SwitchState.Unknown : PowerMode.Get() is not { } pm ? SwitchState.Unavailable
                    : pm == PowerMode.Mode.Efficiency ? SwitchState.On : SwitchState.Off;
                return new Reading(ssid, dark, night, bright, readBright, a, d, p);
            });
            var (wifi, bt) = await radios;
            var r = await rest;
            if (_closed) return;
            // The lists' test aid pretends both radios are there and on.
            if (WifiNetworks.Fake) { wifi = bt = SwitchState.On; r = r with { Ssid = "Home" }; }

            _lastWifi = wifi; _lastBt = bt; _lastSsid = r.Ssid;
            ShowWifi(wifi, r.Ssid);
            if (names != null && await names is { } found && !_closed) { _lastBtNames = found; _btNamesAt = DateTime.Now; }
            if (_closed) return;
            ShowBluetooth(bt);
            PaintSwitch(); // an open list's own switch follows too
            if (r.Air != SwitchState.Unknown) { _lastAir = r.Air; ShowSimple(_air, r.Air); }
            if (r.Dnd != SwitchState.Unknown) { _lastDnd = r.Dnd; ShowSimple(_dnd, r.Dnd); }
            if (r.Power != SwitchState.Unknown) { _lastPower = r.Power; ShowSimple(_power, r.Power); }
            _lastDark = r.Dark; ShowBool(_dark, r.Dark);
            _lastNight = r.Night; ShowNight(r.Night);

            if (_displayBox != null)
            {
                bool hasDisplay = DisplayBrightness.Found is DisplayBrightness.Source.Laptop or DisplayBrightness.Source.Monitor;
                if (r.BrightRead && r.Bright is int b && (DateTime.Now - _brightSetAt).TotalSeconds > 2 && !_display.Dragging)
                {
                    _display.Value = b;
                    _lastBright = b;
                }
                var vis = hasDisplay || _editing ? Visibility.Visible : Visibility.Collapsed;
                if (_displayBox.Visibility != vis) { _displayBox.Visibility = vis; _m.Relayout(); }
            }

            // On this thread, like the volume: Windows' audio objects used from two threads at once stop casting.
            var (outs, def) = AudioOutputs.List();
            _lastOutputs = outs; _lastDefault = def;
            ShowOutputs(outs, def);
        }
        catch (Exception ex) { SystemControls.LogOnce("control center refresh", ex); }
        finally { _busy = false; }
    }

    private void ShowWifi(SwitchState s, string? ssid)
    {
        string status = s switch
        {
            SwitchState.Unknown => "…",
            SwitchState.Unavailable => "Not available",
            SwitchState.Off => "Off",
            _ => ssid ?? "Not connected",
        };
        _wifi.Show(s, status);
    }

    /// <summary>Bluetooth's row: the connected device's name when it's on (and how many more), like macOS.</summary>
    private void ShowBluetooth(SwitchState s)
    {
        if (s == SwitchState.On && _pending.Values.Where(p => p.connect).Select(p => p.name).FirstOrDefault() is { } connecting)
            _bt.Show(s, "Connecting to " + connecting + "…");
        else if (s == SwitchState.On && _lastBtNames.Count > 0)
            _bt.Show(s, _lastBtNames[0] + (_lastBtNames.Count > 1 ? $" +{_lastBtNames.Count - 1}" : ""));
        else ShowSimple(_bt, s);
    }

    private static void ShowSimple(Tile tile, SwitchState s)
    {
        tile.Show(s, s switch { SwitchState.Unknown => "…", SwitchState.Unavailable => "Not available", SwitchState.On => "On", _ => "Off" });
    }

    private static void ShowBool(Tile tile, bool? on) =>
        ShowSimple(tile, on switch { true => SwitchState.On, false => SwitchState.Off, null => SwitchState.Unknown });

    private void ShowNight(bool? on)
    {
        // A stored state BarDock can't read: the switch opens Settings instead.
        if (on == null && !_firstRead) _night.Show(SwitchState.Off, "Open in Settings");
        else ShowBool(_night, on);
    }

    // ───────────────────────── switching ─────────────────────────

    private async void ToggleWifi() => await ToggleRadio(_wifi, true, "ms-settings:network-wifi");
    private async void ToggleBluetooth() => await ToggleRadio(_bt, false, "ms-settings:bluetooth");

    private async Task ToggleRadio(Tile tile, bool wifi, string settings)
    {
        if (tile.State == SwitchState.Unavailable) { Close(); SystemControls.OpenUri(settings); return; }
        if (tile.State == SwitchState.Unknown) return;
        bool on = tile.State != SwitchState.On;
        tile.Hold(on ? SwitchState.On : SwitchState.Off, on ? (wifi ? "Not connected" : "On") : "Off");
        bool ok = await SystemControls.SetRadioAsync(wifi, on);
        if (!wifi) _btNamesAt = DateTime.MinValue; // look again for what reconnects
        if (_closed) return;
        tile.Release();
        if (!ok) { Close(); SystemControls.OpenUri(settings); return; }
        Refresh();
        RadioSwitched(wifi);
    }

    /// <summary>Switch one of the quick toggles that may have no way in from here (then Settings opens).</summary>
    private async void ToggleQuick(Tile tile, Func<bool, bool> set, string settings, Action<SwitchState> remember)
    {
        if (tile.State == SwitchState.Unavailable) { Close(); SystemControls.OpenUri(settings); return; }
        if (tile.State == SwitchState.Unknown) return;
        bool on = tile.State != SwitchState.On;
        var now = on ? SwitchState.On : SwitchState.Off;
        tile.Hold(now, on ? "On" : "Off");
        bool ok = WifiNetworks.Fake || await Task.Run(() => set(on));
        if (_closed) return;
        tile.Release();
        if (!ok) { Close(); SystemControls.OpenUri(settings); return; }
        remember(now);
        if (WifiNetworks.Fake) tile.Show(now, on ? "On" : "Off");
        Refresh();
    }

    private void ToggleAirplane() => ToggleQuick(_air, QuickToggles.SetAirplane, "ms-settings:network-airplanemode", s => _lastAir = s);
    private void ToggleDnd() => ToggleQuick(_dnd, QuickToggles.SetDoNotDisturb, "ms-settings:notifications", s => _lastDnd = s);
    // On: Windows' "Best power efficiency"; off: back to Balanced.
    private void ToggleLowPower() => ToggleQuick(_power, on => PowerMode.Set(on ? PowerMode.Mode.Efficiency : PowerMode.Mode.Balanced),
        "ms-settings:powersleep", s => _lastPower = s);

    private async void ToggleDark()
    {
        if (_dark.State == SwitchState.Unknown) return;
        bool dark = _dark.State != SwitchState.On;
        _dark.Hold(dark ? SwitchState.On : SwitchState.Off, dark ? "On" : "Off");
        await Task.Run(() => SystemControls.SetDarkMode(dark));
        _lastDark = dark;
        if (_closed) return;
        _dark.Release();
        Refresh();
    }

    private async void ToggleNight()
    {
        if (_night.State == SwitchState.Unknown) return;
        bool on = _night.State != SwitchState.On;
        _night.Hold(on ? SwitchState.On : SwitchState.Off, on ? "On" : "Off");
        bool ok = await Task.Run(() => SystemControls.SetNightLight(on));
        if (_closed) return;
        _night.Release();
        if (!ok) { Close(); SystemControls.OpenUri("ms-settings:nightlight"); return; }
        _lastNight = on;
        Refresh();
    }

    // ───────────────────────── sound ─────────────────────────

    private void ShowVolume()
    {
        if (_sound.Dragging || (DateTime.Now - _volumeSetAt).TotalSeconds < 1) return;
        try
        {
            int level = _hub.Audio.Level;
            bool muted = _hub.Audio.Muted;
            _sound.Track.Opacity = level < 0 ? 0.5 : 1;
            _sound.Value = Math.Max(0, level);
            _sound.SetIcon(VolumeIcon(Math.Max(0, level), muted));
        }
        catch (Exception ex) { SystemControls.LogOnce("control center volume", ex); }
    }

    private void SetVolume(int v)
    {
        _volumeSetAt = DateTime.Now;
        try
        {
            _hub.Audio.Level = v;
            if (v == 0 && !_hub.Audio.Muted) _hub.Audio.Muted = true;
            _sound.SetIcon(VolumeIcon(v, v == 0));
        }
        catch (Exception ex) { SystemControls.LogOnce("control center volume set", ex); }
    }

    /// <summary>The kind of output the sound goes to, if the sound icon is to show it.</summary>
    private AudioOutputs.Kind OutputKind(string? id = null) =>
        _hub.Settings.SoundOutputIcon && _lastOutputs.FirstOrDefault(d => d.Id == (id ?? _lastDefault)) is { } d ? d.Kind : AudioOutputs.Kind.Speakers;

    private string VolumeIcon(int level, bool muted) => AudioOutputs.Icon(OutputKind(), level, muted);

    private string _outputsKey = "";

    private void ShowOutputs(List<AudioOutputs.Device> list, string? def)
    {
        var current = list.FirstOrDefault(d => d.Id == def);
        _outputName.Text = current?.Name ?? (_firstRead ? "…" : "None");
        var kind = OutputKind(def);
        _outputIcon.Content = current == null || kind == AudioOutputs.Kind.Speakers ? null : Icons.Line(AudioOutputs.Icon(kind, 100, false), 12, _sub, 1.6);
        if (!_sound.Dragging) ShowVolume();
        _outputName.ToolTip = current?.Name;
        ShowSource();
        string key = def + "|" + _hub.Settings.SoundOutputIcon + "|" + string.Join("|", list.Select(d => d.Id + "=" + d.Name + "=" + d.Kind));
        if (key == _outputsKey) return;
        _outputsKey = key;
        _outputList.Children.Clear();
        foreach (var d in list) _outputList.Children.Add(OutputRow(d, d.Id == def));
        if (_outputList.Visibility == Visibility.Visible) _m.Relayout();
    }

    private UIElement OutputRow(AudioOutputs.Device d, bool isDefault)
    {
        // Like the canvas: the device's icon, its name, and a tick on the one playing.
        bool icons = _hub.Settings.SoundOutputIcon;
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        if (icons)
        {
            var ic = Icons.Line(AudioOutputs.Icon(d.Kind, 100, false), 14, isDefault ? _fg : _sub, 1.6);
            ic.HorizontalAlignment = HorizontalAlignment.Center;
            g.Children.Add(ic);
        }
        if (isDefault)
        {
            var tick = Icons.Line(MenuIcons.Check, 13, _fg, 2.2);
            tick.HorizontalAlignment = HorizontalAlignment.Center;
            if (icons) { tick.Margin = new Thickness(6, 0, 0, 0); Grid.SetColumn(tick, 2); }
            g.Children.Add(tick);
        }
        var name = Ui.Text(d.Name, _fg, 12);
        name.TextTrimming = TextTrimming.CharacterEllipsis;
        name.Margin = new Thickness(6, 0, 0, 0);
        Grid.SetColumn(name, 1);
        g.Children.Add(name);
        var row = new Border { CornerRadius = new CornerRadius(7), Padding = new Thickness(6, 5, 8, 5), Background = Brushes.Transparent, Child = g };
        row.MouseEnter += (_, _) => row.Background = _hoverBg;
        row.MouseLeave += (_, _) => row.Background = Brushes.Transparent;
        Ui.AutomationName(row, d.Name);
        System.Windows.Automation.AutomationProperties.SetItemStatus(row, isDefault ? "on" : "off");
        Click(row, async () =>
        {
            if (isDefault) return;
            _outputName.Text = d.Name;
            await AudioOutputs.SetDefaultAsync(d.Id);
            if (!_closed) Refresh();
        });
        return row;
    }

    private void ToggleOutputs()
    {
        bool open = _outputList.Visibility != Visibility.Visible;
        _outputList.Visibility = open ? Visibility.Visible : Visibility.Collapsed;
        Ui.Animate(_outputChevron.RenderTransform, RotateTransform.AngleProperty, open ? 180 : 0, 160);
        _m.Relayout();
    }

    // ───────────────────────── one switch ─────────────────────────

    /// <summary>Row: a round switch and its name, in the connectivity block. Wide: the same as a tile of its own.
    /// Small: a square tile that's coloured all over when on. Icon: the grid's one-column tile, just the switch's
    /// circle (its name shows on hover), coloured all over when on.</summary>
    private enum TileKind { Row, Wide, Small, Icon, Big }

    private sealed class Tile
    {
        public readonly FrameworkElement Box;
        public SwitchState State { get; private set; } = SwitchState.Unknown;
        public bool Held => _held;
        private readonly ControlCenter _c;
        private readonly TileKind _kind;
        private readonly string _title;
        private readonly Border _surface;          // what's coloured: the circle, or the whole small tile
        private readonly Border? _tile;            // a wide tile's own background
        private readonly Border? _more;            // a row's name (a 2×2 tile's arrow), which opens its list
        private readonly Path _icon;
        private readonly Path? _iconFill;
        private readonly TextBlock _name;
        private readonly TextBlock? _status;
        private readonly Path? _chevron;
        private readonly Border? _circle;          // an Icon tile's circle
        private bool _held;
        private static readonly Brush White = Brushes.White;
        private static readonly Brush OnCircle = Theme.Brush(Color.FromArgb(0x38, 0xFF, 0xFF, 0xFF));

        public Tile(ControlCenter c, TileKind kind, string title, string icon, string? fill, Action click, Action? more = null, string? moreName = null)
        {
            _c = c; _kind = kind; _title = title;
            double size = kind is TileKind.Small or TileKind.Icon ? 17 : kind == TileKind.Big ? 19 : 15;
            _icon = Icons.Line(icon, size, c._fg, 1.8);
            if (fill != null) _iconFill = Icons.Fill(fill, size, c._fg);
            var glyph = new Grid { Width = size, Height = size, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
            glyph.Children.Add(_icon);
            if (_iconFill != null) glyph.Children.Add(_iconFill);

            if (kind == TileKind.Icon)
            {
                _circle = new Border
                {
                    Width = 34, Height = 34, CornerRadius = new CornerRadius(17), Child = glyph,
                    HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
                };
                _name = Ui.Text(title, c._fg, 11);
                _surface = new Border { CornerRadius = new CornerRadius(c._radius), Padding = new Thickness(6), Child = _circle, Cursor = Cursors.Arrow };
                _surface.MouseEnter += (_, _) => Paint();
                _surface.MouseLeave += (_, _) => Paint();
                Click(_surface, click);
                Ui.AutomationName(_surface, title);
                Box = _surface;
                return;
            }

            if (kind == TileKind.Small)
            {
                _name = Ui.Text(title, c._fg, 11, FontWeights.SemiBold);
                _name.HorizontalAlignment = HorizontalAlignment.Center;
                _name.TextTrimming = TextTrimming.CharacterEllipsis;
                _name.Margin = new Thickness(0, 6, 0, 0);
                var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
                col.Children.Add(glyph);
                col.Children.Add(_name);
                _surface = new Border
                {
                    CornerRadius = new CornerRadius(c._radius), Padding = new Thickness(4, 10, 4, 10), Child = col, Cursor = Cursors.Arrow,
                };
                _surface.MouseEnter += (_, _) => Paint();
                _surface.MouseLeave += (_, _) => Paint();
                Click(_surface, click);
                Ui.AutomationName(_surface, title);
                Box = _surface;
                return;
            }

            if (kind == TileKind.Big)
            {
                // 2×2: a big circle at the top, the name and status at the bottom, and for Wi-Fi and Bluetooth an
                // arrow at the top right that opens the list. The rest of the tile switches. Only the circle lights.
                _surface = new Border
                {
                    Width = 40, Height = 40, CornerRadius = new CornerRadius(20), Child = glyph,
                    HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top,
                };
                _name = Ui.Text(title, c._fg, 13.5, FontWeights.SemiBold);
                _name.TextTrimming = TextTrimming.CharacterEllipsis;
                _status = Ui.Text("…", c._sub, 11.5);
                _status.TextTrimming = TextTrimming.CharacterEllipsis;
                var words = new StackPanel { VerticalAlignment = VerticalAlignment.Bottom };
                words.Children.Add(_name);
                words.Children.Add(_status);
                var big = new Grid();
                big.Children.Add(_surface);
                big.Children.Add(words);
                if (more != null)
                {
                    _chevron = Icons.Line(ChevronIcon, 11, c._fg, 2.4);
                    _chevron.HorizontalAlignment = HorizontalAlignment.Center;
                    _chevron.VerticalAlignment = VerticalAlignment.Center;
                    _more = new Border
                    {
                        Width = 26, Height = 26, CornerRadius = new CornerRadius(13), Background = c._circleOff, Child = _chevron,
                        HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Top, Cursor = Cursors.Arrow,
                        ToolTip = moreName,
                    };
                    _more.MouseEnter += (_, _) => _more.Background = c._circleOffHover;
                    _more.MouseLeave += (_, _) => _more.Background = c._circleOff;
                    Click(_more, more);
                    Ui.AutomationName(_more, moreName);
                    big.Children.Add(_more);
                }
                _tile = new Border
                {
                    CornerRadius = new CornerRadius(c._radius), Padding = new Thickness(12), Background = c._moduleBg, Child = big,
                    Cursor = Cursors.Arrow,
                };
                _tile.MouseEnter += (_, _) => Paint();
                _tile.MouseLeave += (_, _) => Paint();
                Click(_tile, click);
                Ui.AutomationName(_tile, title);
                Box = _tile;
                return;
            }

            _surface = new Border
            {
                Width = 30, Height = 30, CornerRadius = new CornerRadius(15), Child = glyph, Cursor = Cursors.Arrow,
                VerticalAlignment = VerticalAlignment.Center,
            };
            _name = Ui.Text(title, c._fg, 12.5, FontWeights.SemiBold);
            _name.TextTrimming = TextTrimming.CharacterEllipsis;
            _status = Ui.Text("…", c._sub, 11);
            _status.TextTrimming = TextTrimming.CharacterEllipsis;
            var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            text.Children.Add(_name);
            text.Children.Add(_status);

            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.Children.Add(_surface);

            if (kind is TileKind.Row or TileKind.Wide && more != null)
            {
                // The circle switches; the name opens the list, with an arrow to say so.
                _chevron = Icons.Line(ChevronIcon, 10, c._sub, 2.4);
                _chevron.VerticalAlignment = VerticalAlignment.Center;
                _chevron.Margin = new Thickness(4, 0, 0, 0);
                var inner = new DockPanel { LastChildFill = true };
                DockPanel.SetDock(_chevron, System.Windows.Controls.Dock.Right);
                inner.Children.Add(_chevron);
                inner.Children.Add(text);
                _more = new Border
                {
                    CornerRadius = new CornerRadius(8), Padding = new Thickness(6, 2, 4, 2), Margin = new Thickness(3, 0, -4, 0),
                    Background = Brushes.Transparent, Child = inner, Cursor = Cursors.Arrow,
                };
                _more.MouseEnter += (_, _) => _more.Background = c._faint;
                _more.MouseLeave += (_, _) => _more.Background = Brushes.Transparent;
                Click(_more, more);
                Ui.AutomationName(_more, moreName);
                Grid.SetColumn(_more, 1);
                g.Children.Add(_more);
                _surface.MouseEnter += (_, _) => Paint();
                _surface.MouseLeave += (_, _) => Paint();
                Click(_surface, click);
                Ui.AutomationName(_surface, title);
                if (kind == TileKind.Row) { Box = g; return; }
                // A tile of its own in the grid: the circle switches, the name opens the list, the rest switches too.
                _tile = new Border
                {
                    CornerRadius = new CornerRadius(c._radius), Padding = new Thickness(8, 8, 6, 8), Background = c._moduleBg, Child = g,
                    Cursor = Cursors.Arrow,
                };
                g.VerticalAlignment = VerticalAlignment.Center;
                _tile.MouseEnter += (_, _) => Paint();
                _tile.MouseLeave += (_, _) => Paint();
                Click(_tile, click);
                Box = _tile;
                return;
            }

            text.Margin = new Thickness(9, 0, 0, 0);
            Grid.SetColumn(text, 1);
            g.Children.Add(text);
            if (kind == TileKind.Row)
            {
                var row = new Border { Background = Brushes.Transparent, Child = g, Cursor = Cursors.Arrow };
                row.MouseEnter += (_, _) => Paint();
                row.MouseLeave += (_, _) => Paint();
                Click(row, click);
                Ui.AutomationName(row, title);
                Box = row;
                return;
            }

            _tile = new Border
            {
                CornerRadius = new CornerRadius(c._radius), Padding = new Thickness(10), Background = c._moduleBg, Child = g,
                Cursor = Cursors.Arrow,
            };
            g.VerticalAlignment = VerticalAlignment.Center;
            _tile.MouseEnter += (_, _) => Paint();
            _tile.MouseLeave += (_, _) => Paint();
            Click(_tile, click);
            Ui.AutomationName(_tile, title);
            Box = _tile;
        }

        /// <summary>Show a state read from Windows (ignored while a change of ours is under way).</summary>
        public void Show(SwitchState s, string status)
        {
            if (_held) return;
            Set(s, status);
        }

        /// <summary>Show the new state right away while it's being switched.</summary>
        public void Hold(SwitchState s, string status) { _held = true; Set(s, status); }
        public void Release() => _held = false;

        private void Set(SwitchState s, string status)
        {
            State = s;
            if (_status != null) _status.Text = status;
            var target = _kind is TileKind.Small or TileKind.Icon ? _surface : (FrameworkElement)(_tile ?? (_more != null ? _surface : Box));
            target.ToolTip = s == SwitchState.Unavailable ? $"{_title}: open Settings" : _kind is TileKind.Small or TileKind.Icon ? $"{_title}: {status}" : null;
            System.Windows.Automation.AutomationProperties.SetItemStatus(target, s == SwitchState.On ? "on" : status);
            Paint();
        }

        private void Paint()
        {
            bool on = State == SwitchState.On;
            if (_kind == TileKind.Icon)
            {
                bool hover = _surface.IsMouseOver;
                _surface.Background = on ? (hover ? _c._onHover : _c._accent) : (hover ? _c._moduleHover : _c._moduleBg);
                _circle!.Background = on ? OnCircle : _c._circleOff;
                _icon.Stroke = on ? White : _c._fg;
                if (_iconFill != null) _iconFill.Fill = on ? White : _c._fg;
            }
            else if (_kind == TileKind.Small)
            {
                bool hover = _surface.IsMouseOver;
                _surface.Background = on ? (hover ? _c._onHover : _c._accent) : (hover ? _c._moduleHover : _c._moduleBg);
                _icon.Stroke = on ? White : _c._fg;
                if (_iconFill != null) _iconFill.Fill = on ? White : _c._fg;
                _name.Foreground = on ? White : _c._fg;
            }
            else
            {
                bool hover = _more != null && _kind != TileKind.Big ? _surface.IsMouseOver : Box.IsMouseOver;
                _surface.Background = on ? (hover ? _c._onHover : _c._accent) : (hover ? _c._circleOffHover : _c._circleOff);
                _icon.Stroke = on ? White : _c._fg;
                if (_iconFill != null) _iconFill.Fill = on ? White : _c._fg;
                if (_tile != null) _tile.Background = _tile.IsMouseOver ? _c._moduleHover : _c._moduleBg;
            }
            Box.Opacity = State == SwitchState.Unavailable ? 0.55 : 1;
        }
    }

    // ───────────────────────── one slider ─────────────────────────

    /// <summary>A rounded track filled from the left, with its icon inside the left end, like macOS.</summary>
    private sealed class Slider
    {
        private const double H = 24;
        public readonly Grid Track = new() { Height = H, Background = Brushes.Transparent, Cursor = Cursors.Arrow };
        public bool Dragging { get; private set; }
        private readonly Border _fill;
        private readonly Grid _iconBox = new() { Width = H, Height = H, HorizontalAlignment = HorizontalAlignment.Left, IsHitTestVisible = false };
        private readonly Brush _iconBrush;
        private readonly Action<int> _changed;
        private int _value;
        private string _iconData = "";

        public Slider(ControlCenter c, string icon, Action<int> changed)
        {
            _changed = changed;
            bool dark = c._t.Fg.R > 128;
            var trackBg = Theme.Brush(Theme.WithAlpha(c._t.Fg, dark ? 0.14 : 0.10));
            var fill = dark ? Theme.Brush(Theme.WithAlpha(c._t.Fg, 0.95)) : Brushes.White;
            _iconBrush = Theme.Brush(Color.FromRgb(0x70, 0x70, 0x7A));
            Track.Children.Add(new Border { CornerRadius = new CornerRadius(H / 2), Background = trackBg, IsHitTestVisible = false });
            _fill = new Border
            {
                CornerRadius = new CornerRadius(H / 2), Background = fill, Width = H, HorizontalAlignment = HorizontalAlignment.Left,
                IsHitTestVisible = false,
            };
            if (!dark) { _fill.BorderBrush = Theme.Brush(c._t.Line); _fill.BorderThickness = new Thickness(0.5); }
            Track.Children.Add(_fill);
            Track.Children.Add(_iconBox);
            SetIcon(icon);

            Track.SizeChanged += (_, _) => Layout();
            Track.MouseLeftButtonDown += (_, e) =>
            {
                e.Handled = true;
                Dragging = true;
                Track.CaptureMouse();
                FromMouse(e);
            };
            Track.MouseMove += (_, e) => { if (Dragging) FromMouse(e); };
            Track.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (Track.IsMouseCaptured) Track.ReleaseMouseCapture(); };
            Track.LostMouseCapture += (_, _) => Dragging = false;
            Track.MouseWheel += (_, e) =>
            {
                e.Handled = true;
                Change(_value + (e.Delta > 0 ? 5 : -5));
            };
        }

        public int Value
        {
            get => _value;
            set { _value = Math.Clamp(value, 0, 100); Layout(); }
        }

        public void SetIcon(string data)
        {
            if (data == _iconData) return;
            _iconData = data;
            _iconBox.Children.Clear();
            var p = Icons.Line(data, 14, _iconBrush, 1.8);
            p.HorizontalAlignment = HorizontalAlignment.Center;
            p.VerticalAlignment = VerticalAlignment.Center;
            _iconBox.Children.Add(p);
        }

        private void FromMouse(MouseEventArgs e)
        {
            double w = Track.ActualWidth;
            if (w <= H) return;
            double x = e.GetPosition(Track).X;
            Change((int)Math.Round((x - H / 2) / (w - H) * 100));
        }

        private void Change(int v)
        {
            v = Math.Clamp(v, 0, 100);
            if (v == _value) return;
            _value = v;
            Layout();
            try { _changed(v); } catch (Exception ex) { Log.Write("slider: " + ex.Message); }
        }

        private void Layout()
        {
            double w = Track.ActualWidth;
            if (w <= H) return;
            _fill.Width = H + (w - H) * _value / 100.0;
        }
    }
}
