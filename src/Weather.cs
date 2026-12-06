using System;
using System.Collections.Generic;
using System.Globalization;
using System.Net.Http;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Threading;

namespace BarDock;

/// <summary>A place found by name, for the city picker.</summary>
internal sealed record Place(string Name, string? Admin1, string? Country, double Lat, double Lon)
{
    /// <summary>"Amsterdam, North Holland, Netherlands": many places share a name, so show where it is.</summary>
    public string Label
    {
        get
        {
            var parts = new List<string> { Name };
            if (!string.IsNullOrWhiteSpace(Admin1) && Admin1 != Name) parts.Add(Admin1!);
            if (!string.IsNullOrWhiteSpace(Country)) parts.Add(Country!);
            return string.Join(", ", parts);
        }
    }
}

internal sealed record HourForecast(DateTime Time, double Temp, int Code, bool IsDay);
internal sealed record DayForecast(DateOnly Date, double Hi, double Lo, int Code);

/// <summary>The weather as last fetched: now, the next hours and the next days.</summary>
internal sealed class WeatherNow
{
    public double Temp { get; init; }
    public int Code { get; init; }
    public bool IsDay { get; init; }
    public double TodayHi { get; init; }
    public double TodayLo { get; init; }
    public IReadOnlyList<HourForecast> Hours { get; init; } = Array.Empty<HourForecast>();
    public IReadOnlyList<DayForecast> Days { get; init; } = Array.Empty<DayForecast>();
    /// <summary>When BarDock fetched it (this PC's clock).</summary>
    public DateTime Fetched { get; init; }
    /// <summary>The place, units and position it is for, so a changed setting doesn't show old numbers.</summary>
    public string Key { get; init; } = "";
}

/// <summary>
/// The forecast from Open-Meteo (free, no key, data CC BY 4.0). Fetched when started and every 30 minutes,
/// sooner again after a failure. Nothing runs until <see cref="Start"/>, so with weather off it costs nothing.
/// </summary>
internal sealed class WeatherService : IDisposable
{
    private static readonly HttpClient Http = MakeClient();

    private static HttpClient MakeClient()
    {
        var h = new HttpClient { Timeout = TimeSpan.FromSeconds(10) };
        h.DefaultRequestHeaders.UserAgent.ParseAdd("BarDock");
        return h;
    }

    private static readonly TimeSpan Every = TimeSpan.FromMinutes(30);
    // After a failure (no network yet after start or sleep), try again sooner, then back off.
    private static readonly TimeSpan[] Retry = { TimeSpan.FromMinutes(1), TimeSpan.FromMinutes(2), TimeSpan.FromMinutes(5), TimeSpan.FromMinutes(10) };

    private readonly Settings _s;
    private readonly Dispatcher _ui;
    private DispatcherTimer? _timer;
    private int _failures;
    private bool _busy, _again;
    private string? _lastError;

    public WeatherService(Settings s, Dispatcher ui) { _s = s; _ui = ui; }

    /// <summary>The latest forecast for the chosen place, or null while there is none (no place, or not fetched yet).</summary>
    public WeatherNow? Current { get; private set; }

    /// <summary>Raised on the UI thread when <see cref="Current"/> changes.</summary>
    public event Action? Changed;

    public bool Running => _timer != null;

    /// <summary>The last fetch failed (offline, or Open-Meteo didn't answer).</summary>
    public bool Failing => _failures > 0;

    public void Start()
    {
        if (_timer != null) return;
        _timer = new DispatcherTimer(DispatcherPriority.Background, _ui) { Interval = Every };
        _timer.Tick += (_, _) => Refresh();
        _timer.Start();
        Refresh();
    }

    public void Stop()
    {
        _timer?.Stop();
        _timer = null;
    }

    public void Dispose() => Stop();

