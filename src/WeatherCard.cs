using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;

namespace BarDock;

/// <summary>
/// The weather card: drops from the temperature in the bar's right pill. The place, the temperature now
/// and today's high and low, the next six hours, and five days with their range drawn against the week's.
/// </summary>
internal static class WeatherCard
{
    private const double Width = 300;

    public static GlassMenu? Open_ { get; private set; }
    public static DateTime ClosedAt { get; private set; } = DateTime.MinValue;

    private static readonly Color Amber = Color.FromRgb(0xF5, 0x9E, 0x0B);

    /// <summary>Open the card under the bar, its right edge at <paramref name="rightPx"/>.</summary>
    public static GlassMenu Show(WeatherService svc, Settings s, Theme t, bool blur, int rightPx, int topPx, double scale)
    {
        var m = new GlassMenu(t, blur, Width);
        var host = new StackPanel();
        m.AddContent(host);

        void Fill()
        {
            host.Children.Clear();
            try { Build(host, svc, s, t); }
            catch (Exception ex) { Log.Write("weather card: " + ex.Message); }
        }
        void OnChanged() { Fill(); m.Relayout(); }

        Fill();
        Action handler = OnChanged;
        svc.Changed += handler;
        m.Closed += (_, _) =>
        {
            svc.Changed -= handler;
            if (Open_ == m) Open_ = null;
            ClosedAt = DateTime.Now;
        };
        Open_ = m;
        m.Open(rightPx, topPx, above: false, scale, alignRight: true);

        // Coming back after a long sleep: fetch now rather than at the next half hour.
        if (svc.Current is { } w && DateTime.Now - w.Fetched > TimeSpan.FromMinutes(45)) svc.Refresh();
        return m;
    }

    private static void Build(StackPanel host, WeatherService svc, Settings s, Theme t)
    {
        var fg = Theme.Brush(t.Fg);
        var sub = Theme.Brush(t.Sub);
        bool use24 = s.Use24Hour;

        if (s.WeatherLat == null || s.WeatherLon == null)
        {
            host.Children.Add(Message("Choose a place in Settings › Top bar", sub));
            return;
        }
        var w = svc.Current;
        if (w == null)
        {
            host.Children.Add(Message(svc.Failing ? "Couldn’t get the forecast. BarDock will try again shortly." : "Getting the forecast…", sub));
            return;
        }

        // ── now ──
        var place = Ui.Text(string.IsNullOrWhiteSpace(s.WeatherPlace) ? "Weather" : s.WeatherPlace, sub, 11);
        var temp = Ui.Text(WeatherService.Deg(w.Temp), fg, 40, FontWeights.Bold);
        temp.FontFamily = Ui.FontDisplay;
        temp.Margin = new Thickness(-1, -2, 0, -2);
        var line = Ui.Text(WeatherService.Describe(w.Code) + " · H " + WeatherService.Deg(w.TodayHi) + "  L " + WeatherService.Deg(w.TodayLo), fg, 12);
        var left = new StackPanel();
        left.Children.Add(place);
        left.Children.Add(temp);
        left.Children.Add(line);
        var big = Icons.Line(WeatherService.IconFor(w.Code, w.IsDay), 46, fg, 1.5);
        big.VerticalAlignment = VerticalAlignment.Top;
        big.Margin = new Thickness(8, 6, 0, 0);
        var top = new DockPanel { Margin = new Thickness(10, 6, 10, 8) };
        DockPanel.SetDock(big, System.Windows.Controls.Dock.Right);
        top.Children.Add(big);
        top.Children.Add(left);
        Ui.AutomationName(top, (s.WeatherPlace + ": " + WeatherService.Describe(w.Code) + ", " + WeatherService.Deg(w.Temp)).Trim(' ', ':'));
        host.Children.Add(top);

        // ── the next hours ──
        if (w.Hours.Count > 0)
        {
            var hours = new UniformGrid { Rows = 1, Columns = w.Hours.Count, Margin = new Thickness(4, 0, 4, 6) };
            foreach (var h in w.Hours)
            {
                var col = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center };
                var when = Ui.Text(h.Time.ToString(use24 ? "HH" : "h tt", CultureInfo.CurrentCulture).Trim(), sub, 11);
                when.HorizontalAlignment = HorizontalAlignment.Center;
                var ic = Icons.Line(WeatherService.IconFor(h.Code, h.IsDay), 16, fg, 1.5);
                ic.Margin = new Thickness(0, 4, 0, 4);
                var tt = Ui.Text(WeatherService.Deg(h.Temp), fg, 12, FontWeights.SemiBold);
                tt.HorizontalAlignment = HorizontalAlignment.Center;
                col.Children.Add(when);
                col.Children.Add(ic);
                col.Children.Add(tt);
                col.ToolTip = WeatherService.Describe(h.Code);
                hours.Children.Add(col);
            }
            host.Children.Add(hours);
        }

