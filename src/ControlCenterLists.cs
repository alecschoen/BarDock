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

namespace BarDock;

/// <summary>
/// The Control Center's lists: the arrow on the Wi-Fi and Bluetooth tiles turns the card into the networks
/// or devices around, with a back arrow to return. Only there when "Wi-Fi and Bluetooth lists" is on.
/// </summary>
internal sealed partial class ControlCenter
{
    private const string BackIcon = "M15 6l-6 6 6 6";
    private const string LockIcon = "M7 11V8a5 5 0 0 1 10 0v3M6 11h12v9H6z";
    private const string HeadphonesIcon = "M4 15v-3a8 8 0 0 1 16 0v3M4 15h3v5H4zM17 15h3v5h-3z";
    private const string KeyboardIcon = "M3 7h18v10H3zM7 11h1M11 11h1M15 11h1M8 14h8";
    private const string PhoneIcon = "M8 3h8v18H8zM11 18h2";

    private enum PageKind { None, Wifi, Bluetooth }

    private PageKind _pageKind;
    private DispatcherTimer? _pageTimer;
    private StackPanel? _pageBody;
    private Border? _pageSwitch;

    // Wi-Fi page state.
    private List<WifiNetworks.Net> _nets = new();
    private WifiNetworks.Status _wifiStatus = WifiNetworks.Status.Ok;
    private bool _scanning, _scannedOnce;
    private string? _pwFor, _connecting, _errorFor, _error;

    // Bluetooth page state.
    private List<BtDevices.Device> _paired = new();
    private bool _pairedRead, _btBusy;
    // The last list read, so the page opens showing it (then reads again) instead of "…".
    private static List<BtDevices.Device>? _lastPaired;
    private BtDevices.Nearby? _nearby;
    private readonly HashSet<string> _working = new();
    // Devices Windows took a connect or disconnect for, until it says they did (or gives up after PendingSec).
    private readonly Dictionary<string, (bool connect, DateTime since, string name)> _pending = new();
    // Devices that didn't connect in time: "Didn't connect", with Try again.
    private readonly HashSet<string> _didntConnect = new();
    private DispatcherTimer? _pendingTimer;
    private const double PendingSec = 20;

    // ───────────────────────── moving between the card and a list ─────────────────────────

    private void OpenWifiList() => OpenPage(PageKind.Wifi);
    private void OpenBluetoothList() => OpenPage(PageKind.Bluetooth);

