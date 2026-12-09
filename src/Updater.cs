using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net.Http;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;

namespace BarDock;

/// <summary>
/// Updates BarDock from its GitHub releases. Once a day (and shortly after starting) it asks GitHub for the
/// newest release; when that is newer it offers it in a small card under the bar. Updating downloads the
/// matching zip (the full or the small one, whichever this copy is), checks it against the release's
/// SHA256SUMS, then swaps the exe: Windows lets a running exe be renamed, so this one becomes BarDock.old.exe,
/// the new one takes its place, and BarDock restarts. The next start deletes the old file.
/// Turned off with "checkForUpdates": false (Settings → General).
/// </summary>
internal static class Updater
{
    private const string LatestRelease = "https://api.github.com/repos/alecschoen/BarDock/releases/latest";

    internal sealed record Release(Version Version, string PageUrl, string ZipUrl, string ZipName, string? SumsUrl);

    /// <summary>A newer version than this one, once a check has found it.</summary>
    public static Release? Available { get; private set; }
    /// <summary>What the last check found, for the settings window.</summary>
    public static string Status { get; private set; } = "Not checked yet";
    public static bool Busy { get; private set; }
    /// <summary>Available, Status or Busy changed (on the UI thread).</summary>
    public static event Action? Changed;

    private static Settings _s = null!;
    private static DispatcherTimer? _timer;
    private static Version? _cardShownFor;

    public static Version Current
    {
        get
        {
            var v = typeof(Updater).Assembly.GetName().Version ?? new Version(0, 0);
            return new Version(v.Major, v.Minor, Math.Max(0, v.Build));
        }
    }

    /// <summary>"0.9", or "0.9.1" when there is a third number.</summary>
    public static string Show(Version v) => v.Build > 0 ? $"{v.Major}.{v.Minor}.{v.Build}" : $"{v.Major}.{v.Minor}";

    /// <summary>True for the full download (it includes .NET), false for the small one.</summary>
    private static bool SelfContained => typeof(Updater).Assembly.GetCustomAttributes<AssemblyMetadataAttribute>()
        .Any(a => a.Key == "SelfContained" && string.Equals(a.Value, "true", StringComparison.OrdinalIgnoreCase));

