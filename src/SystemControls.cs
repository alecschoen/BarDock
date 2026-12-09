using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32;
using Windows.Devices.Radios;

namespace BarDock;

/// <summary>The state of a switch in the Control Center.</summary>
internal enum SwitchState { Unknown, Unavailable, Off, On }

/// <summary>
/// The Windows side of the Control Center: Wi-Fi and Bluetooth radios, the connected network's name,
/// dark mode, Night light and opening Settings pages. Everything here may be slow or fail on some PCs,
/// so callers run it off the UI thread (the radio calls are async) and every failure is caught here.
/// </summary>
internal static class SystemControls
{
    private static readonly HashSet<string> Logged = new();

    /// <summary>Write a failure to the log once per area, so a timer that keeps failing doesn't fill it.</summary>
    internal static void LogOnce(string area, Exception ex)
    {
        lock (Logged) { if (!Logged.Add(area)) return; }
        Log.Write(area + ": " + ex.Message);
    }

    public static void OpenUri(string uri)
    {
        try { Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true }); }
        catch (Exception ex) { Log.Write("open " + uri + ": " + ex.Message); }
    }

    // ───────────────────────── Wi-Fi and Bluetooth radios ─────────────────────────

    private static Task<RadioAccessStatus>? _access;

    /// <summary>Whether the Wi-Fi and Bluetooth radios are on. Unavailable when there is no such radio or Windows says no.</summary>
    public static async Task<(SwitchState wifi, SwitchState bluetooth)> RadiosAsync()
    {
        try
        {
            _access ??= Radio.RequestAccessAsync().AsTask();
            RadioAccessStatus access;
            try { access = await _access; }
            catch { _access = null; throw; }
            if (access != RadioAccessStatus.Allowed) return (SwitchState.Unavailable, SwitchState.Unavailable);
            var radios = await Radio.GetRadiosAsync();
            return (StateOf(radios, RadioKind.WiFi), StateOf(radios, RadioKind.Bluetooth));
        }
        catch (Exception ex)
        {
            LogOnce("radios", ex);
            return (SwitchState.Unavailable, SwitchState.Unavailable);
        }
    }

    private static SwitchState StateOf(IReadOnlyList<Radio> radios, RadioKind kind)
    {
        var mine = radios.Where(r => r.Kind == kind).ToList();
        if (mine.Count == 0) return SwitchState.Unavailable;
        return mine.Any(r => r.State == RadioState.On) ? SwitchState.On : SwitchState.Off;
    }

    /// <summary>Turn the Wi-Fi (or Bluetooth) radio on or off. False if Windows didn't allow it or there is no radio.</summary>
    public static async Task<bool> SetRadioAsync(bool wifi, bool on)
    {
        try
        {
            var kind = wifi ? RadioKind.WiFi : RadioKind.Bluetooth;
            // Ask first: switching can be refused (or throw) for an app that hasn't.
            try
            {
                var access = await Radio.RequestAccessAsync();
                if (access != RadioAccessStatus.Allowed) { Log.Write("radio set: access " + access); return false; }
            }
            catch (Exception ex) { Log.Write($"radio access: {ex.GetType().Name} 0x{ex.HResult:X8} {ex.Message}".TrimEnd()); }
            var radios = await Radio.GetRadiosAsync();
            var mine = radios.Where(r => r.Kind == kind).ToList();
            if (mine.Count == 0) return false;
            bool ok = true;
            foreach (var r in mine)
            {
                var res = await r.SetStateAsync(on ? RadioState.On : RadioState.Off);
                if (res != RadioAccessStatus.Allowed) ok = false;
            }
            return ok;
        }
        catch (Exception ex)
        {
            Log.Write($"radio set: {ex.GetType().Name} 0x{ex.HResult:X8} {ex.Message}".TrimEnd());
            return false;
        }
    }

    // ───────────────────────── the Wi-Fi network's name ─────────────────────────

    [DllImport("wlanapi.dll")] private static extern uint WlanOpenHandle(uint clientVersion, IntPtr reserved, out uint negotiatedVersion, out IntPtr handle);
    [DllImport("wlanapi.dll")] private static extern uint WlanCloseHandle(IntPtr handle, IntPtr reserved);
    [DllImport("wlanapi.dll")] private static extern uint WlanEnumInterfaces(IntPtr handle, IntPtr reserved, out IntPtr list);
    [DllImport("wlanapi.dll")] private static extern uint WlanQueryInterface(IntPtr handle, ref Guid iface, int opCode, IntPtr reserved, out uint dataSize, out IntPtr data, IntPtr opcodeValueType);
    [DllImport("wlanapi.dll")] private static extern void WlanFreeMemory(IntPtr p);

    private const int WlanCurrentConnection = 7;   // wlan_intf_opcode_current_connection
    private const int WlanConnected = 1;           // wlan_interface_state_connected
    private const int InterfaceInfoSize = 16 + 512 + 4; // GUID, WCHAR[256] description, state
    private const int SsidLengthOffset = 4 + 4 + 512;   // state, mode, WCHAR[256] profile name, then DOT11_SSID

    /// <summary>The name of the Wi-Fi network this PC is on, or null when it isn't on one.</summary>
    public static string? WifiName()
    {
        if (SystemStatus.Network() != SystemStatus.Net.Wifi) return null;
        string? name = null;
        try { name = SsidFromWlan(); }
        catch (Exception ex) { LogOnce("wlan", ex); }
        // Newer Windows only gives the network's name to apps with location access; the connection's
        // profile name is the same name in nearly every case.
        if (string.IsNullOrEmpty(name))
        {
            try
            {
                foreach (var p in Windows.Networking.Connectivity.NetworkInformation.GetConnectionProfiles())
                {
                    if (p.IsWlanConnectionProfile && p.GetNetworkConnectivityLevel() != Windows.Networking.Connectivity.NetworkConnectivityLevel.None)
                    {
                        name = p.ProfileName;
                        break;
                    }
                }
            }
            catch (Exception ex) { LogOnce("wifi profile", ex); }
        }
        return string.IsNullOrEmpty(name) ? null : name;
    }

    private static string? SsidFromWlan()
    {
        if (WlanOpenHandle(2, IntPtr.Zero, out _, out var h) != 0) return null;
        IntPtr list = IntPtr.Zero;
        try
        {
            if (WlanEnumInterfaces(h, IntPtr.Zero, out list) != 0 || list == IntPtr.Zero) return null;
            int count = Marshal.ReadInt32(list, 0);
            for (int i = 0; i < count; i++)
            {
                IntPtr item = list + 8 + i * InterfaceInfoSize;
                if (Marshal.ReadInt32(item, 16 + 512) != WlanConnected) continue;
                var id = Marshal.PtrToStructure<Guid>(item);
                if (WlanQueryInterface(h, ref id, WlanCurrentConnection, IntPtr.Zero, out uint size, out var data, IntPtr.Zero) != 0 || data == IntPtr.Zero) continue;
                try
                {
                    if (size < SsidLengthOffset + 4 + 32) continue;
                    int len = Math.Clamp(Marshal.ReadInt32(data, SsidLengthOffset), 0, 32);
                    if (len == 0) continue;
                    var bytes = new byte[len];
                    Marshal.Copy(data + SsidLengthOffset + 4, bytes, 0, len);
                    return Encoding.UTF8.GetString(bytes);
                }
                finally { WlanFreeMemory(data); }
            }
            return null;
        }
        finally
        {
            if (list != IntPtr.Zero) WlanFreeMemory(list);
            WlanCloseHandle(h, IntPtr.Zero);
        }
    }

    // ───────────────────────── dark mode ─────────────────────────

    private const string PersonalizeKey = @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr SendMessageTimeout(IntPtr hWnd, int msg, IntPtr wParam, string lParam, int flags, int timeout, out IntPtr result);

    /// <summary>Whether Windows' apps are in dark mode (null if it can't be read).</summary>
    public static bool? DarkMode()
    {
        try
        {
            using var k = Registry.CurrentUser.OpenSubKey(PersonalizeKey);
            return k?.GetValue("AppsUseLightTheme") is int v && v == 0;
        }
        catch (Exception ex) { LogOnce("dark mode", ex); return null; }
    }

    /// <summary>Put Windows' apps and Windows itself in dark (or light) mode, and tell open apps so they follow.</summary>
    public static void SetDarkMode(bool dark)
    {
        try
        {
            using (var k = Registry.CurrentUser.CreateSubKey(PersonalizeKey))
            {
                k.SetValue("AppsUseLightTheme", dark ? 0 : 1, RegistryValueKind.DWord);
                k.SetValue("SystemUsesLightTheme", dark ? 0 : 1, RegistryValueKind.DWord);
            }
            const int WM_SETTINGCHANGE = 0x1A, SMTO_ABORTIFHUNG = 2;
            SendMessageTimeout(Native.HWND_BROADCAST, WM_SETTINGCHANGE, IntPtr.Zero, "ImmersiveColorSet", SMTO_ABORTIFHUNG, 200, out _);
        }
        catch (Exception ex) { Log.Write("dark mode set: " + ex.Message); }
    }

    // ───────────────────────── Night light ─────────────────────────
    // Windows keeps Night light's on/off state in a small binary value with no public API. The layout below
    // is the one Windows 10 and 11 write (documented by the open-source sem-reg project):
    //   43 42 01 00 0A 02 01 00 2A 06 <seconds since 1970, LEB128> 2A 2B 0E <body length, LEB128> 43 42 01
    //   body: 00 [10 00 when on] [D0 0A 02 when switched by hand] C6 14 <FILETIME, LEB128> 00 00 00 00
    // Before Night light was ever switched on, the value is just the header and an empty record:
    //   43 42 01 00 0A 02 01 00 2A 2A 00 00 00   (off)
    // Anything else is left alone and Settings opens instead.

    private const string NightKey = @"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";
    private static readonly byte[] NightHead = { 0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06 };
    private static readonly byte[] NightNeverUsed = { 0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x2A, 0x00, 0x00, 0x00 };
    private static readonly object NightGate = new();
    private static byte[]? _nightBefore;

    /// <summary>Whether Night light is on; null when its stored state isn't in a layout BarDock knows.</summary>
    public static bool? NightLight()
    {
        try
        {
            using var k = Registry.CurrentUser.OpenSubKey(NightKey);
            if (k == null) return false; // never used: it's off
            if (k.GetValue("Data") is not byte[] data) return false;
            return ParseNight(data, out _);
        }
        catch (Exception ex) { LogOnce("night light", ex); return null; }
    }

    /// <summary>
    /// Turn Night light on or off by rewriting its stored state. False when the state isn't in the expected
    /// layout or the write didn't stick (the old value is put back); then the caller opens Settings instead.
    /// </summary>
    public static bool SetNightLight(bool on)
    {
        lock (NightGate)
        {
            try
            {
                using var k = Registry.CurrentUser.OpenSubKey(NightKey, writable: true);
                if (k?.GetValue("Data") is not byte[] old) return false;
                if (ParseNight(old, out ulong epoch) is not bool) { LogOnce("night light layout", new FormatException("unexpected layout: " + Convert.ToHexString(old.Length > 64 ? old[..64] : old))); return false; }
                var fresh = BuildNight(on, epoch);
                _nightBefore = old;
                k.SetValue("Data", fresh, RegistryValueKind.Binary);
                // Read it back: if it doesn't say what we wrote, undo.
                if (k.GetValue("Data") is byte[] check && ParseNight(check, out _) == on) return true;
                Log.Write("night light: the new state didn't read back, putting the old one back");
                k.SetValue("Data", old, RegistryValueKind.Binary);
                return false;
            }
            catch (Exception ex)
            {
                Log.Write("night light set: " + ex.Message);
                UndoNightLight();
                return false;
            }
        }
    }

    /// <summary>Put back Night light's stored state from before BarDock's last change.</summary>
    public static void UndoNightLight()
    {
        lock (NightGate)
        {
            if (_nightBefore == null) return;
            try
            {
                using var k = Registry.CurrentUser.CreateSubKey(NightKey);
                k.SetValue("Data", _nightBefore, RegistryValueKind.Binary);
            }
            catch (Exception ex) { Log.Write("night light undo: " + ex.Message); }
        }
    }

    /// <summary>On or off from the stored bytes, or null if they aren't in the known layout.</summary>
    private static bool? ParseNight(byte[] d, out ulong epoch)
    {
        epoch = 0;
        if (d.AsSpan().SequenceEqual(NightNeverUsed)) return false;
        int i = 0;
        if (!Expect(d, ref i, NightHead)) return null;
        if (!ReadLeb(d, ref i, out epoch)) return null;
        if (!Expect(d, ref i, 0x2A, 0x2B, 0x0E)) return null;
        if (!ReadLeb(d, ref i, out ulong bodyLen)) return null;
        if (!Expect(d, ref i, 0x43, 0x42, 0x01)) return null;
        if ((ulong)(d.Length - i) != bodyLen) return null;
        if (!Expect(d, ref i, 0x00)) return null;
        bool on = Expect(d, ref i, 0x10, 0x00);
        Expect(d, ref i, 0xD0, 0x0A, 0x02); // switched by hand rather than by the schedule
        if (!Expect(d, ref i, 0xC6, 0x14)) return null;
        if (!ReadLeb(d, ref i, out _)) return null;
        if (!Expect(d, ref i, 0x00, 0x00, 0x00, 0x00)) return null;
        return i == d.Length ? on : null;
    }

    private static byte[] BuildNight(bool on, ulong oldEpoch)
    {
        var body = new List<byte> { 0x00 };
        if (on) body.AddRange(new byte[] { 0x10, 0x00 });
        body.AddRange(new byte[] { 0xD0, 0x0A, 0x02 }); // switched by hand
        body.AddRange(new byte[] { 0xC6, 0x14 });
        WriteLeb(body, (ulong)DateTime.UtcNow.ToFileTimeUtc());
        body.AddRange(new byte[] { 0x00, 0x00, 0x00, 0x00 });

        // The change time must move forward, or Windows ignores the new value.
        ulong now = (ulong)DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        var all = new List<byte>(NightHead);
        WriteLeb(all, Math.Max(now, oldEpoch + 2));
        all.AddRange(new byte[] { 0x2A, 0x2B, 0x0E });
        WriteLeb(all, (ulong)body.Count);
        all.AddRange(new byte[] { 0x43, 0x42, 0x01 });
        all.AddRange(body);
        return all.ToArray();
    }

    private static bool Expect(byte[] d, ref int i, params byte[] want)
    {
        if (i + want.Length > d.Length) return false;
        for (int n = 0; n < want.Length; n++) if (d[i + n] != want[n]) return false;
        i += want.Length;
        return true;
    }

    private static bool ReadLeb(byte[] d, ref int i, out ulong value)
    {
        value = 0;
        for (int shift = 0; shift < 64 && i < d.Length; shift += 7)
        {
            byte b = d[i++];
            value |= (ulong)(b & 0x7F) << shift;
            if ((b & 0x80) == 0) return true;
        }
        return false;
    }

    private static void WriteLeb(List<byte> to, ulong value)
    {
        do
        {
            byte b = (byte)(value & 0x7F);
            value >>= 7;
            if (value != 0) b |= 0x80;
            to.Add(b);
        } while (value != 0);
    }
}

