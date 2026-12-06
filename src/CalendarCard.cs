using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;

namespace BarDock;

/// <summary>
/// The calendar card: drops from the clock. A month to page through, today in the accent colour, a dot
/// under days with events, and the chosen day's events below (from the calendar links in Settings).
/// </summary>
internal static class CalendarCard
{
    private const double Width = 330;
    private const int MaxRows = 8;

    public static GlassMenu? Open_ { get; private set; }
    public static DateTime ClosedAt { get; private set; } = DateTime.MinValue;

    /// <summary>One colour per calendar link, in order.</summary>
    public static readonly Color[] Palette =
    {
        Color.FromRgb(0x60, 0xA5, 0xFA), Color.FromRgb(0xF5, 0x9E, 0x0B), Color.FromRgb(0x34, 0xD3, 0x99),
        Color.FromRgb(0xF4, 0x72, 0xB6), Color.FromRgb(0xA7, 0x8B, 0xFA),
    };

    public static Color FeedColor(int index) => Palette[((index % Palette.Length) + Palette.Length) % Palette.Length];

    /// <summary>Open the card under the bar, centred on <paramref name="centerXPx"/> (the clock island's middle).</summary>
    /// <param name="use24Hour">How to show times; when left out, as the bar's clock does.</param>
    public static GlassMenu Show(CalendarFeed? feed, Theme t, bool blur, int centerXPx, int topPx, double scale, bool? use24Hour = null)
    {
        bool use24 = use24Hour ?? Use24FromSettings();
        var m = new GlassMenu(t, blur, Width);
        var view = new MonthView(m, feed, t, use24);
        m.AddContent(view.Root);

        Action handler = view.Refill;
        if (feed != null) feed.Changed += handler;
        // Page through months with the arrow keys too.
        m.PreviewKeyDown += (_, e) =>
        {
            if (e.Key is Key.Left or Key.PageUp) { view.Move(-1); e.Handled = true; }
            else if (e.Key is Key.Right or Key.PageDown) { view.Move(1); e.Handled = true; }
            else if (e.Key == Key.Home) { view.GoToday(); e.Handled = true; }
        };
        m.Closed += (_, _) =>
        {
            if (feed != null) feed.Changed -= handler;
            if (Open_ == m) Open_ = null;
            ClosedAt = DateTime.Now;
        };
        Open_ = m;
        // GlassMenu lines a right-aligned card's right edge up with the anchor: put that half a card right of centre.
        int halfPx = (int)Math.Round(Math.Round(Width * scale) / 2);
        m.Open(centerXPx + halfPx, topPx, above: false, scale, alignRight: true);
        return m;
    }

    private static bool Use24FromSettings()
    {
        try { return App.Current_.HubRef?.Settings.Use24Hour ?? true; }
        catch { return true; }
    }

    /// <summary>"12:30", or "12:30 PM" with the 12-hour clock.</summary>
    public static string Time(DateTime t, bool use24) =>
        t.ToString(use24 ? "HH:mm" : "h:mm tt", CultureInfo.CurrentCulture).Trim();

    // ───────────────────────── the month ─────────────────────────

    private sealed class MonthView
    {
        public readonly StackPanel Root = new();
        private readonly GlassMenu _m;
        private readonly CalendarFeed? _feed;
        private readonly Theme _t;
        private readonly bool _use24;
        private readonly Brush _fg, _sub, _dim, _accent, _white, _hover;
        private readonly CultureInfo _c = CultureInfo.CurrentCulture;
        private readonly TextBlock _title;
        private readonly UniformGrid _days = new() { Columns = 7 };
        private readonly StackPanel _list = new();
        private readonly TextBlock _caption;
        private DateOnly _month;     // the first of the month on show
        private DateOnly _selected;

