using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace BarDock;

/// <summary>Settings for the bar's extras, the screens the bar and dock go on, and hot corners.</summary>
internal sealed partial class SettingsWindow
{
    private void BarExtrasRows()
    {
        Add(Toggle("Calendar", "Clicking the clock opens the month, with events from calendar links you add", _s.Calendar, on =>
        {
            _s.Calendar = on;
            _hub.ApplyExtras();
        }));
        if (_s.Calendar)
            Add(Indented(CalendarCard.FeedsEditor(_s, _t, () => { _s.Save(); _hub.ApplyExtras("calendar"); })));

        Add(Toggle("Weather", "The temperature in the bar; click it for the forecast", _s.Weather, on =>
        {
            _s.Weather = on;
            _hub.ApplyExtras();
        }));
        if (_s.Weather)
            Add(Indented(WeatherCard.PlaceEditor(_s, _t, () => { _s.Save(); _hub.ApplyExtras("weather"); })));

        Add(Toggle("Control Center", "Wi-Fi, Bluetooth, Do not disturb, brightness, sound, what’s playing and more in one card", _s.ControlCenter, on =>
        {
            _s.ControlCenter = on;
            _hub.ApplyExtras();
        }));
        if (_s.ControlCenter)
        {
            Add(Toggle("Wi-Fi and Bluetooth lists", "Click Wi-Fi’s or Bluetooth’s name to see the networks and devices around, to connect or pair right there", _s.ControlCenterLists, on => _s.ControlCenterLists = on));
            Add(Toggle("Edit mode", "Tiles in sizes of your choice, from one square to the full width; click Edit at the bottom of the card to move, resize or hide them. Off: the classic layout", _s.ControlCenterGrid, on => Change(() => _s.ControlCenterGrid = on)));
            Add(Indented(ControlCenterEditor()));
        }
        Add(Toggle("Battery card", "Click the battery for the charge, time left and Windows’ power mode; off opens Windows’ battery settings", _s.BatteryCard, on => _s.BatteryCard = on));
        Add(Toggle("System info", "CPU, memory and network speed in the bar; click for the busiest apps", _s.SystemMonitor, on =>
        {
            _s.SystemMonitor = on;
            _hub.ApplyExtras();
        }));
        Add(Toggle("3D printer", "A running print shows in the clock island, with pause and stop", _s.Printer3D, on =>
        {
            _s.Printer3D = on;
            _hub.ApplyExtras("printer");
        }));
        if (_s.Printer3D) PrinterRows();

        Add(Toggle("File Explorer buttons", "New folder, copy path, open in Terminal and hidden files, while File Explorer is in front", _s.ExplorerActions, on =>
        {
            _s.ExplorerActions = on;
            _hub.ApplyExtras();
        }));
        Add(Toggle("Window tabs", "When the app in front has several windows, they show as tabs in the bar", _s.WindowTabs, on =>
        {
            _s.WindowTabs = on;
            _hub.ApplyExtras();
        }));
        Add(Row("Start button", _s.StartButton == "launcher" ? "The button opens BarDock’s menu; the Windows key alone opens its launcher (Win plus a key still goes to Windows)"
                : _s.StartButton == "menu" ? "The button opens BarDock’s menu: this PC, settings, recent items and power" : "The button opens Windows’ Start",
            Segments(new[] { ("windows", "Windows Start"), ("menu", "Menu"), ("launcher", "Menu + launcher") }, _s.StartButton, k =>
            {
                _s.StartButton = k;
                App.Current_.ApplyStartKey();
            })));
        Add(Toggle("App menu", "Clicking the app’s name lists its windows, and can minimise, zoom or quit it", _s.AppMenu, on => _s.AppMenu = on));

        Add(Toggle("Brightness in the clock", "The clock shows the screen’s brightness when it changes, like the volume", _s.BrightnessIsland, on =>
        {
            _s.BrightnessIsland = on;
            App.Current_.ForBars(b => b.ApplyBrightness());
        }));
        Add(Toggle("BarDock’s volume pop-up", "The volume keys show the change in the clock instead of Windows’ pop-up", _s.VolumeKeys, on =>
        {
            _s.VolumeKeys = on;
            App.Current_.ApplyVolumeKeys();
        }));
        Add(Toggle("Sound icon shows the device", "Headphones, earbuds, a headset or a screen instead of the speaker, when the sound goes there", _s.SoundOutputIcon, on =>
        {
            _s.SoundOutputIcon = on;
            App.Current_.ForBars(b => b.ApplySoundOutput());
        }));
        Add(Toggle("Show when the sound moves", "Plug in headphones or connect earbuds and the clock shows the device and its volume for a moment", _s.SoundOutputIsland, on => _s.SoundOutputIsland = on));

        Add(Toggle("Hide the bar with a shortcut", "Hidden, it gets out of windows’ way like the dock; push the mouse against the top edge to see it", _s.BarHideKey, on =>
        {
            _s.BarHideKey = on;
            if (!on) _s.BarHidden = false;
            App.Current_.ForBars(b => b.ApplyShortcuts());
            App.Current_.SetBarsHidden(_s.BarHidden);
        }));
        if (_s.BarHideKey)
        {
            Add(Row("Hide shortcut", null, Hotkeys.Editor(_s.BarHideShortcut, _t, _dark, k =>
            {
                _s.BarHideShortcut = k;
                _s.Save();
                App.Current_.ForBars(b => b.ApplyShortcuts());
            })));
            Add(Row("Hidden", "Out of the way: there while the top of the screen is clear, gone when a window reaches it",
                Segments(new[] { ("dodge", "Out of the way"), ("always", "Fully") }, _s.BarHideMode, k =>
                {
                    _s.BarHideMode = k;
                    App.Current_.ForBars(b => b.ApplyHideMode());
                })));
        }

        Add(Toggle("BarDock search", "The bar’s magnifier and a shortcut open a search for apps, files, settings and sums", _s.Search, on =>
        {
            _s.Search = on;
            App.Current_.ForBars(b => b.ApplyShortcuts());
        }));
        if (_s.Search)
            Add(Row("Search shortcut", "Alt+Space is free unless another launcher took it", Hotkeys.Editor(_s.SearchShortcut, _t, _dark, k =>
            {
                _s.SearchShortcut = k;
                _s.Save();
                App.Current_.ForBars(b => b.ApplyShortcuts());
            })));
    }