        // ── the next days ──
        if (w.Days.Count > 0)
        {
            host.Children.Add(new Border { Height = 1, Margin = new Thickness(8, 4, 8, 4), Background = Theme.Brush(t.Line) });
            double min = w.Days.Min(d => d.Lo), max = w.Days.Max(d => d.Hi);
            var track = Theme.Brush(Theme.WithAlpha(t.Fg, 0.12));
            var amber = Theme.Brush(Amber);
            var today = w.Days[0].Date;
            foreach (var d in w.Days)
            {
                var g = new Grid { Height = 28, Margin = new Thickness(10, 0, 10, 0) };
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(58) });
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(24) });
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(38) });
                g.ColumnDefinitions.Add(new ColumnDefinition());
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(38) });
                string name = d.Date == today ? "Today" : d.Date.ToString("ddd", CultureInfo.CurrentCulture);
                var day = Ui.Text(name, fg, 12.5, d.Date == today ? FontWeights.SemiBold : FontWeights.Normal);
                var ic = Icons.Line(WeatherService.IconFor(d.Code, true), 16, fg, 1.5);
                ic.HorizontalAlignment = HorizontalAlignment.Left;
                var lo = Ui.Text(WeatherService.Deg(d.Lo), sub, 12);
                lo.HorizontalAlignment = HorizontalAlignment.Right;
                lo.Margin = new Thickness(0, 0, 8, 0);
                var hi = Ui.Text(WeatherService.Deg(d.Hi), fg, 12, FontWeights.SemiBold);
                hi.HorizontalAlignment = HorizontalAlignment.Left;
                hi.Margin = new Thickness(8, 0, 0, 0);
                var bar = RangeBar(d.Lo, d.Hi, min, max, track, amber);
                Grid.SetColumn(ic, 1); Grid.SetColumn(lo, 2); Grid.SetColumn(bar, 3); Grid.SetColumn(hi, 4);
                g.Children.Add(day); g.Children.Add(ic); g.Children.Add(lo); g.Children.Add(bar); g.Children.Add(hi);
                g.ToolTip = WeatherService.Describe(d.Code);
                Ui.AutomationName(g, name + ": " + WeatherService.Describe(d.Code) + ", low " + WeatherService.Deg(d.Lo) + ", high " + WeatherService.Deg(d.Hi));
                host.Children.Add(g);
            }
        }

        // ── credit (the data is CC BY 4.0) ──
        var foot = Ui.Text("Weather data by Open-Meteo.com · updated " + w.Fetched.ToString(use24 ? "HH:mm" : "h:mm tt", CultureInfo.CurrentCulture).Trim(), sub, 11);
        foot.Margin = new Thickness(10, 6, 10, 4);
        foot.Cursor = Cursors.Hand;
        foot.ToolTip = "open-meteo.com";
        foot.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            try { Process.Start(new ProcessStartInfo("https://open-meteo.com/") { UseShellExecute = true }); }
            catch (Exception ex) { Log.Write("weather: " + ex.Message); }
            GlassMenu.Current?.CloseMenu();
        };
        host.Children.Add(foot);
    }

    private static TextBlock Message(string text, Brush sub)
    {
        var tb = Ui.Text(text, sub, 12);
        tb.TextWrapping = TextWrapping.Wrap;
        tb.TextTrimming = TextTrimming.None;
        tb.Margin = new Thickness(10, 8, 10, 8);
        return tb;
    }

    /// <summary>A 4 px track with the day's low to high filled in, on the scale of the whole week.</summary>
    private static FrameworkElement RangeBar(double lo, double hi, double min, double max, Brush track, Brush fill)
    {
        var g = new Grid { Height = 4, VerticalAlignment = VerticalAlignment.Center };
        var back = new Border { CornerRadius = new CornerRadius(2), Background = track };
        Grid.SetColumnSpan(back, 3);
        g.Children.Add(back);
        double span = max - min;
        double a = span > 0.01 ? Math.Clamp((lo - min) / span, 0, 1) : 0;
        double b = span > 0.01 ? Math.Clamp((hi - min) / span, 0, 1) : 1;
        if (b - a < 0.04) b = Math.Min(1, a + 0.04); // always a visible piece
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(a, GridUnitType.Star) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(b - a, GridUnitType.Star) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(Math.Max(0, 1 - b), GridUnitType.Star) });
        var bar = new Border { CornerRadius = new CornerRadius(2), Background = fill };
        Grid.SetColumn(bar, 1);
        g.Children.Add(bar);
        return g;
    }

    // ───────────────────────── in Settings ─────────────────────────

    /// <summary>
    /// The place and units for Settings › Top bar: search a town or city, or use where this PC is; °C or °F.
    /// Saves the settings and calls <paramref name="changed"/> after each change.
    /// </summary>
    public static FrameworkElement PlaceEditor(Settings s, Theme t, Action changed)
    {
        var ui = new EditorUi(t);
        var box = new StackPanel { Margin = new Thickness(14, 10, 14, 12) };

        // Title and units side by side.
        var head = new DockPanel { LastChildFill = true };
        var units = new ContentControl { Focusable = false, VerticalAlignment = VerticalAlignment.Top };
        DockPanel.SetDock(units, System.Windows.Controls.Dock.Right);
        head.Children.Add(units);
        var titles = new StackPanel();
        titles.Children.Add(Ui.Text("Place", ui.Fg, 13));
        titles.Children.Add(ui.Note("The forecast is for this place. Search for a town or city, or use where this PC is."));
        head.Children.Add(titles);
        box.Children.Add(head);

        var chosen = Ui.Text("", ui.Fg, 12.5, FontWeights.SemiBold);
        chosen.Margin = new Thickness(0, 2, 0, 8);
        box.Children.Add(chosen);

        void ShowChosen()
        {
            bool set = s.WeatherLat != null && s.WeatherLon != null;
            chosen.Text = set ? (string.IsNullOrWhiteSpace(s.WeatherPlace) ? "Chosen place" : s.WeatherPlace) : "No place chosen yet";
            chosen.Foreground = set ? ui.Fg : ui.Sub;
            chosen.FontWeight = set ? FontWeights.SemiBold : FontWeights.Normal;
        }
        void ShowUnits()
        {
            units.Content = ui.Segments(new[] { ("c", "°C"), ("f", "°F") }, s.WeatherUnit, k =>
            {
                if (string.Equals(s.WeatherUnit, k, StringComparison.OrdinalIgnoreCase)) return;
                s.WeatherUnit = k;
                s.Save();
                ShowUnits();
                Changed(changed);
            });
        }
        ShowChosen();
        ShowUnits();

        // Search.
        var (inputBox, input) = ui.Input("Town or city");
        var results = new StackPanel { Margin = new Thickness(0, 4, 0, 0) };
        var status = ui.Note("");
        status.Visibility = Visibility.Collapsed;
        int searchNo = 0;

        void Pick(string label, double lat, double lon)
        {
            s.WeatherPlace = label;
            s.WeatherLat = lat;
            s.WeatherLon = lon;
            s.Save();
            results.Children.Clear();
            input.Text = "";
            status.Visibility = Visibility.Collapsed;
            ShowChosen();
            Changed(changed);
        }

        void Status(string text)
        {
            status.Inlines.Clear();
            status.Text = text;
            status.Visibility = text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        async void Search()
        {
            string q = input.Text.Trim();
            results.Children.Clear();
            if (q.Length < 2) { Status("Type at least two letters."); return; }
            int no = ++searchNo;
            Status("Searching…");
            List<Place> found;
            try { found = await WeatherService.SearchPlacesAsync(q); }
            catch (Exception ex)
            {
                if (no != searchNo) return;
                Log.Write("weather search: " + ex.GetType().Name + ": " + ex.Message);
                Status("Couldn’t search. Check your internet connection.");
                return;
            }
            if (no != searchNo) return; // a newer search is on its way
            if (found.Count == 0) { Status("No places found with that name."); return; }
            Status("");
            foreach (var p in found)
                results.Children.Add(ui.ListRow(p.Label, () => Pick(p.Label, p.Lat, p.Lon)));
        }

        var searchBtn = ui.TextButton("Search", Search);
        searchBtn.Margin = new Thickness(8, 0, 0, 0);
        input.KeyDown += (_, e) => { if (e.Key == Key.Enter) { e.Handled = true; Search(); } };
        var searchRow = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(searchBtn, System.Windows.Controls.Dock.Right);
        searchRow.Children.Add(searchBtn);
        searchRow.Children.Add(inputBox);
        box.Children.Add(searchRow);
        box.Children.Add(results);

        // Where this PC is.
        bool locating = false;
        async void Locate()
        {
            if (locating) return;
            locating = true;
            searchNo++;
            results.Children.Clear();
            Status("Finding where this PC is…");
            (double lat, double lon)? at = null;
            try { at = await WeatherService.CurrentLocationAsync(); }
            catch (Exception ex) { Log.Write("weather location: " + ex.Message); }
            locating = false;
            if (at is { } p)
            {
                Pick("Current location", p.lat, p.lon);
                return;
            }
            Status("");
            status.Text = "";
            status.Inlines.Add(new System.Windows.Documents.Run("Location is off or not allowed. "));
            var link = new System.Windows.Documents.Hyperlink(new System.Windows.Documents.Run("Open location settings"))
            {
                Foreground = Theme.Brush(t.Accent), Cursor = Cursors.Hand,
            };
            link.Click += (_, _) =>
            {
                try { Process.Start(new ProcessStartInfo("ms-settings:privacy-location") { UseShellExecute = true }); }
                catch (Exception ex) { Log.Write("weather: " + ex.Message); }
            };
            status.Inlines.Add(link);
            status.Visibility = Visibility.Visible;
        }
        var here = ui.TextButton("Use my current location", Locate);
        here.HorizontalAlignment = HorizontalAlignment.Left;
        here.Margin = new Thickness(0, 8, 0, 0);
        box.Children.Add(here);
        status.Margin = new Thickness(0, 6, 0, 0);
        box.Children.Add(status);
        return box;
    }

    private static void Changed(Action changed)
    {
        try { changed(); } catch (Exception ex) { Log.Write("weather settings: " + ex.Message); }
    }
}