/// <summary>
/// The brightness of the main display: a laptop's own panel through WMI, or an external monitor over DDC/CI.
/// Setting it is slow (DDC especially), so writes go to one background worker that only writes the latest
/// value, at most every 150 ms.
/// </summary>
internal static class DisplayBrightness
{
    public enum Source { Unknown, None, Laptop, Monitor }

    /// <summary>Where the brightness comes from, found the first time the card opens.</summary>
    public static Source Found { get; private set; } = Source.Unknown;

    private static readonly object Io = new();   // one WMI/DDC call at a time
    private static readonly object Gate = new();
    private static int _pending = -1;
    private static bool _running;

    /// <summary>
    /// The brightness 0–100, or null if it can't be read. With <paramref name="probe"/>, look again for a
    /// laptop panel or a DDC monitor (a monitor may have been plugged in since); otherwise use what was found.
    /// Slow: call it off the UI thread.
    /// </summary>
    public static int? Read(bool probe)
    {
        lock (Io)
        {
            if (probe || Found == Source.Unknown)
            {
                var v = ReadWmi();
                if (v != null) { Found = Source.Laptop; return v; }
                v = ReadDdc();
                Found = v != null ? Source.Monitor : Source.None;
                return v;
            }
            return Found switch
            {
                Source.Laptop => ReadWmi(),
                Source.Monitor => ReadDdc(),
                _ => null,
            };
        }
    }

