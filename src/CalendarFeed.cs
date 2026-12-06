using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Threading;
using Ical.Net;
using Ical.Net.CalendarComponents;
using Ical.Net.DataTypes;
using Ical.Net.Evaluation;

namespace BarDock;

/// <summary>One event (or one time of a repeating event), in this PC's local time.</summary>
/// <param name="End">Exclusive. For all-day events, midnight after the last day.</param>
/// <param name="FeedIndex">Which calendar link it came from (picks its colour).</param>
internal sealed record CalEvent(string Title, DateTime Start, DateTime End, bool AllDay, int FeedIndex);

/// <summary>
/// The calendar links (ICS) as stored in settings: encrypted with Windows' data protection for this user,
/// because a calendar's secret address lets anyone read it.
/// </summary>
internal static class CalendarFeeds
{
    // Ties the encrypted links to BarDock, so other apps' DPAPI data can't be swapped in.
    private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("BarDock calendar feeds");

    /// <summary>The saved links, decrypted. Ones that can't be read (another user's, a damaged file) are left out.</summary>
    public static List<string> Load(Settings s)
    {
        var list = new List<string>();
        foreach (var p in s.CalendarFeedsProtected)
        {
            try
            {
                var plain = Unprotect(Convert.FromBase64String(p));
                if (plain != null) list.Add(Encoding.UTF8.GetString(plain));
            }
            catch (Exception ex) { Log.Write("calendar links: one couldn't be read (" + ex.GetType().Name + ")"); }
        }
        return list;
    }

    /// <summary>Encrypt and store the links, then save the settings.</summary>
    public static void Save(Settings s, List<string> urls)
    {
        var list = new List<string>();
        foreach (var u in urls)
        {
            try
            {
                var enc = Protect(Encoding.UTF8.GetBytes(u));
                if (enc != null) list.Add(Convert.ToBase64String(enc));
            }
            catch (Exception ex) { Log.Write("calendar links: couldn't encrypt one (" + ex.GetType().Name + ")"); }
        }
        s.CalendarFeedsProtected = list;
        s.Save();
    }

    /// <summary>webcal:// is the same feed over https.</summary>
    public static string Normalize(string url)
    {
        url = url.Trim();
        if (url.StartsWith("webcals://", StringComparison.OrdinalIgnoreCase)) return "https://" + url[10..];
        if (url.StartsWith("webcal://", StringComparison.OrdinalIgnoreCase)) return "https://" + url[9..];
        return url;
    }

    /// <summary>A link someone may paste: an absolute http(s) or webcal address.</summary>
    public static bool IsValid(string url)
    {
        return Uri.TryCreate(Normalize(url), UriKind.Absolute, out var u)
            && (u.Scheme == Uri.UriSchemeHttps || u.Scheme == Uri.UriSchemeHttp)
            && u.Host.Length > 0;
    }

    /// <summary>"calendar.google.com/…ab12": enough to tell links apart without showing the secret part.</summary>
    public static string Mask(string url)
    {
        if (!Uri.TryCreate(Normalize(url), UriKind.Absolute, out var u)) return "…";
        string tail = url.TrimEnd('/');
        int dot = tail.LastIndexOf('.');
        if (dot > tail.Length - 6 && dot > 0) tail = tail[..dot]; // drop ".ics"
        tail = tail.Length >= 4 ? tail[^4..] : "";
        return u.Host + "/…" + tail;
    }

    // ── DPAPI (CryptProtectData), for this Windows user ──

    [StructLayout(LayoutKind.Sequential)]
    private struct DataBlob { public int Size; public IntPtr Data; }

    private const int CRYPTPROTECT_UI_FORBIDDEN = 0x1;

