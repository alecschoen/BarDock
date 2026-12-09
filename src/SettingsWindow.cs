using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Shapes;
using System.Windows.Shell;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// BarDock's settings (mockup D): sections in a sidebar, and above each section's settings a small live
/// picture of the bar and dock that shows what they'll look like. Changes save as you make them; the ones
/// BarDock can only pick up at start show a "Restart now" banner.
/// </summary>
internal sealed partial class SettingsWindow : Window
{
    private static SettingsWindow? _open;

    /// <summary>The settings BarDock was started with that only take effect at start (see <see cref="RestartKey"/>).</summary>
    public static string StartedWith = "";

    public static string RestartKey(Settings s) =>
        string.Join("|", s.Dark, s.Accent, s.AccentSource, s.Blur, s.Look, s.HideTaskbar, s.ShowDock, s.DockIconSize, s.Tray, s.ShowWindowTitle,
            // Apps' badges, progress and calls for attention are only listened for when one of them is on at start.
            s.DockBadges || s.DockProgress || s.DockBounce || s.DockAttentionDot);

    public static void Open(Hub hub)
    {
        if (_open != null)
        {
            if (_open.WindowState == WindowState.Minimized) _open.WindowState = WindowState.Normal;
            _open.Activate();
            return;
        }
        _open = new SettingsWindow(hub, setup: false);
        Action refresh = () => { if (_open is { } w && w._section == "general") w.Render(); };
        Updater.Changed += refresh;
        _open.Closed += (_, _) => { _open = null; Updater.Changed -= refresh; };
        _open.Show();
        _open.Activate();
    }

    // The sidebar's outline icons (24×24): lines, and the parts drawn filled.
    private const string FrameIcon = "M5.5 4h13A2.5 2.5 0 0 1 21 6.5v11a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5v-11A2.5 2.5 0 0 1 5.5 4z";
    private static readonly string GearIcon = MenuIcons.Gear;

    private static readonly (string Id, string Name, string Blurb, string Icon, string? Fill)[] Sections =
    {
        ("general", "General", "How BarDock starts and what it takes over from Windows.", GearIcon, null),
        ("look", "Appearance", "Colours, glass and motion for the bar, the dock and their menus.",
            "M12 3a9 9 0 1 0 0 18c1.1 0 1.8-.8 1.8-1.8 0-.5-.2-.9-.5-1.2-.3-.3-.5-.8-.5-1.2 0-1 .8-1.8 1.8-1.8H17a4 4 0 0 0 4-4C21 6.6 17 3 12 3z",
            Icons.Dot(7.5, 11, 1.2) + Icons.Dot(10, 7, 1.2) + Icons.Dot(14.5, 7, 1.2) + Icons.Dot(17.2, 10.6, 1.2)),
        ("bar", "Top bar", "The strip across the top of the screen.", FrameIcon, "M5.5 4h13A2.5 2.5 0 0 1 21 6.5V9H3V6.5A2.5 2.5 0 0 1 5.5 4z"),
        ("dock", "Dock", "The row of apps along the bottom of the screen.", FrameIcon, "M8.25 14h7.5a1.75 1.75 0 0 1 0 3.5h-7.5a1.75 1.75 0 0 1 0-3.5z"),
        ("tray", "Background apps", "Tray icons, in the bar and in the Background apps card.",
            "M8 8.5l4-4 4 4M3 13h18v4.5A2.5 2.5 0 0 1 18.5 20h-13A2.5 2.5 0 0 1 3 17.5z", Icons.Dot(8, 16.5, 1) + Icons.Dot(12, 16.5, 1) + Icons.Dot(16, 16.5, 1)),
        ("screens", "Screens & corners", "Which screens get the bar and the dock, and what the screen’s corners do.",
            "M4.5 4h15a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zM9 21h6M12 17v4M5.5 10V7h3M18.5 11v3h-3", null),
    };

    private static readonly (string Hex, string Name)[] Accents =
    {
        ("#3B82F6", "Blue"), ("#7C3AED", "Purple"), ("#DB2777", "Pink"), ("#EA580C", "Orange"), ("#16A34A", "Green"), ("#64748B", "Graphite"),
    };

    private readonly Hub _hub;
    private readonly Settings _s;
    private readonly Theme _t;
    private readonly bool _dark;
    private readonly Brush _fg, _sub, _line, _group, _ctrl, _ctrlOn, _trackOff, _hover;
    private string _section = "general";
    private string? _shownSection;          // the section the body shows (it fades in when this changes)

    // The sidebar: a pill that slides to the section you pick, under buttons made once.
    private readonly Grid _navBox = new();
    private readonly Border _pill = new();
    private readonly TranslateTransform _pillMove = new();
    private readonly List<(string Id, Border Box)> _navItems = new();
    private const double NavStep = 38;      // a button's height and the gap under it
    private readonly TextBlock _hint;
    private readonly Grid _content = new();
    private readonly bool _glass;

    private readonly StackPanel _nav = new();
    private readonly TextBlock _title;
    private readonly TextBlock _blurb;
    private readonly StackPanel _rows = new();
    private readonly Border _preview = new();
    private readonly Border _banner = new();
    private readonly ScrollViewer _scroll;
    private StackPanel? _apps;

