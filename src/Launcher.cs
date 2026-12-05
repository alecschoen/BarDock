using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;

namespace BarDock;

/// <summary>Starting apps, matching running windows to pinned apps, and a few shell folders.</summary>
internal static class Launcher
{
    private static readonly Dictionary<string, string?> TargetCache = new(StringComparer.OrdinalIgnoreCase);

    public static void Launch(string path, string? args = null)
    {
        try
        {
            if (path.StartsWith("shell:", StringComparison.OrdinalIgnoreCase) || path.StartsWith("::"))
                Process.Start(new ProcessStartInfo("explorer.exe", "\"" + path + "\"") { UseShellExecute = true });
            else
                Process.Start(new ProcessStartInfo(path) { UseShellExecute = true, Arguments = args ?? "", WorkingDirectory = SafeDir(path) });
        }
        catch (Exception ex) { Log.Write("launch " + path + ": " + ex.Message); }
    }

    private static string SafeDir(string path)
    {
        try
        {
            if (File.Exists(path)) return Path.GetDirectoryName(path) ?? "";
        }
        catch { }
        return "";
    }

    public static void ShowInExplorer(string path)
    {
        try { Process.Start(new ProcessStartInfo("explorer.exe", "/select,\"" + path + "\"") { UseShellExecute = true }); }
        catch (Exception ex) { Log.Write("reveal: " + ex.Message); }
    }

    /// <summary>The exe a pinned item starts: the path itself, or the target of a .lnk shortcut.</summary>
    public static string? Target(string path)
    {
        if (TargetCache.TryGetValue(path, out var t)) return t;
        t = null;
        try
        {
            if (path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) t = path;
            else if (path.EndsWith(".lnk", StringComparison.OrdinalIgnoreCase) && File.Exists(path))
            {
                var type = Type.GetTypeFromProgID("WScript.Shell");
                if (type != null)
                {
                    dynamic shell = Activator.CreateInstance(type)!;
                    dynamic lnk = shell.CreateShortcut(path);
                    string target = lnk.TargetPath;
                    if (!string.IsNullOrEmpty(target)) t = target;
                }
            }
        }
        catch (Exception ex) { Log.Write("lnk " + path + ": " + ex.Message); }
        TargetCache[path] = t;
        return t;
    }

    public static bool Matches(PinnedApp p, AppWindow w)
    {
        if (w.ExePath.Length == 0) return false;
        string file = Path.GetFileName(w.ExePath);
        if (!string.IsNullOrEmpty(p.Match))
            return p.Match.Split(';').Any(m => file.Equals(m.Trim(), StringComparison.OrdinalIgnoreCase));
        var target = Target(p.Path);
        if (target == null) return false;
        return string.Equals(target, w.ExePath, StringComparison.OrdinalIgnoreCase)
            || file.Equals(Path.GetFileName(target), StringComparison.OrdinalIgnoreCase);
    }

    [DllImport("shell32.dll")]
    private static extern int SHGetKnownFolderPath([MarshalAs(UnmanagedType.LPStruct)] Guid id, uint flags, IntPtr token, out IntPtr path);

    public static string Downloads
    {
        get
        {
            try
            {
                if (SHGetKnownFolderPath(new Guid("374DE290-123F-4565-9164-39C4925E467B"), 0, IntPtr.Zero, out var p) == 0)
                {
                    string s = Marshal.PtrToStringUni(p) ?? "";
                    Marshal.FreeCoTaskMem(p);
                    if (s.Length > 0) return s;
                }
            }
            catch { }
            return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");
        }
    }

    public const string RecycleBin = "::{645FF040-5081-101B-9F08-00AA002F954E}";

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SHEmptyRecycleBin(IntPtr hwnd, string? root, uint flags);

    /// <summary>Empty the Recycle Bin. Windows asks for confirmation itself.</summary>
    public static void EmptyRecycleBin() => SHEmptyRecycleBin(IntPtr.Zero, null, 0);

    [StructLayout(LayoutKind.Sequential)]
    private struct SHQUERYRBINFO { public int cbSize; public long i64Size; public long i64NumItems; }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern int SHQueryRecycleBin(string? root, ref SHQUERYRBINFO info);

    /// <summary>How many items are in the Recycle Bin (all drives) and their total size in bytes.</summary>
    public static (long items, long bytes) RecycleBinInfo()
    {
        var info = new SHQUERYRBINFO { cbSize = Marshal.SizeOf<SHQUERYRBINFO>() };
        try { if (SHQueryRecycleBin(null, ref info) == 0) return (info.i64NumItems, info.i64Size); } catch { }
        return (-1, 0);
    }

    public static string FormatSize(long bytes)
    {
        string[] units = { "bytes", "KB", "MB", "GB", "TB" };
        double v = bytes; int u = 0;
        while (v >= 1024 && u < units.Length - 1) { v /= 1024; u++; }
        return u == 0 ? $"{bytes} bytes" : v >= 100 ? $"{v:0} {units[u]}" : $"{v:0.#} {units[u]}";
    }

    /// <summary>The newest files in Downloads, ordered by <paramref name="sort"/> (date, name or kind).</summary>
    public static List<FileSystemInfo> RecentDownloads(int count, string sort)
    {
        var list = RecentDownloads(count);
        return sort switch
        {
            "name" => list.OrderBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase).ToList(),
            "kind" => list.OrderBy(f => f is DirectoryInfo ? "" : f.Extension, StringComparer.OrdinalIgnoreCase).ThenBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase).ToList(),
            _ => list,
        };
    }

    /// <summary>The newest files in Downloads, newest first.</summary>
    public static List<FileSystemInfo> RecentDownloads(int count)
    {
        try
        {
            var dir = new DirectoryInfo(Downloads);
            return dir.EnumerateFileSystemInfos()
                .Where(f => (f.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0
                         && !f.Name.EndsWith(".crdownload", StringComparison.OrdinalIgnoreCase)
                         && !f.Name.EndsWith(".part", StringComparison.OrdinalIgnoreCase)
                         && !f.Name.EndsWith(".tmp", StringComparison.OrdinalIgnoreCase)
                         && !f.Name.Equals("desktop.ini", StringComparison.OrdinalIgnoreCase))
                .OrderByDescending(f => f.LastWriteTime)
                .Take(count)
                .ToList();
        }
        catch (Exception ex) { Log.Write("downloads: " + ex.Message); return new(); }
    }
}
