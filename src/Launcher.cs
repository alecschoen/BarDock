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

    /// <summary>Start <paramref name="path"/>. With <paramref name="asAdmin"/> Windows asks to run it as administrator;
    /// when it can't be (a Store app that doesn't allow it, say) it starts as usual, and a declined prompt starts nothing.</summary>
    public static void Launch(string path, string? args = null, bool asAdmin = false)
    {
        if (asAdmin)
        {
            try
            {
                Process.Start(new ProcessStartInfo(path) { UseShellExecute = true, Verb = "runas", Arguments = args ?? "", WorkingDirectory = SafeDir(path) });
                return;
            }
            catch (System.ComponentModel.Win32Exception ex) when (ex.NativeErrorCode == 1223) { return; } // the prompt was declined
            catch (Exception ex) { Log.Write("launch as admin " + path + ": " + ex.Message); }
        }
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

    /// <summary>
    /// The Recycle Bin's two icons, empty and full: the user's own choice (Desktop icon settings) if they
    /// changed it, else Windows' (imageres.dll, the same ones Explorer shows).
    /// </summary>
    public static (string empty, string full) RecycleBinIcons()
    {
        const string clsid = @"CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon";
        string? empty = null, full = null;
        try
        {
            using (var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Explorer\" + clsid))
            { empty = k?.GetValue("empty") as string; full = k?.GetValue("full") as string; }
            using (var k = Microsoft.Win32.Registry.ClassesRoot.OpenSubKey(clsid))
            { empty ??= k?.GetValue("Empty") as string; full ??= k?.GetValue("Full") as string; }
        }
        catch { }
        return (empty ?? @"%SystemRoot%\System32\imageres.dll,-55", full ?? @"%SystemRoot%\System32\imageres.dll,-54");
    }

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
    public static List<FileSystemInfo> RecentDownloads(int count, string sort) => RecentFiles(Downloads, count, sort);

    /// <summary>The newest files in a folder, ordered by <paramref name="sort"/> (date, name or kind).</summary>
    public static List<FileSystemInfo> RecentFiles(string folder, int count, string sort)
    {
        var list = RecentFiles(folder, count);
        return sort switch
        {
            "name" => list.OrderBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase).ToList(),
            "kind" => list.OrderBy(f => f is DirectoryInfo ? "" : f.Extension, StringComparer.OrdinalIgnoreCase).ThenBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase).ToList(),
            _ => list,
        };
    }

    /// <summary>The newest files in a folder, newest first, leaving out hidden files and unfinished downloads.</summary>
    public static List<FileSystemInfo> RecentFiles(string folder, int count)
    {
        try
        {
            var dir = new DirectoryInfo(folder);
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
        catch (Exception ex) { Log.Write("stack " + folder + ": " + ex.Message); return new(); }
    }

    /// <summary>
    /// Everything visible in a folder for a stack's Grid or List view: folders first, then files, each in
    /// <paramref name="sort"/> order (date = newest first). At most <paramref name="max"/>; <paramref name="total"/> says how many there are.
    /// </summary>
    public static List<FileSystemInfo> FolderItems(string folder, string sort, int max, out int total)
    {
        total = 0;
        try
        {
            var all = new DirectoryInfo(folder).EnumerateFileSystemInfos()
                .Where(f => (f.Attributes & (FileAttributes.Hidden | FileAttributes.System)) == 0
                         && !f.Name.Equals("desktop.ini", StringComparison.OrdinalIgnoreCase))
                .ToList();
            total = all.Count;
            IEnumerable<FileSystemInfo> sorted = sort switch
            {
                "name" => all.OrderBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase),
                "kind" => all.OrderBy(f => f.Extension, StringComparer.OrdinalIgnoreCase).ThenBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase),
                _ => all.OrderByDescending(f => f.LastWriteTime),
            };
            return sorted.OrderBy(f => f is DirectoryInfo ? 0 : 1).Take(max).ToList(); // OrderBy is stable: keeps the sort within each group
        }
        catch (Exception ex) { Log.Write("stack " + folder + ": " + ex.Message); return new(); }
    }

    /// <summary>How many visible things a folder holds.</summary>
    public static int CountItems(string folder)
    {
        try { return new DirectoryInfo(folder).EnumerateFileSystemInfos().Count(f => (f.Attributes & FileAttributes.Hidden) == 0); }
        catch { return 0; }
    }

    /// <summary>A folder's name for the dock: "Documents", or the drive ("C:") for a drive's root.</summary>
    public static string FolderName(string folder)
    {
        string n = Path.GetFileName(folder.TrimEnd('\\', '/'));
        return n.Length > 0 ? n : folder.TrimEnd('\\', '/');
    }

    /// <summary>
    /// Put files into a folder the way Explorer does when you drop them: moved on the same drive, copied
    /// to another one. Windows shows its own progress and "replace or skip" questions.
    /// </summary>
    public static void MoveInto(IEnumerable<string> paths, string folder)
    {
        string root = Path.GetPathRoot(Path.GetFullPath(folder)) ?? "";
        foreach (var p in paths)
        {
            try
            {
                string full = Path.GetFullPath(p).TrimEnd('\\');
                string target = Path.Combine(folder, Path.GetFileName(full));
                if (string.Equals(Path.GetDirectoryName(full), folder.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)) continue; // already there
                if ((folder.TrimEnd('\\') + "\\").StartsWith(full + "\\", StringComparison.OrdinalIgnoreCase)) continue;          // into itself
                bool sameDrive = string.Equals(Path.GetPathRoot(full), root, StringComparison.OrdinalIgnoreCase);
                const Microsoft.VisualBasic.FileIO.UIOption ui = Microsoft.VisualBasic.FileIO.UIOption.AllDialogs;
                const Microsoft.VisualBasic.FileIO.UICancelOption cancel = Microsoft.VisualBasic.FileIO.UICancelOption.DoNothing;
                if (Directory.Exists(full))
                {
                    if (sameDrive) Microsoft.VisualBasic.FileIO.FileSystem.MoveDirectory(full, target, ui, cancel);
                    else Microsoft.VisualBasic.FileIO.FileSystem.CopyDirectory(full, target, ui, cancel);
                }
                else if (File.Exists(full))
                {
                    if (sameDrive) Microsoft.VisualBasic.FileIO.FileSystem.MoveFile(full, target, ui, cancel);
                    else Microsoft.VisualBasic.FileIO.FileSystem.CopyFile(full, target, ui, cancel);
                }
            }
            catch (Exception ex) { Log.Write("move " + p + ": " + ex.Message); }
        }
    }
}
