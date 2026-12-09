using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// The top bar from mockup D4: three floating pills (left: Start, desktops, app; centre: clock island;
/// right: status) that grow into one seamless full-width bar when a window touches the top.
/// The centre grows in place, in the same colour, to show music or volume, and opens on hover.
/// </summary>
internal sealed partial class TopBar : Window
{
    private const double BarH = 32, FloatTop = 5, FloatH = 30, Side = 8, TallH = 230;

    private readonly Hub _hub;
    private readonly Theme _t;
    private readonly Settings _s;
    private readonly Brush _fg, _sub, _dim, _accent;

    private IntPtr _hwnd;
    private AppBar? _appBar;
    private Backdrop? _backdrop;
    private double _scale = 1;
    private double _w = 1440;
    private bool _hiddenForFullscreen;
    private bool _tall;
    private bool _menuOpen;
    private readonly uint _taskbarCreatedMsg = RegisterWindowMessage("TaskbarCreated");

    private readonly Canvas _root = new();
    private readonly Border _base = new();
    private readonly Border _left = new(), _right = new(), _island = new();
    // The island's outline is drawn on top as its own shape, so the island's fill covers it edge to edge.
    // (A Border fills only inside its outline: in full-bar mode that left a thin untinted line under the bar.)
    private readonly Border _islandEdge = new() { BorderThickness = new Thickness(1), IsHitTestVisible = false };
    private readonly StackPanel _leftContent = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
    private readonly StackPanel _rightContent = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
    private readonly Grid _islandGrid = new() { ClipToBounds = true };
    // Full-bar mode: the part of the island hanging below the bar, filled with the bar's colour as one shape.
    // (It used to be a two-colour gradient on the island, whose soft step showed as a faint line under the bar.)
    private readonly System.Windows.Shapes.Path _islandLower = new() { IsHitTestVisible = false, Opacity = 0 };
    // Full-bar mode: the bar's bottom line, which follows the open island down and around,
    // and the two small inward curves where the island flows out of the bar.
    private readonly System.Windows.Shapes.Path _outline = new() { IsHitTestVisible = false, StrokeThickness = 1, Opacity = 0 };
    private readonly System.Windows.Shapes.Path _fillets = new() { IsHitTestVisible = false, Opacity = 0 };

    // Animated values
    private readonly Smooth _attach = new(0, 12);
    private readonly Smooth _islW = new(160, 16), _islH = new(FloatH, 16);
    private readonly FrameLoop _loop;

    // Left pill parts
    private readonly StackPanel _desks = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
    private readonly Image _appIcon = new() { Width = 16, Height = 16, Margin = new Thickness(0, 0, 7, 0) };
    private readonly TextBlock _appName;
    private readonly TextBlock _appTitle;
    private readonly TextBlock _chevron;
    private string _deskKey = "";
    private int _deskCurrent;

    // Right pill parts
    private readonly Border _netBtn, _volBtn, _batBtn;

