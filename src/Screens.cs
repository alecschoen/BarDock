using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using static BarDock.Native;

namespace BarDock;

/// <summary>One connected screen. <see cref="Id"/> is made from the monitor's name and the port it's plugged into,
/// so a choice made for it survives unplugging and Windows renumbering its displays.</summary>
internal sealed record ScreenInfo(string Id, string Name, IntPtr Handle, RECT Bounds, RECT Work, bool Primary);

/// <summary>The connected screens, and which of them the bar and the dock go on.</summary>
internal static class Screens
{
    public static List<ScreenInfo> All()
    {
        var names = TargetNames();
        var list = new List<(IntPtr h, MONITORINFOEX mi)>();
        MonitorEnumProc cb = (IntPtr h, IntPtr dc, ref RECT r, IntPtr data) =>
        {
            var mi = new MONITORINFOEX { cbSize = Marshal.SizeOf<MONITORINFOEX>() };
            if (GetMonitorInfoEx(h, ref mi)) list.Add((h, mi));
            return true;
        };
        try { EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, cb, IntPtr.Zero); }
        catch (Exception ex) { Log.Write("screens: " + ex.Message); }
        GC.KeepAlive(cb);

        var result = new List<ScreenInfo>();
        var used = new HashSet<string>();
        int n = 0;
        foreach (var (h, mi) in list.OrderBy(m => m.mi.rcMonitor.Left).ThenBy(m => m.mi.rcMonitor.Top))
        {
            n++;
            bool primary = (mi.dwFlags & 1) != 0;
            names.TryGetValue(mi.szDevice, out var t);
            string name = t.friendly is { Length: > 0 } f ? f : "Screen " + n;
            string id = t.key ?? mi.szDevice;
            // Two identical monitors on identical ports can't be told apart: keep their ids unique anyway.
            while (!used.Add(id)) id += "+";
            result.Add(new ScreenInfo(id, name, h, mi.rcMonitor, mi.rcWork, primary));
        }
        if (result.Count == 0)
        {
            var p = PrimaryMonitor();
            result.Add(new ScreenInfo("primary", "Main screen", IntPtr.Zero, p.rcMonitor, p.rcWork, true));
        }
        return result;
    }

    /// <summary>The screens a bar or dock should be on: main | all | pick (the ids picked). Never none.</summary>
    public static List<ScreenInfo> Chosen(string mode, List<string> picked)
    {
        var all = All();
        var main = all.FirstOrDefault(s => s.Primary) ?? all[0];
        List<ScreenInfo> res = mode switch
        {
            "all" => all,
            "pick" => all.Where(s => picked.Contains(s.Id)).ToList(),
            _ => new List<ScreenInfo> { main },
        };
        // None of the picked screens is connected: the main screen keeps it, so it's never lost.
        if (res.Count == 0) res.Add(main);
        return res;
    }

    /// <summary>The screen with this id now, or the main screen if it's gone.</summary>
    public static MONITORINFO Info(string? id)
    {
        if (id != null)
            foreach (var s in All())
                if (s.Id == id)
                {
                    var mi = new MONITORINFO { cbSize = Marshal.SizeOf<MONITORINFO>() };
                    if (s.Handle != IntPtr.Zero && GetMonitorInfo(s.Handle, ref mi)) return mi;
                }
        return PrimaryMonitor();
    }

    /// <summary>The screen's handle now (Zero if it's gone or it's the main screen's job).</summary>
    public static IntPtr Handle(string? id) => id == null ? IntPtr.Zero : All().FirstOrDefault(s => s.Id == id)?.Handle ?? IntPtr.Zero;

    /// <summary>This screen's area, or the main screen's if the handle is Zero or no longer valid.</summary>
    public static MONITORINFO Of(IntPtr handle)
    {
        var mi = new MONITORINFO { cbSize = Marshal.SizeOf<MONITORINFO>() };
        if (handle != IntPtr.Zero && GetMonitorInfo(handle, ref mi)) return mi;
        return PrimaryMonitor();
    }

    /// <summary>Windows' display device (\\.\DISPLAY1) → the monitor's name and a key of name, model and port.</summary>
    private static Dictionary<string, (string friendly, string? key)> TargetNames()
    {
        var map = new Dictionary<string, (string, string?)>(StringComparer.OrdinalIgnoreCase);
        try
        {
            if (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, out uint np, out uint nm) != 0) return map;
            var paths = new DISPLAYCONFIG_PATH_INFO[np];
            var modes = new DISPLAYCONFIG_MODE_INFO[nm];
            if (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, ref np, paths, ref nm, modes, IntPtr.Zero) != 0) return map;
            for (int i = 0; i < np; i++)
            {
                var src = new DISPLAYCONFIG_SOURCE_DEVICE_NAME();
                src.header.type = 1; src.header.size = (uint)Marshal.SizeOf<DISPLAYCONFIG_SOURCE_DEVICE_NAME>();
                src.header.adapterId = paths[i].sourceAdapter; src.header.id = paths[i].sourceId;
                if (DisplayConfigGetDeviceInfo(ref src) != 0) continue;
                var tgt = new DISPLAYCONFIG_TARGET_DEVICE_NAME();
                tgt.header.type = 2; tgt.header.size = (uint)Marshal.SizeOf<DISPLAYCONFIG_TARGET_DEVICE_NAME>();
                tgt.header.adapterId = paths[i].targetAdapter; tgt.header.id = paths[i].targetId;
                if (DisplayConfigGetDeviceInfo(ref tgt) != 0) continue;
                string friendly = tgt.monitorFriendlyDeviceName ?? "";
                if (friendly.Length == 0 && tgt.outputTechnology == 0x80000000) friendly = "Built-in screen";
                string key = $"{friendly}|{tgt.edidManufactureId:X4}{tgt.edidProductCodeId:X4}|{tgt.outputTechnology:X}-{tgt.connectorInstance}";
                map[src.viewGdiDeviceName] = (friendly, key);
            }
        }
        catch (Exception ex) { Log.Write("screen names: " + ex.Message); }
        return map;
    }

    // ── Windows APIs ──

    private delegate bool MonitorEnumProc(IntPtr hMon, IntPtr hdc, ref RECT rc, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumDisplayMonitors(IntPtr hdc, IntPtr clip, MonitorEnumProc cb, IntPtr data);
    [DllImport("user32.dll", EntryPoint = "GetMonitorInfoW", CharSet = CharSet.Unicode)] private static extern bool GetMonitorInfoEx(IntPtr hMon, ref MONITORINFOEX mi);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct MONITORINFOEX
    {
        public int cbSize;
        public RECT rcMonitor, rcWork;
        public uint dwFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string szDevice;
    }

    private const uint QDC_ONLY_ACTIVE_PATHS = 2;

    [StructLayout(LayoutKind.Sequential)] private struct LUID { public uint Low; public int High; }

    [StructLayout(LayoutKind.Sequential)]
    private struct DISPLAYCONFIG_PATH_INFO
    {
        public LUID sourceAdapter; public uint sourceId, sourceModeIdx, sourceFlags;
        public LUID targetAdapter; public uint targetId, targetModeIdx, outputTechnology, rotation, scaling, refreshNum, refreshDen, scanLineOrdering;
        public int targetAvailable; public uint targetFlags;
        public uint flags;
    }

    [StructLayout(LayoutKind.Sequential, Size = 64)]
    private struct DISPLAYCONFIG_MODE_INFO { public uint infoType, id; public LUID adapterId; }

    [StructLayout(LayoutKind.Sequential)]
    private struct DISPLAYCONFIG_DEVICE_INFO_HEADER { public uint type, size; public LUID adapterId; public uint id; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct DISPLAYCONFIG_SOURCE_DEVICE_NAME
    {
        public DISPLAYCONFIG_DEVICE_INFO_HEADER header;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string viewGdiDeviceName;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct DISPLAYCONFIG_TARGET_DEVICE_NAME
    {
        public DISPLAYCONFIG_DEVICE_INFO_HEADER header;
        public uint flags, outputTechnology;
        public ushort edidManufactureId, edidProductCodeId;
        public uint connectorInstance;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string monitorFriendlyDeviceName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string monitorDevicePath;
    }

    [DllImport("user32.dll")] private static extern int GetDisplayConfigBufferSizes(uint flags, out uint numPaths, out uint numModes);
    [DllImport("user32.dll")]
    private static extern int QueryDisplayConfig(uint flags, ref uint numPaths, [Out] DISPLAYCONFIG_PATH_INFO[] paths, ref uint numModes, [Out] DISPLAYCONFIG_MODE_INFO[] modes, IntPtr topology);
    [DllImport("user32.dll")] private static extern int DisplayConfigGetDeviceInfo(ref DISPLAYCONFIG_SOURCE_DEVICE_NAME info);
    [DllImport("user32.dll")] private static extern int DisplayConfigGetDeviceInfo(ref DISPLAYCONFIG_TARGET_DEVICE_NAME info);
}