    [DllImport("crypt32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool CryptProtectData(ref DataBlob dataIn, string? description, ref DataBlob entropy, IntPtr reserved, IntPtr prompt, int flags, out DataBlob dataOut);

    [DllImport("crypt32.dll", SetLastError = true)]
    private static extern bool CryptUnprotectData(ref DataBlob dataIn, IntPtr description, ref DataBlob entropy, IntPtr reserved, IntPtr prompt, int flags, out DataBlob dataOut);

    [DllImport("kernel32.dll")]
    private static extern IntPtr LocalFree(IntPtr mem);

    private static byte[]? Protect(byte[] data) => Run(data, true);
    private static byte[]? Unprotect(byte[] data) => Run(data, false);

    private static byte[]? Run(byte[] data, bool protect)
    {
        var input = new DataBlob { Size = data.Length, Data = Marshal.AllocHGlobal(Math.Max(1, data.Length)) };
        var entropy = new DataBlob { Size = Entropy.Length, Data = Marshal.AllocHGlobal(Entropy.Length) };
        var output = default(DataBlob);
        try
        {
            Marshal.Copy(data, 0, input.Data, data.Length);
            Marshal.Copy(Entropy, 0, entropy.Data, Entropy.Length);
            bool ok = protect
                ? CryptProtectData(ref input, "BarDock", ref entropy, IntPtr.Zero, IntPtr.Zero, CRYPTPROTECT_UI_FORBIDDEN, out output)
                : CryptUnprotectData(ref input, IntPtr.Zero, ref entropy, IntPtr.Zero, IntPtr.Zero, CRYPTPROTECT_UI_FORBIDDEN, out output);
            if (!ok) throw new InvalidOperationException("DPAPI error " + Marshal.GetLastWin32Error());
            var result = new byte[output.Size];
            Marshal.Copy(output.Data, result, 0, output.Size);
            return result;
        }
        finally
        {
            // Wipe the plain text we copied into unmanaged memory before freeing it.
            if (input.Data != IntPtr.Zero)
            {
                Marshal.Copy(new byte[data.Length], 0, input.Data, data.Length);
                Marshal.FreeHGlobal(input.Data);
            }
            if (entropy.Data != IntPtr.Zero) Marshal.FreeHGlobal(entropy.Data);
            if (output.Data != IntPtr.Zero) LocalFree(output.Data);
        }
    }
}

/// <summary>
/// Events from the calendar links in settings (Google's secret iCal address, Outlook's published ICS link…).
/// Windows' own calendar can't be read by an app like BarDock, so links are the way in.
/// Downloads every link when started and every 20 minutes, reads them on a background thread (they can be
/// several MB) and keeps the events from a week ago to six weeks ahead.
/// </summary>
internal sealed class CalendarFeed : IDisposable
{
    private static readonly HttpClient Http = MakeClient();

    private static HttpClient MakeClient()
    {
        var handler = new HttpClientHandler { AutomaticDecompression = DecompressionMethods.All };
        var h = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(45) };
        h.DefaultRequestHeaders.UserAgent.ParseAdd("BarDock");
        return h;
    }

    public const int DaysBack = 7, DaysAhead = 42;
    private static readonly TimeSpan Every = TimeSpan.FromMinutes(20);

    /// <summary>What we know of one link: its events and what the server said last time (to skip unchanged downloads).</summary>
    private sealed class FeedState
    {
        public List<CalEvent> Events = new();
        public string? ETag;
        public DateTimeOffset? LastModified;
        public DateOnly WindowStart;
    }

    private readonly Settings _s;
    private readonly Dispatcher _ui;
    private DispatcherTimer? _timer;
    private CancellationTokenSource? _cts;
    private bool _busy, _again;
    private Dictionary<string, FeedState> _feeds = new();          // only touched by the one running refresh
    private readonly HashSet<string> _logged = new();                // errors already in the log
    private Dictionary<DateOnly, List<CalEvent>> _byDay = new();     // UI thread

    public CalendarFeed(Settings s, Dispatcher ui) { _s = s; _ui = ui; }

    /// <summary>Raised on the UI thread when the events changed.</summary>
    public event Action? Changed;

    /// <summary>How many links are set (some may have failed to load).</summary>
    public int FeedCount { get; private set; }

    /// <summary>When the last refresh finished, or null before the first.</summary>
    public DateTime? Updated { get; private set; }

    public void Start()
    {
        if (_timer != null) return;
        _cts = new CancellationTokenSource();
        _timer = new DispatcherTimer(DispatcherPriority.Background, _ui) { Interval = Every };
        _timer.Tick += (_, _) => Refresh();
        _timer.Start();
        Refresh();
    }

    public void Stop()
    {
        _timer?.Stop();
        _timer = null;
        try { _cts?.Cancel(); } catch { }
        _cts?.Dispose();
        _cts = null;
    }

    public void Dispose() => Stop();

    /// <summary>The events on a day, all-day ones first, then by start time.</summary>
    public IReadOnlyList<CalEvent> On(DateOnly day) =>
        _byDay.TryGetValue(day, out var list) ? list : Array.Empty<CalEvent>();

    /// <summary>Whether anything is on that day (for the dots in the month).</summary>
    public bool HasEvents(DateOnly day) => _byDay.ContainsKey(day);

    /// <summary>Download and read the links now (also after they changed in Settings).</summary>
    public void Refresh()
    {
        if (!_ui.CheckAccess()) { _ui.BeginInvoke(new Action(Refresh)); return; }
        if (_timer == null || _cts == null) return;
        if (_busy) { _again = true; return; }
        _busy = true;
        var urls = CalendarFeeds.Load(_s).Select(CalendarFeeds.Normalize).ToList();
        FeedCount = urls.Count;
        var token = _cts.Token;
        var today = DateOnly.FromDateTime(DateTime.Now);
        Task.Run(() => LoadAllAsync(urls, today, token), token).ContinueWith(t =>
        {
            _ui.BeginInvoke(new Action(() =>
            {
                _busy = false;
                if (_timer == null) return;
                if (t.IsCompletedSuccessfully)
                {
                    _byDay = t.Result;
                    Updated = DateTime.Now;
                    try { Changed?.Invoke(); } catch (Exception ex) { Log.Write("calendar: " + ex.Message); }
                }
                if (_again) { _again = false; Refresh(); }
            }));
        }, TaskScheduler.Default);
    }

    private async Task<Dictionary<DateOnly, List<CalEvent>>> LoadAllAsync(List<string> urls, DateOnly today, CancellationToken token)
    {
        var next = new Dictionary<string, FeedState>();
        var all = new List<CalEvent>();
        for (int i = 0; i < urls.Count; i++)
        {
            token.ThrowIfCancellationRequested();
            string url = urls[i];
            if (next.ContainsKey(url)) continue; // the same link twice
            if (!_feeds.TryGetValue(url, out var st)) st = new FeedState();
            next[url] = st;
            try
            {
                await LoadOneAsync(url, i, st, today, token).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (token.IsCancellationRequested) { throw; }
            catch (Exception ex)
            {
                // Keep what this link gave last time. Never log the link itself: it's a secret address.
                string why = ex switch
                {
                    TaskCanceledException => "timed out",
                    HttpRequestException h when h.StatusCode is HttpStatusCode code => "the server said " + (int)code + " " + code,
                    HttpRequestException h => "couldn't connect (" + (h.HttpRequestError) + ")",
                    _ => "couldn't read it (" + ex.GetType().Name + ")",
                };
                Note("calendar link " + (i + 1) + ": " + why);
            }
            // Its colour follows its place in the list, even when the list changed since it loaded.
            foreach (var e in st.Events) all.Add(e.FeedIndex == i ? e : e with { FeedIndex = i });
        }
        _feeds = next;
        return ByDay(all, today);
    }

    private async Task LoadOneAsync(string url, int index, FeedState st, DateOnly today, CancellationToken token)
    {
        var windowStart = today.AddDays(-DaysBack);
        using var req = new HttpRequestMessage(HttpMethod.Get, url);
        // Unchanged since last time and the same days wanted: the server can answer "not modified".
        bool sameWindow = st.WindowStart == windowStart && st.Events.Count > 0;
        if (sameWindow && st.ETag != null) req.Headers.TryAddWithoutValidation("If-None-Match", st.ETag);
        if (sameWindow && st.LastModified is { } lm) req.Headers.IfModifiedSince = lm;
        using var resp = await Http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, token).ConfigureAwait(false);
        if (resp.StatusCode == HttpStatusCode.NotModified && sameWindow) return;
        resp.EnsureSuccessStatusCode();
        string text = await resp.Content.ReadAsStringAsync(token).ConfigureAwait(false);
        var events = Parse(text, index, windowStart, today.AddDays(DaysAhead + 1), token);
        st.Events = events;
        st.ETag = resp.Headers.ETag?.ToString();
        st.LastModified = resp.Content.Headers.LastModified;
        st.WindowStart = windowStart;
    }

    // ───────────────────────── reading ICS ─────────────────────────

    private static int _tzSetup;

    /// <summary>
    /// Time zones Ical.Net doesn't know (Outlook's "Customized Time Zone", say) count as this PC's own,
    /// instead of losing the event.
    /// </summary>
    private void SetupTimeZones()
    {
        if (Interlocked.Exchange(ref _tzSetup, 1) == 1) return;
        var standard = TimeZoneResolvers.Default;
        // Remembered, so a big feed doesn't look up (and fail on) the same name thousands of times.
        var known = new System.Collections.Concurrent.ConcurrentDictionary<string, NodaTime.DateTimeZone>(StringComparer.Ordinal);
        TimeZoneResolvers.TimeZoneResolver = id => known.GetOrAdd(id, name =>
        {
            try { return standard(name); }
            catch
            {
                Note("calendar: a time zone wasn't recognised; its events are shown in local time");
                try { return NodaTime.DateTimeZoneProviders.Bcl.GetSystemDefault(); }
                catch { return NodaTime.DateTimeZone.Utc; }
            }
        });
    }

    private List<CalEvent> Parse(string ics, int index, DateOnly fromDay, DateOnly toDay, CancellationToken token)
    {
        SetupTimeZones();
        var result = new List<CalEvent>();
        DateTime from = fromDay.ToDateTime(TimeOnly.MinValue), to = toDay.ToDateTime(TimeOnly.MinValue);
        // A day either side, in UTC, so time zones can't push anything out; the exact cut is below.
        var calFrom = new CalDateTime(from.ToUniversalTime().AddDays(-1), CalDateTime.UtcTzId);
        var calTo = new CalDateTime(to.ToUniversalTime().AddDays(1), CalDateTime.UtcTzId);
        // Stop odd rules that never produce a date (the 31st of February) instead of searching forever.
        var options = new EvaluationOptions { MaxUnmatchedIncrementsLimit = 2000 };
        int failed = 0;

        foreach (var cal in CalendarCollection.Load(new StringReader(ics)))
        {
            var events = cal.Events.ToList();

            // A changed time of a repeating event (RECURRENCE-ID) replaces that time in the series.
            // If it was changed more than once, the highest SEQUENCE wins.
            var overrides = new Dictionary<(string, DateTime), CalendarEvent>();
            foreach (var ev in events)
            {
                if (RecurrenceOf(ev) is not { } rid || ev.Uid == null) continue;
                var key = (ev.Uid, rid.Value);
                if (!overrides.TryGetValue(key, out var had) || ev.Sequence >= had.Sequence) overrides[key] = ev;
            }

            foreach (var ev in events)
            {
                token.ThrowIfCancellationRequested();
                try
                {
                    if (ev.Start == null) continue;
                    var rid = RecurrenceOf(ev);
                    bool isOverride = rid != null && ev.Uid != null;
                    if (isOverride && !ReferenceEquals(overrides[(ev.Uid!, rid!.Value)], ev)) continue;
                    if (!ev.IsActive) continue; // cancelled (a cancelled change removes that time too)
                    string title = string.IsNullOrWhiteSpace(ev.Summary) ? "(No title)" : ev.Summary.Trim();
                    foreach (var occ in ev.GetOccurrences(calFrom, options).TakeWhileBefore(calTo))
                    {
                        if (!isOverride && ev.Uid != null && overrides.ContainsKey((ev.Uid, occ.Period.StartTime.Value))) continue;
                        var e = Convert(occ.Period, title, index);
                        if (e != null && e.End > from && e.Start < to) result.Add(e);
                    }
                }
                catch (OperationCanceledException) { throw; }
                catch (Exception) { failed++; }
            }
        }
        if (failed > 0) Note("calendar link " + (index + 1) + ": " + failed + " event(s) couldn't be read and were skipped");
        return result;
    }

    /// <summary>The RECURRENCE-ID: which time of the series this changed copy replaces.</summary>
    private static CalDateTime? RecurrenceOf(CalendarEvent ev) => ev.RecurrenceIdentifier?.StartTime;

    private static CalEvent? Convert(Period p, string title, int index)
    {
        var s = p.StartTime;
        var e = p.EffectiveEndTime;
        if (!s.HasTime)
        {
            // All day: the dates are the same everywhere, so no time zone conversion.
            var start = s.Date.ToDateTime(TimeOnly.MinValue);
            var end = e != null ? e.Date.ToDateTime(TimeOnly.MinValue) : start.AddDays(1);
            if (end <= start) end = start.AddDays(1);
            return new CalEvent(title, start, end, true, index);
        }
        var ls = Local(s);
        var le = e != null ? Local(e) : ls;
        if (le < ls) le = ls;
        return new CalEvent(title, ls, le, false, index);
    }

    /// <summary>To this PC's time. Times without a zone ("floating") already are local.</summary>
    private static DateTime Local(CalDateTime t) =>
        t.IsFloating ? DateTime.SpecifyKind(t.Value, DateTimeKind.Local) : t.AsUtc.ToLocalTime();

    /// <summary>Each event under every day it covers, each day sorted.</summary>
    private static Dictionary<DateOnly, List<CalEvent>> ByDay(List<CalEvent> all, DateOnly today)
    {
        var first = today.AddDays(-DaysBack);
        var last = today.AddDays(DaysAhead);
        var map = new Dictionary<DateOnly, List<CalEvent>>();
        foreach (var e in all)
        {
            var d0 = DateOnly.FromDateTime(e.Start);
            // The end is exclusive: an event to midnight doesn't show on the next day.
            var endLast = e.End > e.Start ? e.End.AddTicks(-1) : e.Start;
            var d1 = DateOnly.FromDateTime(endLast);
            if (d0 < first) d0 = first;
            if (d1 > last) d1 = last;
            for (var d = d0; d <= d1; d = d.AddDays(1))
            {
                if (!map.TryGetValue(d, out var list)) map[d] = list = new List<CalEvent>();
                list.Add(e);
            }
        }
        foreach (var list in map.Values)
            list.Sort((a, b) =>
            {
                if (a.AllDay != b.AllDay) return a.AllDay ? -1 : 1;
                int c = a.Start.CompareTo(b.Start);
                if (c != 0) return c;
                c = a.End.CompareTo(b.End);
                return c != 0 ? c : string.Compare(a.Title, b.Title, StringComparison.CurrentCultureIgnoreCase);
            });
        return map;
    }

    /// <summary>Log a problem once, not every 20 minutes.</summary>
    private void Note(string msg)
    {
        lock (_logged)
        {
            if (!_logged.Add(msg)) return;
        }
        Log.Write(msg);
    }
}