    /// <summary>The brightness changed (0–100): from a laptop's keys or Windows (see the bar's power notification),
    /// or set from BarDock. Raised on the UI thread.</summary>
    public static event Action<int>? Changed;

    public static void Announce(int value)
    {
        Last = Math.Clamp(value, 0, 100);
        Changed?.Invoke(Last.Value);
    }

    /// <summary>The last brightness asked for or announced, if any (so the island can step it with the wheel).</summary>
    public static int? Last { get; set; }

    /// <summary>Ask for a new brightness. Returns at once; the newest value wins.</summary>
    public static void Set(int value)
    {
        Last = Math.Clamp(value, 0, 100);
        Announce(Last.Value);
        lock (Gate)
        {
            _pending = Math.Clamp(value, 0, 100);
            if (_running) return;
            _running = true;
        }
        Task.Run(Worker);
    }

    private static void Worker()
    {
        while (true)
        {
            int v;
            lock (Gate)
            {
                if (_pending < 0) { _running = false; return; }
                v = _pending;
                _pending = -1;
            }
            var sw = Stopwatch.StartNew();
            try
            {
                lock (Io)
                {
                    if (Found == Source.Laptop) WriteWmi(v);
                    else if (Found == Source.Monitor) WriteDdc(v);
                }
            }
            catch (Exception ex) { SystemControls.LogOnce("brightness set", ex); }
            int rest = 150 - (int)sw.ElapsedMilliseconds;
            if (rest > 0) Thread.Sleep(rest);
        }
    }

