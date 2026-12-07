using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace BarDock;

internal enum SearchKind { App, Setting, File }

/// <summary>
/// One thing the search box can find. <paramref name="Target"/> is what opens it (a shortcut, "shell:AppsFolder\…",
/// an ms-settings: page, a file); <paramref name="IconKey"/> is where its icon comes from.
/// </summary>
internal sealed record SearchItem(SearchKind Kind, string Name, string Detail, string Target, string IconKey, string Keywords = "")
{
    public void Open() => Launcher.Launch(Target);

    /// <summary>Apps, Windows tools and programs can start as administrator (Ctrl+Shift+Enter, as in Windows' search).</summary>
    public bool CanRunAsAdmin => Kind switch
    {
        SearchKind.App => true,
        SearchKind.Setting => !Target.StartsWith("ms-settings:", StringComparison.OrdinalIgnoreCase),
        _ => Path.GetExtension(Target).ToLowerInvariant() is ".exe" or ".lnk" or ".bat" or ".cmd" or ".msc",
    };

    public void OpenAsAdmin() => Launcher.Launch(Target, null, asAdmin: true);
}

/// <summary>Ranking shared by apps and settings: whole name, then the start of the name, then the start of any word, then anywhere.</summary>
internal static class SearchMatch
{
    private static readonly char[] WordBreaks = { ' ', '-', '_', '.', '(', ')', '&', '/', '\\', ',', '+', '›' };

    /// <summary>How well <paramref name="name"/> (and its keywords) matches the query; 0 means not at all.</summary>
    public static int Score(string name, string keywords, string q)
    {
        if (q.Length == 0) return 0;
        if (name.Equals(q, StringComparison.OrdinalIgnoreCase)) return 1000;
        if (name.StartsWith(q, StringComparison.OrdinalIgnoreCase)) return 900;
        var words = name.Split(WordBreaks, StringSplitOptions.RemoveEmptyEntries);
        foreach (var w in words) if (w.StartsWith(q, StringComparison.OrdinalIgnoreCase)) return 750;
        if (q.Contains(' ') && AllWordsStart(words, q)) return 700;
        string bare = Bare(q); // "wifi" finds "Wi-Fi"
        if (bare.Length > 1 && Bare(name).StartsWith(bare, StringComparison.OrdinalIgnoreCase)) return 650;
        if (name.Contains(q, StringComparison.OrdinalIgnoreCase)) return 500;
        if (keywords.Length > 0)
        {
            var kw = keywords.Split(WordBreaks, StringSplitOptions.RemoveEmptyEntries);
            foreach (var w in kw) if (w.StartsWith(q, StringComparison.OrdinalIgnoreCase)) return 450;
            if (keywords.Contains(q, StringComparison.OrdinalIgnoreCase)) return 350;
            if (q.Contains(' ') && AllWordsStart(words.Concat(kw).ToArray(), q)) return 300;
        }
        return 0;
    }

    private static string Bare(string s) => new(s.Where(char.IsLetterOrDigit).ToArray());

    private static bool AllWordsStart(string[] words, string q)
    {
        foreach (var part in q.Split(' ', StringSplitOptions.RemoveEmptyEntries))
            if (!words.Any(w => w.StartsWith(part, StringComparison.OrdinalIgnoreCase))) return false;
        return true;
    }

    /// <summary>The items that match, best first (shorter names win a tie: "Edge" before "Edge Beta").</summary>
    public static List<(SearchItem item, int score)> Rank(IEnumerable<SearchItem> items, string q)
    {
        var list = new List<(SearchItem, int)>();
        foreach (var it in items)
        {
            int s = Score(it.Name, it.Keywords, q);
            if (s > 0) list.Add((it, s));
        }
        return list.OrderByDescending(x => x.Item2).ThenBy(x => x.Item1.Name.Length)
                   .ThenBy(x => x.Item1.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
    }
}

/// <summary>
/// Installed apps: shortcuts in the Start menu folders, plus Store apps from the Apps folder.
/// Read once on a background thread and kept for 10 minutes.
/// </summary>
internal static class AppIndex
{
    private static volatile List<SearchItem>? _items;
    private static DateTime _loadedAt;
    private static Task? _loading;
    private static readonly object Gate = new();

    public static IReadOnlyList<SearchItem> Items => _items ?? (IReadOnlyList<SearchItem>)Array.Empty<SearchItem>();

