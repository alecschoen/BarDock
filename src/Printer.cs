using System;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Net.Security;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.Authentication;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Threading;

namespace BarDock;

/// <summary>A 3D printer on the local network whose print BarDock shows in the clock island.</summary>
internal sealed class PrinterSettings
{
    public string Kind { get; set; } = "bambu";      // bambu | moonraker | octoprint
    /// <summary>IP or host name on the local network (Moonraker and OctoPrint may add a port, e.g. 192.168.1.20:7125).</summary>
    public string Host { get; set; } = "";
    /// <summary>Bambu: the printer's serial number.</summary>
    public string Serial { get; set; } = "";
    /// <summary>Bambu: the LAN access code; OctoPrint (and Moonraker, if it asks for one): the API key.
    /// Encrypted for this Windows user, so it is never stored in plain text.</summary>
    public string SecretProtected { get; set; } = "";
    /// <summary>Shown in the card; empty means "3D printer".</summary>
    public string Name { get; set; } = "";

    [JsonIgnore] public string Secret
    {
        get => Unprotect(SecretProtected);
        set => SecretProtected = Protect(value);
    }

    [JsonIgnore] public string DisplayName => string.IsNullOrWhiteSpace(Name) ? "3D printer" : Name.Trim();

    // Windows' data protection (DPAPI): only this user on this PC can read it back.
    private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("BarDock printer");
    private const int UiForbidden = 0x1;
    private static bool _unprotectLogged;

    [StructLayout(LayoutKind.Sequential)]
    private struct DataBlob { public int Size; public IntPtr Data; }

    [DllImport("crypt32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool CryptProtectData(ref DataBlob dataIn, string? description, ref DataBlob entropy,
        IntPtr reserved, IntPtr prompt, int flags, out DataBlob dataOut);

    [DllImport("crypt32.dll", SetLastError = true)]
    private static extern bool CryptUnprotectData(ref DataBlob dataIn, IntPtr description, ref DataBlob entropy,
        IntPtr reserved, IntPtr prompt, int flags, out DataBlob dataOut);

    [DllImport("kernel32.dll")] private static extern IntPtr LocalFree(IntPtr mem);

    private static string Protect(string? plain)
    {
        if (string.IsNullOrEmpty(plain)) return "";
        var data = Encoding.UTF8.GetBytes(plain);
        try { return Convert.ToBase64String(Dpapi(data, protect: true)); }
        catch (Exception ex) { Log.Write("printer: couldn't encrypt the access code: " + ex.Message); return ""; }
        finally { Array.Clear(data); }
    }

    private static string Unprotect(string stored)
    {
        if (string.IsNullOrEmpty(stored)) return "";
        try
        {
            var data = Dpapi(Convert.FromBase64String(stored), protect: false);
            try { return Encoding.UTF8.GetString(data); }
            finally { Array.Clear(data); }
        }
        catch (Exception ex)
        {
            // Saved by another Windows user or on another PC: it has to be entered again.
            if (!_unprotectLogged) { _unprotectLogged = true; Log.Write("printer: couldn't read the saved access code: " + ex.Message); }
            return "";
        }
    }

    private static unsafe byte[] Dpapi(byte[] input, bool protect)
    {
        fixed (byte* pIn = input, pEnt = Entropy)
        {
            var inBlob = new DataBlob { Size = input.Length, Data = (IntPtr)pIn };
            var entBlob = new DataBlob { Size = Entropy.Length, Data = (IntPtr)pEnt };
            DataBlob outBlob;
            bool ok = protect
                ? CryptProtectData(ref inBlob, "BarDock printer", ref entBlob, IntPtr.Zero, IntPtr.Zero, UiForbidden, out outBlob)
                : CryptUnprotectData(ref inBlob, IntPtr.Zero, ref entBlob, IntPtr.Zero, IntPtr.Zero, UiForbidden, out outBlob);
            if (!ok) throw new Win32Exception(Marshal.GetLastWin32Error());
            try
            {
                var r = new byte[outBlob.Size];
                Marshal.Copy(outBlob.Data, r, 0, r.Length);
                return r;
            }
            finally
            {
                if (!protect) new Span<byte>((void*)outBlob.Data, outBlob.Size).Clear();
                LocalFree(outBlob.Data);
            }
        }
    }
}

/// <summary>What the printer is doing, as last heard. A new object each time it changes.</summary>
internal sealed class PrintStatus
{
    /// <summary>BarDock is talking to the printer. When false, Error says why (or it hasn't connected yet).</summary>
    public bool Connected;
    /// <summary>A job is under way, paused or not.</summary>
    public bool Printing;
    public bool Paused;
    /// <summary>The last job finished (or failed / was stopped). Stays set until the next job starts.</summary>
    public bool Finished;
    public bool Failed;
    public string JobName = "";
    /// <summary>0 to 100.</summary>
    public double Percent;
    public TimeSpan? Remaining;
    public int? Layer, TotalLayers;
    public double? Nozzle, NozzleTarget, Bed, BedTarget;
    /// <summary>Short and user-facing, e.g. "Wrong access code" or "Can't reach 192.168.1.20".</summary>
    public string? Error;