/// <summary>Controls for the settings editors of the bar's extras, in the Settings window's own look.</summary>
internal sealed class EditorUi
{
    public readonly Theme T;
    public readonly bool Dark;
    public readonly Brush Fg, Sub, Line, Ctrl, CtrlOn, CtrlHover, Item;

    public EditorUi(Theme t)
    {
        T = t;
        Dark = t.Fg.R > 128;
        Fg = Theme.Brush(t.Fg);
        Sub = Theme.Brush(Dark ? Color.FromRgb(0xA9, 0xA9, 0xB3) : Color.FromRgb(0x5B, 0x5B, 0x66));
        Line = Theme.Brush(t.Line);
        Ctrl = Theme.Brush(Theme.WithAlpha(t.Fg, 0.08));
        CtrlOn = Theme.Brush(Dark ? Color.FromArgb(0x33, 0xFF, 0xFF, 0xFF) : Colors.White);
        CtrlHover = Theme.Brush(Theme.WithAlpha(t.Fg, 0.14));
        Item = Theme.Brush(Theme.WithAlpha(t.Fg, 0.04));
    }

    public TextBlock Note(string text)
    {
        var n = Ui.Text(text, Sub, 11.5);
        n.TextWrapping = TextWrapping.Wrap;
        n.TextTrimming = TextTrimming.None;
        n.Margin = new Thickness(0, 2, 12, 6);
        return n;
    }