    /// <summary>Read the apps again if the list is missing or older than 10 minutes. Done when the task is.</summary>
    public static Task Refresh()
    {
        lock (Gate)
        {
            if (_loading != null) return _loading;
            if (_items != null && DateTime.UtcNow - _loadedAt < TimeSpan.FromMinutes(10)) return Task.CompletedTask;
            var done = new TaskCompletionSource();
            var t = new Thread(() =>
            {
                try { _items = Load(); }
                catch (Exception ex) { Log.Write("search apps: " + ex.Message); }
                lock (Gate) { _loadedAt = DateTime.UtcNow; _loading = null; }
                done.TrySetResult();
            }) { IsBackground = true, Name = "Search apps" };
            t.SetApartmentState(ApartmentState.STA); // the shell's Apps folder wants a single-threaded apartment
            _loading = done.Task;
            t.Start();
            return _loading;
        }
    }

    private static List<SearchItem> Load()
    {
        var byName = new Dictionary<string, SearchItem>(StringComparer.OrdinalIgnoreCase);
        foreach (var folder in new[] { Environment.SpecialFolder.CommonStartMenu, Environment.SpecialFolder.StartMenu })
        {
            string root = Path.Combine(Environment.GetFolderPath(folder), "Programs");
            if (!Directory.Exists(root)) continue;
            var opts = new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = true, AttributesToSkip = FileAttributes.Hidden | FileAttributes.System };
            IEnumerable<string> files;
            try { files = Directory.EnumerateFiles(root, "*.*", opts).ToList(); }
            catch (Exception ex) { Log.Write("search apps " + root + ": " + ex.Message); continue; }
            foreach (var f in files)
            {
                string ext = Path.GetExtension(f);
                bool lnk = ext.Equals(".lnk", StringComparison.OrdinalIgnoreCase);
                bool url = ext.Equals(".url", StringComparison.OrdinalIgnoreCase);
                if (!lnk && !url) continue;
                string name = Path.GetFileNameWithoutExtension(f);
                if (Skip(name)) continue;
                if (url && IsWebLink(f)) continue; // keep game links (steam://…), not websites
                byName.TryAdd(name, new SearchItem(SearchKind.App, name, "App", f, f));
            }
        }

        // Store apps (and anything else with an app id) only show up in the Apps folder.
        try
        {
            var type = Type.GetTypeFromProgID("Shell.Application");
            if (type != null)
            {
                dynamic shell = Activator.CreateInstance(type)!;
                try
                {
                    dynamic? folder = shell.NameSpace("shell:AppsFolder");
                    if (folder != null)
                    {
                        dynamic items = folder.Items();
                        int n = items.Count;
                        for (int i = 0; i < n; i++)
                        {
                            dynamic it = items.Item(i);
                            if (it == null) continue;
                            string name = it.Name ?? "";
                            string id = it.Path ?? "";
                            if (name.Length == 0 || id.Length == 0 || byName.ContainsKey(name) || Skip(name)) continue;
                            if (id.Contains("://")) continue;
                            bool packaged = id.Contains('!');
                            if (!packaged && !id.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) continue;
                            string target = @"shell:AppsFolder\" + id;
                            byName[name] = new SearchItem(SearchKind.App, name, "App", target, target);
                        }
                    }
                }
                finally { Marshal.FinalReleaseComObject(shell); }
            }
        }
        catch (Exception ex) { Log.Write("search apps folder: " + ex.Message); }

        return byName.Values.ToList();
    }

    /// <summary>Uninstallers, help files and read-me links aren't apps.</summary>
    private static bool Skip(string name)
    {
        string n = name.ToLowerInvariant();
        return n.StartsWith("uninstall") || n.Contains(" uninstall") || n.Contains("uninstaller")
            || n.Contains("readme") || n.Contains("read me") || n == "help" || n.StartsWith("help ") || n.EndsWith(" help")
            || n.Contains("documentation") || n.Contains("release notes") || n.EndsWith(" website") || n.EndsWith(" web site")
            || n.EndsWith(" license") || n.EndsWith(" licence");
    }