    public PrintStatus Clone() => (PrintStatus)MemberwiseClone();

    public bool SameAs(PrintStatus o) =>
        Connected == o.Connected && Printing == o.Printing && Paused == o.Paused && Finished == o.Finished && Failed == o.Failed
        && JobName == o.JobName && Percent == o.Percent && Remaining == o.Remaining && Layer == o.Layer && TotalLayers == o.TotalLayers
        && Nozzle == o.Nozzle && NozzleTarget == o.NozzleTarget && Bed == o.Bed && BedTarget == o.BedTarget && Error == o.Error;
}

/// <summary>
/// Follows a 3D printer on the local network: a Bambu Lab printer over its MQTT service (TLS, port 8883),
/// or Klipper (Moonraker) and OctoPrint over HTTP. Nothing runs until Start; Dispose stops everything.
/// </summary>
internal sealed class PrinterWatcher : IDisposable
{
    private enum Phase { Idle, Printing, Paused, Finished, Failed }

    /// <summary>One reading from any kind of printer, before "finished stays finished" is applied.</summary>
    private sealed class Reading
    {
        public Phase Phase;
        public string Job = "";
        public double Percent;
        public TimeSpan? Remaining;
        public int? Layer, TotalLayers;
        public double? Nozzle, NozzleTarget, Bed, BedTarget;
    }

    /// <summary>A problem worth telling the user about, already worded for them.</summary>
    private sealed class PrinterException : Exception { public PrinterException(string msg) : base(msg) { } }

    private static class Web
    {
        // Created the first time a Moonraker or OctoPrint printer is used.
        public static readonly HttpClient Client = Make();
        private static HttpClient Make()
        {
            var h = new HttpClient(new SocketsHttpHandler
            {
                ConnectTimeout = TimeSpan.FromSeconds(5),
                PooledConnectionLifetime = TimeSpan.FromMinutes(5),
            }) { Timeout = TimeSpan.FromSeconds(5) };
            h.DefaultRequestHeaders.UserAgent.ParseAdd("BarDock");
            return h;
        }
    }

    private const string PushAll = "{\"pushing\":{\"sequence_id\":\"0\",\"command\":\"pushall\"}}";

    private readonly PrinterSettings _settings;
    private readonly Dispatcher _ui;
    private CancellationTokenSource? _cts;
    private volatile bool _disposed;
    private string _kind = "", _host = "", _serial = "", _secret = "", _base = "";
    private volatile Mqtt? _mqtt;
    private readonly SemaphoreSlim _wake = new(0);

    // Owned by the background loop.
    private PrintStatus _last = new();
    private Phase? _ended;           // Finished or Failed, until the next job starts
    private bool _octoActive;
    private volatile bool _gotReport;
    private volatile string? _abortReason;

    private readonly object _logGate = new();
    private string? _logged;

    /// <summary>The last known state; never null. Replaced (not changed) on the UI thread.</summary>
    public PrintStatus Status { get; private set; } = new();
    /// <summary>Status changed (on the UI thread).</summary>
    public event Action? Changed;

    public PrinterWatcher(PrinterSettings s, Dispatcher ui) { _settings = s; _ui = ui; }

    public void Start()
    {
        if (_disposed || _cts != null) return;
        _kind = (_settings.Kind ?? "").Trim().ToLowerInvariant();
        _host = (_settings.Host ?? "").Trim();
        _serial = (_settings.Serial ?? "").Trim();
        _secret = _settings.Secret.Trim();
        _base = BaseUrl(_host);
        _cts = new CancellationTokenSource();
        var ct = _cts.Token;
        _ = Task.Run(() => RunAsync(ct));
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        try { _cts?.Cancel(); } catch { }
        _mqtt?.Close();
    }

    public Task PauseAsync() => CommandAsync("pause");
    public Task ResumeAsync() => CommandAsync("resume");
    public Task StopAsync() => CommandAsync("stop");

