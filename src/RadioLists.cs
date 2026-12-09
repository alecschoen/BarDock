using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using Windows.Devices.Enumeration;
using Windows.Devices.WiFi;
using Windows.Networking.Connectivity;
using Windows.Security.Credentials;

namespace BarDock;

/// <summary>
/// The Wi-Fi networks around, for the Control Center's list: scan, connect (with a password for a new locked
/// network) and disconnect. Windows keeps the passwords, as it does when you connect from its own list.
/// </summary>
internal static class WifiNetworks
{
    public sealed record Net(string Ssid, int Bars, bool Secured, bool Known, bool Connected, WiFiAvailableNetwork? Raw);

    public enum Status { Ok, NoAdapter, Denied }

    private static WiFiAdapter? _adapter;

    /// <summary>A test aid: with a file named "fake-radios" next to the settings, the lists show made-up
    /// networks and devices, so the cards can be tried on a PC without Wi-Fi or Bluetooth.</summary>
    public static bool Fake => File.Exists(System.IO.Path.Combine(Settings.Folder, "fake-radios"));

    /// <summary>The networks in reach, the connected one first, then known ones, then by strength.
    /// <paramref name="fresh"/> asks the adapter to look again (a few seconds) instead of using its last scan.</summary>
    public static async Task<(Status, List<Net>)> ScanAsync(bool fresh)
    {
        if (Fake) return (Status.Ok, FakeNets());
        try
        {
            var access = await WiFiAdapter.RequestAccessAsync();
            if (access != WiFiAccessStatus.Allowed) return (Status.Denied, new());
            var adapters = await WiFiAdapter.FindAllAdaptersAsync();
            if (adapters.Count == 0) return (Status.NoAdapter, new());
            var a = _adapter = adapters[0];
            if (fresh)
            {
                try { await a.ScanAsync(); }
                catch (Exception ex) { SystemControls.LogOnce("wifi scan", ex); }
            }
            string? connected = null;
            try
            {
                var p = await a.NetworkAdapter.GetConnectedProfileAsync();
                connected = p?.WlanConnectionProfileDetails?.GetConnectedSsid();
            }
            catch (Exception ex) { SystemControls.LogOnce("wifi connected", ex); }
            var known = KnownNames();
            var list = a.NetworkReport.AvailableNetworks
                .Where(n => !string.IsNullOrWhiteSpace(n.Ssid))
                .GroupBy(n => n.Ssid)
                .Select(g => g.OrderByDescending(n => n.NetworkRssiInDecibelMilliwatts).First())
                .Select(n => new Net(n.Ssid, n.SignalBars, IsSecured(n), known.Contains(n.Ssid), n.Ssid == connected, n))
                .OrderByDescending(n => n.Connected).ThenByDescending(n => n.Known).ThenByDescending(n => n.Bars).ThenBy(n => n.Ssid)
                .ToList();
            return (Status.Ok, list);
        }
        catch (Exception ex)
        {
            SystemControls.LogOnce("wifi list", ex);
            return (Status.NoAdapter, new());
        }
    }

    private static bool IsSecured(WiFiAvailableNetwork n) =>
        n.SecuritySettings.NetworkAuthenticationType is not (NetworkAuthenticationType.Open80211 or NetworkAuthenticationType.None or NetworkAuthenticationType.Unknown);

    private static HashSet<string> KnownNames()
    {
        var set = new HashSet<string>(StringComparer.Ordinal);
        try
        {
            foreach (var p in NetworkInformation.GetConnectionProfiles())
                if (p.IsWlanConnectionProfile && !string.IsNullOrEmpty(p.ProfileName)) set.Add(p.ProfileName);
        }
        catch (Exception ex) { SystemControls.LogOnce("wifi profiles", ex); }
        return set;
    }

