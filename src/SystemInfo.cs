using System;
using System.Collections.Generic;
using System.Linq;
using System.Net.NetworkInformation;
using Microsoft.Win32;

namespace BarDock;

/// <summary>Virtual desktops, read from where Explorer stores them in the registry.</summary>
internal static class VirtualDesktops
{
    private const string Key = @"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

    public sealed record Desktop(Guid Id, string Name);

    /// <summary>All desktops in order, and the index of the current one.</summary>
    public static (List<Desktop> list, int current) Read()
    {
        var list = new List<Desktop>();
        int current = 0;
        try
        {
            using var k = Registry.CurrentUser.OpenSubKey(Key);
            if (k?.GetValue("VirtualDesktopIDs") is byte[] ids)
            {
                for (int i = 0; i + 16 <= ids.Length; i += 16)
                {
                    var id = new Guid(ids.AsSpan(i, 16));
                    using var dk = Registry.CurrentUser.OpenSubKey(Key + @"\Desktops\" + id.ToString("B"));
                    string name = dk?.GetValue("Name") as string ?? "";
                    list.Add(new Desktop(id, name.Length > 0 ? name : "Desktop " + (list.Count + 1)));
                }
            }
            // Windows 11 keeps the current desktop here; older builds keep it under SessionInfo.
            if (k?.GetValue("CurrentVirtualDesktop") is byte[] cur && cur.Length == 16)
            {
                var id = new Guid(cur);
                int idx = list.FindIndex(d => d.Id == id);
                if (idx >= 0) current = idx;
            }
        }
        catch (Exception ex) { Log.Write("desktops: " + ex.Message); }
        if (list.Count == 0) list.Add(new Desktop(Guid.Empty, "Desktop 1"));
        return (list, current);
    }

    /// <summary>Move from desktop <paramref name="from"/> to <paramref name="to"/> with Ctrl+Win+Left/Right.</summary>
    public static void SwitchTo(int from, int to)
    {
        ushort arrow = to > from ? Native.VK_RIGHT : Native.VK_LEFT;
        for (int i = 0; i < Math.Abs(to - from); i++)
            Native.SendKeys(Native.VK_CONTROL, Native.VK_LWIN, arrow);
    }
}

internal static class SystemStatus
{
    /// <summary>Battery percent, or null on a desktop PC without a battery.</summary>
    public static (int percent, bool charging)? Battery()
    {
        if (!Native.GetSystemPowerStatus(out var s)) return null;
        if ((s.BatteryFlag & 128) != 0 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100) return null;
        return (s.BatteryLifePercent, s.ACLineStatus == 1);
    }

    /// <summary>How long the battery should last at the current rate, or null when plugged in or Windows can't tell yet.</summary>
    public static TimeSpan? BatteryLeft()
    {
        if (!Native.GetSystemPowerStatus(out var s) || s.ACLineStatus == 1 || s.BatteryLifeTime < 0) return null;
        return TimeSpan.FromSeconds(s.BatteryLifeTime);
    }

    public enum Net { None, Wifi, Wired }

    public static Net Network()
    {
        try
        {
            var up = NetworkInterface.GetAllNetworkInterfaces()
                .Where(n => n.OperationalStatus == OperationalStatus.Up
                         && n.NetworkInterfaceType != NetworkInterfaceType.Loopback
                         && n.NetworkInterfaceType != NetworkInterfaceType.Tunnel
                         && !n.Description.Contains("Virtual", StringComparison.OrdinalIgnoreCase)
                         && !n.Description.Contains("Hyper-V", StringComparison.OrdinalIgnoreCase)
                         && n.GetIPProperties().GatewayAddresses.Count > 0)
                .ToList();
            if (up.Any(n => n.NetworkInterfaceType == NetworkInterfaceType.Wireless80211)) return Net.Wifi;
            if (up.Count > 0) return Net.Wired;
        }
        catch { }
        return Net.None;
    }
}
