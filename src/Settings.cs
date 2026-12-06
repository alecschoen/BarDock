using System;
using System.Collections.Generic;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace BarDock;

internal sealed class PinnedApp
{
    public string Name { get; set; } = "";
    /// <summary>An .exe, a shortcut (.lnk), a folder, a shell:AppsFolder\… id, or a URI such as ms-settings:</summary>
    public string Path { get; set; } = "";
    public string? Args { get; set; }
    /// <summary>Optional exe file name that running windows of this app have, e.g. SystemSettings.exe.</summary>
    public string? Match { get; set; }
}

/// <summary>A folder kept in the dock next to Downloads; clicking it fans out its newest files.</summary>
internal sealed class StackFolder
{
    public string Path { get; set; } = "";
    public string Sort { get; set; } = "date";   // date | name | kind
    /// <summary>How it opens: fan (newest files in a curve), grid (a panel of the whole folder) or list (a menu with subfolders).</summary>
    public string View { get; set; } = "grid";
    /// <summary>What its dock icon shows: folder, or newest (the newest file on a small pile).</summary>
    public string Icon { get; set; } = "folder";
}

/// <summary>Stored in %APPDATA%\BarDock\settings.json. Edit it and choose Restart from the bar's menu.</summary>
internal sealed class Settings
{
    public string Theme { get; set; } = "dark";            // dark | light | auto (follows Windows)
    public string Accent { get; set; } = "#3B82F6";
    public bool Use24Hour { get; set; } = true;
    public bool ShowWindowTitle { get; set; } = false;
    public bool Blur { get; set; } = true;
    public bool HideTaskbar { get; set; } = true;
    public bool ShowDock { get; set; } = true;
    public string DockHide { get; set; } = "dodge";        // dodge | always | never
    public int DockIconSize { get; set; } = 48;
    public bool DockMagnify { get; set; } = true;
    /// <summary>How icons answer the mouse when magnify is off: wave | lift | springy.</summary>
    public string DockMotion { get; set; } = "wave";
    public bool DockShowRunning { get; set; } = true;
    public bool DockPreviews { get; set; } = true;
    /// <summary>Only the windows on the virtual desktop you're on count as open in the dock.</summary>
    public bool DockThisDesktop { get; set; } = false;
    /// <summary>Show the last few apps you closed (that aren't pinned) after a divider.</summary>
    public bool DockRecent { get; set; } = false;
    /// <summary>Those apps, newest first (at most 3).</summary>
    public List<PinnedApp> RecentApps { get; set; } = new();
    public string DownloadsSort { get; set; } = "date";   // date | name | kind
    /// <summary>How Downloads opens: fan | grid | list.</summary>
    public string DownloadsView { get; set; } = "fan";
    /// <summary>What the Downloads icon shows: folder | newest.</summary>
    public string DownloadsIcon { get; set; } = "folder";
    public List<PinnedApp> Pinned { get; set; } = new();
    /// <summary>Folders shown as stacks after Downloads.</summary>
    public List<StackFolder> Stacks { get; set; } = new();
    /// <summary>Show the background apps (tray icons) in the bar. Off gives them back to the Windows taskbar's tray.</summary>
    public bool Tray { get; set; } = true;
    /// <summary>Show background apps' menus in the glass style (where they're ordinary Windows menus).</summary>
    public bool TrayGlassMenus { get; set; } = true;
    /// <summary>Tray icons kept in the bar, in order. Empty until you change it: then the bar follows Windows' own choice.</summary>
    public List<string>? TrayPinned { get; set; }
    /// <summary>The order of the other tray icons in the Background apps card.</summary>
    public List<string> TrayOrder { get; set; } = new();
    /// <summary>Look for a new version on GitHub once a day and offer it.</summary>
    public bool CheckForUpdates { get; set; } = true;
    /// <summary>For testing: where to read the newest release from instead of GitHub (a URL or a file).</summary>
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] public string? UpdateFeed { get; set; }

    [JsonIgnore] public bool Dark => Theme.ToLowerInvariant() switch
    {
        "light" => false,
        "auto" => !WindowsIsLight(),
        _ => true,
    };

    [JsonIgnore] public bool AutoTheme => string.Equals(Theme, "auto", StringComparison.OrdinalIgnoreCase);

    /// <summary>
    /// Whether Windows is in light mode, as its taskbar and Start are ("Choose your Windows mode" in
    /// Settings → Personalisation → Colours; that's the one a taskbar follows, not the apps' mode).
    /// </summary>
    public static bool WindowsIsLight()
    {
        try
        {
            using var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
            return k?.GetValue("SystemUsesLightTheme") is int v && v != 0;
        }
        catch { return false; }
    }

    public static string Folder => System.IO.Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "BarDock");
    public static string FilePath => System.IO.Path.Combine(Folder, "settings.json");

    private static readonly JsonSerializerOptions Json = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
    };

    public static Settings Load()
    {
        try
        {
            if (File.Exists(FilePath))
            {
                var s = JsonSerializer.Deserialize<Settings>(File.ReadAllText(FilePath), Json);
                if (s != null) return s;
            }
        }
        catch (Exception ex)
        {
            // Keep the user's file: move it aside and start from the defaults.
            Log.Write("settings: " + ex.Message + " (moved to settings.json.bad)");
            try { File.Copy(FilePath, FilePath + ".bad", true); } catch { }
        }
        var d = new Settings { Pinned = DefaultPins() };
        d.Save();
        return d;
    }

    public void Save()
    {
        try
        {
            Directory.CreateDirectory(Folder);
            File.WriteAllText(FilePath, JsonSerializer.Serialize(this, Json));
        }
        catch (Exception ex) { Log.Write("save settings: " + ex.Message); }
    }

    private static List<PinnedApp> DefaultPins()
    {
        string win = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        string pf86 = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86);
        string pf = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        var list = new List<PinnedApp>
        {
            new() { Name = "File Explorer", Path = System.IO.Path.Combine(win, "explorer.exe") },
        };
        foreach (var (name, path) in new[]
        {
            ("Microsoft Edge", System.IO.Path.Combine(pf86, @"Microsoft\Edge\Application\msedge.exe")),
            ("Google Chrome", System.IO.Path.Combine(pf, @"Google\Chrome\Application\chrome.exe")),
            ("Firefox", System.IO.Path.Combine(pf, @"Mozilla Firefox\firefox.exe")),
            ("Visual Studio Code", System.IO.Path.Combine(local, @"Programs\Microsoft VS Code\Code.exe")),
            ("Terminal", System.IO.Path.Combine(local, @"Microsoft\WindowsApps\wt.exe")),
            ("Notepad", System.IO.Path.Combine(win, @"System32\notepad.exe")),
        })
        {
            if (File.Exists(path))
                list.Add(new PinnedApp { Name = name, Path = path, Match = name == "Terminal" ? "WindowsTerminal.exe" : null });
        }
        list.Add(new PinnedApp
        {
            Name = "Settings",
            Path = @"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            Match = "SystemSettings.exe",
        });
        return list;
    }
}

internal static class Log
{
    private static readonly object Gate = new();
    public static void Write(string msg)
    {
        try
        {
            lock (Gate)
            {
                Directory.CreateDirectory(Settings.Folder);
                File.AppendAllText(System.IO.Path.Combine(Settings.Folder, "log.txt"), $"{DateTime.Now:yyyy-MM-dd HH:mm:ss} {msg}{Environment.NewLine}");
            }
        }
        catch { }
    }
}