        public MonthView(GlassMenu m, CalendarFeed? feed, Theme t, bool use24)
        {
            _m = m; _feed = feed; _t = t; _use24 = use24;
            _fg = Theme.Brush(t.Fg);
            _sub = Theme.Brush(t.Sub);
            _dim = Theme.Brush(t.Dim);
            _accent = Theme.Brush(t.Accent);
            _white = Brushes.White;
            _hover = Theme.Brush(Theme.WithAlpha(t.Fg, 0.10));
            var today = Today;
            _selected = today;
            _month = new DateOnly(today.Year, today.Month, 1);

            // Header: the month (click it to come back to today) and the arrows.
            _title = Ui.Text("", _fg, 14, FontWeights.SemiBold);
            var titleBtn = Ui.Button(_title, t, GoToday, "Back to today", 26);
            titleBtn.Padding = new Thickness(6, 0, 8, 0);
            titleBtn.HorizontalAlignment = HorizontalAlignment.Left;
            var prev = Ui.Button(Icons.Line("M15 5l-7 7 7 7", 14, _fg, 2), t, () => Move(-1), "Previous month", 26);
            var next = Ui.Button(Icons.Line("M9 5l7 7-7 7", 14, _fg, 2), t, () => Move(1), "Next month", 26);
            var arrows = Ui.Row(2, prev, next);
            var head = new DockPanel { Margin = new Thickness(4, 2, 4, 6) };
            DockPanel.SetDock(arrows, System.Windows.Controls.Dock.Right);
            head.Children.Add(arrows);
            head.Children.Add(titleBtn);
            Root.Children.Add(head);

            // Weekday initials, starting on this culture's first day of the week.
            var names = new UniformGrid { Columns = 7, Rows = 1, Margin = new Thickness(6, 0, 6, 2) };
            var first = _c.DateTimeFormat.FirstDayOfWeek;
            for (int i = 0; i < 7; i++)
            {
                var dow = (DayOfWeek)(((int)first + i) % 7);
                var tb = Ui.Text(_c.DateTimeFormat.GetShortestDayName(dow), _sub, 11, FontWeights.SemiBold);
                tb.HorizontalAlignment = HorizontalAlignment.Center;
                tb.Height = 18;
                Ui.AutomationName(tb, _c.DateTimeFormat.GetDayName(dow));
                names.Children.Add(tb);
            }
            Root.Children.Add(names);
            _days.Margin = new Thickness(6, 0, 6, 4);
            Root.Children.Add(_days);

            Root.Children.Add(new Border { Height = 1, Margin = new Thickness(8, 4, 8, 4), Background = Theme.Brush(t.Line) });
            _caption = Ui.Text("", _sub, 11, FontWeights.SemiBold);
            _caption.Margin = new Thickness(10, 2, 10, 4);
            Root.Children.Add(_caption);
            Root.Children.Add(_list);

            Fill();
        }

        private static DateOnly Today => DateOnly.FromDateTime(DateTime.Now);

        public void Move(int months)
        {
            _month = _month.AddMonths(months);
            // Keep a day of the shown month selected, so its events are what's listed.
            var today = Today;
            _selected = today.Year == _month.Year && today.Month == _month.Month ? today : _month;
            Refill();
        }

        public void GoToday()
        {
            var today = Today;
            _month = new DateOnly(today.Year, today.Month, 1);
            _selected = today;
            Refill();
        }

        /// <summary>Redraw (the month changed, or new events arrived) and fit the card to it.</summary>
        public void Refill()
        {
            try { Fill(); } catch (Exception ex) { Log.Write("calendar card: " + ex.Message); }
            _m.Relayout();
        }

        private void Fill()
        {
            _title.Text = _month.ToDateTime(TimeOnly.MinValue).ToString("Y", _c); // "December 2026", as the culture writes it
            FillDays();
            FillEvents();
        }

        private void FillDays()
        {
            _days.Children.Clear();
            var today = Today;
            int offset = ((int)_month.DayOfWeek - (int)_c.DateTimeFormat.FirstDayOfWeek + 7) % 7;
            int inMonth = DateTime.DaysInMonth(_month.Year, _month.Month);
            int rows = (offset + inMonth + 6) / 7;
            _days.Rows = rows;
            var start = _month.AddDays(-offset);
            for (int i = 0; i < rows * 7; i++)
            {
                var d = start.AddDays(i);
                _days.Children.Add(DayCell(d, d.Month == _month.Month, d == today, d == _selected));
            }
        }

        private UIElement DayCell(DateOnly d, bool inMonth, bool isToday, bool selected)
        {
            var g = new Grid { Height = 28, Background = Brushes.Transparent, Cursor = Cursors.Hand };
            var circle = new Ellipse { Width = 24, Height = 24, VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 1, 0, 0) };
            if (isToday) circle.Fill = _accent;
            else if (selected) { circle.Stroke = _accent; circle.StrokeThickness = 1.5; }
            g.Children.Add(circle);