    /// <summary>For "Test connection": null when the printer answers, otherwise what's wrong.</summary>
    public static async Task<string?> TestAsync(PrinterSettings s, CancellationToken ct)
    {
        string kind = (s.Kind ?? "").Trim().ToLowerInvariant();
        string host = (s.Host ?? "").Trim();
        string serial = (s.Serial ?? "").Trim();
        string secret = s.Secret.Trim();
        try
        {
            string? missing = Missing(kind, host, serial, secret);
            if (missing != null) return missing;
            if (kind == "bambu") await TestBambuAsync(host, serial, secret, ct);
            else await ReadHttpAsync(kind, BaseUrl(host), secret, false, ct);
            return null;
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { return "Cancelled"; }
        catch (Exception ex) { return Describe(ex, kind, host); }
    }

    // ---- shared ----

    private async Task RunAsync(CancellationToken ct)
    {
        try
        {
            string? missing = Missing(_kind, _host, _serial, _secret);
            if (missing != null) { PublishError(missing, null); return; }
            if (_kind == "bambu") await RunBambuAsync(ct);
            else await RunHttpAsync(ct);
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { }
        catch (Exception ex) { Log.Write("printer: " + ex.GetType().Name + ": " + ex.Message); }
    }

    private static string? Missing(string kind, string host, string serial, string secret)
    {
        if (kind is not ("bambu" or "moonraker" or "octoprint")) return "Choose the kind of printer";
        if (host.Length == 0) return "Enter the printer's address";
        if (kind != "bambu" && !Uri.TryCreate(BaseUrl(host), UriKind.Absolute, out _)) return "That address doesn't look right";
        if (kind == "bambu" && serial.Length == 0) return "Enter the printer's serial number";
        if (kind == "bambu" && secret.Length == 0) return "Enter the printer's access code";
        if (kind == "octoprint" && secret.Length == 0) return "Enter OctoPrint's API key";
        return null;
    }

    private static string BaseUrl(string host)
    {
        host = host.Trim().TrimEnd('/');
        return host.Contains("://", StringComparison.Ordinal) ? host : "http://" + host;
    }

    private void Publish(Reading r)
    {
        bool active = r.Phase is Phase.Printing or Phase.Paused;
        if (active) _ended = null;
        else if (r.Phase is Phase.Finished or Phase.Failed) _ended = r.Phase;

        var s = new PrintStatus
        {
            Connected = true,
            Printing = active,
            Paused = r.Phase == Phase.Paused,
            Finished = _ended == Phase.Finished,
            Failed = _ended == Phase.Failed,
            JobName = r.Job,
            Percent = Math.Clamp(r.Percent, 0, 100),
            Remaining = active ? r.Remaining : null,
            Layer = r.Layer,
            TotalLayers = r.TotalLayers,
            Nozzle = r.Nozzle, NozzleTarget = r.NozzleTarget, Bed = r.Bed, BedTarget = r.BedTarget,
        };
        // After a job the printer may forget its name and progress (Klipper does on a reset): keep showing them.
        if (!active && _ended != null && s.JobName.Length == 0) { s.JobName = _last.JobName; s.Percent = _last.Percent; s.Layer ??= _last.Layer; s.TotalLayers ??= _last.TotalLayers; }
        if (_ended == Phase.Finished) s.Percent = 100;
        if (!active && _ended == null) { s.Layer = null; s.TotalLayers = null; }
        Post(s);
    }

    private void PublishError(string msg, Exception? ex)
    {
        var s = _last.Clone();
        s.Connected = false;
        s.Printing = false;
        s.Paused = false;
        s.Remaining = null;
        s.Error = msg;
        Post(s);
        LogOnce(msg, ex);
    }

    private void Post(PrintStatus s)
    {
        if (_disposed) return;
        _last = s;
        try
        {
            _ui.BeginInvoke(new Action(() =>
            {
                if (_disposed || Status.SameAs(s)) return;
                Status = s;
                Changed?.Invoke();
            }));
        }
        catch { }
    }

    private void LogOnce(string msg, Exception? ex)
    {
        lock (_logGate)
        {
            if (msg == _logged) return;
            _logged = msg;
        }
        string detail = ex == null || ex is PrinterException ? "" : $" ({ex.GetType().Name}: {ex.Message.TrimEnd('.')})";
        Log.Write("printer: " + msg + detail);
    }

    private void Connected() { lock (_logGate) _logged = null; }

    private static string Describe(Exception ex, string kind, string host)
    {
        string brand = kind == "octoprint" ? "OctoPrint" : kind == "moonraker" ? "Moonraker" : "a Bambu Lab printer";
        switch (ex)
        {
            case PrinterException p: return p.Message;
            case HttpRequestException h when h.StatusCode is HttpStatusCode code:
                return code switch
                {
                    HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden => kind == "octoprint"
                        ? "Wrong API key"
                        : "Moonraker wants an API key (or add this PC to its trusted clients)",
                    HttpStatusCode.NotFound => $"{host} doesn't look like {brand}",
                    HttpStatusCode.ServiceUnavailable when kind == "moonraker" => "Klipper isn't ready",
                    _ => $"{host} answered {(int)code} {code}",
                };
            case HttpRequestException h when h.HttpRequestError == HttpRequestError.NameResolutionError:
                return $"Can't find {host}";
            case HttpRequestException h when h.InnerException is SocketException se:
                return Describe(se, kind, host);
            case HttpRequestException:
                return $"Can't reach {host}";
            case SocketException se:
                return se.SocketErrorCode switch
                {
                    SocketError.HostNotFound or SocketError.NoData or SocketError.TryAgain => $"Can't find {host}",
                    SocketError.ConnectionRefused => $"{host} refused the connection",
                    _ => $"Can't reach {host}",
                };
            case AuthenticationException:
                return $"Couldn't make a secure connection to {host}";
            case OperationCanceledException or TimeoutException:
                return $"{host} didn't answer";
            case JsonException or InvalidDataException:
                return $"{host} sent something unexpected";
            case IOException:
                return $"Lost the connection to {host}";
            default:
                return ex.Message.TrimEnd('.');
        }
    }

    private async Task CommandAsync(string what)
    {
        var cts = _cts;
        if (_disposed || cts == null) return;
        var ct = cts.Token;
        try
        {
            switch (_kind)
            {
                case "bambu":
                    var m = _mqtt;
                    if (m == null) { Log.Write($"printer {what}: not connected"); return; }
                    await m.PublishAsync($"device/{_serial}/request",
                        $"{{\"print\":{{\"sequence_id\":\"0\",\"command\":\"{what}\",\"param\":\"\"}}}}", ct);
                    break;
                case "moonraker":
                    await PostAsync(_base + "/printer/print/" + (what == "stop" ? "cancel" : what), null, _secret, ct);
                    break;
                case "octoprint":
                    await PostAsync(_base + "/api/job",
                        what == "stop" ? "{\"command\":\"cancel\"}" : $"{{\"command\":\"pause\",\"action\":\"{what}\"}}", _secret, ct);
                    break;
            }
            if (_wake.CurrentCount == 0) _wake.Release();
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { }
        catch (Exception ex) { Log.Write($"printer {what}: {Describe(ex, _kind, _host)}"); }
    }

    // ---- Moonraker and OctoPrint ----

    private async Task RunHttpAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            bool active = false;
            try
            {
                var r = await ReadHttpAsync(_kind, _base, _secret, _octoActive, ct);
                if (_kind == "octoprint") _octoActive = r.Phase is Phase.Printing or Phase.Paused;
                active = r.Phase is Phase.Printing or Phase.Paused;
                Publish(r);
                Connected();
            }
            catch (OperationCanceledException) when (ct.IsCancellationRequested) { return; }
            catch (Exception ex) { PublishError(Describe(ex, _kind, _host), ex); }
            try { await _wake.WaitAsync(TimeSpan.FromSeconds(active ? 5 : 30), ct); }
            catch (OperationCanceledException) { return; }
        }
    }

    private static Task<Reading> ReadHttpAsync(string kind, string baseUrl, string secret, bool octoWasActive, CancellationToken ct) =>
        kind == "octoprint" ? ReadOctoPrintAsync(baseUrl, secret, octoWasActive, ct) : ReadMoonrakerAsync(baseUrl, secret, ct);

    private static async Task<Reading> ReadMoonrakerAsync(string baseUrl, string secret, CancellationToken ct)
    {
        using var doc = await GetJsonAsync(baseUrl + "/printer/objects/query?print_stats&display_status&extruder&heater_bed&virtual_sdcard", secret, ct);
        var st = Child(Child(doc.RootElement, "result"), "status");
        if (st.ValueKind != JsonValueKind.Object) throw new InvalidDataException("no status");
        var ps = Child(st, "print_stats");
        var r = new Reading
        {
            Phase = (Text(ps, "state") ?? "").ToLowerInvariant() switch
            {
                "printing" => Phase.Printing,
                "paused" => Phase.Paused,
                "complete" => Phase.Finished,
                "error" or "cancelled" => Phase.Failed,
                _ => Phase.Idle,
            },
            Job = CleanName(Text(ps, "filename")),
        };
        // Slicers that send M73 fill display_status; otherwise go by how far through the file it is.
        double p = Num(Child(st, "display_status"), "progress") ?? 0;
        if (p <= 0) p = Num(Child(st, "virtual_sdcard"), "progress") ?? 0;
        r.Percent = p * 100;
        double took = Num(ps, "print_duration") ?? 0;
        if (p > 0.005 && took > 0) r.Remaining = TimeSpan.FromSeconds(took * (1 - p) / p);
        var info = Child(ps, "info");
        r.Layer = Int(info, "current_layer");
        r.TotalLayers = Int(info, "total_layer");
        if (r.TotalLayers is <= 0) { r.Layer = null; r.TotalLayers = null; }
        var ex = Child(st, "extruder");
        r.Nozzle = Num(ex, "temperature");
        r.NozzleTarget = Num(ex, "target");
        var bed = Child(st, "heater_bed");
        r.Bed = Num(bed, "temperature");
        r.BedTarget = Num(bed, "target");
        return r;
    }

    private static async Task<Reading> ReadOctoPrintAsync(string baseUrl, string secret, bool wasActive, CancellationToken ct)
    {
        var r = new Reading();
        using (var doc = await GetJsonAsync(baseUrl + "/api/job", secret, ct))
        {
            var root = doc.RootElement;
            string state = Text(root, "state") ?? "";
            var progress = Child(root, "progress");
            double done = Num(progress, "completion") ?? 0;
            var file = Child(Child(root, "job"), "file");
            r.Job = CleanName(Text(file, "display") ?? Text(file, "name"));
            r.Percent = done;
            if (state.StartsWith("Paus", StringComparison.OrdinalIgnoreCase)) r.Phase = Phase.Paused;
            else if (state.StartsWith("Printing", StringComparison.OrdinalIgnoreCase) || state.StartsWith("Starting", StringComparison.OrdinalIgnoreCase)
                || state.StartsWith("Finishing", StringComparison.OrdinalIgnoreCase) || state.StartsWith("Resuming", StringComparison.OrdinalIgnoreCase)
                || state.StartsWith("Cancelling", StringComparison.OrdinalIgnoreCase))
                r.Phase = Phase.Printing;
            // OctoPrint has no "finished" state: it goes back to Operational, at 100 % when the job ran to the end.
            else if (state.StartsWith("Operational", StringComparison.OrdinalIgnoreCase) && r.Job.Length > 0 && done >= 99.9) r.Phase = Phase.Finished;
            else if (wasActive) r.Phase = Phase.Failed;
            else r.Phase = Phase.Idle;
            double? left = Num(progress, "printTimeLeft");
            if (left is > 0) r.Remaining = TimeSpan.FromSeconds(left.Value);
        }
        try
        {
            // 409 while OctoPrint isn't connected to the printer: no temperatures then.
            using var doc = await GetJsonAsync(baseUrl + "/api/printer?exclude=sd,state", secret, ct);
            var t = Child(doc.RootElement, "temperature");
            var tool = Child(t, "tool0");
            r.Nozzle = Num(tool, "actual");
            r.NozzleTarget = Num(tool, "target");
            var bed = Child(t, "bed");
            r.Bed = Num(bed, "actual");
            r.BedTarget = Num(bed, "target");
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { throw; }
        catch { }
        return r;
    }

    private static async Task<JsonDocument> GetJsonAsync(string url, string secret, CancellationToken ct)
    {
        using var req = new HttpRequestMessage(HttpMethod.Get, url);
        if (secret.Length > 0) req.Headers.TryAddWithoutValidation("X-Api-Key", secret);
        using var res = await Web.Client.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, ct);
        if (!res.IsSuccessStatusCode) throw new HttpRequestException(null, null, res.StatusCode);
        await using var stream = await res.Content.ReadAsStreamAsync(ct);
        return await JsonDocument.ParseAsync(stream, cancellationToken: ct);
    }

    private static async Task PostAsync(string url, string? json, string secret, CancellationToken ct)
    {
        using var req = new HttpRequestMessage(HttpMethod.Post, url);
        if (secret.Length > 0) req.Headers.TryAddWithoutValidation("X-Api-Key", secret);
        if (json != null) req.Content = new StringContent(json, Encoding.UTF8, "application/json");
        using var res = await Web.Client.SendAsync(req, ct);
        if (!res.IsSuccessStatusCode) throw new HttpRequestException(null, null, res.StatusCode);
    }

    // ---- Bambu Lab ----

    private async Task RunBambuAsync(CancellationToken ct)
    {
        int[] waits = { 5, 15, 60 };
        int attempt = 0;
        while (!ct.IsCancellationRequested)
        {
            try { await BambuSessionAsync(ct); }
            catch (OperationCanceledException) when (ct.IsCancellationRequested) { return; }
            catch (Exception ex)
            {
                if (ct.IsCancellationRequested) return;
                PublishError(Describe(ex, _kind, _host), ex);
            }
            if (_gotReport) attempt = 0;
            int wait = waits[Math.Min(attempt++, waits.Length - 1)];
            try { await Task.Delay(TimeSpan.FromSeconds(wait), ct); }
            catch (OperationCanceledException) { return; }
        }
    }

    private async Task BambuSessionAsync(CancellationToken ct)
    {
        _gotReport = false;
        _abortReason = null;
        string reportTopic = $"device/{_serial}/report";
        var m = await Mqtt.OpenAsync(_host, "bblp", _secret, ct);
        using var watch = CancellationTokenSource.CreateLinkedTokenSource(ct);
        bool subscribed = false;
        try
        {
            _mqtt = m;
            if (_disposed) return;
            await m.SubscribeAsync(reportTopic, ct);
            subscribed = true;
            await m.PublishAsync($"device/{_serial}/request", PushAll, ct);
            _ = WatchAsync(m, watch.Token);
            var state = new BambuState();
            while (true)
            {
                var (topic, payload) = await m.ReadPublishAsync(ct);
                if (topic != reportTopic) continue;
                using var doc = JsonDocument.Parse(payload);
                var print = Child(doc.RootElement, "print");
                if (print.ValueKind != JsonValueKind.Object) continue;
                state.Merge(print);
                if (!_gotReport) { _gotReport = true; Connected(); }
                Publish(state.ToReading());
            }
        }
        catch (Exception) when (!ct.IsCancellationRequested && _abortReason != null) { throw new PrinterException(_abortReason); }
        catch (Exception ex) when (!ct.IsCancellationRequested && subscribed && !_gotReport && ex is IOException or ObjectDisposedException)
        {
            throw new PrinterException("The printer hung up: check the serial number");
        }
        finally
        {
            _mqtt = null;
            watch.Cancel();
            m.Close();
        }
    }

    /// <summary>Pings every 30 s and drops a connection that went quiet or never sent a report.</summary>
    private async Task WatchAsync(Mqtt m, CancellationToken ct)
    {
        try
        {
            long started = Environment.TickCount64, lastPing = started;
            while (true)
            {
                await Task.Delay(5000, ct);
                long now = Environment.TickCount64;
                if (!_gotReport && now - started > 20000) { _abortReason = "No reports from the printer: check the serial number"; m.Close(); return; }
                if (now - m.LastReceived > 75000) { _abortReason = $"{_host} stopped answering"; m.Close(); return; }
                if (now - lastPing >= 30000) { lastPing = now; await m.PingAsync(ct); }
            }
        }
        catch { }
    }

    private static async Task TestBambuAsync(string host, string serial, string secret, CancellationToken ct)
    {
        string reportTopic = $"device/{serial}/report";
        var m = await Mqtt.OpenAsync(host, "bblp", secret, ct);
        try
        {
            await m.SubscribeAsync(reportTopic, ct);
            await m.PublishAsync($"device/{serial}/request", PushAll, ct);
            using var t = CancellationTokenSource.CreateLinkedTokenSource(ct);
            t.CancelAfter(TimeSpan.FromSeconds(10));
            while (true)
            {
                var (topic, _) = await m.ReadPublishAsync(t.Token);
                if (topic == reportTopic) return;
            }
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested) { throw new PrinterException("No reports from the printer: check the serial number"); }
        catch (IOException) when (!ct.IsCancellationRequested) { throw new PrinterException("The printer hung up: check the serial number"); }
        finally { m.Close(); }
    }

    /// <summary>The printer's last full report with each later change merged in (P1 and A1 only send changes).</summary>
    private sealed class BambuState
    {
        private string? _state, _job;
        private double? _percent, _left, _layer, _layers, _nozzle, _nozzleT, _bed, _bedT;

        public void Merge(JsonElement p)
        {
            _state = Text(p, "gcode_state") ?? _state;
            string? job = Text(p, "subtask_name");
            if (string.IsNullOrWhiteSpace(job)) job = Text(p, "gcode_file");
            if (!string.IsNullOrWhiteSpace(job)) _job = job;
            _percent = Num(p, "mc_percent") ?? _percent;
            _left = Num(p, "mc_remaining_time") ?? _left;
            _layer = Num(p, "layer_num") ?? _layer;
            _layers = Num(p, "total_layer_num") ?? _layers;
            _nozzle = Num(p, "nozzle_temper") ?? _nozzle;
            _nozzleT = Num(p, "nozzle_target_temper") ?? _nozzleT;
            _bed = Num(p, "bed_temper") ?? _bed;
            _bedT = Num(p, "bed_target_temper") ?? _bedT;
        }

        public Reading ToReading()
        {
            var r = new Reading
            {
                Phase = (_state ?? "").ToUpperInvariant() switch
                {
                    "RUNNING" or "PREPARE" or "SLICING" => Phase.Printing,
                    "PAUSE" => Phase.Paused,
                    "FINISH" => Phase.Finished,
                    "FAILED" => Phase.Failed,
                    _ => Phase.Idle,
                },
                Job = CleanName(_job),
                Percent = _percent ?? 0,
                Remaining = _left is >= 0 ? TimeSpan.FromMinutes(_left.Value) : null,
                Nozzle = _nozzle, NozzleTarget = _nozzleT, Bed = _bed, BedTarget = _bedT,
            };
            if (_layers is > 0)
            {
                r.TotalLayers = (int)_layers.Value;
                r.Layer = (int)(_layer ?? 0);
            }
            return r;
        }
    }

    /// <summary>
    /// Just enough MQTT 3.1.1 for a Bambu printer: connect, subscribe, QoS 0 publish both ways, ping.
    /// One reader at a time; writes may come from any thread.
    /// </summary>
    private sealed class Mqtt
    {
        private const int MaxPacket = 8 * 1024 * 1024;
        private readonly TcpClient _tcp;
        private readonly SslStream _ssl;
        private readonly SemaphoreSlim _write = new(1, 1);
        private readonly byte[] _one = new byte[1];
        private int _closed;
        private ushort _nextId;

        public long LastReceived { get; private set; } = Environment.TickCount64;

        private Mqtt(TcpClient tcp, SslStream ssl) { _tcp = tcp; _ssl = ssl; }

        public static async Task<Mqtt> OpenAsync(string host, string user, string password, CancellationToken ct)
        {
            using var t = CancellationTokenSource.CreateLinkedTokenSource(ct);
            t.CancelAfter(TimeSpan.FromSeconds(5));
            var tcp = new TcpClient { NoDelay = true };
            Mqtt? m = null;
            bool reached = false;
            try
            {
                await tcp.ConnectAsync(host, 8883, t.Token);
                reached = true;
                t.CancelAfter(TimeSpan.FromSeconds(10));
                // The printer's certificate is self-signed: accept it, for this connection only (it's a device on the LAN).
                var ssl = new SslStream(tcp.GetStream(), false);
                m = new Mqtt(tcp, ssl);
                await ssl.AuthenticateAsClientAsync(new SslClientAuthenticationOptions
                {
                    TargetHost = host,
                    RemoteCertificateValidationCallback = static (_, _, _, _) => true,
                    CertificateRevocationCheckMode = X509RevocationMode.NoCheck,
                }, t.Token);

                byte[] connect = Packet(0x10,
                    Str("MQTT"), new byte[] { 4, 0xC2, 0, 60 },   // level 4, user + password + clean session, keep-alive 60 s
                    Str("bardock_" + Guid.NewGuid().ToString("N")[..8]), Str(user), Str(password));
                try { await m.SendAsync(connect, t.Token); }
                finally { Array.Clear(connect); }

                var (type, _, body) = await m.ReadPacketAsync(t.Token);
                if (type != 2 || body.Length < 2) throw new PrinterException("The printer answered something unexpected");
                if (body[1] != 0)
                    throw new PrinterException(body[1] switch
                    {
                        1 => "The printer doesn't accept this MQTT version",
                        2 => "The printer refused BarDock's client id",
                        3 => "The printer's MQTT service is unavailable",
                        4 or 5 => "Wrong access code",
                        _ => $"The printer refused the connection ({body[1]})",
                    });
                return m;
            }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested)
            {
                m?.Close(); tcp.Dispose();
                throw new PrinterException(reached ? $"{host} didn't answer" : $"Can't reach {host}");
            }
            catch
            {
                m?.Close(); tcp.Dispose();
                throw;
            }
        }

        public async Task SubscribeAsync(string topic, CancellationToken ct)
        {
            using var t = CancellationTokenSource.CreateLinkedTokenSource(ct);
            t.CancelAfter(TimeSpan.FromSeconds(10));
            ushort id = ++_nextId == 0 ? ++_nextId : _nextId;
            await SendAsync(Packet(0x82, new[] { (byte)(id >> 8), (byte)id }, Str(topic), new byte[] { 0 }), t.Token);
            try
            {
                while (true)
                {
                    var (type, _, body) = await ReadPacketAsync(t.Token);
                    if (type != 9) continue;
                    if (body.Length >= 3 && body[2] == 0x80) throw new PrinterException("The printer refused the serial number");
                    return;
                }
            }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested) { throw new PrinterException("The printer didn't confirm the subscription"); }
        }

