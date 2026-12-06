using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace BarDock;

/// <summary>
/// What's new: once after an update, the settings window lists the features added since the version that ran
/// before, and the ones now on for new installs that are off here, each with its switch. Nothing changes by
/// itself: your choices stay until you flip one (or "Turn all on"). Also opened from Settings › General.
/// </summary>
internal sealed partial class SettingsWindow
{
    private sealed record News(List<Feature> Added, List<Feature> NowOn, Version? From);
    private News? _news;

    /// <summary>At start: after an update, offer what's new once. A first run gets the setup instead.</summary>
    public static void AfterStart(Hub hub)
    {
        var s = hub.Settings;
        var cur = Features.Current;
        if (!s.SetupDone)
        {
            s.LastVersion = Features.Show(cur);
            s.Save();
            OpenSetup(hub);
            return;
        }
        // Before this was kept, the setup (new in 0.11) was the last thing seen.
        var from = Features.Parse(s.LastVersion) ?? new Version(0, 11);
        if (from == cur) return;
        s.LastVersion = Features.Show(cur);
        s.Save();
        if (from > cur || !s.WhatsNew) return;
        var (added, nowOn) = Features.Since(from, s);
        Log.Write($"updated from {Features.Show(from)}: {added.Count} new, {nowOn.Count} now on by default");
        if (added.Count + nowOn.Count > 0) OpenWhatsNew(hub, new News(added, nowOn, from));
    }

    /// <summary>Settings › General: what this version added, whatever is on.</summary>
    public static void OpenWhatsNew(Hub hub)
    {
        var (added, nowOn) = Features.InThisVersion();
        OpenWhatsNew(hub, new News(added, nowOn, null));
    }

    private static void OpenWhatsNew(Hub hub, News news)
    {
        if (_open != null) _open.Close();
        var w = new SettingsWindow(hub, setup: false) { Title = "What’s new in BarDock" };
        w._news = news;
        w._footer.Visibility = Visibility.Visible;
        w._preview.Visibility = Visibility.Collapsed;
        _open = w;
        w.Closed += (_, _) => { if (_open == w) _open = null; };
        w.Render();
        w.Show();
        w.ToFront();
    }

    /// <summary>
    /// Opened at start, BarDock isn't the foreground app, so Windows would leave the window behind whatever is in
    /// front (File Explorer, a browser). Borrow the front for it, the way Search does.
    /// </summary>
    private void ToFront()
    {
        Activate();
        var hwnd = new System.Windows.Interop.WindowInteropHelper(this).Handle;
        if (hwnd != IntPtr.Zero && Native.GetForegroundWindow() != hwnd) Native.Activate(hwnd);
    }

    private IEnumerable<Feature> NewsFeatures => _news == null ? Enumerable.Empty<Feature>() : _news.Added.Concat(_news.NowOn);

    private void RenderNews()
    {
        var n = _news!;
        _title.Text = "New in BarDock " + Features.Show(Features.Current);
        _blurb.Text = n.From is { } from
            ? $"Since you last used BarDock ({Features.Show(from)}). Switch on what you want; everything else stays as you had it. All of it is in Settings too."
            : "What this version added, and what it turns on for new installs. All of it is in Settings too.";

        _nav.Children.Clear();
        var side = Ui.Text("Nothing here changes until you flip a switch. This window comes once after an update; it’s in Settings › General after that.", _sub, 12);
        side.TextWrapping = TextWrapping.Wrap;
        side.Margin = new Thickness(10, 4, 10, 0);
        _nav.Children.Add(side);

        _rows.Children.Clear();
        _apps = null;
        void Group(string caption, List<Feature> list)
        {
            if (list.Count == 0) return;
            Add(Caption(caption));
            foreach (var f in list)
                Add(Toggle(f.Name, f.Blurb, f.Get(_s), on => Flip(f, on)));
        }
        Group("New", n.Added);
        Group(n.From != null ? "Now on for new installs" : "On for new installs from this version", n.NowOn);
        if (_rows.Children.Count == 0)
            Add(Row("Nothing to switch on", "This version brings fixes and polish only", new Border()));
        RenderNewsFooter();
    }

    private void Flip(Feature f, bool on)
    {
        f.Set(_s, on);
        try { f.Apply(); } catch (Exception ex) { Log.Write("what's new " + f.Name + ": " + ex.Message); }
    }

    private FrameworkElement Caption(string text)
    {
        var tb = Ui.Text(text.ToUpperInvariant(), _sub, 10.5, FontWeights.SemiBold);
        tb.Margin = new Thickness(16, 12, 16, 6);
        return tb;
    }

    private void RenderNewsFooter()
    {
        var all = NewsFeatures.ToList();
        int on = all.Count(f => f.Get(_s));
        var left = Ui.Row(8);
        if (on < all.Count)
            left.Children.Add(TextButton("Turn all on", () => Change(() => { foreach (var f in all.Where(f => !f.Get(_s))) Flip(f, true); })));
        var count = Ui.Text(all.Count == 0 ? "" : $"{on} of {all.Count} on", _sub, 12.5);
        count.VerticalAlignment = VerticalAlignment.Center;
        count.Margin = new Thickness(0, 0, 12, 0);
        var done = TextButton("Done", Close);
        done.Background = Theme.Brush(Accent);
        done.MouseEnter += (_, _) => done.Background = Theme.Brush(Lighter(Accent));
        done.MouseLeave += (_, _) => done.Background = Theme.Brush(Accent);
        ((TextBlock)done.Child).Foreground = Brushes.White;
        ((TextBlock)done.Child).FontWeight = FontWeights.SemiBold;
        var right = Ui.Row(8, count, done);
        var bar = new DockPanel { Margin = new Thickness(28, 10, 28, 14), LastChildFill = false };
        DockPanel.SetDock(left, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
        bar.Children.Add(left);
        bar.Children.Add(right);
        _footer.BorderBrush = _line;
        _footer.BorderThickness = new Thickness(0, 1, 0, 0);
        _footer.Child = bar;
    }
}