    private static bool IsWebLink(string path)
    {
        try
        {
            foreach (var line in File.ReadLines(path))
            {
                if (!line.StartsWith("URL=", StringComparison.OrdinalIgnoreCase)) continue;
                string u = line[4..].Trim();
                return u.StartsWith("http:", StringComparison.OrdinalIgnoreCase) || u.StartsWith("https:", StringComparison.OrdinalIgnoreCase);
            }
        }
        catch { }
        return false;
    }
}

/// <summary>Common Windows settings pages, and a few classic Windows tools.</summary>
internal static class SettingsIndex
{
    /// <summary>The Settings app, for the settings' icon.</summary>
    public const string SettingsAppIcon = @"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

    private static List<SearchItem>? _items;

    public static IReadOnlyList<SearchItem> Items => _items ??= Build();

    private static List<SearchItem> Build()
    {
        var list = new List<SearchItem>();
        void S(string name, string section, string uri, string keywords = "") =>
            list.Add(new SearchItem(SearchKind.Setting, name, "Settings › " + section, "ms-settings:" + uri, SettingsAppIcon, keywords));

        // System
        S("Display", "System", "display", "screen monitor resolution brightness hdr refresh rate orientation rotate");
        S("Display scaling", "System", "display", "scale dpi size text bigger zoom layout");
        S("Night light", "System", "nightlight", "blue light warm evening");
        S("Graphics", "System", "display-advancedgraphics", "gpu graphics card performance");
        S("Sound", "System", "sound", "audio speakers headphones output input volume");
        S("Sound devices", "System", "sound-devices", "audio speakers microphone");
        S("Volume mixer", "System", "apps-volume", "app volume audio");
        S("Notifications", "System", "notifications", "alerts banners do not disturb");
        S("Do not disturb", "System", "notifications", "notifications quiet silence");
        S("Focus", "System", "quiethours", "focus assist concentrate session");
        S("Power & battery", "System", "powersleep", "sleep screen timeout battery power mode energy shut down lid");
        S("Energy saver", "System", "batterysaver", "battery saver");
        S("Storage", "System", "storagesense", "disk space drive free up clean");
        S("Storage Sense", "System", "storagepolicies", "clean up temporary files recycle bin");
        S("Disks & volumes", "System", "disksandvolumes", "drive partition format");
        S("Multitasking", "System", "multitasking", "snap windows alt tab title bar shake");
        S("Snap windows", "System", "multitasking", "multitasking layouts");
        S("Virtual desktops", "System", "multitasking", "desktops multitasking");
        S("Nearby sharing", "System", "crossdevice", "share shared experiences");
        S("Clipboard", "System", "clipboard", "history copy paste");
        S("Projecting to this PC", "System", "project", "miracast wireless display cast");
        S("Remote Desktop", "System", "remotedesktop", "rdp remote access");
        S("Activation", "System", "activation", "product key license");
        S("Troubleshoot", "System", "troubleshoot", "fix problems troubleshooters");
        S("Recovery", "System", "recovery", "reset this pc advanced startup reinstall go back");
        S("Optional features", "System", "optionalfeatures", "features add install");
        S("For developers", "System", "developers", "developer mode sudo dev drive");
        S("About", "System", "about", "pc name rename specs system info version windows edition ram processor");

        // Bluetooth & devices
        S("Bluetooth & devices", "Bluetooth & devices", "bluetooth", "bluetooth pair connect devices headphones");
        S("Devices", "Bluetooth & devices", "connecteddevices", "add device connected");
        S("Printers & scanners", "Bluetooth & devices", "printers", "print printer scanner");
        S("Mouse", "Bluetooth & devices", "mousetouchpad", "pointer speed scroll buttons primary");
        S("Touchpad", "Bluetooth & devices", "devices-touchpad", "trackpad gestures tap scroll");
        S("Cameras", "Bluetooth & devices", "camera", "webcam camera");
        S("Pen & Windows Ink", "Bluetooth & devices", "pen", "stylus ink handwriting");
        S("AutoPlay", "Bluetooth & devices", "autoplay", "usb removable drive");
        S("USB", "Bluetooth & devices", "usb", "usb notifications");
        S("Phone Link", "Bluetooth & devices", "mobile-devices", "mobile phone android iphone");

        // Network & internet
        S("Network & internet", "Network & internet", "network-status", "network internet connection status");
        S("Wi-Fi", "Network & internet", "network-wifi", "wifi wireless wlan");
        S("Known networks", "Network & internet", "network-wifisettings", "wifi saved networks forget");
        S("Ethernet", "Network & internet", "network-ethernet", "cable wired lan");
        S("VPN", "Network & internet", "network-vpn", "virtual private network");
        S("Mobile hotspot", "Network & internet", "network-mobilehotspot", "tethering share internet");
        S("Airplane mode", "Network & internet", "network-airplanemode", "flight mode aeroplane");
        S("Proxy", "Network & internet", "network-proxy", "proxy server");
        S("Advanced network settings", "Network & internet", "network-advancedsettings", "adapters network reset dns ip");

        // Personalisation
        S("Personalisation", "Personalisation", "personalization", "personalization look appearance");
        S("Background", "Personalisation", "personalization-background", "wallpaper desktop picture slideshow");
        S("Colours", "Personalisation", "personalization-colors", "colors accent dark mode light mode transparency");
        S("Themes", "Personalisation", "themes", "theme desktop icons cursor");
        S("Lock screen", "Personalisation", "lockscreen", "lock screen picture");
        S("Start", "Personalisation", "personalization-start", "start menu folders recommended");
        S("Taskbar", "Personalisation", "taskbar", "taskbar alignment system tray corner icons");
        S("Fonts", "Personalisation", "fonts", "typeface install font");
        S("Text input", "Personalisation", "personalization-textinput", "touch keyboard emoji themes ime");

        // Apps
        S("Installed apps", "Apps", "appsfeatures", "apps & features uninstall remove programs");
        S("Default apps", "Apps", "defaultapps", "default browser open with file types associations");
        S("Startup apps", "Apps", "startupapps", "startup autostart login boot");
        S("Apps for websites", "Apps", "appsforwebsites", "links open");
        S("Video playback", "Apps", "videoplayback", "hdr video");
        S("Offline maps", "Apps", "maps", "maps download");

        // Accounts
        S("Your info", "Accounts", "yourinfo", "accounts profile picture microsoft account");
        S("Sign-in options", "Accounts", "signinoptions", "password pin windows hello fingerprint face login dynamic lock");
        S("Email & accounts", "Accounts", "emailandaccounts", "mail accounts");
        S("Family", "Accounts", "family-group", "family children kids");
        S("Other users", "Accounts", "otherusers", "add user account guest");
        S("Windows backup", "Accounts", "backup", "backup onedrive sync remember");
        S("Access work or school", "Accounts", "workplace", "work school organisation organization");

        // Time & language
        S("Date & time", "Time & language", "dateandtime", "clock time zone sync");
        S("Language & region", "Time & language", "regionlanguage", "language region country locale format display language");
        S("Region format", "Time & language", "regionformatting", "date format number format currency");
        S("Typing", "Time & language", "typing", "keyboard autocorrect spelling spell check suggestions");
        S("Advanced keyboard settings", "Time & language", "keyboard-advanced", "keyboard input method switch layout language bar");
        S("Speech", "Time & language", "speech", "voice recognition");

        // Gaming
        S("Game Mode", "Gaming", "gaming-gamemode", "games performance");
        S("Game Bar", "Gaming", "gaming-gamebar", "xbox game bar");
        S("Captures", "Gaming", "gaming-gamedvr", "game dvr recording screenshots clips");

        // Accessibility
        S("Text size", "Accessibility", "easeofaccess-display", "bigger text font size accessibility");
        S("Visual effects", "Accessibility", "easeofaccess-visualeffects", "animations transparency scroll bars accessibility");
        S("Mouse pointer and touch", "Accessibility", "easeofaccess-mousepointer", "cursor size pointer colour color accessibility");
        S("Text cursor", "Accessibility", "easeofaccess-cursor", "caret indicator thickness accessibility");
        S("Magnifier", "Accessibility", "easeofaccess-magnifier", "zoom accessibility");
        S("Colour filters", "Accessibility", "easeofaccess-colorfilter", "color filters colour blind grayscale accessibility");
        S("Contrast themes", "Accessibility", "easeofaccess-highcontrast", "high contrast accessibility");
        S("Narrator", "Accessibility", "easeofaccess-narrator", "screen reader accessibility");
        S("Audio accessibility", "Accessibility", "easeofaccess-audio", "mono audio flash accessibility");
        S("Captions", "Accessibility", "easeofaccess-closedcaptioning", "subtitles closed captions accessibility");
        S("Voice access", "Accessibility", "easeofaccess-speechrecognition", "speech voice typing accessibility");
        S("Keyboard accessibility", "Accessibility", "easeofaccess-keyboard", "keyboard sticky keys filter keys on-screen keyboard accessibility");
        S("Mouse keys", "Accessibility", "easeofaccess-mouse", "mouse keys numeric keypad accessibility");
        S("Eye control", "Accessibility", "easeofaccess-eyecontrol", "eye tracker accessibility");

        // Privacy & security
        S("Privacy & security", "Privacy & security", "privacy", "privacy security permissions");
        S("Windows Security", "Privacy & security", "windowsdefender", "antivirus virus defender firewall protection");
        S("Find my device", "Privacy & security", "findmydevice", "lost stolen location");
        S("Location", "Privacy & security", "privacy-location", "gps location services");
        S("Camera access", "Privacy & security", "privacy-webcam", "camera webcam privacy permission");
        S("Microphone access", "Privacy & security", "privacy-microphone", "microphone mic privacy permission");
        S("Diagnostics & feedback", "Privacy & security", "privacy-feedback", "telemetry diagnostic data feedback");
        S("Activity history", "Privacy & security", "privacy-activityhistory", "history timeline");
        S("Searching Windows", "Privacy & security", "search", "search index indexer");

        // Windows Update
        S("Windows Update", "Windows Update", "windowsupdate", "update updates check patches upgrade");
        S("Update history", "Windows Update", "windowsupdate-history", "installed updates uninstall updates");
        S("Advanced update options", "Windows Update", "windowsupdate-options", "active hours optional updates delivery");
        S("Windows Insider Program", "Windows Update", "windowsinsider", "insider preview builds");
        S("Delivery Optimisation", "Windows Update", "delivery-optimization", "delivery optimization bandwidth download");

        // Classic tools
        string sys = Environment.GetFolderPath(Environment.SpecialFolder.System);
        void T(string name, string file, string keywords)
        {
            string path = Path.Combine(sys, file);
            list.Add(new SearchItem(SearchKind.Setting, name, "Windows tool", path, path, keywords));
        }
        T("Device Manager", "devmgmt.msc", "drivers hardware devices");
        T("Task Manager", "Taskmgr.exe", "processes kill end task performance cpu memory");
        T("Control Panel", "control.exe", "control panel classic");
        T("Disk Cleanup", "cleanmgr.exe", "clean temporary files free space");

        return list;
    }
}

