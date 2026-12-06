using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Effects;
using System.Windows.Shapes;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Live previews of an app's windows, shown above its dock icon (mockup D4): the app's name, then one live
/// thumbnail per window with its title underneath. Click a thumbnail to switch to that window; the × that
/// shows on the one under the mouse closes it.
///
/// How it's drawn: Windows paints live thumbnails only onto ordinary windows, so the thumbnails go onto a
/// blurred pane (the same kind of window as the bar's blur) that sits right under this see-through window.
/// This window draws the glass tint around the thumbnails, the text and the hover outline.
/// </summary>
internal sealed class WindowPreview : Window
{
    private const double M = 24;            // room for the shadow
    private const double Pad = 10, HeaderH = 16, HeaderGap = 8, BoxW = 168, BoxH = 104, TitleGap = 6, TitleH = 15, ColGap = 10, Radius = 14;
    private const int MaxWindows = 5;

    private readonly Theme _t;
    private readonly Canvas _canvas = new();
    private readonly Grid _root = new();
    private readonly Border _shadow = new();
    private readonly List<IntPtr> _thumbs = new();
    private readonly Brush _fg, _sub, _accent;
    private readonly Color _tint;
    private Backdrop? _backdrop;
    private IntPtr _hwnd;
    private bool _closed;

    public string Key { get; private set; } = "";
    public RECT CardPx { get; private set; }

    /// <summary>Raised when a thumbnail is clicked (the window to switch to).</summary>
    public event Action<IntPtr>? Picked;

    /// <summary>Raised when a thumbnail's × is clicked (the window to close).</summary>
    public event Action<IntPtr>? CloseRequested;

    public WindowPreview(Theme t, bool blur)
    {
        _t = t;
        _fg = Theme.Brush(t.Fg); _sub = Theme.Brush(t.Sub); _accent = Theme.Brush(t.Accent);
        bool dark = t.Fg.R > 128;
        _tint = dark ? Color.FromArgb((byte)(blur ? 205 : 245), 30, 30, 38) : Color.FromArgb((byte)(blur ? 220 : 248), 248, 248, 252);

        WindowStyle = WindowStyle.None;
        AllowsTransparency = true;
        Background = Brushes.Transparent;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        ResizeMode = ResizeMode.NoResize;
        FontFamily = Ui.Font;
        UseLayoutRounding = true;
        Title = "BarDock preview";
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.HighQuality);

        _shadow.CornerRadius = new CornerRadius(Radius);
        _shadow.Background = Brushes.Black;
        _shadow.Opacity = 0.38;
        _shadow.Effect = new DropShadowEffect { BlurRadius = 34, ShadowDepth = 10, Direction = 270, Opacity = 1, Color = Colors.Black };
        _root.Children.Add(_shadow);
        _root.Children.Add(_canvas);
        _root.Opacity = 0;
        Content = _root;