    public static void Start(Settings s)
    {
        _s = s;
        CleanUp();
        LoadWhatInstallNeeds();
        ResumeAfterRestart();
        _timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(20) };
        _timer.Tick += (_, _) =>
        {
            _timer.Interval = TimeSpan.FromHours(24);
            if (_s.CheckForUpdates) _ = CheckAsync(offer: true);
        };
        _timer.Start();
    }

    /// <summary>
    /// Load the parts of .NET that installing uses now, while they're surely there. The small download runs on
    /// the .NET installed in Windows, and Windows Update replaces that (removing the old files) while BarDock
    /// keeps running; a part first needed afterwards is then missing ("Could not load … System.IO.Compression").
    /// Loaded parts stay put, as Windows can't delete a file in use.
    /// </summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static void LoadWhatInstallNeeds()
    {
        try
        {
            foreach (var t in new[] { typeof(ZipFile), typeof(ZipArchive), typeof(SHA256), typeof(FileVersionInfo), typeof(HttpClient), typeof(JsonDocument) })
                _ = t.Assembly.FullName;
        }
        catch (Exception ex) { Log.Write("update: preload: " + ex.Message); }
    }

    // Written before restarting to finish an update that a missing .NET file stopped; read (once) on the next start.
    private static bool _resumed;
    private static string ResumeFile => Path.Combine(Settings.Folder, "update-after-restart");

    /// <summary>A part of .NET was gone (see <see cref="LoadWhatInstallNeeds"/>): a fresh start finds the new ones.</summary>
    private static bool RuntimeFileMissing(Exception? ex)
    {
        for (; ex != null; ex = ex.InnerException)
            // An assembly that won't load names itself like "System.IO.Compression, Version=10.0.0.0, …".
            if (ex is FileNotFoundException { FileName: { } n } && n.Contains("Version=") || ex is FileLoadException) return true;
        return false;
    }

    /// <summary>Carry on with the update a missing .NET file stopped before the restart.</summary>
    private static void ResumeAfterRestart()
    {
        string? want;
        try
        {
            if (!File.Exists(ResumeFile)) return;
            want = File.ReadAllText(ResumeFile).Trim();
            File.Delete(ResumeFile);
            _resumed = true; // once only, so a second failure can't loop
        }
        catch { return; }
        Log.Write("update: carrying on with " + want + " after the restart");
        var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(4) };
        t.Tick += async (_, _) =>
        {
            t.Stop();
            await CheckAsync(offer: false);
            if (Available is { } r && Show(r.Version) == want) Install(r);
        };
        t.Start();
    }

    /// <summary>The switch in Settings changed.</summary>
    public static void SettingChanged()
    {
        if (!_s.CheckForUpdates) { Available = null; Status = "Turned off"; Changed?.Invoke(); }
        else _ = CheckAsync(offer: false);
    }

    private static HttpClient NewClient()
    {
        var http = new HttpClient { Timeout = TimeSpan.FromMinutes(10) };
        http.DefaultRequestHeaders.UserAgent.ParseAdd("BarDock/" + Show(Current));
        http.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json");
        return http;
    }

    /// <summary>A web address, or (for testing) a local file.</summary>
    private static async Task<Stream> OpenAsync(HttpClient http, string url)
    {
        if (Uri.TryCreate(url, UriKind.Absolute, out var u) && u.IsFile) return File.OpenRead(u.LocalPath);
        var r = await http.GetAsync(url, HttpCompletionOption.ResponseHeadersRead);
        r.EnsureSuccessStatusCode();
        return await r.Content.ReadAsStreamAsync();
    }

    public static async Task CheckAsync(bool offer)
    {
        if (Busy) return;
        Busy = true; Changed?.Invoke();
        try
        {
            using var http = NewClient();
            http.Timeout = TimeSpan.FromSeconds(30);
            using var stream = await OpenAsync(http, string.IsNullOrWhiteSpace(_s.UpdateFeed) ? LatestRelease : _s.UpdateFeed!);
            using var doc = await JsonDocument.ParseAsync(stream);
            var rel = Parse(doc.RootElement);
            string when = DateTime.Now.ToString("HH:mm");
            if (rel == null) { Available = null; Status = $"Up to date (checked {when})"; }
            else
            {
                Available = rel;
                Status = $"BarDock {Show(rel.Version)} is available";
                Log.Write("update: " + Show(rel.Version) + " available");
                if (offer && _cardShownFor != rel.Version) { _cardShownFor = rel.Version; ShowOffer(rel); }
            }
        }
        catch (Exception ex)
        {
            Status = "Couldn't check: " + Short(ex);
            Log.Write("update check: " + ex.Message);
        }
        finally { Busy = false; Changed?.Invoke(); }
    }

    /// <summary>The release, if it is newer than this copy and has a zip for it.</summary>
    private static Release? Parse(JsonElement r)
    {
        string tag = r.GetProperty("tag_name").GetString() ?? "";
        if (!Version.TryParse(tag.TrimStart('v', 'V'), out var v)) return null;
        v = new Version(v.Major, v.Minor, Math.Max(0, v.Build));
        if (v <= Current) return null;
        string page = r.TryGetProperty("html_url", out var h) ? h.GetString() ?? "" : "";
        string? zip = null, zipName = null, sums = null;
        bool small = !SelfContained;
        foreach (var a in r.GetProperty("assets").EnumerateArray())
        {
            string name = a.GetProperty("name").GetString() ?? "";
            string url = a.GetProperty("browser_download_url").GetString() ?? "";
            if (name.Contains("SHA256SUMS", StringComparison.OrdinalIgnoreCase)) sums = url;
            else if (name.EndsWith(".zip", StringComparison.OrdinalIgnoreCase)
                     && name.EndsWith("-small.zip", StringComparison.OrdinalIgnoreCase) == small)
            { zip = url; zipName = name; }
        }
        return zip == null ? null : new Release(v, page, zip, zipName!, sums);
    }

    // ───────────────────────── the cards ─────────────────────────

    private static GlassMenu NewCard()
    {
        var hub = App.Current_.HubRef!;
        return new GlassMenu(hub.Theme, hub.Settings.Blur, 300) { Quiet = true };
    }

    private static void OpenCard(GlassMenu m)
    {
        var (x, y, scale) = App.Current_.CardAnchor();
        m.Open(x, y, above: false, scale);
    }

    /// <summary>"BarDock 0.10 is available": Update and restart, What's new, Later. It doesn't take the keyboard;
    /// clicking anywhere else puts it away (the bar's menu and Settings still offer the update).</summary>
    public static void ShowOffer(Release r)
    {
        try
        {
            var m = NewCard();
            m.Header(Ui.Logo(30), $"BarDock {Show(r.Version)} is available", "You have " + Show(Current));
            m.Separator();
            m.Item("Update and restart", MenuIcons.Update, () => Install(r));
            if (r.PageUrl.Length > 0) m.Item("What's new", MenuIcons.Open, () => OpenUrl(r.PageUrl));
            m.Item("Later", null, () => { });
            OpenCard(m);
        }
        catch (Exception ex) { Log.Write("update card: " + ex.Message); }
    }

    /// <summary>Download, check and swap in the new version, showing how far it has got.</summary>
    public static async void Install(Release r)
    {
        if (Busy) return;
        var hub = App.Current_.HubRef!;
        var t = hub.Theme;
        var note = Ui.Text("Downloading…", Theme.Brush(t.Sub), 11);
        note.TextWrapping = TextWrapping.Wrap;
        note.TextTrimming = TextTrimming.None;
        note.MaxWidth = 230;
        var m = NewCard();
        var col = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 0, 0) };
        col.Children.Add(Ui.Text($"Updating to BarDock {Show(r.Version)}", Theme.Brush(t.Fg), 13, FontWeights.SemiBold));
        col.Children.Add(note);
        var row = Ui.Row(0, Ui.Logo(30), col);
        row.Margin = new Thickness(8, 6, 8, 8);
        m.AddContent(row);
        OpenCard(m);

        Busy = true; Changed?.Invoke();
        try
        {
            string exe = Environment.ProcessPath ?? throw new InvalidOperationException("can't find BarDock.exe");
            string dir = Path.GetDirectoryName(exe)!;
            if (!CanWrite(dir))
            {
                // Somewhere like Program Files: BarDock can't replace itself there without asking for admin.
                note.Text = "This folder is read-only: opening the download page";
                m.Relayout();
                if (r.PageUrl.Length > 0) OpenUrl(r.PageUrl);
                return;
            }
            var progress = new Progress<double>(p => note.Text = $"Downloading… {p:P0}");
            string newExe = await Task.Run(() => Fetch(r, progress));
            note.Text = "Restarting…";

            string old = Path.Combine(dir, "BarDock.old.exe");
            try { if (File.Exists(old)) File.Delete(old); }
            catch { old = Path.Combine(dir, $"BarDock.old-{DateTime.Now:yyyyMMddHHmmss}.exe"); }
            File.Move(exe, old);
            try { File.Copy(newExe, exe); }
            catch { File.Move(old, exe); throw; }
            string readme = Path.Combine(Path.GetDirectoryName(newExe)!, "README.md");
            if (File.Exists(readme) && File.Exists(Path.Combine(dir, "README.md")))
                try { File.Copy(readme, Path.Combine(dir, "README.md"), true); } catch { }
            Log.Write($"update: {Show(Current)} → {Show(r.Version)}, restarting");
            App.Current_.Restart(exe);
        }
        catch (Exception ex) when (RuntimeFileMissing(ex) && !_resumed)
        {
            // Windows updated .NET under this running copy. A restart picks up the new one and carries on.
            Log.Write("update: a .NET file is missing (" + ex.Message + "); restarting to finish");
            note.Text = "Restarting to finish…";
            m.Relayout();
            try
            {
                File.WriteAllText(ResumeFile, Show(r.Version));
                string? exe = Environment.ProcessPath;
                if (exe != null && File.Exists(exe)) App.Current_.Restart(exe);
                else throw new FileNotFoundException("BarDock.exe isn't where it was");
            }
            catch (Exception ex2)
            {
                Log.Write("update: restart: " + ex2.Message);
                note.Text = "Couldn't update. Quit BarDock and open it again, then update.";
                Status = note.Text;
            }
        }
        catch (Exception ex)
        {
            Log.Write("update: " + ex);
            note.Text = "Couldn't update: " + Short(ex);
            m.Relayout();
            Status = "Couldn't update: " + Short(ex);
        }
        finally { Busy = false; Changed?.Invoke(); }
    }

    /// <summary>Downloads the zip, checks its SHA-256 against the release's list and unpacks BarDock.exe.
    /// Returns the new exe's path in the temp folder.</summary>
    private static async Task<string> Fetch(Release r, IProgress<double> progress)
    {
        string tmp = TempDir;
        try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
        Directory.CreateDirectory(tmp);
        using var http = NewClient();

        if (r.SumsUrl == null) throw new InvalidDataException("the release has no checksums");
        string sums;
        using (var s = await OpenAsync(http, r.SumsUrl)) using (var rd = new StreamReader(s)) sums = await rd.ReadToEndAsync();
        string? want = sums.Split('\n')
            .Select(l => l.Trim().Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries))
            .FirstOrDefault(p => p.Length >= 2 && p[^1].TrimStart('*') == r.ZipName)?[0].ToLowerInvariant();
        if (want == null) throw new InvalidDataException("no checksum for " + r.ZipName);

        string zip = Path.Combine(tmp, r.ZipName);
        long total = 0;
        if (!(Uri.TryCreate(r.ZipUrl, UriKind.Absolute, out var u) && u.IsFile))
        {
            using var head = await http.GetAsync(r.ZipUrl, HttpCompletionOption.ResponseHeadersRead);
            total = head.Content.Headers.ContentLength ?? 0;
            head.EnsureSuccessStatusCode();
            using var src = await head.Content.ReadAsStreamAsync();
            await Copy(src, zip, total, progress);
        }
        else
        {
            using var src = File.OpenRead(u.LocalPath);
            await Copy(src, zip, src.Length, progress);
        }

        string got;
        using (var f = File.OpenRead(zip)) got = Convert.ToHexString(await SHA256.HashDataAsync(f)).ToLowerInvariant();
        if (got != want) throw new InvalidDataException("the download doesn't match its checksum");

        string outDir = Path.Combine(tmp, "x");
        Directory.CreateDirectory(outDir);
        using (var z = ZipFile.OpenRead(zip))
        {
            foreach (var e in z.Entries)
            {
                string n = e.Name;
                if (n.Equals("BarDock.exe", StringComparison.OrdinalIgnoreCase) || n.Equals("README.md", StringComparison.OrdinalIgnoreCase))
                    e.ExtractToFile(Path.Combine(outDir, n), true);
            }
        }
        string exe = Path.Combine(outDir, "BarDock.exe");
        if (!File.Exists(exe)) throw new InvalidDataException("the zip has no BarDock.exe");
        var info = FileVersionInfo.GetVersionInfo(exe);
        if (info.ProductName != "BarDock") throw new InvalidDataException("the zip's exe isn't BarDock");
        return exe;
    }

    private static async Task Copy(Stream src, string path, long total, IProgress<double> progress)
    {
        using var dst = File.Create(path);
        var buf = new byte[81920];
        long done = 0, lastReport = 0;
        int n;
        while ((n = await src.ReadAsync(buf)) > 0)
        {
            await dst.WriteAsync(buf.AsMemory(0, n));
            done += n;
            if (total > 0 && done - lastReport > total / 50) { lastReport = done; progress.Report((double)done / total); }
        }
        progress.Report(1);
    }

    private static string TempDir => Path.Combine(Path.GetTempPath(), "BarDock-update");

    /// <summary>After an update: remove the old exe and the download.</summary>
    private static void CleanUp()
    {
        try
        {
            string? dir = Path.GetDirectoryName(Environment.ProcessPath);
            if (dir != null)
                foreach (var f in Directory.GetFiles(dir, "BarDock.old*.exe"))
                    try { File.Delete(f); } catch { }
            if (Directory.Exists(TempDir)) Directory.Delete(TempDir, true);
        }
        catch { }
    }

    private static bool CanWrite(string dir)
    {
        try
        {
            string probe = Path.Combine(dir, ".bardock-write-test");
            File.WriteAllText(probe, "");
            File.Delete(probe);
            return true;
        }
        catch { return false; }
    }

    public static void OpenUrl(string url)
    {
        try { Process.Start(new ProcessStartInfo(url) { UseShellExecute = true }); } catch (Exception ex) { Log.Write("open: " + ex.Message); }
    }

    private static string Short(Exception ex) => ex is HttpRequestException or TaskCanceledException
        ? "no connection to GitHub" : ex.Message.TrimEnd('.');
}
