using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace RustyPreview;

public sealed partial class DriveTrace : UserControl
{
    private double[] samples = [];
    private double peak;

    public DriveTrace() => InitializeComponent();

    internal void Update(string series, string rate, double[] values, double sharedPeak)
    {
        Series.Text = series;
        Rate.Text = rate;
        First.Text = values.Length > 1 ? "Oldest" : "";
        samples = values;
        peak = sharedPeak;
        AutomationProperties.SetName(Plot, $"{series}, {rate}, {samples.Length} intervals. Exact values in interval readings.");
        Draw();
    }

    private void PlotResized(object sender, SizeChangedEventArgs args) => Draw();

    private void Draw()
    {
        if (Plot.ActualWidth <= 6 || samples.Length == 0) return;
        double width = Plot.ActualWidth - 6, height = Plot.ActualHeight - 6;
        var points = new PointCollection();
        for (int i = 0; i < samples.Length; i++)
        {
            double x = samples.Length == 1 ? width : i * width / (samples.Length - 1);
            double y = peak > 0 ? height * (1 - samples[i] / peak) : height;
            points.Add(new Point(3 + x, 3 + y));
        }
        Trace.Points = points;
        Canvas.SetLeft(Latest, points[^1].X - 3);
        Canvas.SetTop(Latest, points[^1].Y - 3);
        Latest.Visibility = Visibility.Visible;
    }
}