    private SettingsWindow(Hub hub, bool setup)
    {
        if (setup) _step = 0;
        _hub = hub; _s = hub.Settings; _t = hub.Theme;
        _dark = _s.Dark;
        _fg = Theme.Brush(_t.Fg);
        _sub = Theme.Brush(_dark ? Color.FromRgb(0xA9, 0xA9, 0xB3) : Color.FromRgb(0x5B, 0x5B, 0x66));
        _line = Theme.Brush(_t.Line);
        _group = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.045));
        _ctrl = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.08));
        _ctrlOn = Theme.Brush(_dark ? Color.FromArgb(0x33, 0xFF, 0xFF, 0xFF) : Colors.White);
        _trackOff = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.22));
        _hover = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.07));

        Title = "BarDock settings";
        Width = 880; Height = 680;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.CanMinimize;
        // In glass: Windows' acrylic behind a tint the colour of BarDock's cards (Windows 11 22H2 and later).
        _glass = _s.Blur && Environment.OSVersion.Version.Build >= 22621;
        var solid = _dark ? Color.FromRgb(36, 36, 42) : Color.FromRgb(246, 246, 248);
        Background = _glass ? Brushes.Transparent : Theme.Brush(solid);
        _content.Background = _glass ? Theme.Brush(Color.FromArgb((byte)(_dark ? 184 : 204), solid.R, solid.G, solid.B)) : Brushes.Transparent;
        Foreground = _fg;
        FontFamily = Ui.Font;
        FontSize = 13;
        UseLayoutRounding = true;
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);
        WindowChrome.SetWindowChrome(this, new WindowChrome
        {
            CaptionHeight = 0, ResizeBorderThickness = new Thickness(0), GlassFrameThickness = _glass ? new Thickness(-1) : new Thickness(0, 0, 0, 1),
            UseAeroCaptionButtons = false,
        });
        SourceInitialized += (_, _) =>
        {
            var hwnd = new WindowInteropHelper(this).Handle;
            int round = 2; // DWMWCP_ROUND
            DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref round, sizeof(int));
            // The fine edge of BarDock's cards, as the window's border.
            int edge = _dark ? 0x403A3A : 0xDCD8D8; // COLORREF: 0x00BBGGRR
            DwmSetWindowAttribute(hwnd, 34 /* DWMWA_BORDER_COLOR */, ref edge, sizeof(int));
            if (!_glass) return;
            int dark = _dark ? 1 : 0;
            DwmSetWindowAttribute(hwnd, 20 /* DWMWA_USE_IMMERSIVE_DARK_MODE */, ref dark, sizeof(int));
            int acrylic = 3; // DWMSBT_TRANSIENTWINDOW
            DwmSetWindowAttribute(hwnd, 38 /* DWMWA_SYSTEMBACKDROP_TYPE */, ref acrylic, sizeof(int));
            if (HwndSource.FromHwnd(hwnd)?.CompositionTarget is { } target) target.BackgroundColor = Colors.Transparent;
        };
        PreviewKeyDown += (_, e) => { if (e.Key == Key.Escape) Close(); };

        // ── sidebar ──
        var side = new StackPanel { Margin = new Thickness(10, 16, 10, 16) };
        var tile = Ui.Logo(30);
        var names = new StackPanel { Margin = new Thickness(10, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center };
        names.Children.Add(Ui.Text("BarDock", _fg, 13, FontWeights.SemiBold));
        var v = typeof(App).Assembly.GetName().Version;
        names.Children.Add(Ui.Text(v != null ? $"Version {v.Major}.{v.Minor}" : "", _sub, 11));
        var brand = Ui.Row(0, tile, names);
        brand.Margin = new Thickness(8, 4, 8, 16);
        side.Children.Add(brand);
        _pill.Height = 36;
        _pill.CornerRadius = new CornerRadius(8);
        _pill.VerticalAlignment = VerticalAlignment.Top;
        _pill.Background = Theme.Brush(Theme.WithAlpha(Accent, _dark ? 0.32 : 0.18));
        _pill.RenderTransform = _pillMove;
        _pill.IsHitTestVisible = false;
        _navBox.Children.Add(_pill);
        _navBox.Children.Add(_nav);
        side.Children.Add(_navBox);
        var sideBox = new Border
        {
            Width = 214, Child = side, Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.03)),
            BorderBrush = _line, BorderThickness = new Thickness(0, 0, 1, 0),
        };
        sideBox.MouseLeftButtonDown += DragWindow;

        // ── the section ──
        _title = Ui.Text("", _fg, 20, FontWeights.SemiBold);
        _title.FontFamily = Ui.FontDisplay;
        var close = Ui.Button(Icons.Line(MenuIcons.Close, 14, _fg, 1.8), _t, Close, "Close settings", 32);
        close.CornerRadius = new CornerRadius(8);
        var head = new DockPanel { Margin = new Thickness(28, 14, 14, 10), Background = Brushes.Transparent };
        DockPanel.SetDock(close, System.Windows.Controls.Dock.Right);
        head.Children.Add(close);
        head.Children.Add(_title);
        head.MouseLeftButtonDown += DragWindow;

        _preview.Height = 200;
        _preview.CornerRadius = new CornerRadius(PreviewRadius);
        _preview.Margin = new Thickness(28, 0, 28, 0);
        _preview.Background = Theme.Brush(Color.FromRgb(0x34, 0x43, 0x5C));
        _preview.ClipToBounds = true;
        System.Windows.Automation.AutomationProperties.SetName(_preview, "Preview of the bar and dock");
        _hint = Ui.Text("Click any part of the preview to open its settings. Hover the dock to try it out.", _sub, 11.5);
        _hint.Margin = new Thickness(28, 7, 28, 14);
        _hint.Visibility = Visibility.Collapsed;
        var top = new StackPanel();
        top.Children.Add(_preview);
        top.Children.Add(_hint);

        _blurb = Ui.Text("", _sub, 12.5);
        _blurb.TextWrapping = TextWrapping.Wrap;
        _blurb.Margin = new Thickness(0, 0, 0, 12);
        var body = new StackPanel { Margin = new Thickness(28, 0, 28, 24) };
        body.Children.Add(_blurb);
        body.Children.Add(new Border { CornerRadius = new CornerRadius(10), Background = _group, BorderBrush = _line, BorderThickness = new Thickness(1), Child = _rows });
        _scroll = new ScrollViewer { Content = body, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden, Focusable = false };

        var main = new DockPanel();
        DockPanel.SetDock(head, System.Windows.Controls.Dock.Top);
        DockPanel.SetDock(top, System.Windows.Controls.Dock.Top);
        DockPanel.SetDock(_banner, System.Windows.Controls.Dock.Bottom);
        DockPanel.SetDock(_footer, System.Windows.Controls.Dock.Bottom);
        _footer.Visibility = setup ? Visibility.Visible : Visibility.Collapsed;
        main.Children.Add(head);
        main.Children.Add(top);
        main.Children.Add(_footer);
        main.Children.Add(_banner);
        main.Children.Add(_scroll);

        var root = new Grid();
        root.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        root.ColumnDefinitions.Add(new ColumnDefinition());
        Grid.SetColumn(main, 1);
        root.Children.Add(sideBox);
        root.Children.Add(main);
        _content.Children.Add(root);
        Content = _content;

        Render();
        Loaded += (_, _) => OpenMotion();
    }

    /// <summary>The window settles in as it opens: a fade, and with Motion at Full a small grow.</summary>
    private void OpenMotion()
    {
        var level = Motion.Current;
        if (level == Motion.Level.Off) return;
        _content.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(level == Motion.Level.Full ? 200 : 150))
            { EasingFunction = new Motion.Curve(Motion.Ease) });
        if (level != Motion.Level.Full) return;
        var grow = new ScaleTransform(0.97, 0.97);
        _content.RenderTransformOrigin = new Point(0.5, 0.5);
        _content.RenderTransform = grow;
        var a = new DoubleAnimation(0.97, 1, TimeSpan.FromMilliseconds(320)) { EasingFunction = new Motion.Curve(Motion.Grow) };
        a.Completed += (_, _) => _content.RenderTransform = Transform.Identity;
        grow.BeginAnimation(ScaleTransform.ScaleXProperty, a);
        grow.BeginAnimation(ScaleTransform.ScaleYProperty, a);
    }

    /// <summary>The accent as picked here, so the window's own controls show the choice straight away.</summary>
    private Color Accent => _s.AccentSource is "windows" or "wallpaper" ? WallpaperAccent.Resolve(_s, _t.Accent) : ParseColor(_s.Accent, _t.Accent);

    private void DragWindow(object sender, MouseButtonEventArgs e)
    {
        if (e.ButtonState == MouseButtonState.Pressed && e.OriginalSource == sender) try { DragMove(); } catch { }
    }

    // ───────────────────────── building ─────────────────────────

    private void Render()
    {
        _pill.Visibility = Visibility.Collapsed;
        _hint.Visibility = Visibility.Collapsed;
        if (_news != null) { RenderNews(); RenderBanner(); return; }
        if (_step >= 0) { RenderSetup(); RenderPreview(); RenderBanner(); return; }
        var sec = Sections.First(x => x.Id == _section);
        _title.Text = sec.Name;
        _blurb.Text = sec.Blurb;

        bool moved = _shownSection != null && _shownSection != _section;
        bool first = _shownSection == null;
        _shownSection = _section;
        ShowNav(animate: !first);
        _hint.Visibility = Visibility.Visible;

        _rows.Children.Clear();
        _apps = null;
        switch (_section)
        {
            case "general":
                bool startup = false;
                try { startup = App.StartsWithWindows; } catch { }
                Add(Toggle("Start with Windows", "Opens BarDock when you sign in", startup, on =>
                {
                    try { App.StartsWithWindows = on; } catch (Exception ex) { Log.Write("run key: " + ex.Message); }
                }));
                Add(Toggle("Hide the Windows taskbar", "The bar and dock take its place; quitting BarDock brings it back", _s.HideTaskbar, on => _s.HideTaskbar = on));
                Add(Toggle("Check for updates", "Looks for a new version on GitHub once a day and offers it", _s.CheckForUpdates, on =>
                {
                    _s.CheckForUpdates = on;
                    Updater.SettingChanged();
                }));
                Add(Row("Version " + Updater.Show(Updater.Current), Updater.Status,
                    Updater.Available is { } update
                        ? TextButton("Update to " + Updater.Show(update.Version), () => Updater.Install(update))
                        : TextButton(Updater.Busy ? "Checking…" : "Check now", () => _ = Updater.CheckAsync(offer: false))));
                Add(Row("What’s new", "What version " + Features.Show(Features.Current) + " added, with its switches", TextButton("Show", () => { Close(); OpenWhatsNew(_hub); })));
                Add(Toggle("Show what’s new after updating", "Once after each update, the new features to switch on", _s.WhatsNew, on => _s.WhatsNew = on));
                Add(Row("First-run setup", "The pages that came up the first time, one area at a time", TextButton("Run again", () => { Close(); OpenSetup(_hub); })));
                Add(Row("Settings file", "Everything here, as text, for anything this window doesn't cover",
                    TextButton("Open", () =>
                    {
                        _s.Save();
                        try { Process.Start(new ProcessStartInfo("notepad.exe", "\"" + Settings.FilePath + "\"") { UseShellExecute = true }); } catch { }
                    })));
                break;
            case "look":
                Add(Row("Theme", _s.AutoTheme ? "Follows Windows: " + (_s.Dark ? "dark" : "light") + " right now" : null,
                    Segments(new[] { ("auto", "Automatic"), ("dark", "Dark"), ("light", "Light") }, _s.AutoTheme ? "auto" : _s.Dark ? "dark" : "light", k => _s.Theme = k)));
                Add(Row("Style", _s.GlassLook ? "Graphite or frosted glass with fine edges and rounder cards" : "BarDock’s look before 0.13",
                    Segments(new[] { ("glass", "Glass"), ("classic", "Classic") }, _s.GlassLook ? "glass" : "classic", k => _s.Look = k)));
                Add(Row("Accent colour", _s.AccentSource switch
                {
                    "windows" => "The accent colour set in Windows",
                    "wallpaper" => "Picked from your wallpaper; follows it when it changes",
                    _ => null,
                }, Segments(new[] { ("custom", "Your pick"), ("windows", "Windows"), ("wallpaper", "Wallpaper") }, _s.AccentSource, k => _s.AccentSource = k)));
                if (_s.AccentSource is not ("windows" or "wallpaper")) Add(Row("", null, Swatches()));
                Add(Toggle("Glass blur", "Blurs what is behind the bar, the dock and menus", _s.Blur, on => _s.Blur = on));
                var motion = Motion.Current;
                Add(Row("Motion", (motion switch
                {
                    Motion.Level.Reduced => "Menus and cards fade in and out, without moving",
                    Motion.Level.Off => "Menus and cards appear and go at once",
                    _ => "Menus and cards grow out of the button you click, and shrink back into it",
                }) + (string.IsNullOrEmpty(_s.Motion) ? " (as Windows’ animation effects are set)" : ""),
                    Segments(new[] { ("full", "Full"), ("reduced", "Reduced"), ("off", "Off") }, Motion.Key(motion), k => _s.Motion = k)));
                break;
            case "bar":
                Add(Toggle("24-hour clock", _s.Use24Hour ? "Shows 14:05" : "Shows 2:05", _s.Use24Hour, on => _s.Use24Hour = on));
                Add(Toggle("Show the active app’s name", "Next to the Start button, like a menu bar", _s.ShowWindowTitle, on => _s.ShowWindowTitle = on));
                BarExtrasRows();
                break;
            case "screens":
                ScreensRows();
                break;
            case "dock":
                Add(Toggle("Show the dock", null, _s.ShowDock, on => _s.ShowDock = on));
                Add(Row("Icon size", null, SizeSlider()));
                Add(Toggle("Magnify icons under the mouse", "When off, icons answer the mouse with the motion below", _s.DockMagnify, on => _s.DockMagnify = on));
                Add(Row("Motion without magnify", _s.DockMotion switch
                {
                    "lift" => "Only the icon under the mouse lifts",
                    "springy" => "The icon under the mouse grows a little and springs back",
                    _ => "Icons rise in a soft hill around the mouse",
                }, Segments(new[] { ("wave", "Wave"), ("lift", "Lift"), ("springy", "Springy") }, _s.DockMotion, k => _s.DockMotion = k)));
                Add(Row("Hide the dock", null, Segments(new[] { ("dodge", "When covered"), ("always", "Always"), ("never", "Never") }, _s.DockHide, k =>
                {
                    _s.DockHide = k;
                    App.Current_.ForDocks(d => d.SettingsChanged());
                })));
                Add(Toggle("Show open apps that aren’t pinned", null, _s.DockShowRunning, on =>
                {
                    _s.DockShowRunning = on;
                    App.Current_.ForDocks(d => d.PinsChanged());
                }));
                if (_s.DockShowRunning)
                    Add(Toggle("Divider before open apps", "A line between the pinned apps and the open ones that aren’t pinned", _s.DockDivider, on =>
                    {
                        _s.DockDivider = on;
                        App.Current_.ForDocks(d => d.PinsChanged());
                    }));
                Add(Toggle("Window previews on hover", null, _s.DockPreviews, on => _s.DockPreviews = on));
                Add(Toggle("Badges", "Counts apps show on their taskbar button, like unread mail", _s.DockBadges, on => { _s.DockBadges = on; App.Current_.ForDocks(d => d.SignalsChanged()); }));
                Add(Toggle("Progress bars", "A bar on the icon while an app downloads or copies", _s.DockProgress, on => { _s.DockProgress = on; App.Current_.ForDocks(d => d.SignalsChanged()); }));
                Add(Toggle("Bounce when an app needs you", "It hops 3 times when it asks for attention", _s.DockBounce, on => _s.DockBounce = on));
                Add(Toggle("Attention dot", "Then an orange dot stays until you open the app", _s.DockAttentionDot, on => { _s.DockAttentionDot = on; App.Current_.ForDocks(d => d.SignalsChanged()); }));
                Add(Toggle("Only this desktop’s windows", "With several virtual desktops, the dock shows the apps open on the one you’re on", _s.DockThisDesktop, on =>
                {
                    _s.DockThisDesktop = on;
                    App.Current_.ForDocks(d => d.PinsChanged());
                }));
                Add(Toggle("Recent apps", "The last 3 apps you closed, after a divider", _s.DockRecent, on =>
                {
                    _s.DockRecent = on;
                    if (!on) _s.RecentApps.Clear();
                    App.Current_.ForDocks(d => d.PinsChanged());
                }));
                Add(Toggle("Downloads", "The Downloads folder as a stack in the dock", _s.DockDownloads, on =>
                {
                    _s.DockDownloads = on;
                    App.Current_.ForDocks(d => d.PinsChanged());
                }));
                if (_s.DockDownloads)
                Add(Row("Downloads opens as", "Fan: the newest files in a curve. Grid: the whole folder as icons. List: a menu, with subfolders beside it", Segments(ViewOptions, _s.DownloadsView, k => _s.DownloadsView = k)));
                if (_s.DockDownloads)
                Add(Row("Downloads icon", "The folder, or its newest file on a little pile", Segments(IconOptions, _s.DownloadsIcon, k =>
                {
                    _s.DownloadsIcon = k;
                    App.Current_.ForDocks(d => d.StacksChanged());
                })));
                if (_s.DockDownloads)
                Add(Row("Downloads order", "Each stack has its own order and view in its right-click menu", Segments(new[] { ("date", "Newest"), ("name", "Name"), ("kind", "Kind") }, _s.DownloadsSort, k => _s.DownloadsSort = k)));
                Add(AppsRow());
                Add(StacksRow());
                break;
            case "tray":
                Add(Toggle("Show background apps in the bar", "Off hands them back to the Windows tray", _s.Tray, on => _s.Tray = on));
                Add(Toggle("Glass-style app menus", "Where apps use ordinary Windows menus", _s.TrayGlassMenus, on => _s.TrayGlassMenus = on));
                break;
        }

        RenderPreview();
        RenderBanner();
        if (moved) FadeInBody();
    }

    /// <summary>The section's settings come in as you move to it.</summary>
    private void FadeInBody()
    {
        var level = Motion.Current;
        if (level == Motion.Level.Off) return;
        _scroll.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(level == Motion.Level.Full ? 200 : 150))
            { EasingFunction = new Motion.Curve(Motion.Ease) });
        if (level != Motion.Level.Full) return;
        var move = new TranslateTransform(0, 8);
        _scroll.RenderTransform = move;
        move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(8, 0, TimeSpan.FromMilliseconds(260)) { EasingFunction = new Motion.Curve(Motion.Ease) });
    }

    /// <summary>Change a setting: save it, then redraw (the preview and the banner follow).</summary>
    private void Change(Action apply)
    {
        apply();
        _s.Save();
        Render();
    }

    private void Add(FrameworkElement row)
    {
        if (_rows.Children.Count > 0)
            _rows.Children.Add(new Border { Height = 1, Background = _line });
        _rows.Children.Add(row);
    }

    /// <summary>The sidebar's buttons (made once), with the pill under the one you're on.</summary>
    private void ShowNav(bool animate)
    {
        _pill.Visibility = Visibility.Visible;
        _pill.Background = Theme.Brush(Theme.WithAlpha(Accent, _dark ? 0.32 : 0.18));
        if (_navItems.Count == 0)
            foreach (var x in Sections) _navItems.Add((x.Id, NavButton(x.Id, x.Name, x.Icon, x.Fill)));
        if (_nav.Children.Count != _navItems.Count || _nav.Children[0] != _navItems[0].Box)
        {
            _nav.Children.Clear();
            foreach (var (_, box) in _navItems) _nav.Children.Add(box);
        }
        int at = Math.Max(0, _navItems.FindIndex(x => x.Id == _section));
        foreach (var (id, box) in _navItems) if (id == _section) box.Background = Brushes.Transparent;
        double y = at * NavStep;
        if (!animate || Motion.Current == Motion.Level.Off) { _pillMove.BeginAnimation(TranslateTransform.YProperty, null); _pillMove.Y = y; return; }
        _pillMove.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(y, TimeSpan.FromMilliseconds(Motion.Current == Motion.Level.Full ? 300 : 160))
            { EasingFunction = new Motion.Curve(Motion.Current == Motion.Level.Full ? Motion.Grow : Motion.Ease) });
    }

    private void Go(string id)
    {
        if (_section == id || _step >= 0 || _news != null) return;
        _section = id;
        _scroll.ScrollToTop();
        Render();
    }

    private Border NavButton(string id, string name, string icon, string? fill)
    {
        var row = Ui.Row(10, Icons.Outline(icon, fill, 16, _fg, 1.7), Ui.Text(name, _fg, 13));
        var b = new Border
        {
            Height = 36, Padding = new Thickness(10, 0, 10, 0), CornerRadius = new CornerRadius(8), Margin = new Thickness(0, 0, 0, NavStep - 36),
            Background = Brushes.Transparent, Child = row, Cursor = Cursors.Hand, Focusable = true,
        };
        b.MouseEnter += (_, _) => { if (id != _section) b.Background = _hover; };
        b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
        b.MouseLeftButtonUp += (_, _) => { b.Background = Brushes.Transparent; Go(id); };
        b.KeyDown += (_, e) => { if (e.Key is Key.Enter or Key.Space) Go(id); };
        Ui.AutomationName(b, name);
        return b;
    }

    /// <summary>A row: the label (and a note under it) on the left, its control on the right.</summary>
    private Grid Row(string label, string? note, UIElement control)
    {
        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 16, 0) };
        text.Children.Add(Ui.Text(label, _fg, 13));
        if (!string.IsNullOrEmpty(note))
        {
            var n = Ui.Text(note, _sub, 11.5);
            n.TextWrapping = TextWrapping.Wrap;
            n.Margin = new Thickness(0, 2, 0, 0);
            text.Children.Add(n);
        }
        var g = new Grid { MinHeight = 46, Margin = new Thickness(14, 6, 14, 6) };
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        if (control is FrameworkElement fe) fe.VerticalAlignment = VerticalAlignment.Center;
        Grid.SetColumn((UIElement)control, 1);
        g.Children.Add(text);
        g.Children.Add(control);
        return g;
    }

    private Grid Toggle(string label, string? note, bool on, Action<bool> set)
    {
        var knob = new Ellipse
        {
            Width = 18, Height = 18, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(on ? 19 : 3, 0, 0, 0),
        };
        var sw = new Border
        {
            Width = 40, Height = 24, CornerRadius = new CornerRadius(12), Background = on ? Theme.Brush(Accent) : _trackOff,
            Child = new Grid { Children = { knob } }, Cursor = Cursors.Hand, Focusable = true,
        };
        sw.MouseLeftButtonDown += (_, e) => e.Handled = true;
        sw.MouseLeftButtonUp += (_, e) => { e.Handled = true; Change(() => set(!on)); };
        sw.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) Change(() => set(!on)); };
        Ui.AutomationName(sw, label + (on ? ", on" : ", off"));
        var row = Row(label, note, sw);
        // The whole row works the switch, like Windows' own settings.
        row.Background = Brushes.Transparent;
        row.MouseLeftButtonUp += (_, e) => { if (!e.Handled) Change(() => set(!on)); };
        return row;
    }

    private Border Segments((string Key, string Label)[] options, string current, Action<string> set)
    {
        var p = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var (key, label) in options)
        {
            bool on = string.Equals(key, current, StringComparison.OrdinalIgnoreCase);
            var b = new Border
            {
                MinHeight = 28, Padding = new Thickness(11, 0, 11, 0), CornerRadius = new CornerRadius(6), Margin = new Thickness(p.Children.Count > 0 ? 2 : 0, 0, 0, 0),
                Background = on ? _ctrlOn : Brushes.Transparent, Cursor = Cursors.Hand, Focusable = true,
                Child = Ui.Text(label, on ? _fg : _sub, 12, on ? FontWeights.SemiBold : FontWeights.Normal),
            };
            b.MouseLeftButtonUp += (_, _) => Change(() => set(key));
            b.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) Change(() => set(key)); };
            Ui.AutomationName(b, label);
            p.Children.Add(b);
        }
        return new Border { Padding = new Thickness(2), CornerRadius = new CornerRadius(8), Background = _ctrl, Child = p };
    }

    private StackPanel Swatches()
    {
        var p = new StackPanel { Orientation = Orientation.Horizontal };
        foreach (var (hex, name) in Accents)
        {
            var c = (Color)ColorConverter.ConvertFromString(hex);
            bool on = string.Equals(_s.Accent, hex, StringComparison.OrdinalIgnoreCase);
            var b = new Border
            {
                Width = 30, Height = 30, CornerRadius = new CornerRadius(15), Padding = new Thickness(3), Margin = new Thickness(2, 0, 2, 0),
                BorderThickness = new Thickness(2), BorderBrush = on ? Theme.Brush(c) : Brushes.Transparent,
                Background = Brushes.Transparent, Cursor = Cursors.Hand, Focusable = true,
                Child = new Ellipse { Fill = Theme.Brush(c) },
            };
            b.MouseLeftButtonUp += (_, _) => Change(() => _s.Accent = hex);
            b.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) Change(() => _s.Accent = hex); };
            b.ToolTip = name;
            Ui.AutomationName(b, name);
            p.Children.Add(b);
        }
        return p;
    }

    private Border TextButton(string text, Action act)
    {
        var b = new Border
        {
            MinHeight = 30, Padding = new Thickness(14, 0, 14, 0), CornerRadius = new CornerRadius(7), Background = _ctrl,
            Child = Ui.Text(text, _fg, 12.5), Cursor = Cursors.Hand, Focusable = true,
        };
        b.MouseEnter += (_, _) => b.Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.14));
        b.MouseLeave += (_, _) => b.Background = _ctrl;
        b.MouseLeftButtonUp += (_, _) => act();
        b.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) act(); };
        Ui.AutomationName(b, text);
        return b;
    }

    /// <summary>− [track] + and the size. Drag along the track or use the buttons; steps of 4 px.</summary>
    private StackPanel SizeSlider()
    {
        const double W = 128, Min = 32, Max = 96;
        var fill = new Border { Height = 4, CornerRadius = new CornerRadius(2), Background = Theme.Brush(Accent), HorizontalAlignment = HorizontalAlignment.Left };
        var knob = new Ellipse { Width = 16, Height = 16, Fill = Brushes.White, HorizontalAlignment = HorizontalAlignment.Left, Effect = new System.Windows.Media.Effects.DropShadowEffect { BlurRadius = 4, ShadowDepth = 1, Opacity = 0.4 } };
        var track = new Grid { Width = W + 16, Height = 20, Background = Brushes.Transparent, Cursor = Cursors.Hand };
        var rail = new Border { Height = 4, Margin = new Thickness(8, 0, 8, 0), CornerRadius = new CornerRadius(2), Background = _trackOff };
        var fillBox = new Grid { Margin = new Thickness(8, 0, 8, 0) };
        fillBox.Children.Add(fill);
        track.Children.Add(rail);
        track.Children.Add(fillBox);
        track.Children.Add(knob);
        var value = Ui.Text("", _sub, 12);
        value.Width = 42;
        value.TextAlignment = TextAlignment.Right;
        int size = _s.DockIconSize;
        void Show(int px)
        {
            double f = (px - Min) / (Max - Min);
            fill.Width = Math.Max(0.1, W * f);
            knob.Margin = new Thickness(W * f, 0, 0, 0);
            value.Text = px + " px";
        }
        int At(double x) => (int)Math.Clamp(Min + Math.Round((x - 8) / W * (Max - Min) / 4) * 4, Min, Max);
        Show(size);
        track.MouseLeftButtonDown += (_, e) => { e.Handled = true; track.CaptureMouse(); size = At(e.GetPosition(track).X); Show(size); };
        track.MouseMove += (_, e) => { if (track.IsMouseCaptured) { size = At(e.GetPosition(track).X); Show(size); } };
        track.MouseLeftButtonUp += (_, e) => { e.Handled = true; if (track.IsMouseCaptured) { track.ReleaseMouseCapture(); Change(() => _s.DockIconSize = size); } };
        var minus = TextButton("−", () => Change(() => _s.DockIconSize = (int)Math.Max(Min, _s.DockIconSize - 4)));
        var plus = TextButton("+", () => Change(() => _s.DockIconSize = (int)Math.Min(Max, _s.DockIconSize + 4)));
        minus.Padding = plus.Padding = new Thickness(0);
        minus.Width = plus.Width = 28; minus.MinHeight = plus.MinHeight = 28;
        ((TextBlock)minus.Child).HorizontalAlignment = ((TextBlock)plus.Child).HorizontalAlignment = HorizontalAlignment.Center;
        Ui.AutomationName(minus, "Smaller icons");
        Ui.AutomationName(plus, "Bigger icons");
        return Ui.Row(6, minus, track, plus, value);
    }

    // ───────────────────────── the dock's stacks ─────────────────────────

    private static readonly (string, string)[] ViewOptions = { ("fan", "Fan"), ("grid", "Grid"), ("list", "List") };
    private static readonly (string, string)[] IconOptions = { ("folder", "Folder"), ("newest", "Newest file") };

    private StackPanel StacksRow()
    {
        var box = new StackPanel { Margin = new Thickness(14, 10, 14, 12) };
        var head = new DockPanel { LastChildFill = true };
        var add = TextButton("Add a folder…", AddStack);
        add.VerticalAlignment = VerticalAlignment.Top;
        DockPanel.SetDock(add, System.Windows.Controls.Dock.Right);
        head.Children.Add(add);
        var titles = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        titles.Children.Add(Ui.Text("Stacks", _fg, 13));
        var note = Ui.Text("Folders in the dock, each opening as a Fan, Grid or List. You can also drag a folder onto the dock, right of the divider, and drag a stack in among your apps.", _sub, 11.5);
        note.TextWrapping = TextWrapping.Wrap;
        note.Margin = new Thickness(0, 2, 12, 8);
        titles.Children.Add(note);
        head.Children.Add(titles);
        box.Children.Add(head);
        foreach (var st in _s.Stacks.ToList())
        {
            var icon = new Border { Width = 24, Height = 24, Margin = new Thickness(4, 0, 10, 0), Child = new FolderIcon(FolderIcon.GlyphFor(st.Path)) };
            var remove = Ui.Button(Icons.Line(MenuIcons.Close, 13, _sub, 1.8), _t, () =>
            {
                _s.Stacks.Remove(st);
                _s.Pinned.RemoveAll(p => p.Stack && string.Equals(p.Path.TrimEnd('\\'), st.Path.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase));
                _s.Save();
                App.Current_.ForDocks(d => d.PinsChanged());
                Render();
            }, "Remove " + Launcher.FolderName(st.Path) + " from the dock", 30);
            remove.CornerRadius = new CornerRadius(7);
            var view = Segments(ViewOptions, st.View, k => st.View = k);
            view.VerticalAlignment = VerticalAlignment.Center;
            view.Margin = new Thickness(10, 0, 6, 0);
            var shows = Segments(new[] { ("folder", "Folder"), ("newest", "Newest") }, st.Icon, k =>
            {
                st.Icon = k;
                App.Current_.ForDocks(d => d.StacksChanged());
            });
            shows.VerticalAlignment = VerticalAlignment.Center;
            shows.Margin = new Thickness(10, 0, 0, 0);
            var d = new DockPanel { LastChildFill = true };
            DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
            DockPanel.SetDock(remove, System.Windows.Controls.Dock.Right);
            DockPanel.SetDock(view, System.Windows.Controls.Dock.Right);
            DockPanel.SetDock(shows, System.Windows.Controls.Dock.Right);
            d.Children.Add(icon);
            d.Children.Add(remove);
            d.Children.Add(view);
            d.Children.Add(shows);
            var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            names.Children.Add(Ui.Text(Launcher.FolderName(st.Path), _fg, 13));
            var where = Ui.Text(st.Path, _sub, 11);
            where.TextTrimming = TextTrimming.CharacterEllipsis;
            names.Children.Add(where);
            d.Children.Add(names);
            box.Children.Add(new Border
            {
                Child = d, Padding = new Thickness(8, 4, 4, 4), Margin = new Thickness(0, 0, 0, 4), CornerRadius = new CornerRadius(8),
                Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.04)),
            });
        }
        return box;
    }

    private void AddStack()
    {
        var dlg = new Microsoft.Win32.OpenFolderDialog { Title = "Keep a folder in the dock", Multiselect = true };
        if (dlg.ShowDialog(this) != true) return;
        string dl = Launcher.Downloads.TrimEnd('\\');
        foreach (var f in dlg.FolderNames)
        {
            string path = f.Length == 2 && f[1] == ':' ? f + "\\" : f;
            if (string.Equals(path.TrimEnd('\\'), dl, StringComparison.OrdinalIgnoreCase)
                || _s.Stacks.Any(x => string.Equals(x.Path.TrimEnd('\\'), path.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))) continue;
            _s.Stacks.Add(new StackFolder { Path = path });
        }
        _s.Save();
        App.Current_.ForDocks(d => d.PinsChanged());
        Render();
    }

    // ───────────────────────── the dock's apps ─────────────────────────

    private StackPanel AppsRow()
    {
        var box = new StackPanel { Margin = new Thickness(14, 10, 14, 12) };
        box.Children.Add(Ui.Text("Apps in the dock", _fg, 13));
        var note = Ui.Text("Drag to change the order. Right-click an app in the dock to add it here.", _sub, 11.5);
        note.TextWrapping = TextWrapping.Wrap;
        note.Margin = new Thickness(0, 2, 0, 8);
        box.Children.Add(note);
        _apps = new StackPanel();
        foreach (var pin in _s.Pinned) _apps.Children.Add(AppItem(pin));
        box.Children.Add(_apps);
        return box;
    }

    private PinnedApp? _press, _drag;
    private Point _pressPt, _grab;

    private Border AppItem(PinnedApp pin)
    {
        var grip = Icons.Line("M9 6h.01M9 12h.01M9 18h.01M15 6h.01M15 12h.01M15 18h.01", 14, _sub, 2.8);
        var icon = new Border { Width = 24, Height = 24, Margin = new Thickness(10, 0, 10, 0) };
        bool downloads = pin.Stack && pin.Path == PinnedApp.DownloadsPath;
        string name = !pin.Stack ? pin.Name : downloads ? "Downloads" : Launcher.FolderName(pin.Path);
        if (pin.Stack) icon.Child = new FolderIcon(FolderIcon.GlyphFor(downloads ? Launcher.Downloads : pin.Path));
        else if (IconCache.Get(pin.Path, 64) is ImageSource img) icon.Background = IconCache.Brush(img);
        else
        {
            icon.CornerRadius = new CornerRadius(6);
            icon.Background = Theme.Brush(Accent);
            icon.Child = Ui.Text(pin.Name.Length > 0 ? pin.Name[..1].ToUpperInvariant() : "?", Brushes.White, 11, FontWeights.Bold);
            ((TextBlock)icon.Child).HorizontalAlignment = HorizontalAlignment.Center;
        }
        var remove = Ui.Button(Icons.Line(MenuIcons.Close, 13, _sub, 1.8), _t, () =>
        {
            _s.Pinned.Remove(pin);
            // A stack among the apps leaves the dock altogether (Downloads can come back with its switch).
            if (downloads) _s.DockDownloads = false;
            else if (pin.Stack) _s.Stacks.RemoveAll(x => string.Equals(x.Path.TrimEnd('\\'), pin.Path.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase));
            _s.Save();
            App.Current_.ForDocks(d => d.PinsChanged());
            Render();
        }, "Remove " + name + " from the dock", 30);
        remove.CornerRadius = new CornerRadius(7);
        var d = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(grip, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(remove, System.Windows.Controls.Dock.Right);
        d.Children.Add(grip);
        d.Children.Add(icon);
        d.Children.Add(remove);
        d.Children.Add(Ui.Text(name, _fg, 13));
        var item = new Border
        {
            Child = d, Padding = new Thickness(8, 4, 4, 4), Margin = new Thickness(0, 0, 0, 4), CornerRadius = new CornerRadius(8),
            Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.04)), Cursor = Cursors.SizeAll, Tag = pin,
        };

        // Drag to reorder: the item follows the mouse and the others slide aside (like the dock and the tray).
        item.MouseLeftButtonDown += (_, e) =>
        {
            _press = pin;
            _pressPt = e.GetPosition(_apps);
            _grab = e.GetPosition(item);
        };
        item.MouseMove += (_, e) =>
        {
            if (_press != pin || _apps == null || e.LeftButton != MouseButtonState.Pressed) return;
            var m = e.GetPosition(_apps);
            if (_drag == null && Math.Abs(m.Y - _pressPt.Y) > 4) { _drag = pin; Panel.SetZIndex(item, 10); item.Opacity = 0.92; item.CaptureMouse(); }
            if (_drag != pin) return;
            int index = 0;
            foreach (FrameworkElement c in _apps.Children)
            {
                if (c == item) continue;
                if (Slide.Slot(c, _apps).Y + c.ActualHeight / 2 < m.Y) index++;
            }
            if (_apps.Children.IndexOf(item) != index)
                Slide.Reorder(_apps.Children.Cast<UIElement>().ToList(), _apps, item, () =>
                {
                    _apps.Children.Remove(item);
                    _apps.Children.Insert(index, item);
                });
            var slot = Slide.Slot(item, _apps);
            Slide.Hold(item, 0, m.Y - _grab.Y - slot.Y);
        };
        item.MouseLeftButtonUp += (_, _) =>
        {
            bool dragged = _drag == pin;
            _press = null;
            _drag = null;
            if (item.IsMouseCaptured) item.ReleaseMouseCapture();
            if (!dragged || _apps == null) return;
            item.Opacity = 1;
            Panel.SetZIndex(item, 0);
            Slide.Settle(item);
            var order = _apps.Children.OfType<Border>().Select(b => b.Tag).OfType<PinnedApp>().ToList();
            if (order.Count == _s.Pinned.Count)
            {
                _s.Pinned.Clear();
                _s.Pinned.AddRange(order);
                _s.Save();
                App.Current_.ForDocks(d => d.PinsChanged());
                RenderPreview();
            }
        };
        return item;
    }

    // ───────────────────────── preview ─────────────────────────

    // The preview's parts, so pointing at one can light it up without drawing the whole picture again.
    private string? _pvHover;
    private Border? _pvBar, _pvTray, _pvDockRing, _pvChip;
    private TextBlock? _pvChipText;
    /// <summary>The preview corner the pointer is on, so its label sits beside it.</summary>
    private (HorizontalAlignment H, VerticalAlignment V) _pvCorner = (HorizontalAlignment.Left, VerticalAlignment.Top);
    private FrameworkElement? _pvDock;
    private readonly List<(Border Glow, string Corner)> _pvCorners = new();
    private readonly List<(FrameworkElement Icon, double Size)> _pvIcons = new();
    private double _pvDockHidden;   // how far down the dock waits when it hides always (0 when it doesn't)
    private int _pvOver = -1;
    private const double PreviewRadius = 12;

    /// <summary>
    /// A small bar and dock drawn from the settings as they are now (not as BarDock was started). Click a part to
    /// go to its settings; point at the dock to try magnify (or the motion picked instead).
    /// </summary>
    private void RenderPreview()
    {
        bool light = !_s.Dark;
        bool live = _step < 0 && _news == null;
        var accentColor = Accent;
        var accent = Theme.Brush(accentColor);
        var fg = Theme.Brush(light ? Color.FromRgb(0x11, 0x18, 0x27) : Color.FromRgb(0xF5, 0xF5, 0xF7));
        var dim = Theme.Brush(light ? Color.FromArgb(0x66, 0x11, 0x18, 0x27) : Color.FromArgb(0x80, 0xF5, 0xF5, 0xF7));
        var barBg = Theme.Brush(light ? Color.FromArgb((byte)(_s.Blur ? 225 : 255), 240, 240, 246) : Color.FromArgb((byte)(_s.Blur ? 210 : 255), 26, 26, 34));
        var dockBg = Theme.Brush(light ? Color.FromArgb((byte)(_s.Blur ? 130 : 255), 255, 255, 255) : Color.FromArgb((byte)(_s.Blur ? 140 : 255), 40, 40, 52));
        var line = Theme.Brush(light ? Color.FromArgb(31, 0, 0, 0) : Color.FromArgb(36, 255, 255, 255));
        if (_s.GlassLook)
        {
            var glass = light ? Color.FromRgb(246, 246, 248) : Color.FromRgb(36, 36, 42);
            fg = Theme.Brush(light ? Color.FromRgb(0x1C, 0x1C, 0x22) : Color.FromRgb(0xF2, 0xF2, 0xF4));
            barBg = Theme.Brush(Color.FromArgb((byte)(_s.Blur ? (light ? 200 : 176) : 255), glass.R, glass.G, glass.B));
            dockBg = Theme.Brush(Color.FromArgb((byte)(_s.Blur ? (light ? 130 : 120) : 255), glass.R, glass.G, glass.B));
            line = Theme.Brush(light ? Color.FromArgb(22, 0, 0, 0) : Color.FromArgb(28, 255, 255, 255));
        }

        _pvCorners.Clear();
        _pvIcons.Clear();
        _pvOver = -1;
        var g = new Grid();
        // Everything in the screen follows its rounded corners (a Border's own clip is square).
        var screenClip = new RectangleGeometry { RadiusX = PreviewRadius, RadiusY = PreviewRadius };
        g.Clip = screenClip;
        g.SizeChanged += (_, e) => screenClip.Rect = new Rect(e.NewSize);

        // A wallpaper: a warm sky with a few soft shapes, so the glass has something to show.
        var sky = new LinearGradientBrush { StartPoint = new Point(0.4, 0), EndPoint = new Point(0.6, 1) };
        sky.GradientStops.Add(new GradientStop(Color.FromRgb(0xF0, 0xB4, 0x89), 0));
        sky.GradientStops.Add(new GradientStop(Color.FromRgb(0xE3, 0x9A, 0x6C), 0.38));
        sky.GradientStops.Add(new GradientStop(Color.FromRgb(0xB8, 0x6A, 0x58), 0.70));
        sky.GradientStops.Add(new GradientStop(Color.FromRgb(0x6E, 0x40, 0x48), 1));
        _preview.Background = sky;
        var shapes = new Canvas { IsHitTestVisible = false };
        void Blob(double size, Color c, double op, double? left, double? right, double? topY, double? bottom)
        {
            var e = new Ellipse { Width = size, Height = size, Fill = Theme.Brush(c), Opacity = op };
            if (left is { } l) Canvas.SetLeft(e, l);
            if (right is { } r) Canvas.SetRight(e, r);
            if (topY is { } t) Canvas.SetTop(e, t);
            if (bottom is { } b) Canvas.SetBottom(e, b);
            shapes.Children.Add(e);
        }
        Blob(220, Color.FromRgb(0x5B, 0x8D, 0xEF), 0.75, -40, null, 40, null);
        Blob(160, Color.FromRgb(0xF7, 0xD7, 0x74), 0.8, null, 60, -50, null);
        Blob(180, Color.FromRgb(0x3F, 0xB3, 0x9A), 0.7, null, -40, null, -70);
        g.Children.Add(shapes);
        // Shapes seen through the glass are softened, as BarDock's blur does.
        if (_s.Blur) shapes.Effect = new System.Windows.Media.Effects.BlurEffect { Radius = 2 };

        // The Windows taskbar, if it's kept
        if (!_s.HideTaskbar)
            g.Children.Add(new Border { Height = 18, VerticalAlignment = VerticalAlignment.Bottom, Background = Theme.Brush(Color.FromArgb(235, 20, 24, 33)), IsHitTestVisible = false });

        // The dock
        _pvDock = null; _pvDockRing = null; _pvDockHidden = 0;
        double size = Math.Round(_s.DockIconSize * 0.55);
        double dockBottom = _s.HideTaskbar ? 8 : 26;
        if (_s.ShowDock)
        {
            var icons = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Bottom };
            int i = 0;
            foreach (var pin in _s.Pinned.Where(p => !p.Stack).Take(6))
            {
                var tile = new Border { Width = size, Height = size };
                if (IconCache.Get(pin.Path, 64) is ImageSource img) tile.Background = IconCache.Brush(img);
                else { tile.Background = accent; tile.CornerRadius = new CornerRadius(size * 0.22); }
                icons.Children.Add(DockSlot(tile, i == 0 ? accent : null, i));
                _pvIcons.Add((tile, size));
                i++;
            }
            icons.Children.Add(new Border { Width = 1, Height = size * 0.8, Background = line, Margin = new Thickness(6, 0, 6, size * 0.1 + 6), VerticalAlignment = VerticalAlignment.Bottom });
            var dl = new FolderIcon { Width = size, Height = size };
            icons.Children.Add(DockSlot(dl, null, i));
            _pvIcons.Add((dl, size));
            foreach (var st in _s.Stacks.Take(3))
            {
                i++;
                var f = new FolderIcon(FolderIcon.GlyphFor(st.Path)) { Width = size, Height = size };
                icons.Children.Add(DockSlot(f, null, i));
                _pvIcons.Add((f, size));
            }
            double radius = Math.Round(size * 0.42) + 4;
            var dock = new Border
            {
                Background = dockBg, BorderBrush = line, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(radius),
                Padding = new Thickness(10, 5, 10, 3), Child = icons,
            };
            _pvDockRing = new Border
            {
                BorderThickness = new Thickness(2), BorderBrush = Brushes.Transparent, CornerRadius = new CornerRadius(radius + 2), Child = dock,
                HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom,
                Margin = new Thickness(0, 0, 0, dockBottom - 2), Cursor = live ? Cursors.Hand : null,
            };
            _pvDock = _pvDockRing;
            // Hidden "always": just its top peeks out, as it waits at the bottom edge; pointing at it brings it up.
            if (_s.DockHide == "always") _pvDockHidden = size * 0.85 + dockBottom;
            _pvDockRing.RenderTransform = new TranslateTransform(0, _pvDockHidden);
            // The area the dock answers in: the bottom of the screen, like the real one.
            var zone = new Border { Height = Math.Max(70, size * 1.6 + dockBottom + 16), VerticalAlignment = VerticalAlignment.Bottom, Background = Brushes.Transparent };
            var dockLayer = new Grid();
            dockLayer.Children.Add(zone);
            dockLayer.Children.Add(_pvDockRing);
            dockLayer.VerticalAlignment = VerticalAlignment.Bottom;
            if (live)
            {
                dockLayer.MouseEnter += (_, _) => { Hover("dock"); SlideDock(true); };
                dockLayer.MouseLeave += (_, _) => { Hover(null); SlideDock(false); Magnify(-1); };
                dockLayer.MouseMove += (_, e) => Magnify(NearestIcon(e));
                _pvDockRing.MouseLeftButtonUp += (_, _) => Go("dock");
            }
            g.Children.Add(dockLayer);
        }

        // The bar
        var left = Ui.Row(10, Icons.StartDots(11, fg));
        if (_s.ShowWindowTitle) left.Children.Add(Ui.Text("File Explorer", fg, 11, FontWeights.SemiBold));
        var right = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        _pvTray = null;
        if (_s.Tray)
        {
            var dots = new StackPanel { Orientation = Orientation.Horizontal };
            foreach (var b in new[] { dim, dim, accent })
                dots.Children.Add(new Border { Width = 9, Height = 9, CornerRadius = new CornerRadius(3), Background = b, Margin = new Thickness(dots.Children.Count > 0 ? 5 : 0, 0, 0, 0) });
            _pvTray = new Border
            {
                Child = dots, Padding = new Thickness(4, 2, 4, 2), CornerRadius = new CornerRadius(5), Margin = new Thickness(0, 0, 6, 0),
                BorderThickness = new Thickness(1.5), BorderBrush = Brushes.Transparent, Background = Brushes.Transparent,
            };
            if (live)
            {
                _pvTray.MouseEnter += (_, _) => Hover("tray");
                _pvTray.MouseLeave += (_, _) => Hover(_pvBar?.IsMouseOver == true ? "bar" : null);
                _pvTray.MouseLeftButtonUp += (_, e) => { e.Handled = true; Go("tray"); };
            }
            right.Children.Add(_pvTray);
        }
        right.Children.Add(Ui.Text(DateTime.Now.ToString(_s.Use24Hour ? "HH:mm" : "h:mm"), fg, 11));
        var barRow = new DockPanel { Margin = new Thickness(10, 0, 10, 0) };
        DockPanel.SetDock(right, System.Windows.Controls.Dock.Right);
        barRow.Children.Add(right);
        barRow.Children.Add(left);
        // It sits inside the screen with a little room around it and rounded ends, clear of the screen's corners.
        _pvBar = new Border
        {
            Height = 24, VerticalAlignment = VerticalAlignment.Top, Background = barBg, Child = barRow,
            Margin = new Thickness(6, 6, 6, 0), CornerRadius = new CornerRadius(8),
            BorderThickness = new Thickness(2), BorderBrush = Brushes.Transparent, Cursor = live ? Cursors.Hand : null,
        };
        if (live)
        {
            _pvBar.MouseEnter += (_, _) => { if (_pvTray?.IsMouseOver != true) Hover("bar"); };
            _pvBar.MouseLeave += (_, _) => Hover(null);
            _pvBar.MouseLeftButtonUp += (_, _) => Go("bar");
        }
        g.Children.Add(_pvBar);

        // The screen's corners: they glow where a hot corner is set.
        if (live)
            foreach (var (corner, h, v) in new[]
            {
                ("tl", HorizontalAlignment.Left, VerticalAlignment.Top), ("tr", HorizontalAlignment.Right, VerticalAlignment.Top),
                ("bl", HorizontalAlignment.Left, VerticalAlignment.Bottom), ("br", HorizontalAlignment.Right, VerticalAlignment.Bottom),
            })
            {
                var glow = new RadialGradientBrush
                {
                    Center = new Point(h == HorizontalAlignment.Left ? 0 : 1, v == VerticalAlignment.Top ? 0 : 1),
                    RadiusX = 1, RadiusY = 1,
                };
                glow.GradientOrigin = glow.Center;
                glow.GradientStops.Add(new GradientStop(Theme.WithAlpha(accentColor, 0.85), 0));
                glow.GradientStops.Add(new GradientStop(Theme.WithAlpha(accentColor, 0), 0.75));
                var spot = new Border { Width = 22, Height = 22, HorizontalAlignment = h, VerticalAlignment = v, Background = glow, Opacity = 0, Cursor = Cursors.Hand };
                // It still needs to catch the pointer when it doesn't glow.
                var hit = new Border { Width = 22, Height = 22, HorizontalAlignment = h, VerticalAlignment = v, Background = Brushes.Transparent, Cursor = Cursors.Hand };
                hit.MouseEnter += (_, _) => { _pvCorner = (h, v); Hover("screens"); };
                hit.MouseLeave += (_, _) => Hover(null);
                hit.MouseLeftButtonUp += (_, e) => { e.Handled = true; Go("screens"); };
                Ui.AutomationName(hit, "Screen corners");
                spot.IsHitTestVisible = false;
                g.Children.Add(spot);
                g.Children.Add(hit);
                _pvCorners.Add((spot, corner));
            }

        // A fine edge round the screen, on its rounded corners.
        g.Children.Add(new Border
        {
            CornerRadius = new CornerRadius(PreviewRadius), BorderThickness = new Thickness(1), IsHitTestVisible = false,
            BorderBrush = Theme.Brush(light ? Color.FromArgb(40, 0, 0, 0) : Color.FromArgb(46, 255, 255, 255)),
        });

        // The label that says where a click goes.
        _pvChipText = Ui.Text("", Brushes.White, 11);
        _pvChip = new Border
        {
            Child = _pvChipText, Padding = new Thickness(9, 3, 9, 3), CornerRadius = new CornerRadius(10),
            Background = Theme.Brush(Color.FromArgb(217, 20, 20, 26)), IsHitTestVisible = false, Visibility = Visibility.Collapsed,
        };
        g.Children.Add(_pvChip);

        _preview.Child = g;
        ShowFocus();
    }

    /// <summary>The part of the preview the current section is about.</summary>
    private string? SectionPart => _step < 0 && _news == null ? _section switch
    {
        "bar" => "bar", "dock" => "dock", "tray" => "tray", "screens" => "screens", _ => null,
    } : null;

    private void Hover(string? part)
    {
        if (_pvHover == part) return;
        _pvHover = part;
        ShowFocus();
    }

    /// <summary>Ring the part pointed at (or the current section's part), and say where a click on it goes.</summary>
    private void ShowFocus()
    {
        string? focus = _pvHover ?? SectionPart;
        var ring = Theme.Brush(Accent);
        if (_pvBar != null) _pvBar.BorderBrush = focus == "bar" ? ring : Brushes.Transparent;
        if (_pvTray != null) _pvTray.BorderBrush = focus == "tray" ? ring : Brushes.Transparent;
        if (_pvDockRing != null) _pvDockRing.BorderBrush = focus == "dock" ? ring : Brushes.Transparent;
        foreach (var (glow, corner) in _pvCorners)
        {
            string set = corner switch { "tl" => _s.CornerTopLeft, "tr" => _s.CornerTopRight, "bl" => _s.CornerBottomLeft, _ => _s.CornerBottomRight };
            Fade(glow, focus == "screens" && set != "none" ? 1 : 0);
        }
        if (_pvChip == null || _pvChipText == null) return;
        if (_pvHover == null) { _pvChip.Visibility = Visibility.Collapsed; return; }
        bool anyCorner = new[] { _s.CornerTopLeft, _s.CornerTopRight, _s.CornerBottomLeft, _s.CornerBottomRight }.Any(c => c != "none");
        _pvChipText.Text = _pvHover switch
        {
            "tray" => "Background apps ›",
            "dock" => "Dock settings ›",
            "screens" => anyCorner ? "Screens & corners ›" : "Hot corners are off ›",
            _ => "Top bar settings ›",
        };
        double size = Math.Round(_s.DockIconSize * 0.55), dockBottom = _s.HideTaskbar ? 8 : 26;
        (_pvChip.HorizontalAlignment, _pvChip.VerticalAlignment, _pvChip.Margin) = _pvHover switch
        {
            "tray" => (HorizontalAlignment.Right, VerticalAlignment.Top, new Thickness(0, 36, 50, 0)),
            "dock" => (HorizontalAlignment.Center, VerticalAlignment.Bottom, new Thickness(0, 0, 0, dockBottom + size * 1.5 + 22)),
            "screens" => (_pvCorner.H, _pvCorner.V, new Thickness(
                _pvCorner.H == HorizontalAlignment.Left ? 26 : 0, _pvCorner.V == VerticalAlignment.Top ? 36 : 0,
                _pvCorner.H == HorizontalAlignment.Right ? 26 : 0, _pvCorner.V == VerticalAlignment.Bottom ? 10 : 0)),
            _ => (HorizontalAlignment.Left, VerticalAlignment.Top, new Thickness(12, 36, 0, 0)),
        };
        _pvChip.Visibility = Visibility.Visible;
    }

    private static void Fade(UIElement e, double to)
    {
        if (Math.Abs(e.Opacity - to) < 0.01 && !e.HasAnimatedProperties) return;
        if (Motion.Current == Motion.Level.Off) { e.BeginAnimation(OpacityProperty, null); e.Opacity = to; return; }
        e.BeginAnimation(OpacityProperty, new DoubleAnimation(to, TimeSpan.FromMilliseconds(150)) { EasingFunction = new Motion.Curve(Motion.Ease) });
    }

    /// <summary>The dock that hides always comes up while the pointer is on it, and goes down again after.</summary>
    private void SlideDock(bool up)
    {
        if (_pvDock?.RenderTransform is not TranslateTransform t || _pvDockHidden <= 0) return;
        double to = up ? 0 : _pvDockHidden;
        if (Motion.Current == Motion.Level.Off) { t.BeginAnimation(TranslateTransform.YProperty, null); t.Y = to; return; }
        bool full = Motion.Current == Motion.Level.Full;
        t.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(to, TimeSpan.FromMilliseconds(full ? 360 : 200))
            { EasingFunction = new Motion.Curve(full && up ? Motion.Grow : Motion.Ease) });
    }

    private int NearestIcon(MouseEventArgs e)
    {
        if (_pvDockRing == null || !_pvDockRing.IsMouseOver) return -1;
        int best = -1;
        double bestD = double.MaxValue;
        for (int i = 0; i < _pvIcons.Count; i++)
        {
            var icon = _pvIcons[i].Icon;
            double d = Math.Abs(e.GetPosition(icon).X - icon.ActualWidth / 2);
            if (d < bestD) { bestD = d; best = i; }
        }
        return best;
    }

    /// <summary>Icons answer the pointer as the dock is set to: magnify, or the wave, lift or springy motion.</summary>
    private void Magnify(int over)
    {
        if (over == _pvOver) return;
        _pvOver = over;
        bool animate = Motion.Current != Motion.Level.Off;
        var ease = new Motion.Curve(Motion.Ease);
        var dur = TimeSpan.FromMilliseconds(150);
        for (int i = 0; i < _pvIcons.Count; i++)
        {
            var (icon, size) = _pvIcons[i];
            int dist = over < 0 ? 99 : Math.Abs(i - over);
            double k = 1, lift = 0;
            if (_s.DockMagnify) k = dist == 0 ? 1.5 : dist == 1 ? 1.22 : 1;
            else if (_s.DockMotion == "springy") k = dist == 0 ? 1.15 : 1;
            else if (_s.DockMotion == "lift") lift = dist == 0 ? 0.2 : 0;
            else lift = dist == 0 ? 0.2 : dist == 1 ? 0.07 : 0;
            // Like the real dock: it gets wider to make room, but not taller; the icon grows up out of it.
            double sz = Math.Round(size * k);
            var slot = icon.Parent as FrameworkElement;
            if (icon.RenderTransform is not TransformGroup tg)
            {
                tg = new TransformGroup { Children = { new ScaleTransform(), new TranslateTransform() } };
                icon.RenderTransform = tg;
                icon.RenderTransformOrigin = new Point(0.5, 1);
            }
            var sc = (ScaleTransform)tg.Children[0];
            var t = (TranslateTransform)tg.Children[1];
            if (!animate)
            {
                if (slot != null) slot.Width = sz;
                sc.ScaleX = sc.ScaleY = k;
                t.Y = -size * lift;
                continue;
            }
            slot?.BeginAnimation(WidthProperty, new DoubleAnimation(sz, dur) { EasingFunction = ease });
            sc.BeginAnimation(ScaleTransform.ScaleXProperty, new DoubleAnimation(k, dur) { EasingFunction = ease });
            sc.BeginAnimation(ScaleTransform.ScaleYProperty, new DoubleAnimation(k, dur) { EasingFunction = ease });
            t.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(-size * lift, TimeSpan.FromMilliseconds(_s.DockMotion == "springy" ? 260 : 180))
                { EasingFunction = new Motion.Curve(Motion.Grow) });
        }
    }

    private static UIElement DockSlot(FrameworkElement icon, Brush? dot, int i)
    {
        var col = new StackPanel { VerticalAlignment = VerticalAlignment.Bottom, Margin = new Thickness(i == 0 ? 0 : 3, 0, 3, 0) };
        icon.HorizontalAlignment = HorizontalAlignment.Center;
        icon.VerticalAlignment = VerticalAlignment.Bottom;
        // The slot keeps the dock's height; magnify widens it and scales the icon up over the dock's top.
        col.Children.Add(new Grid { Width = icon.Width, Height = icon.Height, Children = { icon } });
        col.Children.Add(new Ellipse { Width = 3, Height = 3, Margin = new Thickness(0, 2, 0, 0), Fill = dot ?? Brushes.Transparent });
        return col;
    }

    private static Color ParseColor(string hex, Color fallback)
    {
        try { return (Color)ColorConverter.ConvertFromString(hex); } catch { return fallback; }
    }

    // ───────────────────────── restart banner ─────────────────────────

    /// <summary>BarDock was made again in new colours: show this window in them too, where it was.</summary>
    public static void LookChanged(Hub hub)
    {
        if (_open is not { } w || ReferenceEquals(w._t, hub.Theme)) return;
        double left = w.Left, top = w.Top;
        if (w._news is { } news)
        {
            w.Close();
            OpenWhatsNew(hub, news);
            if (_open is { } nw) { nw.WindowStartupLocation = WindowStartupLocation.Manual; nw.Left = left; nw.Top = top; }
            return;
        }
        string section = w._section;
        int step = w._step;
        bool setup = step >= 0;
        // Closing the setup marks it done; it's still going, so put that back.
        bool done = hub.Settings.SetupDone;
        w.Close();
        if (hub.Settings.SetupDone != done) { hub.Settings.SetupDone = done; hub.Settings.Save(); }
        if (setup) OpenSetup(hub); else Open(hub);
        if (_open is not { } n) return;
        n.WindowStartupLocation = WindowStartupLocation.Manual;
        n.Left = left; n.Top = top;
        if (setup) n.Go(step);
        else { n._section = section; n.Render(); }
    }

    private void RenderBanner()
    {
        // Everything applies as it's changed now (see App.ApplyLive): no restart needed, so no banner.
        if (RestartKey(_s) != StartedWith)
        {
            StartedWith = RestartKey(_s);
            App.Current_.ApplyLiveSoon();
        }
        _banner.Visibility = Visibility.Collapsed;
        return;
#pragma warning disable CS0162 // the banner is kept for anything that may need a restart again
        if (RestartKey(_s) == StartedWith) { _banner.Visibility = Visibility.Collapsed; return; }
        var restart = new Border
        {
            MinHeight = 32, Padding = new Thickness(14, 0, 14, 0), CornerRadius = new CornerRadius(8), Background = Theme.Brush(Accent),
            Child = Ui.Text("Restart now", Brushes.White, 12.5, FontWeights.SemiBold), Cursor = Cursors.Hand, Focusable = true,
        };
        restart.MouseLeftButtonUp += (_, _) => { Close(); App.Current_.Restart(); };
        restart.KeyDown += (_, e) => { if (e.Key is Key.Space or Key.Enter) { Close(); App.Current_.Restart(); } };
        Ui.AutomationName(restart, "Restart BarDock now");
        var msg = Ui.Text("Some of these changes take effect when BarDock restarts.", _fg, 12.5);
        msg.TextWrapping = TextWrapping.Wrap;
        msg.Margin = new Thickness(10, 0, 12, 0);
        var d = new DockPanel();
        var icon = Icons.Line(MenuIcons.Restart, 16, _fg, 1.8);
        DockPanel.SetDock(icon, System.Windows.Controls.Dock.Left);
        DockPanel.SetDock(restart, System.Windows.Controls.Dock.Right);
        d.Children.Add(icon);
        d.Children.Add(restart);
        d.Children.Add(msg);
        _banner.Child = d;
        _banner.Padding = new Thickness(28, 12, 20, 12);
        _banner.Background = Theme.Brush(Theme.WithAlpha(Accent, 0.16));
        _banner.BorderBrush = _line;
        _banner.BorderThickness = new Thickness(0, 1, 0, 0);
        _banner.Visibility = Visibility.Visible;
    }
}
