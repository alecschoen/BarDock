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

namespace BarDock;

/// <summary>
/// The Control Center card: drops from the right pill like the Background apps card. Four switches
/// (Wi-Fi, Bluetooth, Dark mode, Night light), sliders for the display's brightness and the volume, the sound
/// output to use, and a way into Settings. It opens at once with what it knew last time, then reads the
/// real state in the background, and again every 2 seconds while it's open.
/// </summary>
internal sealed partial class ControlCenter
{
    private const double Width = 300;

    public static ControlCenter? Open_ { get; private set; }
    public static DateTime ClosedAt { get; private set; } = DateTime.MinValue;

    // Line icons, 24×24 like the rest.
    private const string BluetoothIcon = "M7 7l10 10-5 5V2l5 5L7 17";
    private const string MoonIcon = "M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z";
    private const string NightIcon = "M4 18h16M7 14a5 5 0 0 1 10 0M12 4v3M5.6 7.6l1.4 1.4M18.4 7.6L17 9M2 14h2M20 14h2";
    private const string SunIcon = "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0-8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
    private const string ChevronIcon = "M9 6l6 6-6 6";
    private const string SlidersIcon = "M5 7h8M17 7h2M5 17h2M11 17h8M13 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M7 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0";

    // What the card knew when it last closed, so it opens showing that instead of dots.
    private static SwitchState _lastWifi, _lastBt;
    private static string? _lastSsid;
    private static bool? _lastDark, _lastNight;
    private static int? _lastBright;
    private static List<AudioOutputs.Device> _lastOutputs = new();
    private static string? _lastDefault;

