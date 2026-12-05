using System;
using System.Collections.Generic;
using System.Linq;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace BarDock;

/// <summary>A value that eases towards its target every frame (critically damped, no overshoot).</summary>
internal sealed class Smooth
{
    public double Value;
    public double Target;
    private readonly double _speed;

    public Smooth(double v, double speed = 14) { Value = Target = v; _speed = speed; }

    /// <summary>Advance by <paramref name="dt"/> seconds; returns true while still moving.</summary>
    public bool Step(double dt)
    {
        double d = Target - Value;
        if (Math.Abs(d) < 0.01) { Value = Target; return false; }
        Value += d * (1 - Math.Exp(-dt * _speed));
        return true;
    }

    public void Snap() => Value = Target;
    public static implicit operator double(Smooth s) => s.Value;
}

/// <summary>Runs a per-frame callback only while something is animating, so the app idles at 0% CPU.</summary>
internal sealed class FrameLoop
{
    private readonly Func<double, bool> _tick;
    private bool _running;
    private TimeSpan _last;

    /// <param name="tick">Called with seconds since the last frame; return true to keep going.</param>
    public FrameLoop(Func<double, bool> tick) { _tick = tick; }

    public void Kick()
    {
        if (_running) return;
        _running = true;
        _last = TimeSpan.Zero;
        CompositionTarget.Rendering += OnRender;
    }

    private void OnRender(object? sender, EventArgs e)
    {
        var now = ((RenderingEventArgs)e).RenderingTime;
        double dt = _last == TimeSpan.Zero ? 1 / 60.0 : Math.Min(0.05, (now - _last).TotalSeconds);
        if (now == _last) return;
        _last = now;
        if (!_tick(dt))
        {
            CompositionTarget.Rendering -= OnRender;
            _running = false;
        }
    }
}

/// <summary>
/// Drag-to-reorder the way the dock does it: the held item follows the mouse, and the items it passes
/// slide out of its way instead of jumping.
/// </summary>
internal static class Slide
{
    private static readonly Duration Time = new(TimeSpan.FromMilliseconds(200));

    private static TranslateTransform T(UIElement e)
    {
        if (e.RenderTransform is TranslateTransform t) return t;
        var n = new TranslateTransform();
        e.RenderTransform = n;
        return n;
    }

    /// <summary>Where the item's place in the layout is, relative to <paramref name="rel"/> (leaving out any slide).</summary>
    public static Point Slot(UIElement e, UIElement rel)
    {
        var t = T(e);
        var p = e.TranslatePoint(new Point(0, 0), rel);
        return new Point(p.X - t.X, p.Y - t.Y);
    }

    /// <summary>Hold the item this far from its place (it follows the mouse).</summary>
    public static void Hold(UIElement e, double x, double y)
    {
        var t = T(e);
        t.BeginAnimation(TranslateTransform.XProperty, null);
        t.BeginAnimation(TranslateTransform.YProperty, null);
        t.X = x; t.Y = y;
    }

    /// <summary>Let go: the item glides into its place.</summary>
    public static void Settle(UIElement e)
    {
        var t = T(e);
        Glide(t, t.X, t.Y);
    }

    /// <summary>
    /// Run <paramref name="change"/>, which moves items around in their panels; every item of
    /// <paramref name="items"/> but the held one then slides from where it was shown to its new place.
    /// </summary>
    public static void Reorder(IEnumerable<UIElement> items, UIElement rel, UIElement? held, Action change)
    {
        var before = new Dictionary<UIElement, Point>();
        foreach (var e in items)
            if (e != held) try { before[e] = e.TranslatePoint(new Point(0, 0), rel); } catch { }
        change();
        rel.UpdateLayout();
        foreach (var (e, from) in before)
        {
            if (PresentationSource.FromVisual(e) == null) continue;
            Point slot;
            try { slot = Slot(e, rel); } catch { continue; }
            double dx = from.X - slot.X, dy = from.Y - slot.Y;
            if (Math.Abs(dx) < 0.5 && Math.Abs(dy) < 0.5) continue;
            Glide(T(e), dx, dy);
        }
    }

    /// <summary>A small lift while the item is held (scales its inside, so its place stays put).</summary>
    public static void Lift(UIElement inner, bool on, double scale)
    {
        if (inner.RenderTransform is not ScaleTransform s)
        {
            inner.RenderTransformOrigin = new Point(0.5, 0.5);
            inner.RenderTransform = s = new ScaleTransform();
        }
        var a = new DoubleAnimation(on ? scale : 1, new Duration(TimeSpan.FromMilliseconds(140))) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } };
        s.BeginAnimation(ScaleTransform.ScaleXProperty, a);
        s.BeginAnimation(ScaleTransform.ScaleYProperty, a);
    }

    private static void Glide(TranslateTransform t, double fromX, double fromY)
    {
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        t.BeginAnimation(TranslateTransform.XProperty, new DoubleAnimation(fromX, 0, Time) { EasingFunction = ease });
        t.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(fromY, 0, Time) { EasingFunction = ease });
    }
}