    // ── laptop panel (WMI, through the scripting COM objects so no extra package is needed) ──

    private static dynamic? WmiService()
    {
        var t = Type.GetTypeFromProgID("WbemScripting.SWbemLocator");
        if (t == null) return null;
        dynamic? loc = Activator.CreateInstance(t);
        return loc?.ConnectServer(".", @"root\wmi");
    }

    private static int? ReadWmi()
    {
        try
        {
            dynamic? svc = WmiService();
            if (svc == null) return null;
            dynamic set = svc.ExecQuery("SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE");
            int n = (int)set.Count;
            if (n == 0) return null;
            dynamic o = set.ItemIndex(0);
            object value = o.Properties_.Item("CurrentBrightness").Value;
            return Math.Clamp(Convert.ToInt32(value), 0, 100);
        }
        catch (Exception ex) { SystemControls.LogOnce("brightness wmi", ex); return null; } // a desktop PC has no such panel
    }

    private static void WriteWmi(int v)
    {
        dynamic? svc = WmiService();
        if (svc == null) return;
        dynamic set = svc.ExecQuery("SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE");
        int n = (int)set.Count;
        for (int i = 0; i < n; i++)
        {
            dynamic o = set.ItemIndex(i);
            dynamic args = o.Methods_.Item("WmiSetBrightness").InParameters.SpawnInstance_();
            args.Properties_.Item("Timeout").Value = 1;
            args.Properties_.Item("Brightness").Value = (byte)v;
            o.ExecMethod_("WmiSetBrightness", args);
        }
    }