    /// <summary>Connect; null when it worked, else a short reason. <paramref name="password"/> only for a
    /// locked network Windows doesn't know yet.</summary>
    public static async Task<string?> ConnectAsync(Net n, string? password, bool automatic)
    {
        if (Fake)
        {
            await Task.Delay(1200);
            return password == "wrong" ? "Wrong password" : null;
        }
        var a = _adapter;
        if (a == null || n.Raw == null) return "Not available";
        try
        {
            var kind = automatic ? WiFiReconnectionKind.Automatic : WiFiReconnectionKind.Manual;
            var r = password == null
                ? await a.ConnectAsync(n.Raw, kind)
                : await a.ConnectAsync(n.Raw, kind, new PasswordCredential { Password = password });
            return r.ConnectionStatus switch
            {
                WiFiConnectionStatus.Success => null,
                WiFiConnectionStatus.InvalidCredential => "Wrong password",
                WiFiConnectionStatus.Timeout => "No answer",
                WiFiConnectionStatus.NetworkNotAvailable => "Out of reach",
                WiFiConnectionStatus.AccessRevoked => "Not allowed",
                WiFiConnectionStatus.UnsupportedAuthenticationProtocol => "Not supported",
                _ => "Couldn’t connect",
            };
        }
        catch (Exception ex)
        {
            Log.Write("wifi connect: " + ex.Message);
            return "Couldn’t connect";
        }
    }

    public static void Disconnect()
    {
        if (Fake) return;
        try { _adapter?.Disconnect(); }
        catch (Exception ex) { Log.Write("wifi disconnect: " + ex.Message); }
    }

    private static List<Net> FakeNets() => new()
    {
        new("Home", 4, true, true, true, null),
        new("Neighbours 5G", 3, true, false, false, null),
        new("Corner Café Guest", 2, false, false, false, null),
        new("DIRECT-42 Printer", 2, true, false, false, null),
        new("Office-2.4", 1, true, true, false, null),
    };
}

/// <summary>
/// Bluetooth devices for the Control Center's list: the paired ones (connected or not, with their battery when
/// they report it), the ones nearby that could be paired, and connecting or disconnecting headphones and
/// speakers. Windows has no public switch to connect other kinds; those connect by themselves when used.
/// </summary>
internal static class BtDevices
{
    public enum Kind { Audio, Input, Phone, Other }

    public sealed record Device(string Id, string Name, bool Connected, int? Battery, Kind Kind, Guid Container, bool CanSwitch);

