using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;

namespace BarDock;

/// <summary>
/// The Downloads stack's folder, drawn so it can open: the front tips toward you and the papers inside lift
/// as the fan's files rise out of it (option A of the animation mockup, "Flap opens"). Drawn on a 48×48 grid and
/// scaled to whatever size it's given.
/// </summary>
internal sealed class FolderIcon : Viewbox
{
    private const double U = 48;
    // The front: from x 3 to 45, y 15 to 44; it hinges on its bottom edge.
    private const double L = 3, R = 45, T = 15, B = 44, Cx = 24;

    private static readonly Brush MainBrush = Frozen(Color.FromRgb(0x2C, 0x9C, 0xB0));
    private static readonly Brush BackBrush = Frozen(Color.FromRgb(0x22, 0x7A, 0x89));
    private static readonly Brush PaperBack = Frozen(Color.FromRgb(0xE3, 0xE8, 0xEE));
    private static readonly Brush EdgeBrush = Frozen(Color.FromArgb(0x59, 0xFF, 0xFF, 0xFF));

    private readonly Path _front = new() { Fill = MainBrush };
    private readonly Path _edge = new() { Stroke = EdgeBrush, StrokeThickness = 1 };
    private readonly Path _arrow = new()
    {
        Stroke = Brushes.White, StrokeThickness = 2, StrokeStartLineCap = PenLineCap.Round,
        StrokeEndLineCap = PenLineCap.Round, StrokeLineJoin = PenLineJoin.Round,
    };
    private readonly Canvas _papers = new() { Width = 34, Height = 24 };
    private readonly TranslateTransform _lift = new();
    private double _open = -1;

    public FolderIcon()
    {
        Stretch = Stretch.Uniform;
        IsHitTestVisible = false;
        var c = new Canvas { Width = U, Height = U };
        c.Children.Add(Box(3, 5, 17, 8, new CornerRadius(4, 4, 0, 0), BackBrush));   // tab
        c.Children.Add(Box(3, 9, 42, 34, new CornerRadius(5), BackBrush));          // back
        _papers.Children.Add(Box(0, 0, 34, 24, new CornerRadius(3), PaperBack));
        _papers.Children.Add(Box(3, 3, 28, 21, new CornerRadius(3), Brushes.White));
        _papers.RenderTransform = _lift;
        Canvas.SetLeft(_papers, 7); Canvas.SetTop(_papers, 9);
        c.Children.Add(_papers);
        c.Children.Add(_front);
        c.Children.Add(_edge);
        c.Children.Add(_arrow);
        Child = c;
        Open = 0;
    }

    /// <summary>How far the fan is through opening, 0 to 1 (the same clock the fan's files use).</summary>
    public double Open
    {
        get => _open;
        set
        {
            if (Math.Abs(value - _open) < 0.0005) return;
            _open = value;
            Draw();
        }
    }

    public static double Seg(double x, double a, double b) => Math.Clamp((x - a) / (b - a), 0, 1);
    public static double EaseOut(double x) => 1 - Math.Pow(1 - x, 3);
    /// <summary>Eases out with a small overshoot, so things settle into place.</summary>
    public static double EaseBack(double x) { const double c1 = 1.3, c3 = c1 + 1; return 1 + c3 * Math.Pow(x - 1, 3) + c1 * Math.Pow(x - 1, 2); }

    private void Draw()
    {
        // The front tips up to 42° toward you; the papers inside lift a little as it does.
        double a = 42 * Math.PI / 180 * EaseOut(Seg(_open, 0, 0.5));
        _lift.Y = -4 * EaseOut(Seg(_open, 0.05, 0.55));
        double cos = Math.Cos(a), sin = Math.Sin(a);

        // A point on the front, seen in perspective: it drops as the front leans out and its upper part,
        // being nearer, looks a little wider.
        Point P(double x, double y)
        {
            double h = B - y;
            double k = 1 + 0.35 * sin * (h / (B - T));
            return new Point(Cx + (x - Cx) * k, B - h * cos);
        }

        _front.Data = RoundedQuad(P(L, T), P(R, T), P(R, B), P(L, B), 5);
        var edge = new StreamGeometry();
        using (var g = edge.Open())
        {
            g.BeginFigure(P(L + 4, T + 0.5), false, false);
            g.LineTo(P(R - 4, T + 0.5), true, false);
        }
        edge.Freeze();
        _edge.Data = edge;

        // The down arrow, printed on the front (an 18 px arrow centred at 24, 29.5).
        Point A(double x, double y) => P(24 + (x - 12) * 0.75, 29.5 + (y - 12) * 0.75);
        var arrow = new StreamGeometry();
        using (var g = arrow.Open())
        {
            g.BeginFigure(A(12, 4), false, false);
            g.LineTo(A(12, 17), true, true);
            g.BeginFigure(A(6, 12), false, false);
            g.LineTo(A(12, 18), true, true);
            g.LineTo(A(18, 12), true, true);
        }
        arrow.Freeze();
        _arrow.Data = arrow;
    }

    /// <summary>A four-cornered shape with rounded corners.</summary>
    private static Geometry RoundedQuad(Point tl, Point tr, Point br, Point bl, double r)
    {
        var pts = new[] { tl, tr, br, bl };
        var geo = new StreamGeometry();
        using (var g = geo.Open())
        {
            for (int i = 0; i < 4; i++)
            {
                var prev = pts[(i + 3) % 4];
                var c = pts[i];
                var next = pts[(i + 1) % 4];
                var s = Toward(c, prev, r);
                var e = Toward(c, next, r);
                if (i == 0) g.BeginFigure(s, true, true);
                else g.LineTo(s, true, true);
                g.QuadraticBezierTo(c, e, true, true);
            }
        }
        geo.Freeze();
        return geo;
    }

    private static Point Toward(Point from, Point to, double d)
    {
        var v = to - from;
        double len = v.Length;
        return len < 0.001 ? from : from + v * (Math.Min(d, len / 2) / len);
    }

    private static Border Box(double x, double y, double w, double h, CornerRadius r, Brush fill)
    {
        var b = new Border { Width = w, Height = h, CornerRadius = r, Background = fill };
        Canvas.SetLeft(b, x); Canvas.SetTop(b, y);
        return b;
    }

    private static Brush Frozen(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }
}