    /// <summary>Fetch now (also after the place or the units changed in Settings).</summary>
    public void Refresh()
    {
        if (!_ui.CheckAccess()) { _ui.BeginInvoke(new Action(Refresh)); return; }
        if (_timer == null) return;
        string key = KeyOf(_s);
        if (Current != null && Current.Key != key)
        {
            // Another place or unit: the old numbers would be wrong, so hide them until the new ones arrive.
            Current = null;
            Raise();
        }
        if (_s.WeatherLat is not double lat || _s.WeatherLon is not double lon) return;
        if (_busy) { _again = true; return; }
        _busy = true;
        bool f = string.Equals(_s.WeatherUnit, "f", StringComparison.OrdinalIgnoreCase);
        Task.Run(() => FetchAsync(lat, lon, f, key)).ContinueWith(t =>
        {
            _ui.BeginInvoke(new Action(() =>
            {
                _busy = false;
                if (_timer == null) return;
                var now = t.IsCompletedSuccessfully ? t.Result : null;
                if (now != null && now.Key == KeyOf(_s))
                {
                    _failures = 0;
                    _lastError = null;
                    _timer.Interval = Every;
                    Current = now;
                    Raise();
                }
                else if (now == null)
                {
                    // Keep the last good forecast; try again a little sooner.
                    _timer.Interval = Retry[Math.Min(_failures, Retry.Length - 1)];
                    _failures++;
                }
                _timer.Stop();
                _timer.Start();
                if (_again) { _again = false; Refresh(); }
            }));
        }, TaskScheduler.Default);
    }

    private void Raise()
    {
        try { Changed?.Invoke(); } catch (Exception ex) { Log.Write("weather: " + ex.Message); }
    }

    private static string KeyOf(Settings s) =>
        string.Join("|", s.WeatherLat?.ToString("R", CultureInfo.InvariantCulture), s.WeatherLon?.ToString("R", CultureInfo.InvariantCulture), s.WeatherUnit);

    private async Task<WeatherNow?> FetchAsync(double lat, double lon, bool fahrenheit, string key)
    {
        try
        {
            string url = "https://api.open-meteo.com/v1/forecast"
                + "?latitude=" + lat.ToString("0.####", CultureInfo.InvariantCulture)
                + "&longitude=" + lon.ToString("0.####", CultureInfo.InvariantCulture)
                + "&current=temperature_2m,weather_code,is_day"
                + "&hourly=temperature_2m,weather_code,is_day"
                + "&daily=weather_code,temperature_2m_max,temperature_2m_min"
                + "&timezone=auto&forecast_days=6"
                + (fahrenheit ? "&temperature_unit=fahrenheit" : "");
            using var resp = await Http.GetAsync(url).ConfigureAwait(false);
            resp.EnsureSuccessStatusCode();
            await using var stream = await resp.Content.ReadAsStreamAsync().ConfigureAwait(false);
            using var doc = await JsonDocument.ParseAsync(stream).ConfigureAwait(false);
            return Parse(doc.RootElement, key);
        }
        catch (Exception ex)
        {
            // Log each kind of failure once, not every half hour while offline.
            string msg = ex is TaskCanceledException ? "timed out" : ex.GetType().Name + ": " + ex.Message;
            if (msg != _lastError) { _lastError = msg; Log.Write("weather: " + msg); }
            return null;
        }
    }