    private readonly Hub _hub;
    private readonly Theme _t;
    private readonly GlassMenu _m;
    private readonly Brush _fg, _sub, _accent, _offBg, _offHover, _onHover, _faint, _hoverBg;
    private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromSeconds(2) };
    private readonly Tile _wifi, _bt, _dark, _night;
    private readonly Slider _display, _sound;
    private readonly FrameworkElement _displayBox;
    private readonly TextBlock _outputName;
    private readonly Path _outputChevron;
    private readonly StackPanel _outputList = new() { Visibility = Visibility.Collapsed, Margin = new Thickness(4, 4, 4, 0) };
    private readonly StackPanel _main = new();
    private readonly Border _page = new() { Visibility = Visibility.Collapsed };
    private bool _closed, _busy, _firstRead = true;
    private DateTime _brightSetAt = DateTime.MinValue, _volumeSetAt = DateTime.MinValue;

    private ControlCenter(Hub hub, bool blur)
    {
        _hub = hub; _t = hub.Theme;
        _fg = Theme.Brush(_t.Fg); _sub = Theme.Brush(_t.Sub); _accent = Theme.Brush(_t.Accent);
        _offBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12));
        _offHover = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.18));
        _onHover = Theme.Brush(Theme.Lerp(_t.Accent, Colors.White, 0.12));
        _faint = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.06));
        _hoverBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12));
        _m = new GlassMenu(_t, blur, Width);
        bool lists = hub.Settings.ControlCenterLists;

        // ── the four switches ──
        _wifi = new Tile(this, "Wi-Fi", Icons.Wifi + Icons.WifiDot, ToggleWifi, lists ? OpenWifiList : null, "Show Wi-Fi networks");
        _bt = new Tile(this, "Bluetooth", BluetoothIcon, ToggleBluetooth, lists ? OpenBluetoothList : null, "Show Bluetooth devices");
        _dark = new Tile(this, "Dark mode", MoonIcon, ToggleDark);
        _night = new Tile(this, "Night light", NightIcon, ToggleNight);
        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.RowDefinitions.Add(new RowDefinition());
        grid.RowDefinitions.Add(new RowDefinition());
        void Put(Tile tile, int r, int c) { Grid.SetRow(tile.Box, r); Grid.SetColumn(tile.Box, c); grid.Children.Add(tile.Box); }
        Put(_wifi, 0, 0); Put(_bt, 0, 1); Put(_dark, 1, 0); Put(_night, 1, 1);
        _main.Children.Add(grid);

        // ── sliders ──
        _display = new Slider(this, SunIcon, v => { _brightSetAt = DateTime.Now; _lastBright = v; DisplayBrightness.Set(v); });
        _displayBox = Section("Display", _display.Track);
        _displayBox.Visibility = Visibility.Collapsed;
        _main.Children.Add(_displayBox);
        _sound = new Slider(this, Icons.VolumeLoud, SetVolume);
        _main.Children.Add(Section("Sound", _sound.Track));

        // ── sound output ──
        _outputName = Ui.Text("…", _fg, 12, FontWeights.SemiBold);
        var label = Ui.Text("Output: ", _sub, 12);
        _outputChevron = Icons.Line(ChevronIcon, 12, _sub, 2);
        _outputChevron.RenderTransformOrigin = new Point(0.5, 0.5);
        _outputChevron.RenderTransform = new RotateTransform(0);
        _outputChevron.Margin = new Thickness(6, 0, 0, 0);
        var line = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(_outputChevron, System.Windows.Controls.Dock.Right);
        DockPanel.SetDock(label, System.Windows.Controls.Dock.Left);
        line.Children.Add(_outputChevron);
        line.Children.Add(label);
        line.Children.Add(_outputName);
        var output = new Border
        {
            CornerRadius = new CornerRadius(10), Background = _faint, Padding = new Thickness(10, 7, 10, 7),
            Margin = new Thickness(4, 12, 4, 0), Child = line, Cursor = Cursors.Arrow,
        };
        output.MouseEnter += (_, _) => output.Background = _hoverBg;
        output.MouseLeave += (_, _) => output.Background = _faint;
        Click(output, ToggleOutputs);
        Ui.AutomationName(output, "Sound output");
        _main.Children.Add(output);
        _main.Children.Add(_outputList);

        // ── into Settings ──
        _main.Children.Add(new Border { Height = 1, Margin = new Thickness(8, 4, 8, 4), Background = Theme.Brush(_t.Line) });
        var more = Ui.Text("More settings ›", _sub, 12);
        more.Margin = new Thickness(9, 2, 9, 3);
        more.HorizontalAlignment = HorizontalAlignment.Left;
        more.Cursor = Cursors.Hand;
        more.MouseEnter += (_, _) => more.Foreground = _fg;
        more.MouseLeave += (_, _) => more.Foreground = _sub;
        Click(more, () => { Close(); SystemControls.OpenUri("ms-settings:"); });
        Ui.AutomationName(more, "More settings");
        _main.Children.Add(more);

        _m.AddContent(_main);
        _m.AddContent(_page);

        ShowLast();
        _timer.Tick += (_, _) => Refresh();
        _m.Closed += (_, _) =>
        {
            _closed = true;
            _timer.Stop();
            LeavePage();
            if (Open_ == this) Open_ = null;
            ClosedAt = DateTime.Now;
            Closed?.Invoke();
        };
    }

    public event Action? Closed;

    /// <summary>Open the card under the bar, its right edge at <paramref name="rightPx"/> (screen pixels).</summary>
    /// <param name="wifiList">Open on the Wi-Fi networks (the bar's network icon), when the lists are on.</param>
    public static GlassMenu Show(Hub hub, bool blur, int rightPx, int topPx, double scale, bool wifiList = false)
    {
        var c = new ControlCenter(hub, blur);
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

    private FrameworkElement Section(string caption, UIElement content)
    {
        var tb = Ui.Text(caption.ToUpperInvariant(), _sub, 10.5, FontWeights.SemiBold);
        tb.Margin = new Thickness(6, 0, 6, 5);
        var col = new StackPanel { Margin = new Thickness(4, 12, 4, 0) };
        col.Children.Add(tb);
        col.Children.Add(content);
        return col;
    }

    private static void Click(UIElement e, Action act)
    {
        e.MouseLeftButtonDown += (_, a) => a.Handled = true;
        e.MouseLeftButtonUp += (_, a) =>
        {
            a.Handled = true;
            try { act(); } catch (Exception ex) { Log.Write("control center: " + ex.Message); }
        };
    }

    // ───────────────────────── reading the state ─────────────────────────

    private void ShowLast()
    {
        ShowWifi(_lastWifi, _lastSsid);
        ShowSimple(_bt, _lastBt);
        ShowBool(_dark, _lastDark);
        ShowNight(_lastNight);
        if (_lastBright is int b && DisplayBrightness.Found is DisplayBrightness.Source.Laptop or DisplayBrightness.Source.Monitor)
        {
            _display.Value = b;
            _displayBox.Visibility = Visibility.Visible;
        }
        ShowVolume();
        ShowOutputs(_lastOutputs, _lastDefault);
    }

    private sealed record Reading(string? Ssid, bool? Dark, bool? Night, int? Bright, bool BrightRead);

    private async void Refresh()
    {
        if (_busy || _closed) return;
        _busy = true;
        try
        {
            ShowVolume();
            bool probe = _firstRead;
            _firstRead = false;
            // An external monitor's brightness is read only when the card opens: DDC is slow, and nothing
            // else changes it behind our back the way a laptop's brightness keys do.
            bool readBright = (probe || DisplayBrightness.Found == DisplayBrightness.Source.Laptop)
                              && (DateTime.Now - _brightSetAt).TotalSeconds > 2 && !_display.Dragging;
            var radios = SystemControls.RadiosAsync();
            var rest = Task.Run(() =>
            {
                string? ssid = SystemControls.WifiName();
                bool? dark = SystemControls.DarkMode();
                bool? night = SystemControls.NightLight();
                int? bright = readBright ? DisplayBrightness.Read(probe) : null;
                return new Reading(ssid, dark, night, bright, readBright);
            });
            var (wifi, bt) = await radios;
            var r = await rest;
            if (_closed) return;
            // The lists' test aid pretends both radios are there and on.
            if (WifiNetworks.Fake) { wifi = bt = SwitchState.On; r = r with { Ssid = "Home" }; }

            _lastWifi = wifi; _lastBt = bt; _lastSsid = r.Ssid;
            ShowWifi(wifi, r.Ssid);
            ShowSimple(_bt, bt);
            PaintSwitch(); // an open list's own switch follows too
            _lastDark = r.Dark; ShowBool(_dark, r.Dark);
            _lastNight = r.Night; ShowNight(r.Night);

            bool hasDisplay = DisplayBrightness.Found is DisplayBrightness.Source.Laptop or DisplayBrightness.Source.Monitor;
            if (r.BrightRead && r.Bright is int b && (DateTime.Now - _brightSetAt).TotalSeconds > 2 && !_display.Dragging)
            {
                _display.Value = b;
                _lastBright = b;
            }
            var vis = hasDisplay ? Visibility.Visible : Visibility.Collapsed;
            if (_displayBox.Visibility != vis) { _displayBox.Visibility = vis; _m.Relayout(); }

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
        if (_closed) return;
        tile.Release();
        if (!ok) { Close(); SystemControls.OpenUri(settings); return; }
        Refresh();
        RadioSwitched(wifi);
    }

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
            _sound.SetIcon(VolumeIcon(muted ? 0 : Math.Max(0, level)));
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
            _sound.SetIcon(VolumeIcon(v));
        }
        catch (Exception ex) { SystemControls.LogOnce("control center volume set", ex); }
    }

    private static string VolumeIcon(int level) => level <= 0 ? Icons.Mute : level < 50 ? Icons.Volume : Icons.VolumeLoud;

    private string _outputsKey = "";

    private void ShowOutputs(List<AudioOutputs.Device> list, string? def)
    {
        var current = list.FirstOrDefault(d => d.Id == def);
        _outputName.Text = current?.Name ?? (_firstRead ? "…" : "None");
        string key = def + "|" + string.Join("|", list.Select(d => d.Id + "=" + d.Name));
        if (key == _outputsKey) return;
        _outputsKey = key;
        _outputList.Children.Clear();
        foreach (var d in list) _outputList.Children.Add(OutputRow(d, d.Id == def));
        if (_outputList.Visibility == Visibility.Visible) _m.Relayout();
    }

    private UIElement OutputRow(AudioOutputs.Device d, bool isDefault)
    {
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(18) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        if (isDefault)
        {
            var tick = Icons.Line(MenuIcons.Check, 13, _fg, 2.2);
            tick.HorizontalAlignment = HorizontalAlignment.Center;
            g.Children.Add(tick);
        }
        var name = Ui.Text(d.Name, _fg, 12);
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
        Ui.Animate(_outputChevron.RenderTransform, RotateTransform.AngleProperty, open ? 90 : 0, 160);
        _m.Relayout();
    }

    // ───────────────────────── one switch ─────────────────────────

    private sealed class Tile
    {
        public readonly Border Box;
        public SwitchState State { get; private set; } = SwitchState.Unknown;
        private readonly ControlCenter _c;
        private readonly Path _icon;
        private readonly TextBlock _name, _status;
        private readonly string _title;
        private bool _held;
        private static readonly Brush White = Brushes.White;
        private static readonly Brush WhiteSub = Theme.Brush(Color.FromArgb(210, 255, 255, 255));

        private readonly Border? _more;
        private readonly Path? _moreIcon;

        public Tile(ControlCenter c, string title, string icon, Action click, Action? more = null, string? moreName = null)
        {
            _c = c; _title = title;
            _icon = Icons.Line(icon, 18, c._fg, 1.8);
            _icon.HorizontalAlignment = HorizontalAlignment.Left;
            _name = Ui.Text(title, c._fg, 13, FontWeights.SemiBold);
            _name.Margin = new Thickness(0, 8, 0, 0);
            _status = Ui.Text("…", c._sub, 11);
            _status.Margin = new Thickness(0, 1, 0, 0);
            var col = new StackPanel();
            col.Children.Add(_icon);
            col.Children.Add(_name);
            col.Children.Add(_status);
            UIElement child = col;
            var pad = new Thickness(10);
            if (more != null)
            {
                // The list's way in: a narrow segment on the tile's right, the rest of the tile still switches.
                col.Margin = new Thickness(10, 10, 6, 10);
                _moreIcon = Icons.Line(ChevronIcon, 12, c._fg, 2.4);
                _moreIcon.HorizontalAlignment = HorizontalAlignment.Center;
                _moreIcon.VerticalAlignment = VerticalAlignment.Center;
                _more = new Border
                {
                    Width = 26, CornerRadius = new CornerRadius(0, 12, 12, 0), BorderThickness = new Thickness(1, 0, 0, 0),
                    Child = _moreIcon, Cursor = Cursors.Arrow,
                };
                _more.MouseEnter += (_, _) => Paint();
                _more.MouseLeave += (_, _) => Paint();
                Click(_more, more);
                Ui.AutomationName(_more, moreName);
                var g = new Grid();
                g.ColumnDefinitions.Add(new ColumnDefinition());
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                Grid.SetColumn(_more, 1);
                g.Children.Add(col);
                g.Children.Add(_more);
                child = g;
                pad = new Thickness(0);
            }
            _status.TextTrimming = TextTrimming.CharacterEllipsis;
            Box = new Border
            {
                CornerRadius = new CornerRadius(12), Padding = pad, Margin = new Thickness(4),
                Background = c._offBg, Child = child, Cursor = Cursors.Arrow,
            };
            Box.MouseEnter += (_, _) => Paint();
            Box.MouseLeave += (_, _) => Paint();
            Click(Box, click);
            Ui.AutomationName(Box, title);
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
            _status.Text = status;
            Box.ToolTip = s == SwitchState.Unavailable ? "Open Settings" : null;
            System.Windows.Automation.AutomationProperties.SetItemStatus(Box, s == SwitchState.On ? "on" : status);
            Paint();
        }

        private void Paint()
        {
            bool on = State == SwitchState.On;
            bool moreHover = _more?.IsMouseOver == true;
            bool hover = Box.IsMouseOver && !moreHover;
            Box.Background = on ? (hover ? _c._onHover : _c._accent) : (hover ? _c._offHover : _c._offBg);
            if (_more != null)
            {
                var edge = on ? Color.FromArgb(46, 255, 255, 255) : Theme.WithAlpha(_c._t.Fg, 0.14);
                _more.BorderBrush = Theme.Brush(edge);
                _more.Background = Theme.Brush(on ? Color.FromArgb((byte)(moreHover ? 10 : 31), 0, 0, 0) : Theme.WithAlpha(_c._t.Fg, moreHover ? 0.10 : 0.0));
                _moreIcon!.Stroke = on ? White : _c._fg;
            }
            Box.Opacity = State == SwitchState.Unavailable ? 0.55 : 1;
            _icon.Stroke = on ? White : _c._fg;
            _name.Foreground = on ? White : _c._fg;
            _status.Foreground = on ? WhiteSub : _c._sub;
        }
    }

    // ───────────────────────── one slider ─────────────────────────

    /// <summary>A rounded track filled from the left, with its icon inside the left end, like macOS.</summary>
    private sealed class Slider
    {
        private const double H = 26;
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
            var trackBg = Theme.Brush(Theme.WithAlpha(c._t.Fg, dark ? 0.12 : 0.10));
            var fill = dark ? Theme.Brush(Theme.WithAlpha(c._t.Fg, 0.92)) : Brushes.White;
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
