using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using TileSize = BarDock.ControlCenterModules.Size;

namespace BarDock;

/// <summary>
/// The Control Center's grid: 4 columns, rows 64 tall (taller where a tile needs it, like Sound with its outputs
/// open). Tiles fill in order, left to right, each in the first place from the last one on where it fits; a tall
/// tile leaves room beside it for the ones after. Hidden (collapsed) tiles take no place.
/// </summary>
internal sealed class TileGrid : Panel
{
    public const double Gap = 8, RowH = 64;
    public const int Cols = ControlCenterModules.Columns;

    public static readonly DependencyProperty SpanProperty = DependencyProperty.RegisterAttached(
        "Span", typeof(TileSize), typeof(TileGrid),
        new FrameworkPropertyMetadata(new TileSize(2, 1), FrameworkPropertyMetadataOptions.AffectsParentMeasure | FrameworkPropertyMetadataOptions.AffectsParentArrange));

    public static void SetSpan(UIElement e, TileSize z) => e.SetValue(SpanProperty, z);
    public static TileSize GetSpan(UIElement e) => (TileSize)e.GetValue(SpanProperty);

    private readonly record struct Place(int R, int C, int W, int H);

    private readonly Dictionary<UIElement, Place> _at = new();
    private readonly List<bool[]> _used = new();
    private double[] _rowY = Array.Empty<double>(), _rowH = Array.Empty<double>();
    private double _colW = 74;

    /// <summary>Edit mode: the cells no tile covers are drawn dashed, as places to move tiles to.</summary>
    public Pen? EmptyPen { get; set; }
    public double Radius { get; set; } = 12;

    public double ColumnWidth => _colW;

    /// <summary>Where a tile is laid out (without any slide it's doing).</summary>
    public Rect RectOf(UIElement e) =>
        _at.TryGetValue(e, out var p) ? new Rect(X(p.C), _rowY[p.R], Wide(p.W), Tall(p.R, p.H)) : Rect.Empty;

    private double X(int c) => c * (_colW + Gap);
    private double Wide(int w) => w * _colW + (w - 1) * Gap;
    private double Tall(int r, int h)
    {
        double t = 0;
        for (int i = r; i < r + h && i < _rowH.Length; i++) t += _rowH[i] + (i > r ? Gap : 0);
        return t;
    }

    protected override Size MeasureOverride(Size avail)
    {
        _colW = double.IsInfinity(avail.Width) ? 74 : Math.Max(20, (avail.Width - Gap * (Cols - 1)) / Cols);
        _at.Clear();
        _used.Clear();
        bool Free(int r, int c, int w, int h)
        {
            for (int rr = r; rr < r + h; rr++)
            {
                while (_used.Count <= rr) _used.Add(new bool[Cols]);
                for (int cc = c; cc < c + w; cc++) if (_used[rr][cc]) return false;
            }
            return true;
        }
        int cr = 0, ccur = 0;
        foreach (UIElement e in InternalChildren)
        {
            if (e.Visibility == Visibility.Collapsed) { e.Measure(new Size(0, 0)); continue; }
            var z = GetSpan(e);
            int w = Math.Clamp(z.Cols, 1, Cols), h = Math.Max(1, z.Rows);
            int r = cr, c = ccur;
            while (true)
            {
                if (c + w > Cols) { r++; c = 0; continue; }
                if (Free(r, c, w, h)) break;
                c++;
            }
            for (int rr = r; rr < r + h; rr++) for (int cc = c; cc < c + w; cc++) _used[rr][cc] = true;
            _at[e] = new Place(r, c, w, h);
            cr = r; ccur = c + w;
        }
        int rows = _used.Count;
        _rowH = Enumerable.Repeat(RowH, rows).ToArray();
        // A one-row tile that needs more room makes its row taller.
        foreach (var (e, p) in _at)
        {
            if (p.H != 1) continue;
            e.Measure(new Size(Wide(p.W), double.PositiveInfinity));
            _rowH[p.R] = Math.Max(_rowH[p.R], Math.Ceiling(e.DesiredSize.Height));
        }
        _rowY = new double[rows];
        double y = 0;
        for (int i = 0; i < rows; i++) { _rowY[i] = y; y += _rowH[i] + Gap; }
        foreach (var (e, p) in _at)
            if (p.H != 1) e.Measure(new Size(Wide(p.W), Tall(p.R, p.H)));
        double width = double.IsInfinity(avail.Width) ? Wide(Cols) : avail.Width;
        return new Size(width, rows == 0 ? 0 : y - Gap);
    }

    protected override Size ArrangeOverride(Size final)
    {
        foreach (UIElement e in InternalChildren)
        {
            var r = RectOf(e);
            e.Arrange(r.IsEmpty ? new Rect(0, 0, 0, 0) : r);
        }
        InvalidateVisual();
        return final;
    }

    protected override void OnRender(DrawingContext dc)
    {
        base.OnRender(dc);
        if (EmptyPen == null) return;
        for (int r = 0; r < _used.Count && r < _rowY.Length; r++)
            for (int c = 0; c < Cols; c++)
                if (!_used[r][c])
                    dc.DrawRoundedRectangle(null, EmptyPen, new Rect(X(c) + 0.5, _rowY[r] + 0.5, _colW - 1, _rowH[r] - 1), Radius, Radius);
    }

    /// <summary>
    /// Where a held tile should go for the pointer at <paramref name="p"/>: before or after the tile under it,
    /// or last when it's past the end. Its index among the children, or -1 to stay.
    /// </summary>
    public int DropIndex(Point p, UIElement held)
    {
        UIElement? over = null;
        foreach (var (e, _) in _at)
            if (e != held && RectOf(e).Contains(p)) { over = e; break; }
        int cur = InternalChildren.IndexOf(held);
        if (over == null)
        {
            // Over an empty cell or past the end: after the last tile that comes before the pointer, reading
            // left to right and top to bottom (first when none does).
            int last = -1;
            for (int i = 0; i < InternalChildren.Count; i++)
            {
                var e = InternalChildren[i];
                if (e == held) continue;
                var r = RectOf(e);
                if (r.IsEmpty) continue;
                if (r.Bottom <= p.Y || (r.Top <= p.Y && r.Left < p.X)) last = i;
            }
            int at = last + 1;
            if (cur < at) at--;
            return at == cur ? -1 : at;
        }
        var rect = RectOf(over);
        bool after = p.X > rect.Left + rect.Width / 2;
        int to = InternalChildren.IndexOf(over) + (after ? 1 : 0);
        if (cur < to) to--;
        return to == cur ? -1 : to;
    }
}