/// <summary>
/// Files and folders from the Windows Search index. Queries run one at a time on a background thread;
/// only the newest asked-for term runs, older ones are dropped.
/// </summary>
internal sealed class FileSearch
{
    private readonly object _gate = new();
    private readonly Action<int, List<SearchItem>> _done;
    private string? _pending;
    private int _pendingGen;
    private bool _running, _stopped;
    private static bool _failLogged;

    /// <param name="done">Called on the background thread with the query's number and what it found.</param>
    public FileSearch(Action<int, List<SearchItem>> done) { _done = done; }

    /// <summary>Look for <paramref name="term"/>; <paramref name="gen"/> comes back with the results to spot stale ones.</summary>
    public void Query(string term, int gen)
    {
        lock (_gate)
        {
            if (_stopped) return;
            _pending = term;
            _pendingGen = gen;
            if (_running) return;
            _running = true;
        }
        var t = new Thread(Loop) { IsBackground = true, Name = "Search files" };
        t.SetApartmentState(ApartmentState.STA);
        t.Start();
    }

    /// <summary>Drop anything waiting; the query running now finishes and the thread ends.</summary>
    public void Stop()
    {
        lock (_gate) { _stopped = true; _pending = null; }
    }

    private void Loop()
    {
        dynamic? conn = null;
        try
        {
            while (true)
            {
                string term; int gen;
                lock (_gate)
                {
                    if (_pending == null) { _running = false; return; }
                    term = _pending; gen = _pendingGen; _pending = null;
                }
                var found = new List<SearchItem>();
                try
                {
                    if (conn == null)
                    {
                        var type = Type.GetTypeFromProgID("ADODB.Connection") ?? throw new InvalidOperationException("ADODB is not installed");
                        conn = Activator.CreateInstance(type)!;
                        conn.Open("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';");
                    }
                    found = Run(conn, term);
                }
                catch (Exception ex)
                {
                    if (!_failLogged) { _failLogged = true; Log.Write("file search: " + ex.Message); }
                    Close(ref conn);
                }
                try { _done(gen, found); } catch { }
            }
        }
        finally { Close(ref conn); }
    }