            var num = Ui.Text(d.Day.ToString(_c), isToday ? _white : inMonth ? _fg : _dim, 12, isToday ? FontWeights.Bold : FontWeights.Normal);
            num.HorizontalAlignment = HorizontalAlignment.Center;
            num.VerticalAlignment = VerticalAlignment.Top;
            num.Margin = new Thickness(0, 4.5, 0, 0);
            num.TextTrimming = TextTrimming.None;
            g.Children.Add(num);

            if (_feed != null && _feed.HasEvents(d))
            {
                var dot = new Ellipse
                {
                    Width = 4, Height = 4, Fill = isToday ? _white : inMonth ? _sub : _dim,
                    HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Top,
                    // Inside today's filled circle (in white), just under the number elsewhere.
                    Margin = new Thickness(0, isToday ? 20 : 22, 0, 0),
                };
                g.Children.Add(dot);
            }

            if (!isToday && !selected)
            {
                g.MouseEnter += (_, _) => circle.Fill = _hover;
                g.MouseLeave += (_, _) => circle.Fill = null;
            }
            g.MouseLeftButtonDown += (_, e) => e.Handled = true;
            g.MouseLeftButtonUp += (_, e) =>
            {
                e.Handled = true;
                _selected = d;
                if (!inMonth) _month = new DateOnly(d.Year, d.Month, 1);
                Refill();
            };
            Ui.AutomationName(g, d.ToDateTime(TimeOnly.MinValue).ToString("D", _c) + (isToday ? ", today" : ""));
            return g;
        }

        private void FillEvents()
        {
            _list.Children.Clear();
            var today = Today;
            var date = _selected.ToDateTime(TimeOnly.MinValue);
            _caption.Text = _selected == today ? "Today"
                : _selected == today.AddDays(1) ? "Tomorrow"
                : _selected == today.AddDays(-1) ? "Yesterday"
                : date.ToString("dddd", _c) + ", " + date.ToString("M", _c);

            if (_feed == null || _feed.FeedCount == 0)
            {
                _list.Children.Add(Hint("Add calendar links in Settings › Top bar to see your events here."));
                return;
            }
            if (_feed.Updated == null)
            {
                _list.Children.Add(Hint("Loading your calendars…"));
                return;
            }
            if (_selected < today.AddDays(-CalendarFeed.DaysBack) || _selected > today.AddDays(CalendarFeed.DaysAhead))
            {
                _list.Children.Add(Hint("Events are shown from a week ago to six weeks ahead."));
                return;
            }
            var events = _feed.On(_selected);
            if (events.Count == 0)
            {
                _list.Children.Add(Hint("No events"));
                return;
            }
            int shown = events.Count > MaxRows ? MaxRows - 1 : events.Count;
            for (int i = 0; i < shown; i++) _list.Children.Add(EventRow(events[i], date));
            if (shown < events.Count) _list.Children.Add(Hint("and " + (events.Count - shown) + " more"));
        }

        private UIElement EventRow(CalEvent e, DateTime day)
        {
            var bar = new Border
            {
                Width = 3, Height = 16, CornerRadius = new CornerRadius(1.5),
                Background = Theme.Brush(FeedColor(e.FeedIndex)), VerticalAlignment = VerticalAlignment.Center,
            };
            var title = Ui.Text(e.Title, _fg, 12.5);
            title.Margin = new Thickness(9, 0, 10, 0);
            var when = Ui.Text(When(e, day), _sub, 12);
            var g = new Grid { MinHeight = 26, Margin = new Thickness(10, 0, 10, 0) };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            g.ColumnDefinitions.Add(new ColumnDefinition());
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            Grid.SetColumn(title, 1);
            Grid.SetColumn(when, 2);
            g.Children.Add(bar);
            g.Children.Add(title);
            g.Children.Add(when);
            g.ToolTip = e.Title;
            Ui.AutomationName(g, e.Title + ", " + When(e, day));
            return g;
        }

        /// <summary>"All day", the start time, or for something that began on an earlier day, when it ends.</summary>
        private string When(CalEvent e, DateTime day)
        {
            if (e.AllDay) return "All day";
            var next = day.AddDays(1);
            if (e.Start < day)
                return e.End >= next ? "All day" : "until " + Time(e.End, _use24);
            return Time(e.Start, _use24);
        }