    private const string ClassicProto = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}", LeProto = "{bb7bb05e-5972-42b5-94fc-76eaa7084d49}";
    private const string IsConnected = "System.Devices.Aep.IsConnected", ContainerKey = "System.Devices.Aep.ContainerId",
        CodMajor = "System.Devices.Aep.Bluetooth.Cod.Major", LeCategory = "System.Devices.Aep.Bluetooth.Le.Appearance.Category";
    private const string BatteryKey = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2"; // DEVPKEY_Bluetooth_Battery
    private static readonly string[] Props = { IsConnected, ContainerKey, CodMajor, LeCategory };

    private static string Aqs(string proto, bool paired) =>
        $"System.Devices.Aep.ProtocolId:=\"{proto}\" AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#{(paired ? "True" : "False")}";

    /// <summary>The paired devices, connected ones first; null when Windows didn't say in time.</summary>
    public static async Task<List<Device>?> PairedAsync()
    {
        if (WifiNetworks.Fake) return FakePaired();
        var found = new List<Device>();
        try
        {
            // Which devices can be connected from here comes from Windows' audio endpoints. On some PCs asking a
            // disconnected device's endpoint never returns, so it gets a few seconds; without it the devices are
            // still listed (the ones it knew from an earlier look keep their Connect button).
            // The connected ones are read on their own as well: that never hangs, so a connected headset always
            // gets its Disconnect button, even on a PC where the full look never finishes.
            var audioTask = BtAudio.ContainersAsync();
            var activeTask = BtAudio.ConnectedContainersAsync();
            var all = await PairedWatch.ReadAsync(TimeSpan.FromSeconds(8), "bluetooth paired");
            if (all == null) return null;
            var audio = await Within(audioTask, TimeSpan.FromSeconds(4), "bluetooth audio lookup") ?? BtAudio.LastKnown;
            var active = await Within(activeTask, TimeSpan.FromSeconds(3), "bluetooth connected audio lookup");
            if (active != null) BtAudio.Remember(active);
            audio = audio.Union(BtAudio.Remembered).ToHashSet();
            foreach (var d in all)
            {
                if (string.IsNullOrWhiteSpace(d.Name)) continue;
                var cid = Get<Guid?>(d, ContainerKey) ?? Guid.Empty;
                bool conn = Get<bool?>(d, IsConnected) == true;
                found.Add(new Device(d.Id, d.Name, conn, null, KindOf(d), cid, cid != Guid.Empty && audio.Contains(cid)));
            }
            // A device that speaks both kinds of Bluetooth shows up twice: keep one, connected if either is.
            var list = found.GroupBy(d => d.Container == Guid.Empty ? (object)d.Id : d.Container)
                .Select(g => g.OrderByDescending(d => d.Connected).First() with { Connected = g.Any(d => d.Connected), CanSwitch = g.Any(d => d.CanSwitch) })
                .ToList();
            for (int i = 0; i < list.Count; i++)
                if (list[i].Container != Guid.Empty && list[i].Connected) list[i] = list[i] with { Battery = await BatteryAsync(list[i].Container) };
            return list.OrderByDescending(d => d.Connected).ThenBy(d => d.Name).ToList();
        }
        catch (Exception ex)
        {
            SystemControls.LogOnce("bluetooth list", ex);
            return found;
        }
    }

    /// <summary>
    /// The names of the paired devices connected now, sound devices first (for the Control Center's Bluetooth row):
    /// empty when none is, null when Windows didn't answer in time. Lighter than <see cref="PairedAsync"/>: no audio
    /// or battery lookups.
    /// </summary>
    public static async Task<List<string>?> ConnectedNamesAsync()
    {
        if (WifiNetworks.Fake) return FakePaired().Where(d => d.Connected).OrderByDescending(d => d.Kind == Kind.Audio).Select(d => d.Name).ToList();
        try
        {
            var all = await PairedWatch.ReadAsync(TimeSpan.FromSeconds(4), "bluetooth connected names");
            return all?.Where(d => !string.IsNullOrWhiteSpace(d.Name) && Get<bool?>(d, IsConnected) == true)
                .OrderByDescending(d => KindOf(d) == Kind.Audio).Select(d => d.Name).Distinct().ToList();
        }
        catch (Exception ex)
        {
            SystemControls.LogOnce("bluetooth connected names", ex);
            return null;
        }
    }

    /// <summary>
    /// The paired devices, as watchers report them. What Windows already knows arrives at once, where FindAllAsync
    /// waits for the whole look to finish, and on some PCs that look (a scan of the air around) takes longer than
    /// anyone waits. The watchers keep running while the Control Center reads them, so a device that connects or
    /// disconnects shows straight away, and stop half a minute after the last read.
    /// </summary>
    private static class PairedWatch
    {
        private static readonly object Gate = new();
        private static readonly Dictionary<string, DeviceInformation> Found = new();
        private static readonly List<DeviceWatcher> Watchers = new();
        private static TaskCompletionSource<bool> _ready = NewReady();
        private static Timer? _settle, _idle;
        private static int _generation, _completed;

        private static TaskCompletionSource<bool> NewReady() => new(TaskCreationOptions.RunContinuationsAsynchronously);

        /// <summary>The paired devices now, or null when the first report took longer than <paramref name="limit"/>.</summary>
        public static async Task<List<DeviceInformation>?> ReadAsync(TimeSpan limit, string what)
        {
            Task ready;
            lock (Gate)
            {
                if (Watchers.Count == 0 || Watchers.Any(w => w.Status is DeviceWatcherStatus.Aborted or DeviceWatcherStatus.Stopped)) Start();
                _idle ??= new Timer(_ => Stop());
                _idle.Change(TimeSpan.FromSeconds(30), Timeout.InfiniteTimeSpan);
                ready = _ready.Task;
            }
            if (await Task.WhenAny(ready, Task.Delay(limit)) != ready)
            {
                SystemControls.LogOnce(what, new TimeoutException($"no answer after {limit.TotalSeconds:0} s"));
                return null;
            }
            lock (Gate) return Found.Values.ToList();
        }

        /// <summary>Start both watchers afresh (under the lock). The first report counts as done when both say
        /// they've listed everything, or once nothing new has come for a moment and a half.</summary>
        private static void Start()
        {
            StopWatchers();
            int gen = ++_generation;
            Found.Clear();
            _completed = 0;
            if (_ready.Task.IsCompleted) _ready = NewReady();
            _settle ??= new Timer(_ => { lock (Gate) _ready.TrySetResult(true); });
            _settle.Change(1500, Timeout.Infinite);
            try
            {
                foreach (var proto in new[] { ClassicProto, LeProto })
                {
                    var w = DeviceInformation.CreateWatcher(Aqs(proto, true), Props, DeviceInformationKind.AssociationEndpoint);
                    w.Added += (_, d) =>
                    {
                        lock (Gate)
                        {
                            if (gen != _generation) return;
                            Found[d.Id] = d;
                            if (!_ready.Task.IsCompleted) _settle.Change(1500, Timeout.Infinite);
                        }
                    };
                    w.Updated += (_, u) => { lock (Gate) if (gen == _generation && Found.TryGetValue(u.Id, out var d)) d.Update(u); };
                    w.Removed += (_, u) => { lock (Gate) if (gen == _generation) Found.Remove(u.Id); };
                    w.EnumerationCompleted += (_, _) => { lock (Gate) if (gen == _generation && ++_completed == 2) _ready.TrySetResult(true); };
                    Watchers.Add(w);
                    w.Start();
                }
            }
            catch (Exception ex)
            {
                SystemControls.LogOnce("bluetooth paired watch", ex);
                _ready.TrySetResult(true);
            }
        }

        private static void Stop() { lock (Gate) StopWatchers(); }

        private static void StopWatchers()
        {
            foreach (var w in Watchers)
            {
                try { if (w.Status is DeviceWatcherStatus.Started or DeviceWatcherStatus.EnumerationCompleted) w.Stop(); }
                catch { }
            }
            Watchers.Clear();
            _generation++;
        }
    }

    /// <summary>The task's result, or null when it takes longer than <paramref name="limit"/> (logged once).</summary>
    private static async Task<T?> Within<T>(Task<T> task, TimeSpan limit, string what) where T : class
    {
        if (await Task.WhenAny(task, Task.Delay(limit)) == task) return await task;
        SystemControls.LogOnce(what, new TimeoutException($"no answer after {limit.TotalSeconds:0} s"));
        return null;
    }

    private static T? Get<T>(DeviceInformation d, string key) =>
        d.Properties.TryGetValue(key, out var v) && v is T t ? t : default;

    private static Kind KindOf(DeviceInformation d)
    {
        // Classic: the major device class. Low energy: the appearance category.
        if (d.Properties.TryGetValue(CodMajor, out var m) && m is byte major)
            return major switch { 4 => Kind.Audio, 5 => Kind.Input, 2 => Kind.Phone, _ => Kind.Other };
        if (d.Properties.TryGetValue(LeCategory, out var c) && c is ushort cat)
            return cat switch { 15 => Kind.Input, 1 => Kind.Phone, 0x21 or 0x25 or 0x26 => Kind.Audio, _ => Kind.Other };
        return Kind.Other;
    }

    private static async Task<int?> BatteryAsync(Guid container)
    {
        try
        {
            var parts = await Within(DeviceInformation.FindAllAsync($"System.Devices.ContainerId:=\"{{{container}}}\"", new[] { BatteryKey }, DeviceInformationKind.Device).AsTask(),
                TimeSpan.FromSeconds(3), "bluetooth battery lookup");
            if (parts == null) return null;
            foreach (var p in parts)
                if (p.Properties.TryGetValue(BatteryKey, out var v) && v is byte b && b <= 100) return b;
        }
        catch (Exception ex) { SystemControls.LogOnce("bluetooth battery", ex); }
        return null;
    }

    /// <summary>Watch for devices nearby that aren't paired yet, while the list is open.</summary>
    public sealed class Nearby : IDisposable
    {
        private readonly List<DeviceWatcher> _watchers = new();
        private readonly Dictionary<string, Device> _found = new();
        private readonly SynchronizationContext? _ui = SynchronizationContext.Current;
        private System.Windows.Threading.DispatcherTimer? _fakeTimer;
        public event Action? Changed;

        public IReadOnlyList<Device> Devices => _found.Values.OrderBy(d => d.Name).Take(8).ToList();

        public Nearby()
        {
            if (WifiNetworks.Fake)
            {
                _fakeTimer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
                _fakeTimer.Tick += (_, _) =>
                {
                    _fakeTimer.Stop();
                    _found["s"] = new Device("s", "Speaker", false, null, Kind.Audio, Guid.Empty, false);
                    _found["e"] = new Device("e", "Earbuds", false, null, Kind.Audio, Guid.Empty, false);
                    Changed?.Invoke();
                };
                _fakeTimer.Start();
                return;
            }
            try
            {
                foreach (var proto in new[] { ClassicProto, LeProto })
                {
                    var w = DeviceInformation.CreateWatcher(Aqs(proto, false), Props, DeviceInformationKind.AssociationEndpoint);
                    w.Added += (_, d) => Post(() => Add(d.Id, d.Name, KindOf(d)));
                    w.Updated += (_, u) => { };
                    w.Removed += (_, u) => Post(() => { if (_found.Remove(u.Id)) Changed?.Invoke(); });
                    w.Start();
                    _watchers.Add(w);
                }
            }
            catch (Exception ex) { SystemControls.LogOnce("bluetooth nearby", ex); }
        }

        private void Post(Action a) { if (_ui != null) _ui.Post(_ => a(), null); else a(); }

        private void Add(string id, string name, Kind kind)
        {
            // Low-energy beacons without a name, or named after their address, aren't something to pair with.
            if (string.IsNullOrWhiteSpace(name) || name.StartsWith("Bluetooth ", StringComparison.Ordinal) && name.Contains(':')) return;
            _found[id] = new Device(id, name, false, null, kind, Guid.Empty, false);
            Changed?.Invoke();
        }

        public void Dispose()
        {
            _fakeTimer?.Stop();
            foreach (var w in _watchers)
            {
                try { if (w.Status is DeviceWatcherStatus.Started or DeviceWatcherStatus.EnumerationCompleted) w.Stop(); }
                catch { }
            }
            _watchers.Clear();
        }
    }

    /// <summary>Pair a nearby device. Devices that only need a yes are paired here; one that needs a PIN
    /// returns false, and the caller opens Windows' Bluetooth settings to finish there.</summary>
    public static async Task<bool> PairAsync(string id)
    {
        if (WifiNetworks.Fake) { await Task.Delay(1500); return true; }
        try
        {
            var d = await DeviceInformation.CreateFromIdAsync(id);
            var custom = d.Pairing.Custom;
            custom.PairingRequested += (_, a) => { if (a.PairingKind == DevicePairingKinds.ConfirmOnly) a.Accept(); };
            var r = await custom.PairAsync(DevicePairingKinds.ConfirmOnly);
            Log.Write("bluetooth pair: " + r.Status);
            return r.Status is DevicePairingResultStatus.Paired or DevicePairingResultStatus.AlreadyPaired;
        }
        catch (Exception ex)
        {
            Log.Write("bluetooth pair: " + ex.Message);
            return false;
        }
    }

    /// <summary>True when Windows took the request, false when it refused, null when it hasn't answered in 12 s
    /// (the device may well have switched anyway: read the list again to see).</summary>
    public static async Task<bool?> SetConnectedAsync(Device d, bool connect)
    {
        if (WifiNetworks.Fake)
        {
            // Like a real headset: Windows takes the request at once, the device follows a few seconds later.
            // The game controller never answers, to show what happens then.
            await Task.Delay(300);
            if (d.Id != "g") FakeSwitchAt[d.Id] = (connect, DateTime.Now.AddSeconds(4));
            return true;
        }
        var task = BtAudio.SetConnectedAsync(d.Container, connect);
        if (await Task.WhenAny(task, Task.Delay(TimeSpan.FromSeconds(12))) == task) return await task;
        SystemControls.LogOnce("bluetooth " + (connect ? "connect" : "disconnect"), new TimeoutException("no answer after 12 s"));
        return null;
    }

    private static readonly Dictionary<string, (bool on, DateTime at)> FakeSwitchAt = new();

    private static List<Device> FakePaired()
    {
        bool On(string id, bool start) => FakeSwitchAt.TryGetValue(id, out var f) ? (DateTime.Now >= f.at ? f.on : !f.on) : start;
        Device D(string id, string name, bool start, int bat, Kind kind, bool can) =>
            new(id, name, On(id, start), On(id, start) ? bat : null, kind, Guid.Empty, can);
        return new()
        {
            D("h", "Headphones", true, 80, Kind.Audio, true),
            D("k", "Keyboard", true, 55, Kind.Input, false),
            D("g", "Game controller", false, 0, Kind.Other, true),
        };
    }
}