    // ── external monitor (DDC/CI) ──

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct PHYSICAL_MONITOR
    {
        public IntPtr hPhysicalMonitor;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string szPhysicalMonitorDescription;
    }

    [DllImport("dxva2.dll")] private static extern bool GetNumberOfPhysicalMonitorsFromHMONITOR(IntPtr hMonitor, out uint count);
    [DllImport("dxva2.dll")] private static extern bool GetPhysicalMonitorsFromHMONITOR(IntPtr hMonitor, uint count, [Out] PHYSICAL_MONITOR[] monitors);
    [DllImport("dxva2.dll")] private static extern bool DestroyPhysicalMonitors(uint count, PHYSICAL_MONITOR[] monitors);
    [DllImport("dxva2.dll")] private static extern bool GetMonitorBrightness(IntPtr monitor, out uint min, out uint current, out uint max);
    [DllImport("dxva2.dll")] private static extern bool SetMonitorBrightness(IntPtr monitor, uint value);

    private static T? WithMonitors<T>(Func<PHYSICAL_MONITOR[], T?> use)
    {
        var hmon = Native.MonitorFromPoint(new Native.POINT { X = 0, Y = 0 }, Native.MONITOR_DEFAULTTOPRIMARY);
        if (hmon == IntPtr.Zero || !GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, out uint n) || n == 0) return default;
        var mons = new PHYSICAL_MONITOR[n];
        if (!GetPhysicalMonitorsFromHMONITOR(hmon, n, mons)) return default;
        try { return use(mons); }
        finally { DestroyPhysicalMonitors(n, mons); }
    }

    private static int? ReadDdc()
    {
        try
        {
            return WithMonitors<int?>(mons =>
            {
                foreach (var m in mons)
                {
                    if (GetMonitorBrightness(m.hPhysicalMonitor, out uint min, out uint cur, out uint max) && max > min)
                        return (int)Math.Round((Math.Clamp(cur, min, max) - min) * 100.0 / (max - min));
                }
                return null;
            });
        }
        catch (Exception ex) { SystemControls.LogOnce("brightness ddc", ex); return null; }
    }

    private static void WriteDdc(int v)
    {
        WithMonitors<bool>(mons =>
        {
            foreach (var m in mons)
            {
                if (GetMonitorBrightness(m.hPhysicalMonitor, out uint min, out _, out uint max) && max > min)
                    SetMonitorBrightness(m.hPhysicalMonitor, min + (uint)Math.Round((max - min) * v / 100.0));
            }
            return true;
        });
    }
}