    private static void Close(ref dynamic? conn)
    {
        if (conn == null) return;
        try { conn.Close(); } catch { }
        try { Marshal.FinalReleaseComObject(conn); } catch { }
        conn = null;
    }

    private static List<SearchItem> Run(dynamic conn, string term)
    {
        var list = new List<SearchItem>();
        string sql = Sql(term);
        dynamic rs = conn.Execute(sql);
        try
        {
            string profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile).TrimEnd('\\');
            while (!(bool)rs.EOF && list.Count < 8)
            {
                string path = Str(rs.Fields.Item("System.ItemPathDisplay").Value);
                string name = Str(rs.Fields.Item("System.ItemNameDisplay").Value);
                string folder = Str(rs.Fields.Item("System.ItemFolderPathDisplay").Value);
                rs.MoveNext();
                if (path.Length == 0) continue;
                // Start menu shortcuts are already listed as apps.
                if (path.Contains(@"\Start Menu\", StringComparison.OrdinalIgnoreCase)) continue;
                if (name.Length == 0) name = Path.GetFileName(path);
                list.Add(new SearchItem(SearchKind.File, name, ShortFolder(folder, profile), path, IconKey(path)));
            }
        }
        finally
        {
            try { rs.Close(); } catch { }
            try { Marshal.FinalReleaseComObject(rs); } catch { }
        }
        return list;
    }

    private static string Str(object? v) => v is string s ? s : v == null || v is DBNull ? "" : v.ToString() ?? "";

    /// <summary>
    /// The index query. The term is escaped for SQL quotes and LIKE's wildcards; CONTAINS only gets letters,
    /// digits and spaces (it has its own syntax and can't take quotes).
    /// </summary>
    public static string Sql(string term)
    {
        var like = new StringBuilder();
        foreach (char c in term)
        {
            if (c == '\'') like.Append("''");
            else if (c is '%' or '_' or '[') like.Append('[').Append(c).Append(']');
            else like.Append(c);
        }
        var words = new StringBuilder();
        foreach (char c in term) words.Append(char.IsLetterOrDigit(c) ? c : ' ');
        string contains = string.Join(' ', words.ToString().Split(' ', StringSplitOptions.RemoveEmptyEntries));

        string where = $"System.FileName LIKE '{like}%'";
        if (contains.Length > 0) where += $" OR CONTAINS(System.FileName, '\"{contains}*\"')";
        return "SELECT TOP 8 System.ItemPathDisplay, System.ItemNameDisplay, System.ItemFolderPathDisplay FROM SYSTEMINDEX " +
               $"WHERE SCOPE='file:' AND ({where}) ORDER BY System.DateModified DESC";
    }

    /// <summary>The folder to show next to a file: inside your user folder it starts there ("Documents\Work"); long ones keep their end.</summary>
    private static string ShortFolder(string folder, string profile)
    {
        string f = folder;
        if (profile.Length > 0 && f.StartsWith(profile + "\\", StringComparison.OrdinalIgnoreCase)) f = f[(profile.Length + 1)..];
        else if (f.Equals(profile, StringComparison.OrdinalIgnoreCase)) f = Path.GetFileName(profile);
        f = f.Replace("\\", " › ");
        const int max = 44;
        if (f.Length > max)
        {
            var parts = f.Split(" › ");
            string tail = parts[^1];
            for (int i = parts.Length - 2; i >= 0 && tail.Length + parts[i].Length + 3 <= max - 2; i--) tail = parts[i] + " › " + tail;
            f = "… › " + tail;
        }
        return f;
    }

    /// <summary>Most files share their type's icon; programs, shortcuts and icons have their own.</summary>
    private static string IconKey(string path)
    {
        if (Directory.Exists(path)) return "folder|" + path;
        string ext = Path.GetExtension(path).ToLowerInvariant();
        if (ext is ".exe" or ".lnk" or ".url" or ".ico" or ".msc" or ".appref-ms") return path;
        return "ext" + ext + "|" + path;
    }
}