        private TextBlock Hint(string text)
        {
            var tb = Ui.Text(text, _sub, 12);
            tb.TextWrapping = TextWrapping.Wrap;
            tb.TextTrimming = TextTrimming.None;
            tb.Margin = new Thickness(10, 2, 10, 6);
            return tb;
        }
    }

    // ───────────────────────── in Settings ─────────────────────────

    /// <summary>
    /// The calendar links for Settings › Top bar: the saved ones (masked, since they're secret addresses) with a
    /// remove button each, and a box to paste a new one. Saves (encrypted) and calls <paramref name="changed"/>.
    /// </summary>
    public static FrameworkElement FeedsEditor(Settings s, Theme t, Action changed)
    {
        var ui = new EditorUi(t);
        var box = new StackPanel { Margin = new Thickness(14, 10, 14, 12) };
        box.Children.Add(Ui.Text("Calendar links", ui.Fg, 13));
        box.Children.Add(ui.Note(
            "Paste a calendar’s ICS address. Google Calendar: Settings › your calendar › Integrate calendar › Secret address in iCal format. " +
            "Outlook.com: Settings › Calendar › Shared calendars › Publish a calendar, then copy the ICS link. " +
            "Anyone with a link can read that calendar, so BarDock keeps them encrypted for your Windows account."));

        var list = new StackPanel { Margin = new Thickness(0, 2, 0, 4) };
        box.Children.Add(list);

        var (inputBox, input) = ui.Input("https://… or webcal://…");
        var error = ui.Note("");
        error.Visibility = Visibility.Collapsed;
        error.Margin = new Thickness(0, 4, 0, 0);

        void Notify()
        {
            try { changed(); } catch (Exception ex) { Log.Write("calendar settings: " + ex.Message); }
        }

        void Fill()
        {
            list.Children.Clear();
            var urls = CalendarFeeds.Load(s);
            for (int i = 0; i < urls.Count; i++)
            {
                int index = i;
                var dot = new Ellipse { Width = 10, Height = 10, Fill = Theme.Brush(FeedColor(i)), Margin = new Thickness(4, 0, 10, 0), VerticalAlignment = VerticalAlignment.Center };
                string masked = CalendarFeeds.Mask(urls[i]);
                var remove = Ui.Button(Icons.Line(MenuIcons.Close, 13, ui.Sub, 1.8), t, () =>
                {
                    var now = CalendarFeeds.Load(s);
                    if (index < now.Count) now.RemoveAt(index);
                    CalendarFeeds.Save(s, now);
                    Fill();
                    Notify();
                }, "Remove the link " + masked, 30);
                remove.CornerRadius = new CornerRadius(7);
                var d = new DockPanel { LastChildFill = true };
                DockPanel.SetDock(dot, System.Windows.Controls.Dock.Left);
                DockPanel.SetDock(remove, System.Windows.Controls.Dock.Right);
                d.Children.Add(dot);
                d.Children.Add(remove);
                d.Children.Add(Ui.Text(masked, ui.Fg, 12.5));
                list.Children.Add(new Border
                {
                    Child = d, Padding = new Thickness(8, 3, 4, 3), Margin = new Thickness(0, 0, 0, 4), CornerRadius = new CornerRadius(8),
                    Background = ui.Item,
                });
            }
            list.Visibility = urls.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        }

        void Add()
        {
            string raw = input.Text.Trim();
            if (raw.Length == 0) return;
            if (!CalendarFeeds.IsValid(raw))
            {
                error.Text = "That isn’t a web address. Paste the whole link, starting with https:// or webcal://.";
                error.Visibility = Visibility.Visible;
                return;
            }
            string url = CalendarFeeds.Normalize(raw);
            var urls = CalendarFeeds.Load(s);
            if (urls.Any(u => string.Equals(CalendarFeeds.Normalize(u), url, StringComparison.Ordinal)))
            {
                error.Text = "That link is already in the list.";
                error.Visibility = Visibility.Visible;
                return;
            }
            urls.Add(url);
            CalendarFeeds.Save(s, urls);
            input.Text = "";
            error.Visibility = Visibility.Collapsed;
            Fill();
            Notify();
        }

        var addBtn = ui.TextButton("Add", Add);
        addBtn.Margin = new Thickness(8, 0, 0, 0);
        input.KeyDown += (_, e) => { if (e.Key == Key.Enter) { e.Handled = true; Add(); } };
        input.TextChanged += (_, _) => { if (error.Visibility == Visibility.Visible) error.Visibility = Visibility.Collapsed; };
        var row = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(addBtn, System.Windows.Controls.Dock.Right);
        row.Children.Add(addBtn);
        row.Children.Add(inputBox);
        box.Children.Add(row);
        box.Children.Add(error);

        Fill();
        return box;
    }
}
