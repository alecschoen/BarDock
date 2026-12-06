using System;
using System.Runtime.InteropServices;
using System.Threading;

namespace BarDock;

/// <summary>
/// Airplane mode and Do not disturb for the Control Center. Neither has a documented API, so both use the COM
/// objects Windows' own quick settings use, and every failure reads as "not available" (the tile then opens Settings).
/// The objects are made on a short-lived STA thread: callers run these off the UI thread, and the COM servers
/// expect an apartment.
/// </summary>
internal static class QuickToggles
{
    // ───────────────────────── Airplane mode ─────────────────────────
    // The radio manager behind Settings › Network › Airplane mode. GetSystemRadioState says whether radios
    // are allowed (1) or airplane mode is on (0); SetSystemRadioState switches it. It needs no admin rights.

    [ComImport, Guid("DB3AFBFB-08E6-46C6-AA70-BF9A34C30AB7"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IRadioManager
    {
        [PreserveSig] int IsRMSupported(out uint state);
        [PreserveSig] int GetUIRadioInstances(out IntPtr collection);
        [PreserveSig] int GetSystemRadioState(out int enabled, out int unknown, out int reason);
        [PreserveSig] int SetSystemRadioState(int enabled);
    }

    private static readonly Guid RadioManagerClass = new("581333F6-28DB-41BE-BC7A-FF201F12F3F6");

    /// <summary>On, Off, or Unavailable when this PC has no radio manager.</summary>
    public static SwitchState Airplane() => OnSta("airplane", SwitchState.Unavailable, () =>
    {
        var rm = Make<IRadioManager>(RadioManagerClass);
        try
        {
            if (rm.GetSystemRadioState(out int enabled, out _, out _) != 0) return SwitchState.Unavailable;
            return enabled == 0 ? SwitchState.On : SwitchState.Off;
        }
        finally { Marshal.ReleaseComObject(rm); }
    });

    public static bool SetAirplane(bool on) => OnSta("airplane set", false, () =>
    {
        var rm = Make<IRadioManager>(RadioManagerClass);
        try
        {
            int hr = rm.SetSystemRadioState(on ? 0 : 1);
            if (hr != 0) { Log.Write($"airplane set: 0x{hr:X8}"); return false; }
            return rm.GetSystemRadioState(out int enabled, out _, out _) == 0 && (enabled == 0) == on;
        }
        finally { Marshal.ReleaseComObject(rm); }
    });

    // ───────────────────────── Do not disturb ─────────────────────────
    // Windows keeps it as the chosen "quiet hours" profile: Unrestricted is off, Priority only (or Alarms only)
    // is on. Settings › Notifications and the notification centre follow a change at once.

    [ComImport, Guid("6BFF4732-81EC-4FFB-AE67-B6C1BC29631F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IQuietHoursSettings
    {
        [PreserveSig] int get_UserSelectedProfile([MarshalAs(UnmanagedType.LPWStr)] out string id);
        [PreserveSig] int put_UserSelectedProfile([MarshalAs(UnmanagedType.LPWStr)] string id);
    }

    private static readonly Guid QuietHoursClass = new("F53321FA-34F8-4B7F-B9A3-361877CB94CF");
    private const string Unrestricted = "Microsoft.QuietHoursProfile.Unrestricted";
    private const string PriorityOnly = "Microsoft.QuietHoursProfile.PriorityOnly";

    /// <summary>On, Off, or Unavailable when Windows has no quiet hours settings to read.</summary>
    public static SwitchState DoNotDisturb() => OnSta("do not disturb", SwitchState.Unavailable, () =>
    {
        var q = Make<IQuietHoursSettings>(QuietHoursClass);
        try
        {
            if (q.get_UserSelectedProfile(out string id) != 0 || string.IsNullOrEmpty(id)) return SwitchState.Unavailable;
            return string.Equals(id, Unrestricted, StringComparison.OrdinalIgnoreCase) ? SwitchState.Off : SwitchState.On;
        }
        finally { Marshal.ReleaseComObject(q); }
    });

    public static bool SetDoNotDisturb(bool on) => OnSta("do not disturb set", false, () =>
    {
        var q = Make<IQuietHoursSettings>(QuietHoursClass);
        try
        {
            int hr = q.put_UserSelectedProfile(on ? PriorityOnly : Unrestricted);
            if (hr != 0) { Log.Write($"do not disturb set: 0x{hr:X8}"); return false; }
            return q.get_UserSelectedProfile(out string id) == 0
                   && string.Equals(id, Unrestricted, StringComparison.OrdinalIgnoreCase) != on;
        }
        finally { Marshal.ReleaseComObject(q); }
    });

    // ───────────────────────── plumbing ─────────────────────────

    private static T Make<T>(Guid clsid) where T : class =>
        (T)Activator.CreateInstance(Type.GetTypeFromCLSID(clsid, throwOnError: true)!)!;

    /// <summary>Run <paramref name="work"/> on its own STA thread, waiting at most 3 seconds.</summary>
    private static T OnSta<T>(string area, T fallback, Func<T> work)
    {
        T result = fallback;
        var t = new Thread(() =>
        {
            try { result = work(); }
            catch (Exception ex) { SystemControls.LogOnce(area, ex); }
        }) { IsBackground = true, Name = "BarDock " + area };
        t.SetApartmentState(ApartmentState.STA);
        t.Start();
        return t.Join(TimeSpan.FromSeconds(3)) ? result : fallback;
    }
}