/// <summary>
/// Connecting and disconnecting Bluetooth headphones and speakers. Windows has no public call for it; its
/// Bluetooth audio driver takes a "reconnect" or "disconnect" request on the device's sound endpoint, which is
/// what Windows' own sound flyout sends. Runs on a short-lived STA thread, like the sound output switch.
/// </summary>
internal static class BtAudio
{
    private static readonly Type? EnumeratorType = Type.GetTypeFromCLSID(new Guid("BCDE0395-E52F-467C-8E3D-C4579291692E"));
    private static readonly Guid KsPropSetBtAudio = new("7FA06C40-B8F6-4C7E-8556-E8C33A12E54D");
    private const uint ReconnectId = 0, DisconnectId = 1, KsPropertyTypeGet = 1;
    private const int eAll = 2, StateActive = 1, StateUnplugged = 8, VT_CLSID = 72;
    private static readonly Guid ContainerFmt = new("8C7ED206-3F8A-4827-B3AB-AE9E1FAEFC6C"); // PKEY_Device_ContainerId

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceEnumerator
    {
        [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection? devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice? device);
        [PreserveSig] int GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IMMDevice? device);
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

    [ComImport, Guid("2A07407E-6497-4A18-9787-32F79BD0D98F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IDeviceTopology
    {
        [PreserveSig] int GetConnectorCount(out uint count);
        [PreserveSig] int GetConnector(uint index, out IConnector? connector);
    }

    [ComImport, Guid("9C2C4058-23F5-41DE-877A-DF3AF236A09E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IConnector
    {
        [PreserveSig] int GetType(out int type);
        [PreserveSig] int GetDataFlow(out int flow);
        [PreserveSig] int ConnectTo(IConnector other);
        [PreserveSig] int Disconnect();
        [PreserveSig] int IsConnected(out bool connected);
        [PreserveSig] int GetConnectedTo(out IConnector? other);
        [PreserveSig] int GetConnectorIdConnectedTo([MarshalAs(UnmanagedType.LPWStr)] out string? id);
        [PreserveSig] int GetDeviceIdConnectedTo([MarshalAs(UnmanagedType.LPWStr)] out string? id);
    }

    [ComImport, Guid("28F54685-06FD-11D2-B27A-00A0C9223196"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IKsControl
    {
        [PreserveSig] int KsProperty(ref KSPROPERTY property, uint propertyLength, IntPtr data, uint dataLength, out uint returned);
    }

    [StructLayout(LayoutKind.Sequential)] private struct KSPROPERTY { public Guid Set; public uint Id; public uint Flags; }
    [StructLayout(LayoutKind.Sequential)] private struct PROPERTYKEY { public Guid fmtid; public int pid; }
    [StructLayout(LayoutKind.Sequential)] private struct PROPVARIANT { public ushort vt; public ushort r1, r2, r3; public IntPtr p; public IntPtr p2; }
    [DllImport("ole32.dll")] private static extern int PropVariantClear(ref PROPVARIANT pv);

    private static readonly Guid IidTopology = new("2A07407E-6497-4A18-9787-32F79BD0D98F"), IidKsControl = new("28F54685-06FD-11D2-B27A-00A0C9223196");

    /// <summary>The Bluetooth sound devices' filters, by their container (the physical device).</summary>
    /// <remarks>Only the connected devices' endpoints (<paramref name="states"/> = StateActive) is quick everywhere;
    /// on some PCs a disconnected device's endpoint never answers.</remarks>
    private static Dictionary<Guid, List<string>> Filters(IMMDeviceEnumerator en, int states, Guid? only = null)
    {
        var map = new Dictionary<Guid, List<string>>();
        if (en.EnumAudioEndpoints(eAll, states, out var all) != 0 || all == null) return map;
        all.GetCount(out uint n);
        for (uint i = 0; i < n; i++)
        {
            try
            {
                if (all.Item(i, out var ep) != 0 || ep == null) continue;
                var cid = Container(ep);
                if (cid == null || (only != null && cid != only)) continue;
                var iid = IidTopology;
                if (ep.Activate(ref iid, 23 /* CLSCTX_ALL */, IntPtr.Zero, out var o) != 0 || o is not IDeviceTopology topo) continue;
                if (topo.GetConnector(0, out var conn) != 0 || conn == null) continue;
                if (conn.GetDeviceIdConnectedTo(out var filter) != 0 || filter == null) continue;
                if (filter.IndexOf("bth", StringComparison.OrdinalIgnoreCase) < 0) continue;
                if (!map.TryGetValue(cid.Value, out var l)) map[cid.Value] = l = new List<string>();
                if (!l.Contains(filter)) l.Add(filter);
            }
            catch (Exception ex) { SystemControls.LogOnce("bluetooth audio endpoint", ex); }
        }
        return map;
    }

    private static Guid? Container(IMMDevice d)
    {
        if (d.OpenPropertyStore(0, out var store) != 0 || store == null) return null;
        var key = new PROPERTYKEY { fmtid = ContainerFmt, pid = 2 };
        if (store.GetValue(ref key, out var pv) != 0) return null;
        try { return pv.vt == VT_CLSID && pv.p != IntPtr.Zero ? Marshal.PtrToStructure<Guid>(pv.p) : null; }
        finally { PropVariantClear(ref pv); }
    }

    private static Task<T> OnSta<T>(Func<T> f, T fallback)
    {
        var done = new TaskCompletionSource<T>();
        var th = new Thread(() =>
        {
            try { done.TrySetResult(f()); }
            catch (Exception ex) { SystemControls.LogOnce("bluetooth audio", ex); done.TrySetResult(fallback); }
        }) { IsBackground = true, Name = "BarDock bluetooth audio" };
        th.SetApartmentState(ApartmentState.STA);
        th.Start();
        return done.Task;
    }

    private static Task<HashSet<Guid>>? _looking;

    /// <summary>What the last finished look found (empty before one has finished).</summary>
    public static HashSet<Guid> LastKnown { get; private set; } = new();

    /// <summary>
    /// The devices that can be connected and disconnected from here. While a look is still under way (one that
    /// hangs, say), callers share it instead of starting another thread that would hang too.
    /// </summary>
    public static Task<HashSet<Guid>> ContainersAsync()
    {
        if (_looking is { IsCompleted: false } running) return running;
        var t = OnSta(() =>
        {
            var en = (IMMDeviceEnumerator)Activator.CreateInstance(EnumeratorType!)!;
            var found = Filters(en, StateActive | StateUnplugged).Keys.ToHashSet();
            LastKnown = found;
            Remember(found);
            return found;
        }, new HashSet<Guid>());
        _looking = t;
        return t;
    }

    private static readonly object RememberGate = new();
    private static HashSet<Guid> _remembered = new();

    /// <summary>Every sound device seen switchable since BarDock started, so one disconnected from here keeps its
    /// Connect button on a PC where the full look never finishes.</summary>
    public static HashSet<Guid> Remembered { get { lock (RememberGate) return new HashSet<Guid>(_remembered); } }

    public static void Remember(IEnumerable<Guid> ids) { lock (RememberGate) _remembered.UnionWith(ids); }

    /// <summary>The connected sound devices that can be disconnected from here; quick, as it reads only those.</summary>
    public static Task<HashSet<Guid>> ConnectedContainersAsync() => OnSta(() =>
    {
        var en = (IMMDeviceEnumerator)Activator.CreateInstance(EnumeratorType!)!;
        return Filters(en, StateActive).Keys.ToHashSet();
    }, new HashSet<Guid>());

    public static Task<bool> SetConnectedAsync(Guid container, bool connect) => OnSta(() =>
    {
        var en = (IMMDeviceEnumerator)Activator.CreateInstance(EnumeratorType!)!;
        // Disconnecting needs only the connected device's endpoints, so it doesn't wait on a disconnected one.
        // Only this device's endpoints are asked, so another device's that never answers can't hold it up.
        if (!Filters(en, connect ? StateActive | StateUnplugged : StateActive, container).TryGetValue(container, out var filters)) return false;
        bool any = false;
        foreach (var f in filters)
        {
            if (en.GetDevice(f, out var dev) != 0 || dev == null) continue;
            var iid = IidKsControl;
            if (dev.Activate(ref iid, 23, IntPtr.Zero, out var o) != 0 || o is not IKsControl ks) continue;
            var prop = new KSPROPERTY { Set = KsPropSetBtAudio, Id = connect ? ReconnectId : DisconnectId, Flags = KsPropertyTypeGet };
            int hr = ks.KsProperty(ref prop, (uint)Marshal.SizeOf<KSPROPERTY>(), IntPtr.Zero, 0, out _);
            Log.Write($"bluetooth audio {(connect ? "connect" : "disconnect")}: 0x{hr:X8}");
            // One channel answering is enough: asking a speaker's other channel (its hands-free one) after
            // that can block for good, and the device is already connected by then.
            if (hr == 0) { any = true; break; }
        }
        return any;
    }, false);
}