    private void OpenPage(PageKind kind)
    {
        if (_closed) return;
        LeavePage();
        _pageKind = kind;
        bool wifi = kind == PageKind.Wifi;
        var col = new StackPanel { Margin = new Thickness(4, 2, 4, 0) };
        col.Children.Add(Header(wifi ? "Wi-Fi" : "Bluetooth", wifi ? _wifi : _bt));
        _pageBody = new StackPanel();
        col.Children.Add(new ScrollViewer
        {
            Content = _pageBody, MaxHeight = 440, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled, Focusable = false,
        });
        col.Children.Add(new Border { Height = 1, Margin = new Thickness(4, 6, 4, 4), Background = Theme.Brush(_t.Line) });
        if (wifi)
        {
            col.Children.Add(LinkRow("Hidden network…", () => { Close(); SystemControls.OpenUri("ms-settings:network-wifisettings"); }));
            col.Children.Add(LinkRow("Wi-Fi settings…", () => { Close(); SystemControls.OpenUri("ms-settings:network-wifi"); }));
        }
        else col.Children.Add(LinkRow("Bluetooth settings…", () => { Close(); SystemControls.OpenUri("ms-settings:bluetooth"); }));
        _page.Child = col;
        _main.Visibility = Visibility.Collapsed;
        _page.Visibility = Visibility.Visible;

        _pageTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(wifi ? 12 : 5) };
        if (wifi)
        {
            RenderWifi(true);
            _pageTimer.Tick += (_, _) => { if (_pwFor == null && _connecting == null) Scan(true); };
            Scan(false);
            Scan(true);
        }
        else
        {
            if (_lastPaired != null && !_pairedRead) { _paired = _lastPaired; _pairedRead = true; }
            StartNearby();
            RenderBluetooth();
            _pageTimer.Tick += (_, _) => ReadPaired();
            ReadPaired();
        }
        _pageTimer.Start();
        _m.RelayoutSmooth();
        // The list's rows come in one after another, after the header.
        var rows = new List<UIElement> { col.Children[0] };
        foreach (UIElement r in _pageBody.Children) rows.Add(r);
        for (int i = 2; i < col.Children.Count; i++) rows.Add(col.Children[i]);
        _m.RippleList(rows);
    }

    private void Back()
    {
        LeavePage();
        _main.Visibility = Visibility.Visible;
        _page.Visibility = Visibility.Collapsed;
        _page.Child = null;
        _m.RelayoutSmooth();
    }

    /// <summary>Stop what the list was doing: its timer and the watch for devices nearby.</summary>
    private void LeavePage()
    {
        _pageTimer?.Stop();
        _pageTimer = null;
        _nearby?.Dispose();
        _nearby = null;
        _pageKind = PageKind.None;
        _pageBody = null;
        _pageSwitch = null;
        _pwFor = _connecting = _errorFor = _error = null;
        _working.Clear();
        // _pending stays: the main page's Bluetooth tile keeps saying "Connecting to …" until it's done.
    }

    /// <summary>A switch on a tile or a list's header changed a radio: bring the list up to date.</summary>
    private void RadioSwitched(bool wifi)
    {
        PaintSwitch();
        if (wifi && _pageKind == PageKind.Wifi)
        {
            _nets.Clear(); _scannedOnce = false;
            RenderWifi(true);
            if (_wifi.State == SwitchState.On) Scan(true);
        }
        else if (!wifi && _pageKind == PageKind.Bluetooth)
        {
            if (_bt.State == SwitchState.On) StartNearby(); else { _nearby?.Dispose(); _nearby = null; }
            RenderBluetooth();
            ReadPaired();
        }
    }

    // ───────────────────────── pieces ─────────────────────────

    private FrameworkElement Header(string title, Tile tile)
    {
        var back = Pill(null, BackIcon, Back, "Back to Control Center");
        back.Width = 30; back.Padding = new Thickness(0);
        var name = Ui.Text(title, _fg, 15, FontWeights.SemiBold);
        name.Margin = new Thickness(10, 0, 0, 0);
        var knob = new Ellipse { Width = 18, Height = 18, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Center };
        _pageSwitch = new Border
        {
            Width = 40, Height = 24, CornerRadius = new CornerRadius(12), Child = knob, Cursor = Cursors.Arrow,
            VerticalAlignment = VerticalAlignment.Center,
        };
        Click(_pageSwitch, () =>
        {
            if (tile == _wifi) ToggleWifi(); else ToggleBluetooth();
            PaintSwitch();
        });
        PaintSwitch();
        var d = new DockPanel { Margin = new Thickness(2, 4, 4, 8), LastChildFill = true };
        DockPanel.SetDock(back, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(_pageSwitch, System.Windows.Controls.Dock.Right);
        d.Children.Add(back);
        d.Children.Add(_pageSwitch);
        d.Children.Add(name);
        return d;
    }

    private void PaintSwitch()
    {
        if (_pageSwitch == null) return;
        var tile = _pageKind == PageKind.Bluetooth ? _bt : _wifi;
        bool on = tile.State == SwitchState.On;
        _pageSwitch.Background = on ? _accent : Theme.Brush(Theme.WithAlpha(_t.Fg, 0.22));
        if (_pageSwitch.Child is Ellipse k) k.Margin = new Thickness(on ? 19 : 3, 0, 0, 0);
        _pageSwitch.Opacity = tile.State is SwitchState.Unknown or SwitchState.Unavailable ? 0.5 : 1;
        Ui.AutomationName(_pageSwitch, (_pageKind == PageKind.Bluetooth ? "Bluetooth" : "Wi-Fi") + (on ? " on" : " off"));
    }

    /// <summary>A small rounded button: text, an icon, or both.</summary>
    private Border Pill(string? text, string? icon, Action click, string? name = null)
    {
        var normal = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.14));
        var hover = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.24));
        var sp = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Center };
        if (icon != null)
        {
            var p = Icons.Line(icon, 14, _fg, 2.4);
            p.VerticalAlignment = VerticalAlignment.Center;
            sp.Children.Add(p);
        }
        if (text != null) sp.Children.Add(Ui.Text(text, _fg, 12, FontWeights.SemiBold));
        var b = new Border
        {
            CornerRadius = new CornerRadius(14), Padding = new Thickness(12, 0, 12, 0), Height = 28, MinWidth = 28,
            Background = normal, Child = sp, Cursor = Cursors.Arrow, VerticalAlignment = VerticalAlignment.Center,
        };
        b.MouseEnter += (_, _) => b.Background = hover;
        b.MouseLeave += (_, _) => b.Background = normal;
        Click(b, click);
        Ui.AutomationName(b, name ?? text);
        return b;
    }

    private static TextBlock Caption(string text, Brush fg)
    {
        var tb = Ui.Text(text.ToUpperInvariant(), fg, 10.5, FontWeights.SemiBold);
        tb.Margin = new Thickness(8, 10, 8, 4);
        return tb;
    }

    private TextBlock Note(string text)
    {
        var tb = Ui.Text(text, _sub, 12);
        tb.TextWrapping = TextWrapping.Wrap;
        tb.TextTrimming = TextTrimming.None;
        tb.Margin = new Thickness(8, 6, 8, 6);
        return tb;
    }

    /// <summary>A list row: hover highlight, the whole row clickable when <paramref name="click"/> is set.</summary>
    private Border Row(UIElement content, Action? click, Brush? bg = null, string? name = null)
    {
        var rest = bg ?? Brushes.Transparent;
        var row = new Border
        {
            CornerRadius = new CornerRadius(10), Padding = new Thickness(8, 6, 8, 6), MinHeight = 44,
            Background = rest, Child = content, Cursor = Cursors.Arrow,
        };
        if (click != null)
        {
            row.MouseEnter += (_, _) => row.Background = _hoverBg;
            row.MouseLeave += (_, _) => row.Background = rest;
            Click(row, click);
        }
        if (name != null) Ui.AutomationName(row, name);
        return row;
    }

    private FrameworkElement LinkRow(string text, Action click)
    {
        var tb = Ui.Text(text, _sub, 12.5);
        var row = new Border { CornerRadius = new CornerRadius(8), Padding = new Thickness(8, 7, 8, 7), Background = Brushes.Transparent, Child = tb, Cursor = Cursors.Arrow };
        row.MouseEnter += (_, _) => { row.Background = _hoverBg; tb.Foreground = _fg; };
        row.MouseLeave += (_, _) => { row.Background = Brushes.Transparent; tb.Foreground = _sub; };
        Click(row, click);
        Ui.AutomationName(row, text.TrimEnd('…'));
        return row;
    }

    /// <summary>Name over a smaller second line, filling the row's middle.</summary>
    private FrameworkElement TwoLines(string top, UIElement? bottom)
    {
        var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 8, 0) };
        col.Children.Add(Ui.Text(top, _fg, 13, FontWeights.SemiBold));
        if (bottom != null) col.Children.Add(bottom);
        return col;
    }

    private static DockPanel Line3(UIElement left, UIElement middle, UIElement? right)
    {
        var d = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(left, System.Windows.Controls.Dock.Left);
        d.Children.Add(left);
        if (right != null)
        {
            DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
            d.Children.Add(right);
        }
        d.Children.Add(middle);
        return d;
    }

    // ───────────────────────── Wi-Fi ─────────────────────────

    private async void Scan(bool fresh)
    {
        if (_pageKind != PageKind.Wifi || _wifi.State == SwitchState.Off) return;
        if (fresh) { if (_scanning) return; _scanning = true; }
        try
        {
            var (status, list) = await WifiNetworks.ScanAsync(fresh);
            if (_pageKind != PageKind.Wifi) return;
            _wifiStatus = status;
            if (list.Count > 0 || fresh || status != WifiNetworks.Status.Ok) _nets = list;
            if (fresh) _scannedOnce = true;
            RenderWifi();
        }
        finally { if (fresh) _scanning = false; }
    }

    /// <summary>Rebuild the list. A new scan (<paramref name="force"/> false) waits while a password is being
    /// typed, so the box isn't rebuilt under the keys; what you click always shows.</summary>
    private void RenderWifi(bool force = false)
    {
        if (_pageBody == null || _pageKind != PageKind.Wifi) return;
        if (!force && _pwFor != null && _pageBody.IsKeyboardFocusWithin) return;
        var body = _pageBody;
        body.Children.Clear();

        if (_wifi.State == SwitchState.Off) body.Children.Add(Note("Wi-Fi is off."));
        else if (_wifi.State == SwitchState.Unavailable || _wifiStatus == WifiNetworks.Status.NoAdapter) body.Children.Add(Note("There’s no Wi-Fi on this PC."));
        else if (_wifiStatus == WifiNetworks.Status.Denied)
        {
            body.Children.Add(Note("Windows lets apps list Wi-Fi networks only with location access. Turn on “Let desktop apps access your location” to see them here."));
            body.Children.Add(LinkRow("Location settings…", () => { Close(); SystemControls.OpenUri("ms-settings:privacy-location"); }));
        }
        else
        {
            var known = _nets.Where(n => n.Connected || n.Known).ToList();
            var other = _nets.Where(n => !n.Connected && !n.Known).ToList();
            if (known.Count > 0)
            {
                body.Children.Add(Caption(known.Count == 1 ? "Known network" : "Known networks", _sub));
                foreach (var n in known) body.Children.Add(NetRow(n));
            }
            var cap = new DockPanel();
            var looking = Ui.Text(_scanning || !_scannedOnce ? "Looking…" : "", _sub, 11);
            looking.Margin = new Thickness(0, 10, 8, 4);
            DockPanel.SetDock(looking, System.Windows.Controls.Dock.Right);
            cap.Children.Add(looking);
            cap.Children.Add(Caption("Other networks", _sub));
            body.Children.Add(cap);
            if (other.Count == 0) body.Children.Add(Note(_scannedOnce ? "No other networks in reach." : "Looking for networks…"));
            foreach (var n in other) body.Children.Add(NetRow(n));
        }
        if (IsLoaded()) _m.Relayout();
    }

    private bool IsLoaded() => _page.IsLoaded;

    private FrameworkElement NetRow(WifiNetworks.Net n)
    {
        bool busy = _connecting == n.Ssid;
        var icon = SignalIcon(n.Bars, n.Connected ? Brushes.White : _fg);
        string? second = busy ? "Connecting…" : n.Connected ? (n.Secured ? "Connected, secured" : "Connected") : _errorFor == n.Ssid && _pwFor != n.Ssid ? _error : null;
        var sub = second == null ? null : Ui.Text(second, n.Connected ? Theme.Brush(Color.FromArgb(210, 255, 255, 255)) : _sub, 11);
        UIElement? right = null;
        if (n.Connected) right = Pill("Disconnect", null, () => { WifiNetworks.Disconnect(); Refresh(); Rescan(); });
        else if (n.Secured)
        {
            var l = Icons.Line(LockIcon, 13, _sub, 2);
            l.VerticalAlignment = VerticalAlignment.Center;
            right = l;
        }
        var line = Line3(icon, TwoLines(n.Ssid, sub), right);
        var nameText = n.Ssid + (n.Connected ? ", connected" : "") + (n.Secured ? ", secured" : "");
        if (n.Connected)
            return Row(line, null, Theme.Brush(Theme.WithAlpha(_t.Accent, 0.30)), nameText);

        var row = Row(line, busy ? null : () => PickNetwork(n), null, nameText);
        if (_pwFor != n.Ssid) return row;
        var group = new StackPanel();
        group.Children.Add(row);
        group.Children.Add(PasswordBox(n));
        return group;
    }

    private void Rescan()
    {
        var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1.5) };
        t.Tick += (_, _) => { t.Stop(); Scan(false); };
        t.Start();
    }

    private void PickNetwork(WifiNetworks.Net n)
    {
        if (_connecting != null) return;
        if (n.Secured && !n.Known)
        {
            _pwFor = _pwFor == n.Ssid ? null : n.Ssid;
            if (_errorFor != n.Ssid) _error = null;
            RenderWifi(true);
            return;
        }
        Connect(n, null, true);
    }

    private async void Connect(WifiNetworks.Net n, string? password, bool automatic)
    {
        _connecting = n.Ssid;
        _errorFor = _error = null;
        RenderWifi(true);
        string? why = await WifiNetworks.ConnectAsync(n, password, automatic);
        _connecting = null;
        if (_pageKind != PageKind.Wifi) return;
        if (why == null) _pwFor = null;
        else { _errorFor = n.Ssid; _error = why; }
        RenderWifi(true);
        if (why == null) { Refresh(); Scan(false); Rescan(); }
    }

    private FrameworkElement PasswordBox(WifiNetworks.Net n)
    {
        var box = new StackPanel { Margin = new Thickness(8, 2, 8, 8) };
        var label = Ui.Text("Password for " + n.Ssid, _sub, 11.5);
        label.Margin = new Thickness(2, 0, 0, 5);
        box.Children.Add(label);
        var pw = new System.Windows.Controls.PasswordBox
        {
            FontSize = 13, FontFamily = Ui.Font, Padding = new Thickness(8, 5, 8, 5), Foreground = _fg, CaretBrush = _fg,
            Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.08)), BorderBrush = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.25)),
            BorderThickness = new Thickness(1), IsEnabled = _connecting == null,
        };
        System.Windows.Automation.AutomationProperties.SetName(pw, "Password for " + n.Ssid);
        box.Children.Add(new Border { CornerRadius = new CornerRadius(6), ClipToBounds = true, Child = pw });
        var auto = new CheckBox
        {
            Content = Ui.Text("Connect automatically", _fg, 12), IsChecked = true, Margin = new Thickness(0, 8, 0, 0),
            Foreground = _fg, VerticalContentAlignment = VerticalAlignment.Center,
        };
        box.Children.Add(auto);
        if (_errorFor == n.Ssid && _error != null)
        {
            var err = Ui.Text(_error, Theme.Brush(Color.FromRgb(0xF2, 0x6D, 0x6D)), 12, FontWeights.SemiBold);
            err.Margin = new Thickness(2, 6, 0, 0);
            box.Children.Add(err);
        }
        void Go()
        {
            if (_connecting != null || pw.Password.Length == 0) return;
            Connect(n, pw.Password, auto.IsChecked == true);
        }
        pw.KeyDown += (_, e) => { if (e.Key == Key.Enter) { e.Handled = true; Go(); } };
        var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 8, 0, 0) };
        var cancel = Pill("Cancel", null, () => { _pwFor = null; _errorFor = _error = null; RenderWifi(true); });
        var connect = Pill(_connecting == n.Ssid ? "Connecting…" : "Connect", null, Go);
        connect.Margin = new Thickness(8, 0, 0, 0);
        if (_connecting == null) { connect.Background = _accent; ((TextBlock)((StackPanel)connect.Child).Children[0]).Foreground = Brushes.White; }
        buttons.Children.Add(cancel);
        buttons.Children.Add(connect);
        box.Children.Add(buttons);
        // Typing goes straight into the box.
        pw.Loaded += (_, _) => { if (pw.IsEnabled) { _m.Activate(); pw.Focus(); Keyboard.Focus(pw); } };
        return new Border { CornerRadius = new CornerRadius(10), Background = _faint, Margin = new Thickness(0, 2, 0, 4), Child = box };
    }

    /// <summary>Three arcs and a dot, the arcs lit by signal strength (0–4 bars).</summary>
    private static FrameworkElement SignalIcon(int bars, Brush fg)
    {
        var g = new Grid { Width = 20, Height = 20, VerticalAlignment = VerticalAlignment.Center };
        string[] arcs = { "M9 16a5 5 0 0 1 6 0", "M5.5 12.5a10 10 0 0 1 13 0", "M2 9a15 15 0 0 1 20 0" };
        for (int i = 0; i < 3; i++)
        {
            var p = Icons.Line(arcs[i], 20, fg, 2);
            p.Opacity = bars >= i + 2 || i == 0 && bars >= 1 ? 1 : 0.28;
            g.Children.Add(p);
        }
        g.Children.Add(Icons.Line(Icons.WifiDot, 20, fg, 2));
        return g;
    }

    // ───────────────────────── Bluetooth ─────────────────────────

    private void StartNearby()
    {
        if (_nearby != null || _bt.State != SwitchState.On) return;
        _nearby = new BtDevices.Nearby();
        _nearby.Changed += () => { if (_pageKind == PageKind.Bluetooth) RenderBluetooth(); };
    }

    private async void ReadPaired()
    {
        // While a device is connecting, keep looking even from the main page: its Bluetooth tile says so too.
        bool watching = _pageKind == PageKind.Bluetooth || _pending.Count > 0;
        if (!watching || _closed || _btBusy || _working.Count > 0) return;
        if (_bt.State == SwitchState.Off) { _pending.Clear(); RenderBluetooth(); return; }
        _btBusy = true;
        try
        {
            var list = await BtDevices.PairedAsync();
            // No answer yet: the list keeps what it showed, and the next tick asks again.
            if (_closed || list == null || (_pageKind != PageKind.Bluetooth && _pending.Count == 0)) return;
            _paired = _lastPaired = list;
            _pairedRead = true;
            SettlePending();
            KnowConnected();
            RenderBluetooth();
        }
        finally { _btBusy = false; }
    }

    /// <summary>
    /// A device that's waiting is done once Windows says it's connected (or gone). Windows says nothing in
    /// between, so until then the row shows Connecting…; after <see cref="PendingSec"/> it gives up.
    /// </summary>
    private void SettlePending()
    {
        foreach (var (id, p) in _pending.ToList())
        {
            var d = _paired.FirstOrDefault(x => x.Id == id);
            if (d == null || d.Connected == p.connect) { _pending.Remove(id); continue; }
            if ((DateTime.Now - p.since).TotalSeconds < PendingSec) continue;
            _pending.Remove(id);
            if (p.connect) _didntConnect.Add(id);
            Log.Write($"bluetooth: {(p.connect ? "connect" : "disconnect")} not done after {PendingSec} s");
        }
        if (_pending.Count == 0) { _pendingTimer?.Stop(); _pendingTimer = null; }
    }

    private void RenderBluetooth()
    {
        if (_pageBody == null || _pageKind != PageKind.Bluetooth) return;
        var body = _pageBody;
        body.Children.Clear();
        if (_bt.State == SwitchState.Off) body.Children.Add(Note("Bluetooth is off."));
        else if (_bt.State == SwitchState.Unavailable) body.Children.Add(Note("There’s no Bluetooth on this PC."));
        else
        {
            body.Children.Add(Caption("My devices", _sub));
            if (!_pairedRead) body.Children.Add(Note("…"));
            else if (_paired.Count == 0) body.Children.Add(Note("No devices paired yet."));
            foreach (var d in _paired) body.Children.Add(DeviceRow(d, false));

            var cap = new DockPanel();
            var looking = Ui.Text("Looking…", _sub, 11);
            looking.Margin = new Thickness(0, 10, 8, 4);
            DockPanel.SetDock(looking, System.Windows.Controls.Dock.Right);
            cap.Children.Add(looking);
            cap.Children.Add(Caption("Nearby", _sub));
            body.Children.Add(cap);
            var near = _nearby?.Devices.Where(n => !_paired.Any(p => p.Name == n.Name)).ToList() ?? new();
            if (near.Count == 0) body.Children.Add(Note("Put a device in pairing mode to see it here."));
            foreach (var d in near) body.Children.Add(DeviceRow(d, true));
        }
        if (IsLoaded()) _m.Relayout();
    }

    private FrameworkElement DeviceRow(BtDevices.Device d, bool nearby)
    {
        string icon = d.Kind switch
        {
            BtDevices.Kind.Audio => HeadphonesIcon,
            BtDevices.Kind.Input => KeyboardIcon,
            BtDevices.Kind.Phone => PhoneIcon,
            _ => M.BluetoothIcon,
        };
        bool lit = d.Connected && !nearby;
        var glyph = Icons.Line(icon, 17, lit ? Brushes.White : _fg, 1.8);
        glyph.HorizontalAlignment = HorizontalAlignment.Center;
        glyph.VerticalAlignment = VerticalAlignment.Center;
        var circle = new Border
        {
            Width = 32, Height = 32, CornerRadius = new CornerRadius(16), Child = glyph, VerticalAlignment = VerticalAlignment.Center,
            Background = lit ? _accent : Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12)),
        };
        bool working = _working.Contains(d.Id);
        bool pending = !nearby && _pending.ContainsKey(d.Id);
        bool failed = !nearby && !working && !pending && !d.Connected && _didntConnect.Contains(d.Id);
        UIElement? second = null;
        string? stateName = null;
        if (!nearby)
        {
            var sp = new StackPanel { Orientation = Orientation.Horizontal };
            bool connecting = pending ? _pending[d.Id].connect : !d.Connected;
            string state = working || pending ? (connecting ? "Connecting…" : "Disconnecting…")
                : failed ? "Didn’t connect. Is it on and in reach?"
                : d.Connected ? "Connected" : "Not connected";
            stateName = state;
            var stateText = Ui.Text(state, failed ? Theme.Brush(Color.FromRgb(0xF2, 0xB3, 0x6B)) : _sub, 11);
            stateText.TextTrimming = TextTrimming.CharacterEllipsis;
            sp.Children.Add(stateText);
            if (d.Connected && d.Battery is int b && !working && !pending) sp.Children.Add(Battery(b));
            second = sp;
        }
        else if (working) second = Ui.Text("Pairing…", _sub, 11);

        UIElement? right = null;
        if (nearby && !working) right = Pill("Pair", null, () => Pair(d));
        else if (!nearby && (working || pending)) right = Spinner();
        else if (!nearby && d.CanSwitch) right = Pill(failed ? "Try again" : d.Connected ? "Disconnect" : "Connect", null, () => Switch(d));
        string name = d.Name + (nearby ? ", nearby" : ", " + (stateName ?? "").TrimEnd('…', '.').ToLowerInvariant()) + (d.Battery is int bb && d.Connected ? $", battery {bb}%" : "");
        return Row(Line3(circle, TwoLines(d.Name, second), right), null, null, name);
    }

    private FrameworkElement Battery(int pct)
    {
        var shell = new Border
        {
            Width = 16, Height = 8, CornerRadius = new CornerRadius(2), BorderThickness = new Thickness(1), BorderBrush = _sub,
            Padding = new Thickness(1), VerticalAlignment = VerticalAlignment.Center,
            Child = new Border { Width = Math.Max(1, 12 * pct / 100.0), HorizontalAlignment = HorizontalAlignment.Left, CornerRadius = new CornerRadius(1), Background = pct <= 15 ? Theme.Brush(Color.FromRgb(0xF2, 0x6D, 0x6D)) : _sub },
        };
        var sp = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(8, 0, 0, 0) };
        sp.Children.Add(shell);
        var t = Ui.Text(pct + "%", _sub, 11);
        t.Margin = new Thickness(4, 0, 0, 0);
        sp.Children.Add(t);
        return sp;
    }

    /// <summary>
    /// Connect or disconnect. Windows answers "taken" at once but only says the device is connected once it
    /// really is, a few seconds later, so the row says Connecting… until then instead of claiming it early.
    /// </summary>
    private async void Switch(BtDevices.Device d)
    {
        bool connect = !d.Connected;
        _didntConnect.Remove(d.Id);
        _working.Add(d.Id);
        _pending[d.Id] = (connect, DateTime.Now, d.Name);
        RenderBluetooth();
        ShowBluetooth(_bt.State);
        bool? ok = await BtDevices.SetConnectedAsync(d, connect);
        _working.Remove(d.Id);
        if (_closed) return;
        if (ok == false) { _pending.Remove(d.Id); Close(); SystemControls.OpenUri("ms-settings:bluetooth"); return; }
        // Taken (or no answer, when the device may still follow): wait for Windows to say it's done.
        _pending[d.Id] = (connect, DateTime.Now, d.Name);
        RenderBluetooth();
        ShowBluetooth(_bt.State);
        if (_pendingTimer == null)
        {
            _pendingTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            _pendingTimer.Tick += (_, _) => { if (_closed) { _pendingTimer?.Stop(); _pendingTimer = null; } else ReadPaired(); };
            _pendingTimer.Start();
        }
        ReadPaired();
    }

    /// <summary>A small turning ring, where the Connect button was.</summary>
    private FrameworkElement Spinner()
    {
        var ring = new Path
        {
            Data = Geometry.Parse("M8 1.5a6.5 6.5 0 1 1 -6.5 6.5"), Stroke = _sub, StrokeThickness = 1.8,
            StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round, Width = 16, Height = 16,
            RenderTransformOrigin = new Point(0.5, 0.5), Margin = new Thickness(0, 0, 8, 0), VerticalAlignment = VerticalAlignment.Center,
        };
        var turn = new RotateTransform();
        ring.RenderTransform = turn;
        if (Motion.Current != Motion.Level.Off)
        {
            // The list is drawn again every second while it waits: start where the last ring was, so it doesn't jump.
            double from = DateTime.Now.TimeOfDay.TotalMilliseconds % 900 / 900 * 360;
            turn.BeginAnimation(RotateTransform.AngleProperty,
                new System.Windows.Media.Animation.DoubleAnimation(from, from + 360, TimeSpan.FromMilliseconds(900)) { RepeatBehavior = System.Windows.Media.Animation.RepeatBehavior.Forever });
        }
        System.Windows.Automation.AutomationProperties.SetName(ring, "Working");
        return ring;
    }

    /// <summary>What the list knows is connected goes to the Bluetooth row on the main page too.</summary>
    private void KnowConnected()
    {
        _lastBtNames = _paired.Where(p => p.Connected).OrderByDescending(p => p.Kind == BtDevices.Kind.Audio).Select(p => p.Name).ToList();
        _btNamesAt = DateTime.Now;
        ShowBluetooth(_bt.State);
    }

    private async void Pair(BtDevices.Device d)
    {
        _working.Add(d.Id);
        RenderBluetooth();
        bool ok = await BtDevices.PairAsync(d.Id);
        _working.Remove(d.Id);
        if (_pageKind != PageKind.Bluetooth) return;
        if (!ok) { Close(); SystemControls.OpenUri("ms-settings:bluetooth"); return; }
        if (WifiNetworks.Fake) _paired.Add(d with { Connected = true });
        RenderBluetooth();
        ReadPaired();
    }
}