    // Background apps (tray icons): a chevron that opens the card, then the icons kept in the bar
    private readonly StackPanel _trayRow = new() { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
    private readonly Border? _traySep;
    private readonly RotateTransform _trayTurn = new(0);
    private readonly Dictionary<ManagedShell.WindowsTray.NotifyIcon, Border> _trayBtns = new();
    private ManagedShell.WindowsTray.NotifyIcon? _trayPress, _trayDrag;
    private Point _trayPressPt, _trayGrab;
    private bool _trayDropOut;
    private readonly ContentControl _netIcon = new(), _volIcon = new(), _batIcon = new();
    private readonly TextBlock _batText;

    // Island states
    private enum Mode { Idle, Music, Volume, Printing }
    private Mode _mode = Mode.Idle;
    private bool _expanded, _hovering;
    private readonly DispatcherTimer _hoverTimer = new() { Interval = TimeSpan.FromMilliseconds(140) };
    private readonly DispatcherTimer _clock = new() { Interval = TimeSpan.FromMilliseconds(500) };
    private readonly DispatcherTimer _fast = new() { Interval = TimeSpan.FromMilliseconds(150) };
    private readonly DispatcherTimer _slow = new() { Interval = TimeSpan.FromSeconds(3) };
    private DateTime _volumeShownAt = DateTime.MinValue;
    // When music was last playing. Between songs most players briefly report "paused" or no song at all;
    // the island keeps the song up through that gap instead of dropping to the clock and growing back.
    private DateTime _musicSeenAt = DateTime.MinValue;
    private const double MusicGraceSec = 3;
    private int _lastVol = -2; private bool _lastMute;
    // Where the sound goes, for its icon; known after the first look.
    private AudioOutputs.Kind _outKind; private string? _outId; private bool _outKnown;

    private readonly FrameworkElement _idleC, _musicC, _volC, _idleE, _musicE;
    private FrameworkElement? _shown;
    private readonly TextBlock _timeC = new(), _dateC = new(), _timeM = new(), _bigTime = new(), _longDate = new(), _idleInfo1 = new(), _idleInfo2 = new();
    private readonly Border _coverC, _coverE;
    private readonly TextBlock _songTitle = new(), _songArtist = new();
    private readonly Border _progress = new();
    private readonly Border _progressTrack = new();
    private Border? _seekArea;
    private double? _seeking;             // where along the song the mouse is while dragging on the bar (0..1)
    private readonly TextBlock _elapsed = new(), _remaining = new();
    private readonly ContentControl _playPauseIcon = new();
    private readonly Border _volFill = new();
    private readonly TextBlock _volNum = new();
    private readonly ContentControl _volCIcon = new();
    private readonly FrameworkElement _eqC, _eqE;

    /// <summary>The screen it's on (null: the main screen), and that screen's handle as last looked up.</summary>
    private readonly string? _screenId;
    private IntPtr _screen;
    /// <summary>On the main screen (only that one handles shortcuts and the like).</summary>
    public bool IsMain => _screenId == null;
    /// <summary>Screens changed: look this one up again (its handle can change).</summary>
    public void RefreshScreen() => _screen = Screens.Handle(_screenId);
    public string? ScreenId => _screenId;
    private MONITORINFO Mon() => _screenId == null ? PrimaryMonitor() : Screens.Of(_screen);

    public TopBar(Hub hub, string? screenId = null)
    {
        _screenId = screenId;
        _screen = Screens.Handle(screenId);
        _hub = hub; _t = hub.Theme; _s = hub.Settings;
        _fg = Theme.Brush(_t.Fg); _sub = Theme.Brush(_t.Sub); _dim = Theme.Brush(_t.Dim); _accent = Theme.Brush(_t.Accent);

        Title = "BarDock top bar";
        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        FontFamily = Ui.Font;
        FontSize = 13;
        Foreground = _fg;
        UseLayoutRounding = true;
        TextOptions.SetTextFormattingMode(this, TextFormattingMode.Display);
        Left = 0; Top = 0; Width = 800; Height = BarH + 4;
        Content = _root;
        RenderOptions.SetBitmapScalingMode(_root, BitmapScalingMode.HighQuality);

        _loop = new FrameLoop(Frame);

        // ── Base bar, drawn once across the full width when attached (so there are no seams) ──
        _base.Background = Theme.Brush(_t.BarBg);
        _base.Opacity = 0;
        _base.IsHitTestVisible = false;
        _root.Children.Add(_base);
        _fillets.Fill = Theme.Brush(_t.BarBg);
        _root.Children.Add(_fillets);
        _islandLower.Fill = Theme.Brush(_t.BarBg);
        _root.Children.Add(_islandLower);

        // ── Left pill: Start · desktops · current app ──
        _appName = Ui.Text("", _fg, 13, FontWeights.SemiBold);
        _appName.MaxWidth = 220;
        _chevron = Ui.Text("›", _sub, 13);
        _chevron.Margin = new Thickness(7, 0, 7, 0);
        _appTitle = Ui.Text("", _sub, 13);
        _appTitle.MaxWidth = 340;
        var startBtn = Ui.Button(Icons.StartDots(14, _fg), _t, () =>
        {
            if (_s.StartButton == "windows") { SendKeys(VK_LWIN); return; }
            var (x, y, scale) = CardAnchor();
            StartMenu.ToggleMenu(_hub, x, y, scale);
        }, "Start");
        var sep = new Border { Width = 1, Height = 16, Background = Theme.Brush(_t.Line), Margin = new Thickness(6, 0, 8, 0) };
        var appRow = Ui.Row(0, _appIcon, _appName);
        _appRow = appRow;
        appRow.Background = Brushes.Transparent;
        appRow.MouseLeftButtonUp += (_, e) => { if (_s.AppMenu) { e.Handled = true; ShowAppMenu(); } };
        _leftContent.Children.Add(startBtn);
        _leftContent.Children.Add(_desks);
        _leftContent.Children.Add(sep);
        _leftContent.Children.Add(appRow);
        if (_s.ShowWindowTitle) { _leftContent.Children.Add(_chevron); _leftContent.Children.Add(_appTitle); }
        _leftContent.Margin = new Thickness(5, 0, 12, 0);
        SetupSegment(_left, _leftContent, HorizontalAlignment.Left);

        // ── Right pill: notifications · network · volume · battery · search ──
        var bell = Ui.Button(Icons.Line(Icons.Bell, 16, _fg), _t, () => SendKeys(VK_LWIN, 0x4E), "Notifications (Win+N)");
        // With BarDock's Control Center on, these open it (the network icon on the Wi-Fi list); otherwise Windows' quick settings.
        _netBtn = Ui.Button(_netIcon, _t, () => QuickSettings(wifiList: true), "Network");
        _volBtn = Ui.Button(_volIcon, _t, () => QuickSettings(wifiList: false), "Volume: scroll to change");
        _volBtn.MouseWheel += (_, e) => { NudgeVolume(e.Delta > 0 ? 2 : -2); e.Handled = true; };
        _batText = Ui.Text("", _fg, 12);
        _batText.Margin = new Thickness(5, 0, 0, 0);
        _batBtn = Ui.Button(Ui.Row(0, _batIcon, _batText), _t, () => { if (_s.BatteryCard) ToggleBatteryCard(); else OpenUri("ms-settings:batterysaver"); }, "Battery");
        var search = Ui.Button(Icons.Line(Icons.Search, 15, _fg, 1.9), _t, () => { if (_s.Search) SearchWindow.Toggle(_hub); else SendKeys(VK_LWIN, 0x53); },
            _s.Search ? "Search (" + _s.SearchShortcut + ")" : "Search (Win+S)");
        if (_hub.Tray is { } tray)
        {
            var chev = Icons.Line("M6 15l6-6 6 6", 14, _fg, 2);
            chev.RenderTransformOrigin = new Point(0.5, 0.5);
            chev.RenderTransform = _trayTurn;
            _rightContent.Children.Add(Ui.Button(chev, _t, ToggleTrayCard, "Background apps"));
            _rightContent.Children.Add(_trayRow);
            _traySep = new Border { Width = 1, Height = 16, Background = Theme.Brush(_t.Line), Margin = new Thickness(5, 0, 5, 0) };
            _rightContent.Children.Add(_traySep);
            tray.Changed += FillTray;
            _trayWatched = tray;
            FillTray();
        }
        int extrasAt = _rightContent.Children.Count;
        foreach (var b in new[] { bell, _netBtn, _volBtn, _batBtn, search }) _rightContent.Children.Add(b);
        _rightContent.Margin = new Thickness(6, 0, 6, 0);
        SetupSegment(_right, _rightContent, HorizontalAlignment.Right);
        InitExtras(extrasAt);
        // The sides are placed by the frame loop from their measured widths: when something in them grows or shrinks
        // on its own (the weather coming back after a change of units, say), place them again, or the right one
        // hangs off the screen until something else moves.
        _rightContent.SizeChanged += (_, _) => _loop.Kick();
        _leftContent.SizeChanged += (_, _) => _loop.Kick();

        // ── Centre island ──
        _island.Background = Theme.Brush(_t.PillBg);
        _island.BorderThickness = new Thickness(0);
        _island.Child = _islandGrid;
        _island.MouseEnter += (_, _) => { _hovering = true; _hoverTimer.Stop(); _hoverTimer.Start(); };
        _island.MouseLeave += (_, _) => { _hovering = false; _hoverTimer.Stop(); _hoverTimer.Start(); };
        _island.MouseLeftButtonUp += (_, _) =>
        {
            // With the calendar on, clicking the clock opens the month (music and prints keep their own card).
            if (_s.Calendar && _mode == Mode.Idle) { ToggleCalendar(); return; }
            // The song: go to the app that's playing it.
            if (_mode == Mode.Music) { GoToMediaApp(); return; }
            if (!_expanded) { _expanded = true; UpdateIsland(); }
        };
        _island.MouseWheel += (_, e) =>
        {
            if (_mode != Mode.Volume) return;
            e.Handled = true;
            if (_levelBright)
            {
                if (DisplayBrightness.Last is int b && DisplayBrightness.Found is DisplayBrightness.Source.Laptop or DisplayBrightness.Source.Monitor)
                    DisplayBrightness.Set(b + (e.Delta > 0 ? 5 : -5));
            }
            else NudgeVolume(e.Delta > 0 ? 2 : -2);
        };
        _hoverTimer.Tick += (_, _) => { _hoverTimer.Stop(); if (CalendarOpen) return; if (_expanded != _hovering) { _expanded = _hovering; UpdateIsland(); } };
        _root.Children.Add(_island);
        _root.Children.Add(_islandEdge);
        _outline.Stroke = Theme.Brush(_t.Edge);
        _root.Children.Add(_outline);

        var placeholder = Theme.Brush(Color.FromRgb(0xBE, 0x18, 0x5D));
        var pink = Theme.Brush(Color.FromRgb(0xF4, 0x72, 0xB6));

        // idle compact: "14:32  Fri 5 Dec"
        // Digits all the same width, so the clock doesn't change size from one minute to the next.
        foreach (var tb in new[] { _timeC, _timeM, _bigTime }) System.Windows.Documents.Typography.SetNumeralAlignment(tb, FontNumeralAlignment.Tabular);
        _timeC.FontWeight = FontWeights.Bold; _timeC.Foreground = _fg; _timeC.VerticalAlignment = VerticalAlignment.Center;
        _dateC.Foreground = _sub; _dateC.Margin = new Thickness(8, 0, 0, 0); _dateC.VerticalAlignment = VerticalAlignment.Center;
        _idleC = Ui.Row(0, _timeC, _dateC);
        // music compact: cover · time · equaliser
        _coverC = Ui.RoundImage(18, 5, placeholder);
        _timeM.FontWeight = FontWeights.Bold; _timeM.Foreground = _fg; _timeM.VerticalAlignment = VerticalAlignment.Center; _timeM.Margin = new Thickness(12, 0, 12, 0);
        _eqC = Ui.Equalizer(pink, 12);
        _musicC = Ui.Row(0, _coverC, _timeM, _eqC);
        // volume compact: icon · bar · number
        _volFill.Height = 6; _volFill.CornerRadius = new CornerRadius(3); _volFill.Background = _fg; _volFill.HorizontalAlignment = HorizontalAlignment.Left;
        var volTrack = new Border { Width = 150, Height = 6, CornerRadius = new CornerRadius(3), Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.2)), Child = _volFill, Margin = new Thickness(10, 0, 10, 0) };
        _volNum.FontWeight = FontWeights.Bold; _volNum.Foreground = _fg; _volNum.Width = 26; _volNum.TextAlignment = TextAlignment.Right; _volNum.VerticalAlignment = VerticalAlignment.Center;
        _volC = Ui.Row(0, _volCIcon, volTrack, _volNum);
        // idle expanded: big time + date | battery / network
        _idleE = BuildIdleExpanded();
        // music expanded
        _coverE = Ui.RoundImage(52, 12, placeholder);
        _eqE = Ui.Equalizer(pink, 14);
        _musicE = BuildMusicExpanded();

        (_printC, _printE) = BuildPrintPanels();
        foreach (var p in new[] { _idleC, _musicC, _volC, _printC })
        {
            p.HorizontalAlignment = HorizontalAlignment.Center;
            p.VerticalAlignment = VerticalAlignment.Top;
            p.Visibility = Visibility.Hidden;
            _islandGrid.Children.Add(p);
        }
        foreach (var p in new[] { _idleE, _musicE, _printE })
        {
            p.HorizontalAlignment = HorizontalAlignment.Left;
            p.VerticalAlignment = VerticalAlignment.Top;
            p.Visibility = Visibility.Hidden;
            _islandGrid.Children.Add(p);
        }

        // ── Menu (right-click anywhere on the bar) ──
        MouseRightButtonUp += (_, e) => { e.Handled = true; ShowMenu(); };