        SourceInitialized += (_, _) =>
        {
            _hwnd = new WindowInteropHelper(this).Handle;
            MakeToolWindow(_hwnd, noActivate: true);
            int pref = 1;
            DwmSetWindowAttribute(_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, ref pref, sizeof(int));
            HwndSource.FromHwnd(_hwnd)?.AddHook((IntPtr h, int msg, IntPtr w, IntPtr l, ref bool handled) =>
            {
                if (msg == WM_MOUSEACTIVATE) { handled = true; return new IntPtr(MA_NOACTIVATE); }
                return IntPtr.Zero;
            });
        };
    }

    /// <summary>What the preview shows; when this is unchanged there is nothing to redraw.</summary>
    public static string KeyOf(IEnumerable<AppWindow> windows) =>
        string.Join(",", windows.Take(MaxWindows).Select(w => w.Hwnd.ToInt64() + ":" + w.Title + ":" + w.Minimized));

    /// <summary>Show the windows of an app, centred on <paramref name="anchorX"/>, bottom at <paramref name="bottomY"/> (screen pixels).</summary>
    public void Present(string appName, IReadOnlyList<AppWindow> windows, ImageSource? appIcon, int anchorX, int bottomY, double scale)
    {
        var wins = windows.Take(MaxWindows).ToList();
        Key = KeyOf(windows);
        int n = Math.Max(1, wins.Count);
        double cw = 2 * Pad + n * BoxW + (n - 1) * ColGap;
        double ch = Pad + HeaderH + HeaderGap + BoxH + TitleGap + TitleH + Pad;
        double W = cw + 2 * M, H = ch + 2 * M;
        int P(double v) => (int)Math.Round(v * scale);

        // Where the card goes on screen, kept on the monitor.
        var mi = new MONITORINFO { cbSize = System.Runtime.InteropServices.Marshal.SizeOf<MONITORINFO>() };
        GetMonitorInfo(MonitorFromPoint(new POINT { X = anchorX, Y = bottomY }, MONITOR_DEFAULTTONEAREST), ref mi);
        var mon = mi.rcMonitor;
        int cwpx = P(cw), chpx = P(ch), m = P(M), gap = P(8);
        int cardX = Math.Clamp(anchorX - cwpx / 2, mon.Left + gap, Math.Max(mon.Left + gap, mon.Right - cwpx - gap));
        int cardY = Math.Max(mon.Top + gap, bottomY - chpx);
        CardPx = new RECT(cardX, cardY, cardX + cwpx, cardY + chpx);
        int x = cardX - m, y = cardY - m, wpx = P(W), hpx = P(H);

        // Live thumbnails first: their real shapes decide where the glass has holes.
        ClearThumbs();
        _backdrop ??= new Backdrop();
        IntPtr pane = _backdrop.Prepare();
        var holes = new List<Rect>();
        var boxes = new List<Rect>();
        for (int i = 0; i < wins.Count; i++)
        {
            var box = new Rect(Pad + i * (BoxW + ColGap), Pad + HeaderH + HeaderGap, BoxW, BoxH);
            boxes.Add(box);
            Rect hole = Rect.Empty;
            if (!wins[i].Minimized && pane != IntPtr.Zero && DwmRegisterThumbnail(pane, wins[i].Hwnd, out IntPtr thumb) == 0)
            {
                _thumbs.Add(thumb);
                DwmQueryThumbnailSourceSize(thumb, out PSIZE src);
                if (src.x > 0 && src.y > 0)
                {
                    double k = Math.Min(BoxW / src.x * scale, BoxH / src.y * scale);
                    double tw = src.x * k / scale, th = src.y * k / scale;
                    hole = new Rect(box.X + (BoxW - tw) / 2, box.Y + (BoxH - th) / 2, tw, th);
                    var props = new DWM_THUMBNAIL_PROPERTIES
                    {
                        dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                        rcDestination = new RECT(P(hole.Left), P(hole.Top), P(hole.Right), P(hole.Bottom)),
                        opacity = 255, fVisible = 1, fSourceClientAreaOnly = 0,
                    };
                    DwmUpdateThumbnailProperties(thumb, ref props);
                }
            }
            holes.Add(hole);
        }

        BuildCard(appName, wins, appIcon, cw, ch, boxes, holes);

        // The shadow, with the card's outline cut out so it never darkens the glass.
        _shadow.Margin = new Thickness(M + 6, M + 6, M + 6, M + 2);
        _shadow.Width = double.NaN; _shadow.Height = double.NaN;
        var all = new RectangleGeometry(new Rect(-M * 2, -M * 2, W + M * 2, H + M * 2));
        _shadow.Clip = new CombinedGeometry(GeometryCombineMode.Exclude, all, new RectangleGeometry(new Rect(-6, -6, cw, ch), Radius, Radius));
        _canvas.Margin = new Thickness(M);

        bool first = !IsVisible;
        Left = x / scale; Top = y / scale; Width = W; Height = H;
        if (first) Show();
        SetWindowPos(_hwnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        _backdrop.Update(CardPx, _hwnd, new[] { new BlurShape(0, 0, cwpx, chpx, P(Radius), P(Radius)) });
        if (first)
        {
            var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
            _root.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(130)) { EasingFunction = ease });
        }
    }

    private void BuildCard(string appName, List<AppWindow> wins, ImageSource? appIcon, double cw, double ch, List<Rect> boxes, List<Rect> holes)
    {
        _canvas.Children.Clear();
        _canvas.Width = cw; _canvas.Height = ch;

        // Glass tint everywhere except over the live thumbnails.
        var shape = new GeometryGroup { FillRule = FillRule.EvenOdd };
        shape.Children.Add(new RectangleGeometry(new Rect(0, 0, cw, ch), Radius, Radius));
        foreach (var h in holes) if (!h.IsEmpty) shape.Children.Add(new RectangleGeometry(h));
        _canvas.Children.Add(new Path { Data = shape, Fill = Theme.Brush(_tint), IsHitTestVisible = false });
        _canvas.Children.Add(new Border
        {
            Width = cw, Height = ch, CornerRadius = new CornerRadius(Radius),
            BorderBrush = Theme.Brush(_t.Line), BorderThickness = new Thickness(1), IsHitTestVisible = false,
        });

        var name = Ui.Text(appName, _fg, 12, FontWeights.SemiBold);
        name.MaxWidth = cw - 2 * Pad;
        Canvas.SetLeft(name, Pad + 2); Canvas.SetTop(name, Pad - 1);
        _canvas.Children.Add(name);

        var boxBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.08));
        for (int i = 0; i < wins.Count; i++)
        {
            var w = wins[i];
            var box = boxes[i];
            var hole = holes[i];

            // Minimized windows have no live picture: show the app's icon instead.
            if (hole.IsEmpty)
            {
                var placeholder = new Border { Width = BoxW, Height = BoxH, CornerRadius = new CornerRadius(8), Background = boxBg };
                if (appIcon != null) placeholder.Child = new Border { Width = 40, Height = 40, Background = IconCache.Brush(appIcon) };
                Canvas.SetLeft(placeholder, box.X); Canvas.SetTop(placeholder, box.Y);
                _canvas.Children.Add(placeholder);
            }

            var title = Ui.Text(w.Minimized ? w.Title + " (minimized)" : w.Title, _sub, 11);
            title.Width = BoxW;
            Canvas.SetLeft(title, box.X); Canvas.SetTop(title, box.Y + BoxH + TitleGap);
            _canvas.Children.Add(title);

            // The click target: invisible (alpha 1) so the thumbnail shows through but clicks land here.
            var cell = new Grid
            {
                Width = BoxW + 6, Height = BoxH + 6,
                Background = new SolidColorBrush(Color.FromArgb(1, 0, 0, 0)), Cursor = Cursors.Arrow,
            };
            var outline = new Border { CornerRadius = new CornerRadius(10), BorderThickness = new Thickness(2), BorderBrush = Brushes.Transparent };
            cell.Children.Add(outline);
            Canvas.SetLeft(cell, box.X - 3); Canvas.SetTop(cell, box.Y - 3);
            var hwnd = w.Hwnd;

            // × in the corner of the picture (of the box, for a minimized window), shown while the mouse is on it.
            var pic = hole.IsEmpty ? box : hole;
            var close = CloseButton(() => CloseRequested?.Invoke(hwnd), w.Title);
            close.HorizontalAlignment = HorizontalAlignment.Right;
            close.VerticalAlignment = VerticalAlignment.Top;
            close.Margin = new Thickness(0, pic.Top - (box.Y - 3) + 5, box.Right + 3 - pic.Right + 5, 0);
            close.Visibility = Visibility.Hidden;
            cell.Children.Add(close);

            cell.MouseEnter += (_, _) => { outline.BorderBrush = _accent; title.Foreground = _fg; close.Visibility = Visibility.Visible; };
            cell.MouseLeave += (_, _) => { outline.BorderBrush = Brushes.Transparent; title.Foreground = _sub; close.Visibility = Visibility.Hidden; };
            cell.MouseLeftButtonDown += (_, e) => e.Handled = true;
            cell.MouseLeftButtonUp += (_, e) => { e.Handled = true; Picked?.Invoke(hwnd); };
            Ui.AutomationName(cell, w.Title);
            _canvas.Children.Add(cell);
        }
    }

    /// <summary>A small round ×: dark glass, red under the mouse.</summary>
    private static Border CloseButton(Action onClick, string title)
    {
        var normal = Theme.Brush(Color.FromArgb(225, 24, 24, 30));
        var hot = Theme.Brush(Color.FromRgb(0xE0, 0x3E, 0x3E));
        var b = new Border
        {
            Width = 22, Height = 22, CornerRadius = new CornerRadius(11), Background = normal,
            BorderBrush = Theme.Brush(Color.FromArgb(70, 255, 255, 255)), BorderThickness = new Thickness(1),
            Child = Icons.Line(MenuIcons.Close, 10, Brushes.White, 2.2), Cursor = Cursors.Arrow,
        };
        if (b.Child is FrameworkElement fe) { fe.HorizontalAlignment = HorizontalAlignment.Center; fe.VerticalAlignment = VerticalAlignment.Center; }
        b.MouseEnter += (_, _) => b.Background = hot;
        b.MouseLeave += (_, _) => b.Background = normal;
        b.MouseLeftButtonDown += (_, e) => e.Handled = true;
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; onClick(); };
        Ui.AutomationName(b, "Close " + title);
        return b;
    }

    private void ClearThumbs()
    {
        foreach (var t in _thumbs) DwmUnregisterThumbnail(t);
        _thumbs.Clear();
    }

    public bool Contains(POINT p) => !_closed && IsVisible && p.X >= CardPx.Left && p.X < CardPx.Right && p.Y >= CardPx.Top && p.Y < CardPx.Bottom;

    public void Dismiss()
    {
        if (_closed) return;
        _closed = true;
        ClearThumbs();
        _backdrop?.Close();
        _backdrop = null;
        Close();
    }
}