        public Task PublishAsync(string topic, string payload, CancellationToken ct) =>
            SendAsync(Packet(0x30, Str(topic), Encoding.UTF8.GetBytes(payload)), ct);

        public Task PingAsync(CancellationToken ct) => SendAsync(new byte[] { 0xC0, 0 }, ct);

        /// <summary>The next message the printer publishes (answering pings and other packets on the way).</summary>
        public async Task<(string Topic, byte[] Payload)> ReadPublishAsync(CancellationToken ct)
        {
            while (true)
            {
                var (type, flags, body) = await ReadPacketAsync(ct);
                if (type != 3) continue;
                if (body.Length < 2) throw new InvalidDataException("short publish");
                int len = body[0] << 8 | body[1];
                int at = 2 + len;
                if (at > body.Length) throw new InvalidDataException("bad topic");
                string topic = Encoding.UTF8.GetString(body, 2, len);
                int qos = (flags >> 1) & 3;
                if (qos > 0)
                {
                    if (at + 2 > body.Length) throw new InvalidDataException("bad packet id");
                    if (qos == 1) await SendAsync(new byte[] { 0x40, 2, body[at], body[at + 1] }, ct);
                    at += 2;
                }
                return (topic, body[at..]);
            }
        }

        private async Task<(int Type, int Flags, byte[] Body)> ReadPacketAsync(CancellationToken ct)
        {
            await _ssl.ReadExactlyAsync(_one, ct);
            int header = _one[0];
            int len = 0, mul = 1;
            for (int i = 0; ; i++)
            {
                await _ssl.ReadExactlyAsync(_one, ct);
                len += (_one[0] & 0x7F) * mul;
                if ((_one[0] & 0x80) == 0) break;
                if (i == 3) throw new InvalidDataException("bad length");
                mul *= 128;
            }
            if (len > MaxPacket) throw new InvalidDataException("packet too large");
            var body = new byte[len];
            if (len > 0) await _ssl.ReadExactlyAsync(body, ct);
            LastReceived = Environment.TickCount64;
            return (header >> 4, header & 0x0F, body);
        }