    private static WeatherNow Parse(JsonElement root, string key)
    {
        var cur = root.GetProperty("current");
        DateTime nowThere = ParseTime(cur.GetProperty("time").GetString());

        var hourly = root.GetProperty("hourly");
        var hTimes = hourly.GetProperty("time");
        var hTemps = hourly.GetProperty("temperature_2m");
        var hCodes = hourly.GetProperty("weather_code");
        hourly.TryGetProperty("is_day", out var hDay);
        var hours = new List<HourForecast>();
        for (int i = 0; i < hTimes.GetArrayLength() && hours.Count < 6; i++)
        {
            var t = ParseTime(hTimes[i].GetString());
            if (t <= nowThere) continue; // the next six whole hours from now
            if (Num(hTemps[i]) is not double temp) continue;
            bool day = hDay.ValueKind != JsonValueKind.Array || (Num(hDay[i]) ?? 1) != 0;
            hours.Add(new HourForecast(t, temp, (int)(Num(hCodes[i]) ?? 0), day));
        }

        var daily = root.GetProperty("daily");
        var dTimes = daily.GetProperty("time");
        var dMax = daily.GetProperty("temperature_2m_max");
        var dMin = daily.GetProperty("temperature_2m_min");
        var dCodes = daily.GetProperty("weather_code");
        var today = DateOnly.FromDateTime(nowThere);
        var days = new List<DayForecast>();
        for (int i = 0; i < dTimes.GetArrayLength() && days.Count < 5; i++)
        {
            if (!DateOnly.TryParseExact(dTimes[i].GetString(), "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out var d)) continue;
            if (d < today) continue;
            if (Num(dMax[i]) is not double hi || Num(dMin[i]) is not double lo) continue;
            days.Add(new DayForecast(d, hi, lo, (int)(Num(dCodes[i]) ?? 0)));
        }

        double temp0 = Num(cur.GetProperty("temperature_2m")) ?? 0;
        return new WeatherNow
        {
            Temp = temp0,
            Code = (int)(Num(cur.GetProperty("weather_code")) ?? 0),
            IsDay = (Num(cur.GetProperty("is_day")) ?? 1) != 0,
            TodayHi = days.Count > 0 ? days[0].Hi : temp0,
            TodayLo = days.Count > 0 ? days[0].Lo : temp0,
            Hours = hours,
            Days = days,
            Fetched = DateTime.Now,
            Key = key,
        };
    }

    private static double? Num(JsonElement e) => e.ValueKind == JsonValueKind.Number ? e.GetDouble() : null;

    private static DateTime ParseTime(string? s) =>
        DateTime.TryParseExact(s, new[] { "yyyy-MM-ddTHH:mm", "yyyy-MM-ddTHH:mm:ss" }, CultureInfo.InvariantCulture, DateTimeStyles.None, out var t) ? t : DateTime.Now;

    // ───────────────────────── finding a place ─────────────────────────

    /// <summary>Up to five places with this name (Open-Meteo's geocoding). Empty when none; throws when offline.</summary>
    public static async Task<List<Place>> SearchPlacesAsync(string name)
    {
        var list = new List<Place>();
        name = name.Trim();
        if (name.Length < 2) return list;
        string lang = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName;
        if (lang.Length != 2) lang = "en";
        string url = "https://geocoding-api.open-meteo.com/v1/search?name=" + Uri.EscapeDataString(name) + "&count=5&language=" + lang + "&format=json";
        using var resp = await Http.GetAsync(url).ConfigureAwait(false);
        resp.EnsureSuccessStatusCode();
        await using var stream = await resp.Content.ReadAsStreamAsync().ConfigureAwait(false);
        using var doc = await JsonDocument.ParseAsync(stream).ConfigureAwait(false);
        if (!doc.RootElement.TryGetProperty("results", out var results) || results.ValueKind != JsonValueKind.Array) return list;
        foreach (var r in results.EnumerateArray())
        {
            if (list.Count >= 5) break;
            if (!r.TryGetProperty("latitude", out var la) || !r.TryGetProperty("longitude", out var lo)) continue;
            if (la.ValueKind != JsonValueKind.Number || lo.ValueKind != JsonValueKind.Number) continue;
            list.Add(new Place(
                Str(r, "name") ?? name,
                Str(r, "admin1"),
                Str(r, "country"),
                Math.Round(la.GetDouble(), 4),
                Math.Round(lo.GetDouble(), 4)));
        }
        return list;
    }

    private static string? Str(JsonElement e, string prop) =>
        e.TryGetProperty(prop, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;

    /// <summary>
    /// Where this PC is, from Windows' location service, rounded to about a kilometre. Asks once (Windows shows
    /// its own prompt the first time); null when location is off, not allowed, or no fix came.
    /// </summary>
    public static async Task<(double lat, double lon)?> CurrentLocationAsync()
    {
        try
        {
            var access = await Windows.Devices.Geolocation.Geolocator.RequestAccessAsync();
            if (access != Windows.Devices.Geolocation.GeolocationAccessStatus.Allowed) return null;
            var geo = new Windows.Devices.Geolocation.Geolocator { DesiredAccuracy = Windows.Devices.Geolocation.PositionAccuracy.Default };
            var pos = await geo.GetGeopositionAsync(TimeSpan.FromMinutes(10), TimeSpan.FromSeconds(15));
            var p = pos.Coordinate.Point.Position;
            return (Math.Round(p.Latitude, 2), Math.Round(p.Longitude, 2));
        }
        catch (Exception ex)
        {
            Log.Write("weather location: " + ex.GetType().Name + ": " + ex.Message);
            return null;
        }
    }

    // ───────────────────────── words and pictures ─────────────────────────

    /// <summary>A short name for a WMO weather code.</summary>
    public static string Describe(int code) => code switch
    {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 or 48 => "Fog",
        51 or 53 or 55 => "Drizzle",
        56 or 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 or 67 => "Freezing rain",
        71 => "Light snow",
        73 => "Snow",
        75 => "Heavy snow",
        77 => "Snow grains",
        80 or 81 => "Showers",
        82 => "Heavy showers",
        85 or 86 => "Snow showers",
        95 => "Thunderstorm",
        96 or 99 => "Thunderstorm, hail",
        _ => "—",
    };

    // 24×24 line drawings, simple enough to read at 16 px.
    private const string CloudLow = "M6.5 19h11a3.5 3.5 0 0 0 0-7h-.3A5.5 5.5 0 0 0 6.6 13.1 3 3 0 0 0 6.5 19z";
    private const string CloudHigh = "M6.5 15h11a3.5 3.5 0 0 0 0-7h-.3A5.5 5.5 0 0 0 6.6 9.1 3 3 0 0 0 6.5 15z";
    private const string SmallCloud = "M10 20h8a3 3 0 0 0 0-6h-.2A4.5 4.5 0 0 0 9.4 15.1 2.5 2.5 0 0 0 10 20z";
    public const string SunIcon = "M12 7.5a4.5 4.5 0 1 0 0 9a4.5 4.5 0 1 0 0-9zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
    public const string MoonIcon = "M19 16A8 8 0 1 1 8 5a10 10 0 0 0 11 11z";
    public const string CloudIcon = CloudLow;
    public const string SunCloudIcon = "M12 8.5A3.5 3.5 0 1 0 8.5 12M8.5 2v1.5M2 8.5h1.5M3.9 3.9l1.1 1.1M13.1 3.9l-1.1 1.1M3.9 13.1l1.1-1.1M15 8.5h1.5" + SmallCloud;
    public const string MoonCloudIcon = "M13 9A5 5 0 1 1 7 3a6 6 0 0 0 6 6z" + SmallCloud;
    public const string RainIcon = CloudHigh + "M8.5 18l-1 3M12.5 18l-1 3M16.5 18l-1 3";
    public const string SnowIcon = CloudHigh + "M8.5 17.5v4M6.5 19.5h4M15.5 17.5v4M13.5 19.5h4";
    public const string FogIcon = CloudHigh + "M4 18.5h16M7 21.5h10";
    public const string StormIcon = CloudHigh + "M12.5 15.5l-2.5 3.5h4l-2.5 3.5";

    /// <summary>The line drawing for a WMO weather code; clear and partly cloudy show a moon at night.</summary>
    public static string IconFor(int code, bool isDay) => code switch
    {
        0 or 1 => isDay ? SunIcon : MoonIcon,
        2 => isDay ? SunCloudIcon : MoonCloudIcon,
        3 => CloudIcon,
        45 or 48 => FogIcon,
        >= 51 and <= 67 => RainIcon,
        >= 80 and <= 82 => RainIcon,
        >= 71 and <= 77 => SnowIcon,
        85 or 86 => SnowIcon,
        >= 95 => StormIcon,
        _ => CloudIcon,
    };

    /// <summary>"7°": rounded, in the units the forecast was fetched in.</summary>
    public static string Deg(double t)
    {
        int n = (int)Math.Round(t, MidpointRounding.AwayFromZero);
        return n.ToString(CultureInfo.CurrentCulture) + "°";
    }

    // ───────────────────────── in the bar ─────────────────────────

    /// <summary>
    /// A small icon and the temperature, for the bar's right pill. Collapsed while there's no forecast.
    /// With <paramref name="onClick"/> it is a bar button (open the weather card from it).
    /// </summary>
    public static FrameworkElement Pill(WeatherService svc, Theme t, Action? onClick = null)
    {
        var fg = Theme.Brush(t.Fg);
        var icon = Icons.Line(SunIcon, 16, fg, 1.6);
        var text = Ui.Text("", fg, 12);
        text.Margin = new Thickness(4, 0, 0, 0);
        var row = Ui.Row(0, icon, text);
        FrameworkElement root = onClick != null ? Ui.Button(row, t, onClick, "Weather") : row;

        void Update()
        {
            var w = svc.Current;
            if (w == null) { root.Visibility = Visibility.Collapsed; return; }
            var geo = Geometry.Parse(IconFor(w.Code, w.IsDay)).Clone();
            geo.Transform = new ScaleTransform(16 / 24.0, 16 / 24.0);
            geo.Freeze();
            icon.Data = geo;
            text.Text = Deg(w.Temp);
            string tip = Describe(w.Code) + ", " + Deg(w.Temp);
            root.ToolTip = tip;
            Ui.AutomationName(root, "Weather: " + tip);
            root.Visibility = Visibility.Visible;
        }

        Action handler = Update;
        root.Loaded += (_, _) => { svc.Changed -= handler; svc.Changed += handler; Update(); };
        root.Unloaded += (_, _) => svc.Changed -= handler;
        Update();
        return root;
    }
}
