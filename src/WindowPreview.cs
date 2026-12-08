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
/// Live previews of an app's windows, shown above its dock icon: the app's name, then one tile per window,
/// its icon, title and a × in a row above a live picture with rounded corners. The tile under the mouse lights
/// up; click it to switch to that window, the × (or a middle-click) closes it. A minimized window has no live
/// picture: it shows the one taken while it was last on screen (see <see cref="WindowSnapshots"/>).
///
/// How it's drawn: Windows paints live thumbnails only onto ordinary windows, so the thumbnails go onto a
/// blurred pane (the same kind of window as the bar's blur) that sits right under this see-through window.
/// This window draws the glass tint around the thumbnails, the text and the hover outline.
/// </summary>
internal sealed class WindowPreview : Window
{
    private const double M = 24;            // room for the shadow
    private const double Pad = 10, HeaderH = 16, HeaderGap = 4, BoxW = 168, BoxH = 104, Radius = 14;
    private const double Edge = 8, TileP = 6, RowH = 24, RowGap = 4, ColGap = 4, PicR = 8, TileR = 10;
    private const double TileW = BoxW + 2 * TileP, TileH = TileP + RowH + RowGap + BoxH + TileP;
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
        _tint = t.Glass ? t.CardBg : dark ? Color.FromArgb((byte)(blur ? 205 : 245), 30, 30, 38) : Color.FromArgb((byte)(blur ? 220 : 248), 248, 248, 252);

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
        double cw = 2 * Edge + n * TileW + (n - 1) * ColGap;
        double ch = Pad + HeaderH + HeaderGap + TileH + Edge;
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
            var box = new Rect(Edge + i * (TileW + ColGap) + TileP, Pad + HeaderH + HeaderGap + TileP + RowH + RowGap, BoxW, BoxH);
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
            if (Motion.Current == Motion.Level.Off) _root.Opacity = 1;
            else _root.BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(130)) { EasingFunction = ease });
        }
    }

    private void BuildCard(string appName, List<AppWindow> wins, ImageSource? appIcon, double cw, double ch, List<Rect> boxes, List<Rect> holes)
    {
        _canvas.Children.Clear();
        _canvas.Width = cw; _canvas.Height = ch;

        // Glass tint everywhere except over the live pictures, whose corners it rounds off.
        var shape = new GeometryGroup { FillRule = FillRule.EvenOdd };
        shape.Children.Add(new RectangleGeometry(new Rect(0, 0, cw, ch), Radius, Radius));
        foreach (var h in holes) if (!h.IsEmpty) shape.Children.Add(new RectangleGeometry(h, PicR, PicR));
        _canvas.Children.Add(new Path { Data = shape, Fill = Theme.Brush(_tint), IsHitTestVisible = false });
        // The tint is see-through glass; over a picture's square corners it needs to be thicker to hide them.
        var corners = new GeometryGroup { FillRule = FillRule.Nonzero };
        foreach (var h in holes)
            if (!h.IsEmpty) corners.Children.Add(new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(h), new RectangleGeometry(h, PicR, PicR)));
        if (corners.Children.Count > 0)
            _canvas.Children.Add(new Path { Data = corners, Fill = Theme.Brush(Color.FromArgb(215, _tint.R, _tint.G, _tint.B)), IsHitTestVisible = false });
        _canvas.Children.Add(new Border
        {
            Width = cw, Height = ch, CornerRadius = new CornerRadius(Radius),
            BorderBrush = Theme.Brush(_t.Edge), BorderThickness = new Thickness(1), IsHitTestVisible = false,
        });

        var name = Ui.Text(appName, _fg, 12, FontWeights.SemiBold);
        name.MaxWidth = cw - 2 * Pad;
        Canvas.SetLeft(name, Edge + TileP + 2); Canvas.SetTop(name, Pad - 1);
        _canvas.Children.Add(name);

        var boxBg = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.08));
        var lit = Theme.Brush(Theme.WithAlpha(_t.Fg, 0.12));
        for (int i = 0; i < wins.Count; i++)
        {
            var w = wins[i];
            var box = boxes[i];
            var hole = holes[i];
            var tile = new Rect(box.X - TileP, box.Y - RowGap - RowH - TileP, TileW, TileH);

            // No live picture (minimized): the last one taken while it was on screen, else the app's icon.
            var pic = hole;
            if (hole.IsEmpty)
            {
                if (WindowSnapshots.Get(w.Hwnd) is { } shot && shot.PixelWidth > 0 && shot.PixelHeight > 0)
                {
                    double k = Math.Min(BoxW / shot.PixelWidth, BoxH / shot.PixelHeight);
                    double tw = shot.PixelWidth * k, th = shot.PixelHeight * k;
                    pic = new Rect(box.X + (BoxW - tw) / 2, box.Y + (BoxH - th) / 2, tw, th);
                    var img = new Border { Width = tw, Height = th, CornerRadius = new CornerRadius(PicR), Background = new ImageBrush(shot) { Stretch = Stretch.Fill } };
                    RenderOptions.SetBitmapScalingMode(img, BitmapScalingMode.HighQuality);
                    Canvas.SetLeft(img, pic.X); Canvas.SetTop(img, pic.Y);
                    _canvas.Children.Add(img);
                }
                else
                {
                    pic = box;
                    var placeholder = new Border { Width = BoxW, Height = BoxH, CornerRadius = new CornerRadius(PicR), Background = boxBg };
                    if (appIcon != null) placeholder.Child = new Border { Width = 40, Height = 40, Background = IconCache.Brush(appIcon) };
                    Canvas.SetLeft(placeholder, box.X); Canvas.SetTop(placeholder, box.Y);
                    _canvas.Children.Add(placeholder);
                }
            }

            // The light tile behind the window under the mouse, around (not over) its picture.
            var glow = new GeometryGroup { FillRule = FillRule.EvenOdd };
            glow.Children.Add(new RectangleGeometry(tile, TileR, TileR));
            glow.Children.Add(new RectangleGeometry(pic, PicR, PicR));
            var highlight = new Path { Data = glow, Fill = lit, IsHitTestVisible = false, Visibility = Visibility.Hidden };
            _canvas.Children.Add(highlight);

            // The row above the picture: icon, title, ×.
            if (appIcon != null)
            {
                var ic = new Border { Width = 14, Height = 14, Background = IconCache.Brush(appIcon), IsHitTestVisible = false };
                Canvas.SetLeft(ic, box.X + 2); Canvas.SetTop(ic, tile.Y + TileP + (RowH - 14) / 2);
                _canvas.Children.Add(ic);
            }
            double textX = box.X + (appIcon != null ? 22 : 4);
            var title = Ui.Text(w.Title, _sub, 11);
            title.Width = box.Right - 26 - textX;
            title.IsHitTestVisible = false;
            Canvas.SetLeft(title, textX); Canvas.SetTop(title, tile.Y + TileP + (RowH - 15) / 2);
            _canvas.Children.Add(title);

            // The click target: invisible (alpha 1) so the picture shows through but clicks land here.
            var cell = new Grid
            {
                Width = tile.Width, Height = tile.Height,
                Background = new SolidColorBrush(Color.FromArgb(1, 0, 0, 0)), Cursor = Cursors.Arrow,
            };
            Canvas.SetLeft(cell, tile.X); Canvas.SetTop(cell, tile.Y);
            var hwnd = w.Hwnd;
            var close = CloseButton(() => CloseRequested?.Invoke(hwnd), w.Title, _sub);
            close.HorizontalAlignment = HorizontalAlignment.Right;
            close.VerticalAlignment = VerticalAlignment.Top;
            close.Margin = new Thickness(0, TileP + (RowH - 22) / 2, TileP - 1, 0);
            close.Visibility = Visibility.Hidden;
            cell.Children.Add(close);

            cell.MouseEnter += (_, _) => { highlight.Visibility = Visibility.Visible; title.Foreground = _fg; close.Visibility = Visibility.Visible; };
            cell.MouseLeave += (_, _) => { highlight.Visibility = Visibility.Hidden; title.Foreground = _sub; close.Visibility = Visibility.Hidden; };
            cell.MouseLeftButtonDown += (_, e) => e.Handled = true;
            cell.MouseLeftButtonUp += (_, e) => { e.Handled = true; Picked?.Invoke(hwnd); };
            cell.MouseDown += (_, e) => { if (e.ChangedButton == MouseButton.Middle) e.Handled = true; };
            cell.MouseUp += (_, e) => { if (e.ChangedButton == MouseButton.Middle) { e.Handled = true; CloseRequested?.Invoke(hwnd); } };
            Ui.AutomationName(cell, w.Minimized ? w.Title + ", minimized" : w.Title);
            _canvas.Children.Add(cell);
        }
    }

    /// <summary>A small square ×: quiet until it's under the mouse, then red.</summary>
    private static Border CloseButton(Action onClick, string title, Brush fg)
    {
        var hot = Theme.Brush(Color.FromRgb(0xE0, 0x3E, 0x3E));
        var x = Icons.Line(MenuIcons.Close, 10, fg, 2.2);
        x.HorizontalAlignment = HorizontalAlignment.Center;
        x.VerticalAlignment = VerticalAlignment.Center;
        var b = new Border
        {
            Width = 22, Height = 22, CornerRadius = new CornerRadius(6), Background = Brushes.Transparent,
            Child = x, Cursor = Cursors.Arrow, ToolTip = "Close window",
        };
        b.MouseEnter += (_, _) => { b.Background = hot; x.Stroke = Brushes.White; };
        b.MouseLeave += (_, _) => { b.Background = Brushes.Transparent; x.Stroke = fg; };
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