        // ── Timers and events ──
        _clock.Tick += (_, _) => UpdateClock();
        _fast.Tick += (_, _) =>
        {
            PollVolume();
            if (_expanded && _mode == Mode.Music) UpdateProgress();
            // The gap between songs is over and nothing started: now drop back to the clock.
            if (_mode == Mode.Music && !_hub.Media.IsPlaying && (DateTime.Now - _musicSeenAt).TotalSeconds >= MusicGraceSec) UpdateIsland();
        };
        _slow.Tick += (_, _) => { UpdateStatus(); UpdateDesktops(); if (!AudioOutputs.Watching) ReadOutput(); };
        _hub.Changed += OnHubChanged;
        AudioOutputs.Watch();
        AudioOutputs.DefaultChanged += OnOutputChanged;
        ReadOutput();
        BuildExtras();
        _hub.Media.Changed += UpdateIsland;

        SourceInitialized += OnSourceInitialized;
        DpiChanged += (_, _) => Dispatcher.BeginInvoke(new Action(Reposition));
        Loaded += (_, _) =>
        {
            UpdateClock(); UpdateStatus(); UpdateDesktops(); OnHubChanged(); UpdateIsland();
            _clock.Start(); _fast.Start(); _slow.Start();
            _attach.Snap(); _islW.Snap(); _islH.Snap();
            _loop.Kick();
            // Show() makes the window visible after this runs, so a bar hidden by the shortcut is hidden again once it has drawn.
            if (UserHidden) Dispatcher.BeginInvoke(DispatcherPriority.Background, new Action(ApplyVisibility));
        };
        ContentRendered += (_, _) => { if (HiddenNow) ApplyVisibility(); };
    }

    private void SetupSegment(Border seg, StackPanel content, HorizontalAlignment align)
    {
        // The content is not inside the pill: it's placed on its own, at whole pixels measured from the screen edge,
        // so it stays perfectly still while the pill's width animates.
        content.HorizontalAlignment = align;
        seg.BorderThickness = new Thickness(1);
        _root.Children.Add(seg);
        _root.Children.Add(content);
    }

    private FrameworkElement BuildIdleExpanded()
    {
        _bigTime.FontSize = 32; _bigTime.FontWeight = FontWeights.Bold; _bigTime.FontFamily = Ui.FontDisplay; _bigTime.Foreground = _fg;
        _longDate.Foreground = _sub; _longDate.Margin = new Thickness(0, 4, 0, 0);
        var leftCol = new StackPanel { Children = { _bigTime, _longDate } };
        _idleInfo1.FontWeight = FontWeights.SemiBold; _idleInfo1.Foreground = _fg; _idleInfo1.TextAlignment = TextAlignment.Right;
        _idleInfo2.Foreground = _sub; _idleInfo2.TextAlignment = TextAlignment.Right; _idleInfo2.Margin = new Thickness(0, 6, 0, 0);
        var rightCol = new StackPanel { Children = { _idleInfo1, _idleInfo2 }, HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
        var g = new Grid { Width = 340 - 2, Height = 96 - 2 };
        var inner = new Grid { Margin = new Thickness(18, 14, 18, 14) };
        inner.Children.Add(leftCol);
        inner.Children.Add(rightCol);
        g.Children.Add(inner);
        return g;
    }

    /// <summary>The open music card's height. Its content sits centred in it.</summary>
    private const double MusicH = 140;
    private Grid? _times;

    private FrameworkElement BuildMusicExpanded()
    {
        _songTitle.FontWeight = FontWeights.Bold; _songTitle.FontSize = 14; _songTitle.Foreground = _fg; _songTitle.TextTrimming = TextTrimming.CharacterEllipsis;
        _songArtist.Foreground = _sub; _songArtist.TextTrimming = TextTrimming.CharacterEllipsis; _songArtist.Margin = new Thickness(0, 2, 0, 0);
        var names = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12, 0, 12, 0), Children = { _songTitle, _songArtist } };
        var top = new DockPanel { LastChildFill = true };
        DockPanel.SetDock(_coverE, System.Windows.Controls.Dock.Left); top.Children.Add(_coverE);
        DockPanel.SetDock(_eqE, System.Windows.Controls.Dock.Right); top.Children.Add(_eqE);
        top.Children.Add(names);

        _progressTrack.Height = 4; _progressTrack.CornerRadius = new CornerRadius(2); _progressTrack.Background = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.2));
        _progressTrack.VerticalAlignment = VerticalAlignment.Center;
        _progress.Height = 4; _progress.CornerRadius = new CornerRadius(2); _progress.Background = _fg; _progress.HorizontalAlignment = HorizontalAlignment.Left; _progress.Width = 0;
        _progressTrack.Child = _progress;
        // Click or drag along the bar to jump in the song; a taller strip than the bar, so it's easy to hit.
        var seek = new Border { Height = 16, Background = Brushes.Transparent, Margin = new Thickness(0, 6, 0, 0), Child = _progressTrack };
        _seekArea = seek;
        double SeekFrac(MouseEventArgs e) => Math.Clamp(e.GetPosition(_progressTrack).X / Math.Max(1, _progressTrack.ActualWidth), 0, 1);
        seek.MouseLeftButtonDown += (_, e) =>
        {
            e.Handled = true;
            if (!_hub.Media.CanSeek || _hub.Media.Duration <= TimeSpan.Zero) return;
            _seeking = SeekFrac(e);
            seek.CaptureMouse();
            UpdateProgress();
        };
        seek.MouseMove += (_, e) => { if (_seeking != null) { _seeking = SeekFrac(e); UpdateProgress(); } };
        seek.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            if (_seeking is not double f) return;
            _seeking = null;
            seek.ReleaseMouseCapture();
            _hub.Media.Seek(TimeSpan.FromSeconds(_hub.Media.Duration.TotalSeconds * f));
        };
        seek.LostMouseCapture += (_, _) => { if (_seeking != null) { _seeking = null; UpdateProgress(); } };
        foreach (var tb in new[] { _elapsed, _remaining })
        {
            tb.FontSize = 10.5; tb.Foreground = _sub;
            System.Windows.Documents.Typography.SetNumeralAlignment(tb, FontNumeralAlignment.Tabular);
        }
        _remaining.HorizontalAlignment = HorizontalAlignment.Right;
        var times = new Grid { Margin = new Thickness(0, 1, 0, 2), Children = { _elapsed, _remaining } };

        var prev = Ui.Button(Icons.Fill(Icons.Prev, 16, _fg), _t, () => _hub.Media.Previous(), "Previous", 30);
        var play = Ui.Button(_playPauseIcon, _t, () => _hub.Media.PlayPause(), "Play/Pause", 30);
        var next = Ui.Button(Icons.Fill(Icons.Next, 16, _fg), _t, () => _hub.Media.Next(), "Next", 30);
        var buttons = Ui.Row(20, prev, play, next);
        buttons.HorizontalAlignment = HorizontalAlignment.Center;

        // The song's cover and names: click them to go to the app that's playing it.
        top.Background = Brushes.Transparent;
        top.Cursor = Cursors.Hand;
        top.ToolTip = "Go to the app that’s playing";
        top.MouseLeftButtonUp += (_, e) => { e.Handled = true; GoToMediaApp(); };
        _times = times;
        // Centred, so the room above the cover and below the buttons is the same. The buttons' boxes are taller
        // than their glyphs; the small pull-up keeps the glyphs, not the boxes, the same distance from the edge.
        buttons.Margin = new Thickness(0, 0, 0, -6);
        var col = new StackPanel { Margin = new Thickness(14, 0, 14, 0), VerticalAlignment = VerticalAlignment.Center, Children = { top, seek, times, buttons } };
        return new Grid { Width = 380 - 2, Height = MusicH - 2, Children = { col } };
    }

    // ───────────────────────── window setup ─────────────────────────

    private void OnSourceInitialized(object? sender, EventArgs e)
    {
        _hwnd = new WindowInteropHelper(this).Handle;
        MakeToolWindow(_hwnd, noActivate: true);
        int pref = 1; // no Windows 11 rounded corners on the bar window itself
        DwmSetWindowAttribute(_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref pref, sizeof(int));
        HwndSource.FromHwnd(_hwnd)?.AddHook(WndProc);
        ApplyBrightness();

        if (_s.Blur)
        {
            _backdrop = new Backdrop();
            _backdrop.Show();
        }
        if (UserHidden) { _peekTimer.Start(); }
        else CreateAppBar();
        Reposition();
        ApplyVisibility();
        ApplyShortcuts();
    }

    // ───────────────────────── background apps ─────────────────────────

    private void ToggleTrayCard()
    {
        var tray = _hub.Tray;
        if (tray == null || _hwnd == IntPtr.Zero) return;
        if (TrayCard.Open_ != null) { TrayCard.Open_.Close(); return; }
        if ((DateTime.Now - TrayCard.ClosedAt).TotalMilliseconds < 300) return; // this click is what just closed it
        var mon = Mon().rcMonitor;
        double bottom = _attach.Target > 0.5 ? BarH : FloatTop + FloatH;
        int right = (int)Math.Round(_right.PointToScreen(new Point(_right.ActualWidth, 0)).X);
        if (_attach.Target > 0.5) right -= (int)Math.Round(8 * _scale);
        var card = TrayCard.Show(tray, _t, _s.Blur, right, mon.Top + (int)Math.Round((bottom + 6) * _scale), _scale);
        _menuOpen = true;
        Turn(180);
        card.Closed += () => { _menuOpen = false; Turn(0); };
    }

    /// <summary>Where the bar ends on screen, in physical pixels.</summary>
    private int BarBottomPx() => Mon().rcMonitor.Top + (int)Math.Round((_attach.Target > 0.5 ? BarH : FloatTop + FloatH) * _scale);

    private void Turn(double to) => _trayTurn.BeginAnimation(RotateTransform.AngleProperty,
        new System.Windows.Media.Animation.DoubleAnimation(to, TimeSpan.FromMilliseconds(200)) { EasingFunction = new System.Windows.Media.Animation.CubicEase { EasingMode = System.Windows.Media.Animation.EasingMode.EaseOut } });

    /// <summary>Show the icons you keep in the bar, in your order.</summary>
    private void FillTray()
    {
        var tray = _hub.Tray;
        if (tray == null || _trayDrag != null) return;
        var icons = tray.Pinned();
        _trayRow.Children.Clear();
        foreach (var icon in icons)
        {
            if (!_trayBtns.TryGetValue(icon, out var b)) _trayBtns[icon] = b = TrayButton(icon);
            ((Image)b.Child).Source = icon.Icon;
            string name = TrayHost.Name(icon);
            b.ToolTip = string.IsNullOrWhiteSpace(icon.Title) ? name : icon.Title;
            Ui.AutomationName(b, name);
            _trayRow.Children.Add(b);
        }
        foreach (var gone in _trayBtns.Keys.Except(icons).ToList()) _trayBtns.Remove(gone);
        if (_traySep != null) _traySep.Visibility = icons.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        _loop.Kick();
    }

    private static RECT PxOf(FrameworkElement e)
    {
        try
        {
            var a = e.PointToScreen(new Point(0, 0));
            var b = e.PointToScreen(new Point(e.ActualWidth, e.ActualHeight));
            return new RECT((int)a.X, (int)a.Y, (int)b.X, (int)b.Y);
        }
        catch { return default; }
    }

    /// <summary>
    /// One tray icon in the bar. Click and right-click go to the app, as from the Windows tray.
    /// Drag sideways to reorder; drag it down off the bar to put it back in the card.
    /// </summary>
    private Border TrayButton(ManagedShell.WindowsTray.NotifyIcon icon)
    {
        var tray = _hub.Tray!;
        var img = new Image { Width = 16, Height = 16, Stretch = Stretch.Uniform };
        RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
        var hover = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.13));
        var b = new Border
        {
            Child = img, Height = 24, MinWidth = 24, Padding = new Thickness(4, 0, 4, 0), CornerRadius = new CornerRadius(12),
            Background = Brushes.Transparent, VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Arrow,
        };
        b.MouseEnter += (_, _) => { b.Background = hover; tray.Hover(icon, true, PxOf(b)); };
        b.MouseLeave += (_, _) => { if (_trayDrag != icon) b.Background = Brushes.Transparent; tray.Hover(icon, false, PxOf(b)); };
        b.MouseLeftButtonDown += (_, e) =>
        {
            e.Handled = true;
            _trayPress = icon;
            _trayPressPt = e.GetPosition(_trayRow);
            _trayGrab = e.GetPosition(b);
            b.CaptureMouse();
        };
        b.MouseMove += (_, e) =>
        {
            if (_trayPress != icon || e.LeftButton != MouseButtonState.Pressed) { tray.Move(icon); return; }
            var m = e.GetPosition(_trayRow);
            if (_trayDrag == null && (Math.Abs(m.X - _trayPressPt.X) > 5 || Math.Abs(m.Y - _trayPressPt.Y) > 5))
            {
                _trayDrag = icon;
                Panel.SetZIndex(b, 10);
                Slide.Lift(b.Child, true, 1.18);
            }
            if (_trayDrag != icon) return;
            _trayDropOut = m.Y > _trayRow.ActualHeight + 26;
            b.Opacity = _trayDropOut ? 0.35 : 0.95;
            int index = 0;
            foreach (FrameworkElement c in _trayRow.Children)
            {
                if (c == b) continue;
                if (Slide.Slot(c, _trayRow).X + c.ActualWidth / 2 < m.X) index++;
            }
            int cur = _trayRow.Children.IndexOf(b);
            if (cur != index)
                Slide.Reorder(_trayRow.Children.Cast<UIElement>().ToList(), _trayRow, b, () =>
                {
                    _trayRow.Children.Remove(b);
                    _trayRow.Children.Insert(index, b);
                });
            // The held icon follows the mouse along the bar (and dips a little when you pull it down to unpin).
            var slot = Slide.Slot(b, _trayRow);
            Slide.Hold(b, m.X - _trayGrab.X - slot.X, Math.Clamp(m.Y - _trayGrab.Y - slot.Y, -3, 8));
        };
        b.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            bool dragged = _trayDrag == icon, pressed = _trayPress == icon;
            _trayPress = null;
            if (b.IsMouseCaptured) b.ReleaseMouseCapture();
            if (dragged) EndTrayDrag(b, icon);
            else if (pressed) tray.Click(icon, MouseButton.Left, PxOf(b), BarBottomPx(), _t, _scale);
        };
        b.LostMouseCapture += (_, _) => { if (_trayDrag == icon) EndTrayDrag(b, icon); _trayPress = null; };
        b.MouseRightButtonDown += (_, e) => e.Handled = true;
        b.MouseRightButtonUp += (_, e) => { e.Handled = true; tray.Click(icon, MouseButton.Right, PxOf(b), BarBottomPx(), _t, _scale); };
        return b;
    }

    private void EndTrayDrag(Border b, ManagedShell.WindowsTray.NotifyIcon icon)
    {
        _trayDrag = null;
        b.Opacity = 1;
        b.Background = Brushes.Transparent;
        Panel.SetZIndex(b, 0);
        Slide.Lift(b.Child, false, 1);
        Slide.Settle(b);
        var tray = _hub.Tray;
        if (tray == null) return;
        if (_trayDropOut) tray.Place(icon, false);
        else tray.Place(icon, true, _trayRow.Children.IndexOf(b));
        _trayDropOut = false;
    }

    /// <summary>Where a card that comes up on its own hangs from: under the left pill (screen pixels).</summary>
    internal (int x, int y, double scale) CardAnchor()
    {
        var mon = Mon().rcMonitor;
        double bottom = _attach.Target > 0.5 ? BarH : FloatTop + FloatH;
        return (mon.Left + (int)Math.Round(40 * _scale), mon.Top + (int)Math.Round((bottom + 6) * _scale), _scale);
    }

    private void ShowMenu()
    {
        if (_hwnd == IntPtr.Zero) return;
        GetCursorPos(out POINT p);
        var mon = Mon().rcMonitor;
        double bottom = _attach.Target > 0.5 ? BarH : FloatTop + FloatH;
        var menu = App.BuildMenu();
        _menuOpen = true;
        menu.Closed += (_, _) => _menuOpen = false;
        menu.Open(p.X, mon.Top + (int)Math.Round((bottom + 6) * _scale), above: false, _scale);
    }

    private void CreateAppBar()
    {
        _appBar = new AppBar(_hwnd, Mon);
        _appBar.FullscreenChanged += full =>
        {
            // Clicking the desktop can also report "full screen"; ignore that.
            if (full && WindowTracker.IsDesktopForeground()) return;
            SetFullscreenHidden(full);
        };
        _appBar.PositionChanged += Reposition;
    }

    private void SetFullscreenHidden(bool hide)
    {
        if (hide == _hiddenForFullscreen) return;
        _hiddenForFullscreen = hide;
        ApplyVisibility();
    }

    // ───────────────────────── brightness in the island ─────────────────────────

    private static Guid BrightnessGuid = new("8ffee2c6-2d01-46be-adb9-398addc5b4ff"); // GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS
    [DllImport("user32.dll")] private static extern IntPtr RegisterPowerSettingNotification(IntPtr recipient, ref Guid setting, int flags);
    [DllImport("user32.dll")] private static extern bool UnregisterPowerSettingNotification(IntPtr handle);
    private const int WM_POWERBROADCAST = 0x218, PBT_POWERSETTINGCHANGE = 0x8013;
    private TrayHost? _trayWatched;
    private IntPtr _brightNote;
    private bool _brightOn, _brightFirst, _levelBright;

    /// <summary>Start or stop showing brightness changes, to match the setting. Windows tells the bar when the
    /// display's brightness changes (a laptop's keys, Windows' own slider); BarDock's own changes come as an event.</summary>
    internal void ApplyBrightness() => WatchBrightness(_s.BrightnessIsland);
    internal void ApplySoundOutput() => UpdateVolumeIcon();

    private void WatchBrightness(bool on)
    {
        on &= _hwnd != IntPtr.Zero;
        if (on == _brightOn) return;
        _brightOn = on;
        if (on)
        {
            _brightFirst = true; // Windows sends the current value straight away: that isn't a change
            _brightNote = RegisterPowerSettingNotification(_hwnd, ref BrightnessGuid, 0);
            DisplayBrightness.Changed += ShowBrightness;
        }
        else
        {
            if (_brightNote != IntPtr.Zero) UnregisterPowerSettingNotification(_brightNote);
            _brightNote = IntPtr.Zero;
            DisplayBrightness.Changed -= ShowBrightness;
        }
    }

    private void ShowBrightness(int v)
    {
        if (!_brightOn) return;
        _levelBright = true;
        _volCIcon.Content = Icons.Line(WeatherService.SunIcon, 16, _fg, 1.7);
        _volFill.Width = 150 * v / 100.0;
        _volNum.Text = v.ToString();
        _volumeShownAt = DateTime.Now;
        UpdateIsland();
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == WM_POWERBROADCAST && wParam.ToInt32() == PBT_POWERSETTINGCHANGE && _brightOn && lParam != IntPtr.Zero)
        {
            var g = Marshal.PtrToStructure<Guid>(lParam);
            if (g == BrightnessGuid && Marshal.ReadInt32(lParam, 16) >= 4)
            {
                int v = Marshal.ReadInt32(lParam, 20);
                DisplayBrightness.Last = v;
                if (_brightFirst) _brightFirst = false;
                else Dispatcher.BeginInvoke(new Action(() => ShowBrightness(Math.Clamp(v, 0, 100))));
            }
        }
        if (msg == WM_MOUSEACTIVATE) { handled = true; return new IntPtr(MA_NOACTIVATE); }
        if (msg == Hotkeys.WM_HOTKEY) { handled = true; int id = wParam.ToInt32(); Dispatcher.BeginInvoke(new Action(() => OnHotkey(id))); return IntPtr.Zero; }
        if (msg == _taskbarCreatedMsg)
        {
            // Explorer restarted: register again so the space stays reserved, and hide the new taskbar.
            Dispatcher.BeginInvoke(new Action(() => { App.Current_.OnExplorerRestarted(); Reposition(); }));
        }
        return IntPtr.Zero;
    }

    public void ResetAppBar()
    {
        _appBar?.Dispose();
        _appBar = null;
        if (!UserHidden) CreateAppBar();
        SetFullscreenHidden(false);
    }

    /// <summary>Put the bar across the top of the primary monitor and reserve its strip of the screen.</summary>
    public void Reposition()
    {
        if (_hwnd == IntPtr.Zero) return;
        var mon = Mon().rcMonitor;
        SetWindowPos(_hwnd, HWND_TOPMOST, mon.Left, mon.Top, mon.Width, 40, SWP_NOACTIVATE);
        _scale = GetDpiForWindow(_hwnd) / 96.0;
        if (_scale <= 0) _scale = 1;
        _w = mon.Width / _scale;
        SetWindowPos(_hwnd, HWND_TOPMOST, mon.Left, mon.Top, mon.Width, (int)Math.Ceiling((_tall ? TallH : BarH + 4) * _scale), SWP_NOACTIVATE | (_hiddenForFullscreen || HiddenNow ? 0 : SWP_SHOWWINDOW));
        _root.Width = _w;
        _appBar?.Reserve((int)Math.Round(BarH * _scale));
        _loop.Kick();
    }

    private void SetTall(bool tall)
    {
        if (tall == _tall || _hwnd == IntPtr.Zero) return;
        _tall = tall;
        var mon = Mon().rcMonitor;
        SetWindowPos(_hwnd, HWND_TOPMOST, mon.Left, mon.Top, mon.Width, (int)Math.Ceiling((tall ? TallH : BarH + 4) * _scale), SWP_NOACTIVATE);
    }

    // ───────────────────────── state updates ─────────────────────────

    private void OnHubChanged()
    {
        if (_hwnd == IntPtr.Zero) return;
        // Attach (one full bar) when any window reaches the top of the work area.
        var mon = Mon();
        bool attached = WindowTracker.AnyTouchesTop(_hub.Windows, mon, (int)Math.Round(14 * _scale));
        double target = attached ? 1 : 0;
        if (Math.Abs(_attach.Target - target) > 0.001) { _attach.Target = target; _loop.Kick(); }
        UpdateDodge();

        // Current app
        var fg = _hub.Foreground;
        string name, title = "";
        ImageSource? icon;
        if (fg == null)
        {
            name = "Desktop";
            icon = IconCache.Get(System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe"), 32);
        }
        else
        {
            name = WindowTracker.DisplayName(fg);
            title = fg.Title;
            icon = fg.ExePath.Length > 0 ? IconCache.Get(fg.ExePath, 32) : null;
        }
        if (_appName.Text != name) { _appName.Text = name; _loop.Kick(); }
        if (_appTitle.Text != title) { _appTitle.Text = title; _loop.Kick(); }
        _chevron.Visibility = _appTitle.Visibility = title.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        if (!ReferenceEquals(_appIcon.Source, icon)) _appIcon.Source = icon;
        _appIcon.Visibility = icon != null ? Visibility.Visible : Visibility.Collapsed;
        UpdateLeftExtras();
        WatchPrinter();

        // Stay on top of other always-on-top windows now and then.
        if (!_hiddenForFullscreen && !HiddenNow && !_menuOpen && !ForeignPopupOpen()) SetWindowPos(_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }

    /// <summary>
    /// A menu or popup of another app is open (a tray icon's menu, say). Don't cover it: those often open upward
    /// from where the Windows taskbar would be, which up here is under the bar.
    /// </summary>
    private static bool ForeignPopupOpen()
    {
        IntPtr menu = FindWindow("#32768", null);
        if (menu != IntPtr.Zero && IsWindowVisible(menu)) return true;
        IntPtr fg = GetForegroundWindow();
        if (fg == IntPtr.Zero) return false;
        GetWindowThreadProcessId(fg, out uint pid);
        if (pid == (uint)Environment.ProcessId) return false;
        return (GetWindowLongPtr(fg, GWL_EXSTYLE).ToInt64() & WS_EX_TOPMOST) != 0;
    }

    private string TimeFormat => _s.Use24Hour ? "HH:mm" : "h:mm";

    private void UpdateClock()
    {
        var now = DateTime.Now;
        var c = CultureInfo.CurrentCulture;
        string time = now.ToString(TimeFormat, c);
        if (_timeC.Text != time)
        {
            _timeC.Text = _timeM.Text = time;
            _bigTime.Text = time;
            _dateC.Text = now.ToString("ddd d MMM", c);
            _longDate.Text = now.ToString("dddd d MMMM", c);
            UpdateIsland();
        }
    }

    private void UpdateStatus()
    {
        // Network
        var net = SystemStatus.Network();
        _netIcon.Content = net switch
        {
            SystemStatus.Net.Wifi => new Grid { Children = { Icons.Line(Icons.Wifi, 16, _fg, 1.8), Icons.Fill(Icons.WifiDot, 16, _fg) } },
            SystemStatus.Net.Wired => Icons.Line(Icons.Ethernet, 16, _fg, 1.6),
            _ => Icons.Line(Icons.Offline, 16, _sub, 1.8),
        };
        // Battery
        var bat = SystemStatus.Battery();
        _batBtn.Visibility = bat.HasValue ? Visibility.Visible : Visibility.Collapsed;
        if (bat.HasValue)
        {
            _batIcon.Content = Icons.Battery(bat.Value.percent, bat.Value.charging, _fg, _accent);
            _batText.Text = bat.Value.percent + "%";
            _batBtn.ToolTip = $"Battery {bat.Value.percent}%" + (bat.Value.charging ? ", charging" : "");
        }
        _idleInfo1.Text = bat.HasValue ? $"Battery {bat.Value.percent}%" + (bat.Value.charging ? " ⚡" : "") : net switch
        {
            SystemStatus.Net.Wifi => "Wi-Fi connected",
            SystemStatus.Net.Wired => "Ethernet connected",
            _ => "Offline",
        };
        _idleInfo2.Text = CultureInfo.CurrentCulture.Calendar.GetWeekOfYear(DateTime.Now, CalendarWeekRule.FirstFourDayWeek, DayOfWeek.Monday) is int wk ? $"Week {wk}" : "";
        UpdateVolumeIcon();
        _loop.Kick();
    }

    private void UpdateDesktops()
    {
        var (list, current) = VirtualDesktops.Read();
        string key = string.Join("|", list.Select(d => d.Name));
        if (key != _deskKey)
        {
            _deskKey = key;
            _desks.Children.Clear();
            for (int i = 0; i < list.Count; i++)
            {
                int idx = i;
                var dot = new Border { Height = 7, Width = 7, CornerRadius = new CornerRadius(3.5), Background = _dim };
                var btn = Ui.Button(dot, _t, () => { VirtualDesktops.SwitchTo(_deskCurrent, idx); _deskCurrent = idx; Dispatcher.BeginInvoke(new Action(UpdateDesktops), DispatcherPriority.Background); }, list[i].Name, 22);
                btn.Padding = new Thickness(4, 0, 4, 0);
                _desks.Children.Add(btn);
            }
            _deskCurrent = -1;
        }
        if (current != _deskCurrent || _desks.Children.Count > 0)
        {
            _deskCurrent = current;
            for (int i = 0; i < _desks.Children.Count; i++)
            {
                var dot = (Border)((Border)_desks.Children[i]).Child;
                bool on = i == current;
                dot.Background = on ? _accent : _dim;
                if (Math.Abs(dot.Width - (on ? 18 : 7)) > 0.1) Ui.Animate(dot, WidthProperty, on ? 18 : 7, 220);
                System.Windows.Automation.AutomationProperties.SetName(_desks.Children[i], $"Desktop {i + 1}, {list[i].Name}" + (on ? ", current" : ""));
            }
            _loop.Kick();
        }
    }

    private void PollVolume()
    {
        int v = _hub.Audio.Level;
        bool m = _hub.Audio.Muted;
        if (_lastVol == -2) { _lastVol = v; _lastMute = m; UpdateVolumeIcon(); return; }
        if (v != _lastVol || m != _lastMute)
        {
            _lastVol = v; _lastMute = m;
            _volumeShownAt = DateTime.Now;
            UpdateVolumeIcon();
            UpdateIsland();
        }
        else if (_mode == Mode.Volume && (DateTime.Now - _volumeShownAt).TotalSeconds > 1.8)
        {
            UpdateIsland();
        }
    }

    private void NudgeVolume(int delta)
    {
        int v = _hub.Audio.Level;
        if (v < 0) return;
        _hub.Audio.Level = v + delta;
        PollVolume();
    }

    // Windows' thread: come over to this one.
    private void OnOutputChanged() => Dispatcher.BeginInvoke(new Action(() => ReadOutput()));

    /// <summary>
    /// Which output Windows plays to, for the sound icon. When it moves (headphones plugged in, earbuds
    /// connected), the clock shows the new device and its level for a moment, without its name.
    /// </summary>
    private void ReadOutput()
    {
        var d = AudioOutputs.Default();
        if (_outKnown && d?.Id == _outId) return;
        bool moved = _outKnown && d != null;
        _outId = d?.Id; _outKind = d?.Kind ?? AudioOutputs.Kind.Speakers; _outKnown = true;
        _hub.Audio.Forget();
        if (moved) Log.Write($"sound output: now {d!.Kind}");
        if (moved && _lastVol != -2) { _lastVol = _hub.Audio.Level; _lastMute = _hub.Audio.Muted; }
        UpdateVolumeIcon();
        if (moved && _s.SoundOutputIsland)
        {
            _volumeShownAt = DateTime.Now;
            UpdateIsland();
        }
    }

    private void UpdateVolumeIcon()
    {
        int v = _lastVol < 0 ? 0 : _lastVol;
        string icon = AudioOutputs.Icon(_s.SoundOutputIcon ? _outKind : AudioOutputs.Kind.Speakers, v, _lastMute);
        _volIcon.Content = Icons.Line(icon, 16, _fg, 1.7);
        _volCIcon.Content = Icons.Line(icon, 16, _fg, 1.7);
        _levelBright = false;
        _volFill.Width = 150 * (_lastMute ? 0 : v) / 100.0;
        _volNum.Text = _lastMute ? "–" : v.ToString();
        _volBtn.ToolTip = (_lastMute ? "Muted" : $"Volume {v}%") + " · scroll to change";
    }

    private void UpdateProgress()
    {
        var m = _hub.Media;
        double frac = _seeking ?? (m.Duration.TotalSeconds > 0 ? Math.Clamp(m.LivePosition.TotalSeconds / m.Duration.TotalSeconds, 0, 1) : 0);
        _progress.Width = (380 - 2 - 28) * frac;
        bool known = m.Duration > TimeSpan.Zero;
        var at = TimeSpan.FromSeconds(m.Duration.TotalSeconds * frac);
        _elapsed.Text = known ? Clock(at) : "";
        _remaining.Text = known ? "−" + Clock(m.Duration - at) : "";
        if (_times != null) _times.Visibility = known ? Visibility.Visible : Visibility.Collapsed;
        if (_seekArea != null)
        {
            bool can = m.CanSeek && known;
            _seekArea.Cursor = can ? Cursors.Hand : null;
            _seekArea.ToolTip = can ? null : "This app doesn’t let others move through the song";
        }
    }

    private static string Clock(TimeSpan t) => t.TotalHours >= 1 ? t.ToString(@"h\:mm\:ss") : $"{(int)t.TotalMinutes}:{t.Seconds:00}";

    /// <summary>Bring up the app that's playing: its window showing the song if there is one (a browser's tab), else any of its windows.</summary>
    private void GoToMediaApp()
    {
        var m = _hub.Media;
        string src = m.Source;
        if (src.Length == 0) return;
        // Media ids are the app's exe ("Spotify.exe"), a browser's own name, or a Store app's id.
        string want = src.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? src[..^4] : src;
        want = want.ToLowerInvariant() switch
        {
            "msedge" or "microsoftedge" => "msedge",
            "308046b0af4a39cb" or "firefox" => "firefox",
            "chrome" or "google chrome" => "chrome",
            _ => want,
        };
        bool IsSource(AppWindow w)
        {
            string exe = System.IO.Path.GetFileNameWithoutExtension(w.ExePath);
            if (exe.Length > 0 && (exe.Equals(want, StringComparison.OrdinalIgnoreCase)
                || want.Contains('.') == false && want.Length >= 4 && exe.Contains(want, StringComparison.OrdinalIgnoreCase))) return true;
            return src.Contains('!') && (WindowTracker.IsPackaged(w.ExePath) || w.AppKey.StartsWith("uwp:"))
                && string.Equals(WindowTracker.AppIdOf(w), src, StringComparison.OrdinalIgnoreCase);
        }
        var wins = _hub.Windows.Where(IsSource).ToList();
        var best = wins.FirstOrDefault(w => m.Title.Length > 0 && w.Title.Contains(m.Title, StringComparison.OrdinalIgnoreCase)) ?? wins.FirstOrDefault();
        Log.Write("media: go to " + src + ", " + wins.Count + " window(s)");
        if (best != null) { Native.Activate(best.Hwnd); _hub.Refresh(); }
        else if (src.Contains('!')) Launcher.Launch(@"shell:AppsFolder\" + src);
        else Log.Write("media: no window for " + src);
    }

    /// <summary>Decide what the centre shows and how big it is, then animate there.</summary>
    private void UpdateIsland()
    {
        var media = _hub.Media;
        bool volumeRecent = (DateTime.Now - _volumeShownAt).TotalSeconds < 1.8;
        bool playing = media.HasMedia && media.IsPlaying;
        if (playing) _musicSeenAt = DateTime.Now;
        bool lingering = !playing && _songTitle.Text.Length > 0 && (DateTime.Now - _musicSeenAt).TotalSeconds < MusicGraceSec;
        bool printing = PrintShowing(out var print);
        if (printing) FillPrint(print);
        _mode = volumeRecent ? Mode.Volume : playing || lingering ? Mode.Music : printing ? Mode.Printing : Mode.Idle;

        // Fill in the music parts
        if (media.HasMedia)
        {
            var ph = Theme.Brush(Color.FromRgb(0xBE, 0x18, 0x5D));
            Ui.SetImage(_coverC, media.Cover, ph);
            Ui.SetImage(_coverE, media.Cover, ph);
            _songTitle.Text = media.Title;
            _songArtist.Text = media.Artist;
            _playPauseIcon.Content = Icons.Fill(media.IsPlaying ? Icons.Pause : Icons.Play, 18, _fg);
            _eqE.Visibility = media.IsPlaying ? Visibility.Visible : Visibility.Hidden;
            UpdateProgress();
        }

        FrameworkElement panel;
        double w, h;
        bool big = _expanded && _mode != Mode.Volume && !CalendarOpen;
        if (big && _mode == Mode.Printing) { panel = _printE!; w = 340; h = 150; }
        else if (big && (media.HasMedia || lingering)) { panel = _musicE; w = 380; h = MusicH; }
        else if (big) { panel = _idleE; w = 340; h = 96; }
        else
        {
            panel = _mode switch { Mode.Music => _musicC, Mode.Volume => _volC, Mode.Printing => _printC!, _ => _idleC };
            panel.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
            // DesiredSize includes the margin the frame code centres the content with: take it out, or the island
            // grows a little every time this runs (each minute, with the clock).
            double contentW = Math.Max(0, panel.DesiredSize.Width - panel.Margin.Left - panel.Margin.Right);
            w = Math.Max(_mode == Mode.Idle ? 150 : 170, contentW + 32);
            h = 0; // compact: follows the bar height
            _islRestW = w;
        }

        Ui.SetEqualizer(_eqC, panel == _musicC);
        Ui.SetEqualizer(_eqE, panel == _musicE && media.IsPlaying);
        if (!ReferenceEquals(panel, _shown))
        {
            if (_shown != null) _shown.Visibility = Visibility.Hidden;
            _shown = panel;
            Ui.FadeIn(panel, big ? 220 : 160);
        }
        _islW.Target = w;
        _islHTargetExpanded = h;
        if (big) SetTall(true);
        _loop.Kick();
    }

    private double _islHTargetExpanded;
    /// <summary>The island's width when it isn't opened up: what the left side keeps clear of.</summary>
    private double _islRestW = 160;

    // ───────────────────────── per-frame layout ─────────────────────────

    private static double Lerp(double a, double b, double t) => a + (b - a) * t;

    private bool Frame(double dt)
    {
        bool moving = _attach.Step(dt);
        double a = _attach.Value;

        double compactH = Lerp(FloatH, BarH, a);
        _islH.Target = _islHTargetExpanded > 0 ? _islHTargetExpanded : compactH;
        moving |= _islW.Step(dt);
        moving |= _islH.Step(dt);
        if (_islHTargetExpanded <= 0 && !moving && _tall) SetTall(false);

        // Everything is placed on whole screen pixels. Positions are worked out in pixels first and only then turned
        // back into WPF units, so nothing that should stand still ever jumps by a pixel while something else animates.
        double s = _scale;
        int Px(double v) => (int)Math.Round(v * s);
        double D(int px) => px / s;

        double W = _w;
        int wPx = Px(W);
        double top = Lerp(FloatTop, 0, a);
        double segH = Lerp(FloatH, BarH, a);
        double r = Lerp(FloatH / 2, 0, a);
        // The island's width keeps the same odd/even as the bar's, so it's always exactly centred.
        int odd = wPx & 1;
        int iwPx = Math.Max(odd, (int)Math.Round((_islW.Value * s - odd) / 2) * 2 + odd);
        int ixPx = (wPx - iwPx) / 2;
        int ihPx = Px(_islH.Value), topPx = Px(top), segHPx = Px(segH), barPx = Px(BarH);
        double ix = D(ixPx), iw = D(iwPx), ih = D(ihPx);

        // Base bar
        double barY = D(barPx);
        _base.Width = W; _base.Height = barY; _base.Opacity = a;

        // Side pills: shrink-wrapped while floating, stretched to the island when attached.
        // The left side gives way before it reaches the island (at its resting width: a card opened over it is fine).
        FitLeft(Math.Max(0, (W - _islRestW) / 2 - Lerp(Side, 0, a) - 10));
        _leftContent.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        _rightContent.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        double lwFloat = _leftContent.DesiredSize.Width + 2, rwFloat = _rightContent.DesiredSize.Width + 2;
        int lLeftPx = Px(Lerp(Side, 0, a));
        int rRightPx = wPx - Px(Lerp(Side, 0, a));
        int lwPx = Px(Lerp(lwFloat, Math.Max(lwFloat, ix), a));
        int rwPx = Px(Lerp(rwFloat, Math.Max(rwFloat, W - (ix + iw)), a));
        var segBg = Theme.Brush(Theme.WithAlpha(_t.PillBg, 1 - a));
        var segLine = Theme.Brush(Theme.WithAlpha(_t.Edge, 1 - a));
        foreach (var (seg, xPx, wSegPx) in new[] { (_left, lLeftPx, lwPx), (_right, rRightPx - rwPx, rwPx) })
        {
            Canvas.SetLeft(seg, D(xPx)); Canvas.SetTop(seg, D(topPx));
            seg.Width = D(wSegPx); seg.Height = D(segHPx);
            seg.CornerRadius = new CornerRadius(r);
            seg.Background = segBg; seg.BorderBrush = segLine;
        }
        // The pills' contents: the left one from the left edge, the right one from the right edge.
        int border = Px(1);
        int lcH = Px(_leftContent.DesiredSize.Height), rcH = Px(_rightContent.DesiredSize.Height);
        Canvas.SetLeft(_leftContent, D(lLeftPx + border));
        Canvas.SetTop(_leftContent, D(topPx + (segHPx - lcH) / 2));
        Canvas.SetLeft(_rightContent, D(rRightPx - border - Px(_rightContent.DesiredSize.Width)));
        Canvas.SetTop(_rightContent, D(topPx + (segHPx - rcH) / 2));

        // Island: same glass as the pills while floating; when attached its top part is see-through
        // (the base bar shows instead) and only the part hanging below the bar has its own colour.
        double e = Math.Clamp((ih - Lerp(FloatH, BarH, a)) / 30.0, 0, 1);
        double rFloat = Lerp(FloatH / 2, 22, e);
        // Full bar: the part hanging below the bar is rounded from the very first pixel, with corners as round as
        // its height allows, so it flows out smoothly instead of starting as a square block.
        double hang = Math.Max(0, ih - barY);
        double fillet = Math.Min(10, hang / 3);
        double rHang = Math.Max(0, Math.Min(22, hang - fillet));
        double rTop = (1 - a) * rFloat;
        double rBottom = (1 - a) * rFloat + a * rHang;
        Canvas.SetLeft(_island, ix); Canvas.SetTop(_island, D(topPx));
        _island.Width = iw; _island.Height = ih;
        _island.CornerRadius = new CornerRadius(rTop, rTop, rBottom, rBottom);
        Canvas.SetLeft(_islandEdge, ix); Canvas.SetTop(_islandEdge, D(topPx));
        _islandEdge.Width = iw; _islandEdge.Height = ih;
        _islandEdge.CornerRadius = _island.CornerRadius;
        _islandEdge.BorderBrush = Theme.Brush(Theme.WithAlpha(_t.Edge, 1 - a));
        _islandEdge.Visibility = a > 0.995 ? Visibility.Collapsed : Visibility.Visible;
        // Floating: the island has the pills' glass. Attached: that fades out and the bar's colour takes over,
        // from the bar above and from one shape for the part below it.
        _island.Background = Theme.Brush(Theme.WithAlpha(_t.PillBg, 1 - a));
        _islandLower.Opacity = a;
        if (a > 0.005 && hang > 0)
        {
            double rb = Math.Max(0, Math.Min(Math.Min(rBottom, hang), iw / 2));
            var lower = new StreamGeometry();
            using (var g = lower.Open())
            {
                g.BeginFigure(new Point(ix, barY), true, true);
                g.LineTo(new Point(ix + iw, barY), false, false);
                g.LineTo(new Point(ix + iw, ih - rb), false, false);
                if (rb > 0.1) g.ArcTo(new Point(ix + iw - rb, ih), new Size(rb, rb), 0, false, SweepDirection.Clockwise, true, false);
                g.LineTo(new Point(ix + rb, ih), true, false);
                if (rb > 0.1) g.ArcTo(new Point(ix, ih - rb), new Size(rb, rb), 0, false, SweepDirection.Clockwise, true, false);
            }
            lower.Freeze();
            _islandLower.Data = lower;
        }
        else _islandLower.Data = null;
        // The island's content is centred on the screen, not on the growing island, so it doesn't wobble.
        // Compact content sits in the bar's 30–32 px line; the open card's content at the top.
        if (_shown != null)
        {
            bool compact = _shown == _idleC || _shown == _musicC || _shown == _volC;
            double cw = _shown.Width;
            if (compact)
            {
                // DesiredSize includes the margin set last frame: take it out, or the clock nudges itself sideways.
                _shown.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
                cw = Math.Max(0, _shown.DesiredSize.Width - _shown.Margin.Left - _shown.Margin.Right);
            }
            int leftPx = (wPx - Px(cw)) / 2 - ixPx;
            int topIn = compact ? Math.Max(0, (Px(Lerp(FloatH, BarH, a)) - Px(20)) / 2) : border;
            _shown.HorizontalAlignment = HorizontalAlignment.Left;
            _shown.Margin = new Thickness(D(leftPx), D(topIn), 0, 0);
            if (compact) _shown.Height = 20;
        }

        double f = UpdateOutline(a, fillet, barY, ix, iw, ih, rBottom);
        UpdateBackdrop(a, lLeftPx, lwPx, rRightPx - rwPx, rwPx, ixPx, iwPx, ihPx, topPx, segHPx, barPx, Px(r), Px(rTop), Px(rBottom), f);
        return moving;
    }

    /// <summary>
    /// Full-bar mode: one line along the bottom of the bar. Where the island hangs down it curves out of the bar
    /// with small inward-rounded corners, runs down the island's sides and around its bottom, then back into the bar.
    /// </summary>
    private double UpdateOutline(double a, double f, double barY, double ix, double iw, double ih, double rBottom)
    {
        _outline.Opacity = a;
        _fillets.Opacity = a;
        if (a < 0.01) return 0;
        double lt = Math.Max(1, Math.Round(_scale)) / _scale;   // exactly one (or two) screen pixels thick
        _outline.StrokeThickness = lt;
        double y = barY - lt / 2;                    // the line sits on the bar's last pixel row
        double hang = Math.Max(0, ih - barY);        // how far the island reaches below the bar
        double rb = Math.Max(0, Math.Min(rBottom, hang - f));
        double l = ix + lt / 2, r = ix + iw - lt / 2, b = ih - lt / 2;

        var line = new StreamGeometry();
        using (var g = line.Open())
        {
            g.BeginFigure(new Point(0, y), false, false);
            if (hang < 0.5)
            {
                g.LineTo(new Point(_w, y), true, false);
            }
            else
            {
                g.LineTo(new Point(l - f, y), true, false);
                if (f > 0.1) g.ArcTo(new Point(l, y + f), new Size(f, f), 0, false, SweepDirection.Clockwise, true, true);
                g.LineTo(new Point(l, b - rb), true, false);
                if (rb > 0.1) g.ArcTo(new Point(l + rb, b), new Size(rb, rb), 0, false, SweepDirection.Counterclockwise, true, true);
                g.LineTo(new Point(r - rb, b), true, false);
                if (rb > 0.1) g.ArcTo(new Point(r, b - rb), new Size(rb, rb), 0, false, SweepDirection.Counterclockwise, true, true);
                g.LineTo(new Point(r, y + f), true, false);
                if (f > 0.1) g.ArcTo(new Point(r + f, y), new Size(f, f), 0, false, SweepDirection.Clockwise, true, true);
                g.LineTo(new Point(_w, y), true, false);
            }
        }
        line.Freeze();
        _outline.Data = line;

        // The corners between the bar's bottom edge and the island's sides, filled with the bar colour.
        var wedges = new StreamGeometry();
        if (f > 0.1)
        {
            using var g = wedges.Open();
            double L = ix, R = ix + iw;
            g.BeginFigure(new Point(L - f, barY), true, true);
            g.ArcTo(new Point(L, barY + f), new Size(f, f), 0, false, SweepDirection.Clockwise, true, false);
            g.LineTo(new Point(L, barY), true, false);
            g.BeginFigure(new Point(R + f, barY), true, true);
            g.ArcTo(new Point(R, barY + f), new Size(f, f), 0, false, SweepDirection.Counterclockwise, true, false);
            g.LineTo(new Point(R, barY), true, false);
        }
        wedges.Freeze();
        _fillets.Data = wedges;
        return f;
    }

    /// <summary>Blur behind the pills, or behind the whole bar plus the part of the island hanging below it. All in pixels.</summary>
    private void UpdateBackdrop(double a, int lx, int lw, int rx, int rw, int ix, int iw, int ih, int top, int segH, int barH, int r, int rTop, int rBottom, double fillet)
    {
        if (_backdrop == null || _hiddenForFullscreen || _hwnd == IntPtr.Zero) return;
        var shapes = new List<BlurShape>();
        if (_backdrop.Smooth)
        {
            // Overlaps are fine here: the pills stay, and the full bar fades in on top of them.
            shapes.Add(new BlurShape(lx, top, lw, segH, r, r));
            shapes.Add(new BlurShape(rx, top, rw, segH, r, r));
            shapes.Add(new BlurShape(ix, top, iw, ih, rTop, rBottom));
            if (a > 0.005)
            {
                shapes.Add(new BlurShape(0, 0, PxW(), barH, 0, 0, a));
                // The small inward curves where the island leaves the bar, one pixel row at a time.
                double f = fillet * _scale;
                for (int j = 0; j < (int)Math.Ceiling(f) && ih > barH + j; j++)
                {
                    double y = Math.Min(f, j + 1);
                    int wRow = (int)Math.Floor(f - Math.Sqrt(Math.Max(0, f * f - (f - y) * (f - y))));
                    if (wRow <= 0) continue;
                    shapes.Add(new BlurShape(ix - wRow, barH + j, wRow, 1, 0, 0, a, true));
                    shapes.Add(new BlurShape(ix + iw, barH + j, wRow, 1, 0, 0, a, true));
                }
            }
        }
        else if (a > 0.5)
        {
            // Square-cornered fallback: never let two blurs overlap, it shows as a darker band.
            shapes.Add(new BlurShape(0, 0, PxW(), barH, 0, 0));
            if (ih > barH + 1) shapes.Add(new BlurShape(ix, barH, iw, ih - barH, 0, rBottom));
        }
        else
        {
            shapes.Add(new BlurShape(lx, top, lw, segH, r, r));
            shapes.Add(new BlurShape(rx, top, rw, segH, r, r));
            shapes.Add(new BlurShape(ix, top, iw, ih, rTop, rBottom));
        }
        GetWindowRect(_hwnd, out RECT wr);
        _backdrop.Update(wr, _hwnd, shapes);
    }

    private int PxW() => (int)Math.Round(_w * _scale);

    private static void OpenUri(string uri)
    {
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(uri) { UseShellExecute = true }); }
        catch (Exception ex) { Log.Write("open " + uri + ": " + ex.Message); }
    }

    protected override void OnClosed(EventArgs e)
    {
        WatchBrightness(false);
        // Let go of everything shared, so a bar that's closed (a screen unplugged, the look changed) stops for good.
        _hub.Changed -= OnHubChanged;
        AudioOutputs.DefaultChanged -= OnOutputChanged;
        _hub.Media.Changed -= UpdateIsland;
        if (_trayWatched != null) _trayWatched.Changed -= FillTray;
        _clock.Stop(); _fast.Stop(); _slow.Stop(); _hoverTimer.Stop();
        _hub.ExtrasChanged -= BuildExtras;
        if (_watchedPrinter != null) _watchedPrinter.Changed -= OnPrinterChanged;
        _explorerTimer.Stop(); _peekTimer.Stop();
        if (_hwnd != IntPtr.Zero) { Hotkeys.Unregister(_hwnd, HotkeyHideBar); Hotkeys.Unregister(_hwnd, HotkeySearch); }
        _appBar?.Dispose();
        _backdrop?.Close();
        base.OnClosed(e);
    }
}