/// <summary>The sound outputs (speakers, headphones…) and which one Windows uses.</summary>
internal static class AudioOutputs
{
    /// <summary>What kind of thing the sound comes out of, for its icon.</summary>
    public enum Kind { Speakers, Headphones, Headset, Earbuds, BluetoothSpeaker, Screen }

    public sealed record Device(string Id, string Name, Kind Kind = Kind.Speakers);

    /// <summary>The icon for sound going to <paramref name="kind"/>. Speakers show the level in their waves;
    /// anything else is drawn as itself, crossed out when muted.</summary>
    public static string Icon(Kind kind, int level, bool muted)
    {
        bool silent = muted || level <= 0;
        string? device = kind switch
        {
            Kind.Headphones => Icons.Headphones,
            Kind.Headset => Icons.Headset,
            Kind.Earbuds => Icons.Earbuds,
            Kind.BluetoothSpeaker => Icons.BtSpeaker,
            Kind.Screen => Icons.Screen,
            _ => null,
        };
        if (device != null) return silent ? device + Icons.Slash : device;
        return silent ? Icons.Mute : level > 60 ? Icons.VolumeLoud : Icons.Volume;
    }

    // Created by CLSID, not through a [ComImport] class: the enumerator is one shared object, and a typed class in
    // two places makes whichever runs second fail its cast.
    private static readonly Type? EnumeratorType = Type.GetTypeFromCLSID(new Guid("BCDE0395-E52F-467C-8E3D-C4579291692E"));

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceEnumerator
    {
        [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection? devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice? device);
        [PreserveSig] int GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IMMDevice? device);
        [PreserveSig] int RegisterEndpointNotificationCallback(IMMNotificationClient client);
        [PreserveSig] int UnregisterEndpointNotificationCallback(IMMNotificationClient client);
    }

    [ComImport, Guid("7991EEC9-7E89-4D85-8390-6C703CEC60C0"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMNotificationClient
    {
        [PreserveSig] int OnDeviceStateChanged([MarshalAs(UnmanagedType.LPWStr)] string id, int state);
        [PreserveSig] int OnDeviceAdded([MarshalAs(UnmanagedType.LPWStr)] string id);
        [PreserveSig] int OnDeviceRemoved([MarshalAs(UnmanagedType.LPWStr)] string id);
        [PreserveSig] int OnDefaultDeviceChanged(int flow, int role, [MarshalAs(UnmanagedType.LPWStr)] string? id);
        [PreserveSig] int OnPropertyValueChanged([MarshalAs(UnmanagedType.LPWStr)] string id, PROPERTYKEY key);
    }

    /// <summary>Hears Windows change its sound output. Called on one of Windows' threads.</summary>
    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    private sealed class Listener : IMMNotificationClient
    {
        public int OnDeviceStateChanged(string id, int state) => 0;
        public int OnDeviceAdded(string id) => 0;
        public int OnDeviceRemoved(string id) => 0;
        public int OnDefaultDeviceChanged(int flow, int role, string? id)
        {
            if (flow == eRender && role == eMultimedia) try { DefaultChanged?.Invoke(); } catch { }
            return 0;
        }
        public int OnPropertyValueChanged(string id, PROPERTYKEY key) => 0;
    }

    /// <summary>Windows switched its sound output (headphones plugged in, earbuds connected, picked in Settings).
    /// Raised on one of Windows' threads: hand it to the UI thread before touching anything.</summary>
    public static event Action? DefaultChanged;

    private static object? _watchEnum;
    private static Listener? _listener;

    /// <summary>True once Windows tells BarDock about output changes; until then, look now and then.</summary>
    public static bool Watching => _listener != null;

    /// <summary>Start hearing output changes (once; call on the UI thread).</summary>
    public static void Watch()
    {
        if (_listener != null) return;
        try
        {
            var en = (IMMDeviceEnumerator)Activator.CreateInstance(EnumeratorType!)!;
            var l = new Listener();
            if (en.RegisterEndpointNotificationCallback(l) == 0) { _watchEnum = en; _listener = l; }
        }
        catch (Exception ex) { SystemControls.LogOnce("audio watch", ex); }
    }

    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceCollection
    {
        [PreserveSig] int GetCount(out uint count);
        [PreserveSig] int Item(uint index, out IMMDevice? device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDevice
    {
        [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object? iface);
        [PreserveSig] int OpenPropertyStore(int access, out IPropertyStore? store);
        [PreserveSig] int GetId([MarshalAs(UnmanagedType.LPWStr)] out string? id);
        [PreserveSig] int GetState(out int state);
    }

    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPropertyStore
    {
        [PreserveSig] int GetCount(out uint count);
        [PreserveSig] int GetAt(uint index, out PROPERTYKEY key);
        [PreserveSig] int GetValue(ref PROPERTYKEY key, out PROPVARIANT value);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROPERTYKEY { public Guid fmtid; public int pid; }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROPVARIANT
    {
        public ushort vt;
        public ushort r1, r2, r3;
        public IntPtr p;
        public IntPtr p2;
    }

    [DllImport("ole32.dll")] private static extern int PropVariantClear(ref PROPVARIANT pv);

    // Not documented by Microsoft, but stable since Windows 7 and what sound switchers use on Windows 10 and 11.
    [ComImport, Guid("870AF99C-171D-4F9E-AF0D-E63DF40C2BC9")]
    private class PolicyConfigClientCom { }

    [ComImport, Guid("F8679F50-850A-41CF-9C72-430F290290C8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPolicyConfig
    {
        [PreserveSig] int GetMixFormat([MarshalAs(UnmanagedType.LPWStr)] string device, IntPtr format);
        [PreserveSig] int GetDeviceFormat([MarshalAs(UnmanagedType.LPWStr)] string device, int useDefault, IntPtr format);
        [PreserveSig] int ResetDeviceFormat([MarshalAs(UnmanagedType.LPWStr)] string device);
        [PreserveSig] int SetDeviceFormat([MarshalAs(UnmanagedType.LPWStr)] string device, IntPtr endpointFormat, IntPtr mixFormat);
        [PreserveSig] int GetProcessingPeriod([MarshalAs(UnmanagedType.LPWStr)] string device, int useDefault, IntPtr defaultPeriod, IntPtr minimumPeriod);
        [PreserveSig] int SetProcessingPeriod([MarshalAs(UnmanagedType.LPWStr)] string device, IntPtr period);
        [PreserveSig] int GetShareMode([MarshalAs(UnmanagedType.LPWStr)] string device, IntPtr mode);
        [PreserveSig] int SetShareMode([MarshalAs(UnmanagedType.LPWStr)] string device, IntPtr mode);
        [PreserveSig] int GetPropertyValue([MarshalAs(UnmanagedType.LPWStr)] string device, int fxStore, IntPtr key, IntPtr value);
        [PreserveSig] int SetPropertyValue([MarshalAs(UnmanagedType.LPWStr)] string device, int fxStore, IntPtr key, IntPtr value);
        [PreserveSig] int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string device, int role);
        [PreserveSig] int SetEndpointVisibility([MarshalAs(UnmanagedType.LPWStr)] string device, int visible);
    }

    private const int eRender = 0, eMultimedia = 1, DEVICE_STATE_ACTIVE = 1, VT_LPWSTR = 31, VT_UI4 = 19;
    private static readonly Guid FriendlyNameFmt = new("A45C254E-DF1C-4EFD-8020-67D146A850E0"); // PKEY_Device_FriendlyName
    private static readonly Guid FormFactorFmt = new("1DA5D803-D492-4EDD-8C23-E0C0FFEE7F0E");   // PKEY_AudioEndpoint_FormFactor, pid 0
    private static readonly Guid DeviceOnFmt = new("B3F8FA53-0004-438E-9003-51A46E139BFC");     // pid 2: the device under the endpoint, like {1}.BTHENUM\…

    /// <summary>The active outputs and the id of the default one. Call it on the UI thread, where the volume is read too.</summary>
    public static (List<Device> list, string? defaultId) List()
    {
        var list = new List<Device>();
        string? def = null;
        try
        {
            var en = (IMMDeviceEnumerator)Activator.CreateInstance(EnumeratorType!)!;
            if (en.GetDefaultAudioEndpoint(eRender, eMultimedia, out var d) == 0 && d != null && d.GetId(out var id) == 0) def = id;
            if (en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE, out var all) != 0 || all == null) return (list, def);
            all.GetCount(out uint n);
            for (uint i = 0; i < n; i++)
            {
                if (all.Item(i, out var dev) != 0 || dev == null || dev.GetId(out var devId) != 0 || devId == null) continue;
                list.Add(Describe(dev, devId));
            }
        }
        catch (Exception ex) { SystemControls.LogOnce("audio outputs", ex); }
        return (list, def);
    }

    /// <summary>The output Windows plays to now, or null if there is none. On the UI thread, like <see cref="List"/>.</summary>
    public static Device? Default()
    {
        try
        {
            var en = (IMMDeviceEnumerator)Activator.CreateInstance(EnumeratorType!)!;
            if (en.GetDefaultAudioEndpoint(eRender, eMultimedia, out var d) != 0 || d == null || d.GetId(out var id) != 0 || id == null) return null;
            return Describe(d, id);
        }
        catch (Exception ex) { SystemControls.LogOnce("audio default", ex); return null; }
    }

    private static Device Describe(IMMDevice dev, string id)
    {
        if (dev.OpenPropertyStore(0 /* STGM_READ */, out var store) != 0 || store == null) return new Device(id, "Speakers");
        string name = Text(store, FriendlyNameFmt, 14) ?? "Speakers";
        return new Device(id, name, KindOf(Number(store, FormFactorFmt, 0), Text(store, DeviceOnFmt, 2), name));
    }

    /// <summary>
    /// Windows' form factor says headphones, headset, speakers or a screen (HDMI, DisplayPort). For Bluetooth it
    /// comes from the device's own class, so a Bluetooth loudspeaker says Speakers. Earbuds say Headphones like any
    /// other, so they're told apart by name.
    /// </summary>
    internal static Kind KindOf(uint? formFactor, string? under, string name)
    {
        bool bluetooth = under != null && under.Contains("BTH", StringComparison.OrdinalIgnoreCase);
        bool buds = name.Contains("buds", StringComparison.OrdinalIgnoreCase) || name.Contains("pods", StringComparison.OrdinalIgnoreCase)
                    || name.Contains("earphone", StringComparison.OrdinalIgnoreCase);
        switch (formFactor)
        {
            case 3: return bluetooth && buds ? Kind.Earbuds : Kind.Headphones;           // Headphones
            case 5 or 6: return bluetooth && buds ? Kind.Earbuds : Kind.Headset;         // Headset, Handset
            case 9: return Kind.Screen;                                                   // DigitalAudioDisplayDevice
            default:
                if (bluetooth) return buds ? Kind.Earbuds : Kind.BluetoothSpeaker;       // a Bluetooth loudspeaker
                return Kind.Speakers;
        }
    }

    private static string? Text(IPropertyStore store, Guid fmt, int pid)
    {
        var key = new PROPERTYKEY { fmtid = fmt, pid = pid };
        if (store.GetValue(ref key, out var pv) != 0) return null;
        try { return pv.vt == VT_LPWSTR && pv.p != IntPtr.Zero ? Marshal.PtrToStringUni(pv.p) : null; }
        finally { PropVariantClear(ref pv); }
    }

    private static uint? Number(IPropertyStore store, Guid fmt, int pid)
    {
        var key = new PROPERTYKEY { fmtid = fmt, pid = pid };
        if (store.GetValue(ref key, out var pv) != 0) return null;
        try { return pv.vt == VT_UI4 ? (uint)(pv.p.ToInt64() & 0xFFFFFFFF) : null; }
        finally { PropVariantClear(ref pv); }
    }

    /// <summary>
    /// Make <paramref name="id"/> Windows' output for everything (console, media and calls). Runs on a short-lived
    /// STA thread: the policy object has no published proxy, so it's called from the kind of thread sound settings use.
    /// </summary>
    public static Task<bool> SetDefaultAsync(string id)
    {
        var done = new TaskCompletionSource<bool>();
        try
        {
            var th = new Thread(() => done.TrySetResult(SetDefault(id))) { IsBackground = true, Name = "BarDock sound output" };
            th.SetApartmentState(ApartmentState.STA);
            th.Start();
        }
        catch (Exception ex) { Log.Write("audio output set: " + ex.Message); done.TrySetResult(false); }
        return done.Task;
    }

    private static bool SetDefault(string id)
    {
        try
        {
            if (new PolicyConfigClientCom() is not IPolicyConfig pc) { Log.Write("audio outputs: no policy config"); return false; }
            bool ok = true;
            for (int role = 0; role <= 2; role++)
                if (pc.SetDefaultEndpoint(id, role) != 0) ok = false;
            return ok;
        }
        catch (Exception ex) { Log.Write("audio output set: " + ex.Message); return false; }
    }
}
