using System;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace BarDock;

/// <summary>
/// The first-run setup: the settings window, one page per area, with Back and Next. It opens once
/// (on the first run; after updates the What's new window offers the new things) and again from Settings › General. Its switches are the
/// same ones as in Settings.
/// </summary>
internal sealed partial class SettingsWindow
{
    /// <summary>The setup page shown, or -1 for the ordinary settings window.</summary>
    private int _step = -1;
    private readonly Border _footer = new();

    private static readonly (string Name, string Blurb)[] Steps =
    {
        ("Welcome", "BarDock puts a bar across the top of the screen and a dock along the bottom. A few choices, one page at a time; all of them are in Settings later too."),
        ("Look", "Colours and glass for the bar, the dock and their menus."),
        ("Top bar", "Extras for the bar at the top of the screen. Turned off, they use nothing: no timers, no network."),
        ("Dock", "What the dock shows besides your apps."),
        ("Screens", "With more than one screen: where the bar and the dock go, and what the corners do."),
        ("Done", "That’s it. Right-click the bar and choose Settings to change any of this."),
    };

    public static void OpenSetup(Hub hub)
    {
        if (_open != null) _open.Close();
        var w = new SettingsWindow(hub, setup: true) { Title = "Set up BarDock" };
        _open = w;
        w.Closed += (_, _) =>
        {
            _open = null;
            // However it's left (Done, Skip, Esc, the close button), it doesn't come back by itself.
            if (!hub.Settings.SetupDone) { hub.Settings.SetupDone = true; hub.Settings.Save(); }
        };
        w.Show();
        w.ToFront();
    }

    private void RenderSetup()
    {
        var (name, blurb) = Steps[_step];
        _title.Text = _step == 0 ? "Welcome to BarDock" : name;
        _blurb.Text = blurb;

        _nav.Children.Clear();
        for (int i = 0; i < Steps.Length; i++) _nav.Children.Add(StepPill(i));

        _rows.Children.Clear();
        _apps = null;
        switch (_step)
        {
            case 0:
                bool startup = false;
                try { startup = App.StartsWithWindows; } catch { }
                Add(Toggle("Start with Windows", "Opens BarDock when you sign in", startup, on =>
                {
                    try { App.StartsWithWindows = on; } catch (Exception ex) { Log.Write("run key: " + ex.Message); }
                }));
                Add(Toggle("Hide the Windows taskbar", "The bar and dock take its place; quitting BarDock brings it back", _s.HideTaskbar, on => _s.HideTaskbar = on));
                Add(Toggle("Show the dock", null, _s.ShowDock, on => _s.ShowDock = on));
                Add(Toggle("Check for updates", "Looks for a new version on GitHub once a day and offers it", _s.CheckForUpdates, on =>
                {
                    _s.CheckForUpdates = on;
                    Updater.SettingChanged();
                }));
                Add(Toggle("Show what’s new after updating", "Once after each update, the new features to switch on", _s.WhatsNew, on => _s.WhatsNew = on));
                break;
            case 1:
                Add(Row("Theme", null, Segments(new[] { ("auto", "Automatic"), ("dark", "Dark"), ("light", "Light") }, _s.AutoTheme ? "auto" : _s.Dark ? "dark" : "light", k => _s.Theme = k)));
                Add(Row("Style", null,
                    Segments(new[] { ("glass", "Glass"), ("classic", "Classic") }, _s.GlassLook ? "glass" : "classic", k => _s.Look = k)));
                Add(Row("Accent colour", null, Segments(new[] { ("custom", "Your pick"), ("windows", "Windows"), ("wallpaper", "Wallpaper") }, _s.AccentSource, k => _s.AccentSource = k)));
                if (_s.AccentSource is not ("windows" or "wallpaper")) Add(Row("", null, Swatches()));
                Add(Toggle("Glass blur", "Blurs what is behind the bar, the dock and menus", _s.Blur, on => _s.Blur = on));
                Add(Toggle("24-hour clock", _s.Use24Hour ? "Shows 14:05" : "Shows 2:05", _s.Use24Hour, on => _s.Use24Hour = on));
                break;
            case 2:
                BarExtrasRows();
                break;
            case 3:
                Add(Toggle("Magnify icons under the mouse", null, _s.DockMagnify, on => _s.DockMagnify = on));
                Add(Toggle("Badges", "Counts apps show on their taskbar button, like unread mail", _s.DockBadges, on => _s.DockBadges = on));
                Add(Toggle("Progress bars", "A bar on the icon while an app downloads or copies", _s.DockProgress, on => _s.DockProgress = on));
                Add(Toggle("Bounce when an app needs you", "It hops 3 times when it asks for attention", _s.DockBounce, on => _s.DockBounce = on));
                Add(Toggle("Attention dot", "Then an orange dot stays until you open the app", _s.DockAttentionDot, on => _s.DockAttentionDot = on));
                Add(Toggle("Divider before open apps", "A line between the pinned apps and the open ones that aren’t pinned", _s.DockDivider, on => { _s.DockDivider = on; App.Current_.ForDocks(d => d.PinsChanged()); }));
                Add(Toggle("Downloads", "The Downloads folder as a stack in the dock", _s.DockDownloads, on => { _s.DockDownloads = on; App.Current_.ForDocks(d => d.PinsChanged()); }));
                Add(Toggle("Recent apps", "The last 3 apps you closed, after a divider", _s.DockRecent, on => { _s.DockRecent = on; if (!on) _s.RecentApps.Clear(); App.Current_.ForDocks(d => d.PinsChanged()); }));
                Add(Toggle("Only this desktop’s windows", "With several virtual desktops, only the apps open on the one you’re on", _s.DockThisDesktop, on => { _s.DockThisDesktop = on; App.Current_.ForDocks(d => d.PinsChanged()); }));
                break;
            case 4:
                ScreensRows();
                break;
            default:
                int n = ExtrasOn();
                Add(Row(n == 0 ? "Nothing extra is on" : n == 1 ? "1 extra is on" : n + " extras are on",
                    "Settings is in the bar’s right-click menu, and in BarDock’s icon in Start", TextButton("Open Settings", () => { Close(); Open(_hub); })));
                break;
        }
        RenderFooter();
    }

