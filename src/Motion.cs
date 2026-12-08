using System;
using System.Windows;
using System.Windows.Media.Animation;

namespace BarDock;

/// <summary>
/// How much things move as they open and close (Settings › Appearance › Motion).
/// Full: menus and cards grow out of the button you clicked and shrink back into it; their rows ripple in.
/// Reduced: they only fade. Off: they appear and go at once.
/// Unset, it follows Windows: Off when "Animation effects" is off there, Full otherwise.
/// </summary>
internal static class Motion
{
    public enum Level { Full, Reduced, Off }

    /// <summary>The settings in use (set at start).</summary>
    public static Settings? Settings { get; set; }

    public static Level Current => Parse(Settings?.Motion);

    public static Level FromWindows()
    {
        try { return SystemParameters.ClientAreaAnimation ? Level.Full : Level.Off; } catch { return Level.Full; }
    }

    public static Level Parse(string? s) => s switch
    {
        "full" => Level.Full,
        "reduced" => Level.Reduced,
        "off" => Level.Off,
        _ => FromWindows(),
    };

    public static string Key(Level l) => l switch { Level.Reduced => "reduced", Level.Off => "off", _ => "full" };

    // ── timing (from the canvas's style E, "From the button") ──

    /// <summary>The card grows from a quarter of its size, overshooting a touch.</summary>
    public const double GrowFrom = 0.25, GrowMs = 400, FadeInMs = 160;
    /// <summary>Closing: it shrinks back towards the button and fades a moment later.</summary>
    public const double ShrinkMs = 220, FadeOutMs = 180, FadeOutDelayMs = 40;
    /// <summary>Rows come in one after another, a few pixels from where the card opens.</summary>
    public const double RowDelayMs = 110, RowStepMs = 20, RowFadeMs = 200, RowMoveMs = 240, RowDistance = 4;
    /// <summary>Reduced motion: a plain fade.</summary>
    public const double ReducedInMs = 150, ReducedOutMs = 120;

    public static readonly Func<double, double> Ease = Bezier(0.2, 0.8, 0.2, 1);
    public static readonly Func<double, double> Grow = Bezier(0.2, 1.15, 0.3, 1);
    public static readonly Func<double, double> Shrink = Bezier(0.6, 0, 0.9, 0.6);
    public static readonly Func<double, double> Out = Bezier(0.4, 0, 1, 1);

    /// <summary>How far along an animation of <paramref name="ms"/> is after <paramref name="elapsed"/> ms (0 to 1).</summary>
    public static double Progress(double elapsed, double ms, double delay = 0) =>
        ms <= 0 ? 1 : Math.Clamp((elapsed - delay) / ms, 0, 1);

    /// <summary>A CSS-style cubic-bezier(x1, y1, x2, y2) easing curve.</summary>
    public static Func<double, double> Bezier(double x1, double y1, double x2, double y2)
    {
        double Coord(double t, double a, double b) => 3 * a * t * (1 - t) * (1 - t) + 3 * b * t * t * (1 - t) + t * t * t;
        double Slope(double t, double a, double b) => 3 * a * (1 - t) * (1 - t) + 6 * (b - a) * t * (1 - t) + 3 * (1 - b) * t * t;
        return x =>
        {
            if (x <= 0) return 0;
            if (x >= 1) return 1;
            // Find t for this x (Newton's method, then bisection if that stalls), then y at t.
            double t = x;
            for (int i = 0; i < 8; i++)
            {
                double err = Coord(t, x1, x2) - x;
                if (Math.Abs(err) < 1e-5) return Coord(t, y1, y2);
                double d = Slope(t, x1, x2);
                if (Math.Abs(d) < 1e-6) break;
                t -= err / d;
            }
            double lo = 0, hi = 1;
            t = x;
            for (int i = 0; i < 30; i++)
            {
                double v = Coord(t, x1, x2);
                if (Math.Abs(v - x) < 1e-5) break;
                if (v < x) lo = t; else hi = t;
                t = (lo + hi) / 2;
            }
            return Coord(t, y1, y2);
        };
    }

    /// <summary>One of the curves above for WPF's own animations.</summary>
    public sealed class Curve : IEasingFunction
    {
        private readonly Func<double, double> _f;
        public Curve(Func<double, double> f) { _f = f; }
        public double Ease(double t) => _f(t);
    }
}