    public Border TextButton(string text, Action act)
    {
        var b = new Border
        {
            MinHeight = 30, Padding = new Thickness(14, 0, 14, 0), CornerRadius = new CornerRadius(7), Background = Ctrl,
            Child = Ui.Text(text, Fg, 12.5), Cursor = Cursors.Hand, Focusable = true,
        };
        b.MouseEnter += (_, _) => b.Background = CtrlHover;
        b.MouseLeave += (_, _) => b.Background = Ctrl;
        b.MouseLeftButtonUp += (_, _) => act();
        b.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) { e.Handled = true; act(); } };
        Ui.AutomationName(b, text);
        return b;
    }

    public Border Segments((string Key, string Label)[] options, string current, Action<string> set)
    {
        var p = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var (key, label) in options)
        {
            bool on = string.Equals(key, current, StringComparison.OrdinalIgnoreCase);
            var b = new Border
            {
                MinHeight = 28, Padding = new Thickness(11, 0, 11, 0), CornerRadius = new CornerRadius(6), Margin = new Thickness(p.Children.Count > 0 ? 2 : 0, 0, 0, 0),
                Background = on ? CtrlOn : Brushes.Transparent, Cursor = Cursors.Hand, Focusable = true,
                Child = Ui.Text(label, on ? Fg : Sub, 12, on ? FontWeights.SemiBold : FontWeights.Normal),
            };
            b.MouseLeftButtonUp += (_, _) => set(key);
            b.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) { e.Handled = true; set(key); } };
            Ui.AutomationName(b, label);
            p.Children.Add(b);
        }
        return new Border { Padding = new Thickness(2), CornerRadius = new CornerRadius(8), Background = Ctrl, Child = p };
    }

    /// <summary>A text box with rounded corners and a grey hint while it's empty.</summary>
    public (Border box, TextBox input) Input(string hint)
    {
        var tb = new TextBox
        {
            Background = Brushes.Transparent, Foreground = Fg, CaretBrush = Fg, BorderThickness = new Thickness(0),
            FontFamily = Ui.Font, FontSize = 12.5, Padding = new Thickness(6, 0, 6, 0),
            VerticalContentAlignment = VerticalAlignment.Center, MinHeight = 30,
            SelectionBrush = Theme.Brush(T.Accent),
        };
        var ghost = Ui.Text(hint, Sub, 12.5);
        ghost.Margin = new Thickness(9, 0, 0, 0);
        ghost.IsHitTestVisible = false;
        tb.TextChanged += (_, _) => ghost.Visibility = tb.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        System.Windows.Automation.AutomationProperties.SetName(tb, hint);
        var g = new Grid();
        g.Children.Add(ghost);
        g.Children.Add(tb);
        var box = new Border { CornerRadius = new CornerRadius(7), Background = Ctrl, BorderBrush = Line, BorderThickness = new Thickness(1), Child = g };
        tb.GotKeyboardFocus += (_, _) => box.BorderBrush = Theme.Brush(T.Accent);
        tb.LostKeyboardFocus += (_, _) => box.BorderBrush = Line;
        return (box, tb);
    }

    /// <summary>A row in a short list that does something when clicked (a search result).</summary>
    public Border ListRow(string text, Action act)
    {
        var b = new Border
        {
            MinHeight = 30, Padding = new Thickness(10, 0, 10, 0), Margin = new Thickness(0, 0, 0, 2), CornerRadius = new CornerRadius(7),
            Background = Item, Child = Ui.Text(text, Fg, 12.5), Cursor = Cursors.Hand, Focusable = true,
        };
        b.MouseEnter += (_, _) => b.Background = CtrlHover;
        b.MouseLeave += (_, _) => b.Background = Item;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; act(); };
        b.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) { e.Handled = true; act(); } };
        Ui.AutomationName(b, text);
        return b;
    }
}
