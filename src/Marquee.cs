using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace BarDock;

/// <summary>
/// One line of text, the way macOS shows a song that's too long: it fades out at the right edge, and every few
/// seconds slides right to left until it comes round again, then rests. Short text just sits still; so does long
/// text when Windows is set to show fewer animations (then it only fades).
/// </summary>
internal sealed class Marquee : Border
{
    private const double Space = 32, Speed = 28, Rest = 2.5, Fade = 16;

    private readonly TextBlock _a, _b;
    private readonly StackPanel _run = new() { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Left };
    private readonly TranslateTransform _x = new();
    private string _text = "";
    private double _shownFor = -1, _shownWidth = -1;

    public Marquee(Brush fg, double size, FontWeight? weight = null)
    {
        _a = Ui.Text("", fg, size, weight);
        _b = Ui.Text("", fg, size, weight);
        _b.Margin = new Thickness(Space, 0, 0, 0);
        _b.Visibility = Visibility.Collapsed;
        _run.Children.Add(_a);
        _run.Children.Add(_b);
        _run.RenderTransform = _x;
        ClipToBounds = true;
        Child = _run;
        SizeChanged += (_, _) => Update();
        IsVisibleChanged += (_, _) => Update();
    }

    public string Text
    {
        get => _text;
        set
        {
            value ??= "";
            if (value == _text) return;
            _text = value;
            _a.Text = _b.Text = value;
            _shownFor = -1;
            Ui.AutomationName(this, value);
            Dispatcher.BeginInvoke(new Action(Update), System.Windows.Threading.DispatcherPriority.Loaded);
        }
    }

    // The text's own width, however little room there is (the row measures it unconstrained).
    protected override Size MeasureOverride(Size constraint)
    {
        _run.Measure(new Size(double.PositiveInfinity, constraint.Height));
        var d = _a.DesiredSize;
        return new Size(Math.Min(d.Width, constraint.Width), d.Height);
    }

    protected override Size ArrangeOverride(Size final)
    {
        _run.Arrange(new Rect(0, 0, _run.DesiredSize.Width, final.Height));
        return final;
    }

    private void Update()
    {
        double room = ActualWidth, need = _a.DesiredSize.Width;
        if (room <= 0 || !IsVisible) { Stop(); return; }
        if (Math.Abs(need - _shownFor) < 0.5 && Math.Abs(room - _shownWidth) < 0.5) return;
        _shownFor = need; _shownWidth = room;
        if (need <= room + 0.5) { Stop(); OpacityMask = null; return; }

        // Fades out over the last few pixels at the right.
        var mask = new LinearGradientBrush { StartPoint = new Point(0, 0), EndPoint = new Point(1, 0) };
        mask.GradientStops.Add(new GradientStop(Colors.Black, 0));
        mask.GradientStops.Add(new GradientStop(Colors.Black, Math.Max(0, (room - Fade) / room)));
        mask.GradientStops.Add(new GradientStop(Colors.Transparent, 1));
        OpacityMask = mask;

        if (!SystemParameters.ClientAreaAnimation) { Stop(); return; }
        _b.Visibility = Visibility.Visible;
        double dist = need + Space, move = dist / Speed;
        var a = new DoubleAnimationUsingKeyFrames { RepeatBehavior = RepeatBehavior.Forever };
        a.KeyFrames.Add(new DiscreteDoubleKeyFrame(0, KeyTime.FromTimeSpan(TimeSpan.Zero)));
        a.KeyFrames.Add(new DiscreteDoubleKeyFrame(0, KeyTime.FromTimeSpan(TimeSpan.FromSeconds(Rest))));
        a.KeyFrames.Add(new EasingDoubleKeyFrame(-dist, KeyTime.FromTimeSpan(TimeSpan.FromSeconds(Rest + move)),
            new SineEase { EasingMode = EasingMode.EaseInOut }));
        _x.BeginAnimation(TranslateTransform.XProperty, a);
    }

    private void Stop()
    {
        _x.BeginAnimation(TranslateTransform.XProperty, null);
        _x.X = 0;
        _b.Visibility = Visibility.Collapsed;
    }
}