    private int ExtrasOn() => new[]
    {
        _s.Search, _s.ControlCenter, _s.Calendar, _s.Weather, _s.SystemMonitor, _s.Printer3D, _s.ExplorerActions, _s.WindowTabs,
        _s.BarHideKey, _s.StartButton != "windows", _s.AppMenu, _s.BrightnessIsland, _s.VolumeKeys, _s.SoundOutputIcon, _s.SoundOutputIsland, _s.DockBadges, _s.DockProgress, _s.DockBounce, _s.DockAttentionDot, _s.DockRecent,
    }.Count(x => x);

    private Border StepPill(int i)
    {
        bool cur = i == _step, done = i < _step;
        var ring = new Border
        {
            Width = 22, Height = 22, CornerRadius = new CornerRadius(11), BorderThickness = new Thickness(1.5),
            BorderBrush = cur ? Theme.Brush(Accent) : Theme.Brush(Theme.WithAlpha(_t.Fg, 0.25)),
            Background = done ? Theme.Brush(Theme.WithAlpha(Accent, 0.35)) : Brushes.Transparent,
            Child = new TextBlock { Text = done ? "✓" : (i + 1).ToString(), Foreground = cur || done ? _fg : _sub, FontSize = 11, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center },
        };
        var row = Ui.Row(10, ring, Ui.Text(Steps[i].Name, cur || done ? _fg : _sub, 13, cur ? FontWeights.SemiBold : FontWeights.Normal));
        var b = new Border
        {
            Height = 36, Padding = new Thickness(10, 0, 10, 0), CornerRadius = new CornerRadius(8), Margin = new Thickness(0, 0, 0, 2),
            Background = cur ? Theme.Brush(Theme.WithAlpha(Accent, _dark ? 0.22 : 0.14)) : Brushes.Transparent, Child = row, Cursor = Cursors.Hand,
        };
        b.MouseLeftButtonUp += (_, _) => Go(i);
        Ui.AutomationName(b, "Step " + (i + 1) + ": " + Steps[i].Name);
        return b;
    }

    private void Go(int step)
    {
        _step = Math.Clamp(step, 0, Steps.Length - 1);
        _scroll.ScrollToTop();
        Render();
    }

    private static Color Lighter(Color c) =>
        Color.FromRgb((byte)(c.R + (255 - c.R) * 0.12), (byte)(c.G + (255 - c.G) * 0.12), (byte)(c.B + (255 - c.B) * 0.12));

    private void RenderFooter()
    {
        bool last = _step == Steps.Length - 1;
        var skip = Ui.Text(last ? "" : "Skip setup", _sub, 12.5);
        skip.Cursor = Cursors.Hand;
        skip.VerticalAlignment = VerticalAlignment.Center;
        skip.MouseLeftButtonUp += (_, _) => Close();
        int n = ExtrasOn();
        var count = Ui.Text(n + " on", _sub, 12.5);
        count.VerticalAlignment = VerticalAlignment.Center;
        count.Margin = new Thickness(0, 0, 12, 0);
        var buttons = Ui.Row(8);
        buttons.Children.Add(count);
        if (_step > 0) buttons.Children.Add(TextButton("Back", () => Go(_step - 1)));
        var next = TextButton(last ? "Done" : "Next: " + Steps[_step + 1].Name, () => { if (last) Close(); else Go(_step + 1); });
        next.Background = Theme.Brush(Accent);
        next.MouseEnter += (_, _) => next.Background = Theme.Brush(Lighter(Accent));
        next.MouseLeave += (_, _) => next.Background = Theme.Brush(Accent);
        ((TextBlock)next.Child).Foreground = Brushes.White;
        ((TextBlock)next.Child).FontWeight = FontWeights.SemiBold;
        buttons.Children.Add(next);
        var bar = new DockPanel { Margin = new Thickness(28, 10, 28, 14), LastChildFill = false };
        DockPanel.SetDock(skip, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(buttons, System.Windows.Controls.Dock.Right);
        bar.Children.Add(skip);
        bar.Children.Add(buttons);
        _footer.BorderBrush = _line;
        _footer.BorderThickness = new Thickness(0, 1, 0, 0);
        _footer.Child = bar;
    }
}