    private FrameworkElement Indented(FrameworkElement e)
    {
        e.Margin = new Thickness(28, 4, 14, 10);
        return e;
    }

    // ───────────────────────── 3D printer ─────────────────────────

    private string? _printerTest;

    private void PrinterRows()
    {
        var p = _s.Printer;
        string kind = (p.Kind ?? "bambu").ToLowerInvariant();
        Add(Row("Printer", kind switch
        {
            "moonraker" => "Klipper printers (Voron, Creality K1, Sovol…) through Moonraker",
            "octoprint" => "Any printer run by OctoPrint",
            _ => "Bambu Lab, in LAN mode: the access code and serial are on the printer’s screen",
        }, Segments(new[] { ("bambu", "Bambu Lab"), ("moonraker", "Klipper"), ("octoprint", "OctoPrint") }, kind, k =>
        {
            p.Kind = k;
            _printerTest = null;
            _hub.ApplyExtras("printer");
        })));
        Add(Row("Address", "The printer’s IP address or name on your network", Field(p.Host, "192.168.1.50", v => p.Host = v)));
        if (kind == "bambu")
        {
            Add(Row("Serial number", null, Field(p.Serial, "01P00A…", v => p.Serial = v)));
            Add(Row("Access code", "Kept encrypted for your Windows account", Field(p.Secret, "", v => p.Secret = v, secret: true)));
        }
        else
        {
            Add(Row(kind == "octoprint" ? "API key" : "API key (if set)", "Kept encrypted for your Windows account", Field(p.Secret, "", v => p.Secret = v, secret: true)));
        }
        Add(Row("Name", "What the island calls it", Field(p.Name, "3D printer", v => p.Name = v)));
        Add(Row("Test connection", _printerTest, TextButton(_printerTest == "Testing…" ? "Testing…" : "Test", async () =>
        {
            if (_printerTest == "Testing…") return;
            _printerTest = "Testing…";
            Render();
            string? err;
            try
            {
                using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(12));
                err = await PrinterWatcher.TestAsync(p, cts.Token);
            }
            catch (Exception ex) { err = ex.Message; }
            _printerTest = err == null ? "Connected" : err;
            if (IsLoaded) Render();
        })));
    }

    /// <summary>A text box; the setting is saved (and the printer reconnected) when you leave it or press Enter.</summary>
    private FrameworkElement Field(string value, string placeholder, Action<string> set, bool secret = false)
    {
        Control box;
        Func<string> read;
        if (secret)
        {
            var pb = new PasswordBox { Password = value };
            box = pb; read = () => pb.Password;
        }
        else
        {
            var tb = new TextBox { Text = value };
            box = tb; read = () => tb.Text;
        }
        box.Width = 220; box.Height = 30;
        box.Padding = new Thickness(6, 0, 6, 0);
        box.VerticalContentAlignment = VerticalAlignment.Center;
        box.Background = _ctrl; box.Foreground = _fg; box.BorderBrush = _line; box.BorderThickness = new Thickness(1);
        box.FontSize = 12.5;
        if (box is TextBox t) { t.CaretBrush = _fg; if (placeholder.Length > 0) t.ToolTip = "e.g. " + placeholder; }
        if (box is PasswordBox p) p.CaretBrush = _fg;
        string last = value;
        void Commit()
        {
            string v = read().Trim();
            if (v == last) return;
            last = v;
            set(v);
            _s.Save();
            _printerTest = null;
            _hub.ApplyExtras("printer");
        }
        box.LostKeyboardFocus += (_, _) => Commit();
        box.KeyDown += (_, e) => { if (e.Key == Key.Enter) Commit(); };
        return box;
    }

    // ───────────────────────── screens and hot corners ─────────────────────────

    private void ScreensRows()
    {
        var screens = Screens.All();
        ScreenChoice("Top bar", "bar", screens, () => _s.BarScreens, v => _s.BarScreens = v, _s.BarScreenIds);
        if (_s.ShowDock)
            ScreenChoice("Dock", "dock", screens, () => _s.DockScreens, v => _s.DockScreens = v, _s.DockScreenIds);

        foreach (var (label, get, set) in new (string, Func<string>, Action<string>)[]
        {
            ("Top-left corner", () => _s.CornerTopLeft, v => _s.CornerTopLeft = v),
            ("Top-right corner", () => _s.CornerTopRight, v => _s.CornerTopRight = v),
            ("Bottom-left corner", () => _s.CornerBottomLeft, v => _s.CornerBottomLeft = v),
            ("Bottom-right corner", () => _s.CornerBottomRight, v => _s.CornerBottomRight = v),
        })
        {
            Add(Row(label, label.StartsWith("Top-left") ? "Push the mouse into a corner to do something. Not while a mouse button is held or a game is full screen" : null,
                Dropdown(HotCorners.Choices.ToArray(), get(), v => { set(v); App.Current_.ApplyCorners(); })));
        }
    }

    private void ScreenChoice(string what, string key, List<ScreenInfo> screens, Func<string> mode, Action<string> setMode, List<string> picked)
    {
        Add(Row(what + " on", screens.Count < 2 ? "Only one screen is connected now" : null,
            Segments(new[] { ("main", "Main screen"), ("all", "All screens"), ("pick", "Choose") }, mode(), k =>
            {
                setMode(k);
                if (k == "pick" && picked.Count == 0) picked.Add(screens.FirstOrDefault(s => s.Primary)?.Id ?? screens[0].Id);
                App.Current_.ReconcileScreens();
            })));
        if (mode() != "pick") return;
        foreach (var sc in screens)
        {
            bool on = picked.Contains(sc.Id);
            Add(Toggle("    " + sc.Name + (sc.Primary ? " (main)" : ""), $"{sc.Bounds.Width} × {sc.Bounds.Height}", on, v =>
            {
                if (v) { if (!picked.Contains(sc.Id)) picked.Add(sc.Id); }
                else if (picked.Count > 1) picked.Remove(sc.Id); // never none
                App.Current_.ReconcileScreens();
            }));
        }
    }

    /// <summary>A button showing the choice; clicking it opens the choices in a glass menu.</summary>
    private Border Dropdown((string Value, string Label)[] options, string current, Action<string> set)
    {
        string label = options.FirstOrDefault(o => o.Value == current).Label ?? options[0].Label;
        Border? b = null;
        b = TextButton(label + "  ▾", () =>
        {
            var m = new GlassMenu(_t, _s.Blur, 220);
            foreach (var (v, l) in options) m.Radio(l, v == current, () => Change(() => set(v)));
            var at = b!.PointToScreen(new Point(0, b.ActualHeight));
            double scale = PresentationSource.FromVisual(this)?.CompositionTarget?.TransformToDevice.M11 ?? 1;
            m.Open((int)at.X, (int)at.Y + 4, above: false, scale);
        });
        b.MinWidth = 170;
        return b;
    }
}