        private async Task SendAsync(byte[] packet, CancellationToken ct)
        {
            await _write.WaitAsync(ct);
            try
            {
                await _ssl.WriteAsync(packet, ct);
                await _ssl.FlushAsync(ct);
            }
            finally { _write.Release(); }
        }

        /// <summary>Says goodbye if it can, then closes the socket. Safe to call more than once, from any thread.</summary>
        public void Close()
        {
            if (Interlocked.Exchange(ref _closed, 1) != 0) return;
            try
            {
                if (_ssl.IsAuthenticated && _write.Wait(200))
                {
                    try { _ssl.Write(new byte[] { 0xE0, 0 }); _ssl.Flush(); }
                    finally { _write.Release(); }
                }
            }
            catch { }
            try { _ssl.Dispose(); } catch { }
            try { _tcp.Dispose(); } catch { }
        }

        private static byte[] Packet(byte header, params byte[][] parts)
        {
            int len = 0;
            foreach (var p in parts) len += p.Length;
            var ms = new MemoryStream(len + 5);
            ms.WriteByte(header);
            int x = len;
            do
            {
                byte b = (byte)(x % 128);
                x /= 128;
                if (x > 0) b |= 0x80;
                ms.WriteByte(b);
            } while (x > 0);
            foreach (var p in parts) ms.Write(p);
            return ms.ToArray();
        }

