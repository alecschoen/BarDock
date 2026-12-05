using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace BarDock;

/// <summary>Small helpers for building the bar and dock in code.</summary>
internal static class Ui
{
    public static readonly FontFamily Font = new("Segoe UI Variable Text, Segoe UI");
    public static readonly FontFamily FontDisplay = new("Segoe UI Variable Display, Segoe UI");

    public static TextBlock Text(string s, Brush fg, double size = 13, FontWeight? weight = null)
    {
        return new TextBlock
        {
            Text = s, Foreground = fg, FontSize = size, FontFamily = Font,
            FontWeight = weight ?? FontWeights.Normal, VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
    }

    /// <summary>A flat button: transparent until hovered, then a soft highlight.</summary>
    public static Border Button(UIElement content, Theme t, Action onClick, string? tooltip = null, double height = 24)
    {
        var hover = Theme.Brush(Theme.WithAlpha(t.Fg, 0.13));
        var b = new Border
        {
            Child = content, Height = height, MinWidth = height, Padding = new Thickness(6, 0, 6, 0),
            CornerRadius = new CornerRadius(height / 2), Background = Brushes.Transparent,
            VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Arrow,
        };
        if (content is FrameworkElement fe) { fe.HorizontalAlignment = HorizontalAlignment.Center; fe.VerticalAlignment = VerticalAlignment.Center; }
        if (tooltip != null) b.ToolTip = tooltip;
        b.MouseEnter += (_, _) => b.Background = hover;
        b.MouseLeave += (_, _) => b.Background = Brushes.Transparent;
        b.MouseLeftButtonDown += (_, e) => { e.Handled = true; };
        b.MouseLeftButtonUp += (_, e) => { e.Handled = true; onClick(); };
        AutomationName(b, tooltip);
        return b;
    }

    public static void AutomationName(UIElement e, string? name)
    {
        if (!string.IsNullOrEmpty(name)) System.Windows.Automation.AutomationProperties.SetName(e, name);
    }

    public static StackPanel Row(double gap = 0, params UIElement[] children)
    {
        var p = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        for (int i = 0; i < children.Length; i++)
        {
            if (i > 0 && gap > 0 && children[i] is FrameworkElement fe)
                fe.Margin = new Thickness(fe.Margin.Left + gap, fe.Margin.Top, fe.Margin.Right, fe.Margin.Bottom);
            p.Children.Add(children[i]);
        }
        return p;
    }

    public static void FadeIn(UIElement e, double ms = 180)
    {
        e.Visibility = Visibility.Visible;
        e.BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0, 1, TimeSpan.FromMilliseconds(ms)) { EasingFunction = new QuadraticEase() });
    }

    public static void Animate(DependencyObject o, DependencyProperty p, double to, double ms = 200)
    {
        if (o is UIElement u)
            u.BeginAnimation(p, new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
        else if (o is Animatable a)
            a.BeginAnimation(p, new DoubleAnimation(to, TimeSpan.FromMilliseconds(ms)) { EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut } });
    }

    /// <summary>Three little bars bouncing, like a music equaliser. Runs at a low frame rate to stay cheap.</summary>
    public static FrameworkElement Equalizer(Brush fill, double height = 12)
    {
        var row = new StackPanel { Orientation = Orientation.Horizontal, Height = height, VerticalAlignment = VerticalAlignment.Center };
        double[] dur = { 0.45, 0.6, 0.38 };
        for (int i = 0; i < 3; i++)
        {
            var bar = new Border
            {
                Width = 3, Height = height, Background = fill, CornerRadius = new CornerRadius(1.5),
                Margin = new Thickness(i == 0 ? 0 : 2, 0, 0, 0), VerticalAlignment = VerticalAlignment.Bottom,
                RenderTransformOrigin = new Point(0.5, 1),
            };
            var st = new ScaleTransform(1, 0.4);
            bar.RenderTransform = st;
            var anim = new DoubleAnimation(0.25, 1, TimeSpan.FromSeconds(dur[i]))
            {
                AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase(),
                BeginTime = TimeSpan.FromSeconds(i * 0.12),
            };
            Timeline.SetDesiredFrameRate(anim, 24);
            bar.Tag = anim;
            row.Children.Add(bar);
        }
        return row;
    }

    /// <summary>Start or stop an equaliser (stopped ones cost nothing, so the bar can idle).</summary>
    public static void SetEqualizer(FrameworkElement eq, bool on)
    {
        if (eq is not Panel p || (p.Tag as bool?) == on) return;
        p.Tag = on;
        foreach (var child in p.Children)
        {
            if (child is Border { RenderTransform: ScaleTransform st, Tag: DoubleAnimation anim })
                st.BeginAnimation(ScaleTransform.ScaleYProperty, on ? anim : null);
        }
    }

    /// <summary>A rounded image (album cover, app icon).</summary>
    public static Border RoundImage(double size, double radius, Brush placeholder)
    {
        return new Border { Width = size, Height = size, CornerRadius = new CornerRadius(radius), Background = placeholder };
    }

    public static void SetImage(Border b, ImageSource? img, Brush placeholder)
    {
        if (img == null) { b.Background = placeholder; return; }
        var brush = new ImageBrush(img) { Stretch = Stretch.UniformToFill };
        RenderOptions.SetBitmapScalingMode(brush, BitmapScalingMode.HighQuality);
        b.Background = brush;
    }

    /// <summary>The BarDock logo (docs/images/icon.svg), drawn at the given size.</summary>
    public static FrameworkElement Logo(double size)
    {
        var c = new Canvas { Width = 824, Height = 824 };
        void Box(double x, double y, double w, double h, double r, Brush fill)
        {
            var b = new Border { Width = w, Height = h, CornerRadius = new CornerRadius(r), Background = fill };
            Canvas.SetLeft(b, x - 100); Canvas.SetTop(b, y - 100);
            c.Children.Add(b);
        }
        var bg = new LinearGradientBrush(Color.FromRgb(0x2A, 0x31, 0x42), Color.FromRgb(0x11, 0x15, 0x1F), 90);
        var blue = new SolidColorBrush(Color.FromRgb(0x3B, 0x82, 0xF6));
        Brush White(double a) => new SolidColorBrush(Color.FromArgb((byte)(a * 255), 255, 255, 255));
        Box(100, 100, 824, 824, 185, bg);
        Box(200, 220, 624, 44, 22, White(0.9));
        Box(196, 672, 92, 92, 26, White(0.55));
        Box(306, 626, 138, 138, 36, White(0.8));
        Box(462, 560, 204, 204, 52, blue);
        Box(684, 626, 138, 138, 36, White(0.8));
        Box(550, 792, 28, 28, 14, blue);
        return new Viewbox { Width = size, Height = size, Child = c };
    }
}