        private static byte[] Str(string s)
        {
            var b = Encoding.UTF8.GetBytes(s);
            var r = new byte[b.Length + 2];
            r[0] = (byte)(b.Length >> 8);
            r[1] = (byte)b.Length;
            b.CopyTo(r, 2);
            Array.Clear(b);
            return r;
        }
    }

    // ---- JSON helpers ----

    private static JsonElement Child(JsonElement o, string name) =>
        o.ValueKind == JsonValueKind.Object && o.TryGetProperty(name, out var v) ? v : default;

    private static string? Text(JsonElement o, string name) =>
        o.ValueKind == JsonValueKind.Object && o.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;

    private static double? Num(JsonElement o, string name)
    {
        if (o.ValueKind != JsonValueKind.Object || !o.TryGetProperty(name, out var v)) return null;
        if (v.ValueKind == JsonValueKind.Number && v.TryGetDouble(out double d)) return d;
        if (v.ValueKind == JsonValueKind.String && double.TryParse(v.GetString(), NumberStyles.Float, CultureInfo.InvariantCulture, out d)) return d;
        return null;
    }

    private static int? Int(JsonElement o, string name) => Num(o, name) is double d ? (int)d : null;

    /// <summary>"Benchy.gcode.3mf" → "Benchy"; folders dropped.</summary>
    private static string CleanName(string? name)
    {
        string n = (name ?? "").Trim();
        int slash = n.LastIndexOfAny(new[] { '/', '\\' });
        if (slash >= 0) n = n[(slash + 1)..];
        foreach (var ext in new[] { ".gcode.3mf", ".3mf", ".bgcode", ".gcode" })
        {
            if (n.EndsWith(ext, StringComparison.OrdinalIgnoreCase)) { n = n[..^ext.Length]; break; }
        }
        return n;
    }
}
