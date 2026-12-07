using System;
using System.Runtime.InteropServices;

namespace BarDock;

/// <summary>
/// Windows' power mode (Settings › System › Power › Power mode): Best power efficiency, Balanced or Best
/// performance, for the power source in use now, as the quick settings and Settings change it. Windows 11 has
/// documented calls for it; Windows 10 has the older "overlay" ones for its battery slider. Energy saver has
/// no way in from outside Windows, so it is only read.
/// </summary>
internal static class PowerMode
{
    public enum Mode { Efficiency, Balanced, Performance }

    private static readonly Guid BestEfficiency = new("961cc777-2547-4f9d-8174-7d86181b8a7a");
    private static readonly Guid BestPerformance = new("ded574b5-45a0-4f42-8737-46345c09c238");

    public static string Name(Mode m) => m switch
    {
        Mode.Efficiency => "Best power efficiency",
        Mode.Performance => "Best performance",
        _ => "Balanced",
    };

    // Windows 11.
    [DllImport("powrprof.dll")] private static extern uint PowerGetUserConfiguredACPowerMode(out Guid mode);
    [DllImport("powrprof.dll")] private static extern uint PowerGetUserConfiguredDCPowerMode(out Guid mode);
    [DllImport("powrprof.dll")] private static extern uint PowerSetUserConfiguredACPowerMode(ref Guid mode);
    [DllImport("powrprof.dll")] private static extern uint PowerSetUserConfiguredDCPowerMode(ref Guid mode);
    // Windows 10 (and what's in effect now, on both).
    [DllImport("powrprof.dll")] private static extern uint PowerGetEffectiveOverlayScheme(out Guid mode);
    [DllImport("powrprof.dll")] private static extern uint PowerSetActiveOverlayScheme(Guid mode);

    // Battery() says "charging" whenever it's on mains power; a PC without a battery always is.
    private static bool PluggedIn() => SystemStatus.Battery() is not { } b || b.charging;

    private static Mode From(Guid g) => g == BestEfficiency ? Mode.Efficiency : g == BestPerformance ? Mode.Performance : Mode.Balanced;

    private static Guid To(Mode m) => m switch { Mode.Efficiency => BestEfficiency, Mode.Performance => BestPerformance, _ => Guid.Empty };

    /// <summary>The mode chosen for the power source in use now; null when this PC has no power modes to choose.</summary>
    public static Mode? Get()
    {
        try
        {
            bool ac = PluggedIn();
            if ((ac ? PowerGetUserConfiguredACPowerMode(out var g) : PowerGetUserConfiguredDCPowerMode(out g)) == 0) return From(g);
        }
        catch (EntryPointNotFoundException) { }
        catch (Exception ex) { SystemControls.LogOnce("power mode", ex); }
        try { if (PowerGetEffectiveOverlayScheme(out var g) == 0) return From(g); }
        catch (EntryPointNotFoundException) { }
        catch (Exception ex) { SystemControls.LogOnce("power mode overlay", ex); }
        return null;
    }

    /// <summary>Choose the mode for the power source in use now; false when Windows refused (Settings can then).</summary>
    public static bool Set(Mode m)
    {
        var g = To(m);
        try
        {
            bool ac = PluggedIn();
            uint r = ac ? PowerSetUserConfiguredACPowerMode(ref g) : PowerSetUserConfiguredDCPowerMode(ref g);
            if (r == 0) return true;
            Log.Write($"power mode set: {r}");
        }
        catch (EntryPointNotFoundException) { }
        catch (Exception ex) { SystemControls.LogOnce("power mode set", ex); }
        try
        {
            uint r = PowerSetActiveOverlayScheme(g);
            if (r == 0) return true;
            Log.Write($"power mode overlay set: {r}");
        }
        catch (EntryPointNotFoundException) { }
        catch (Exception ex) { SystemControls.LogOnce("power mode overlay set", ex); }
        return false;
    }

    /// <summary>Whether Energy saver (Battery saver on Windows 10) is on now.</summary>
    public static bool EnergySaver()
    {
        try { return Windows.System.Power.PowerManager.EnergySaverStatus == Windows.System.Power.EnergySaverStatus.On; }
        catch (Exception ex) { SystemControls.LogOnce("energy saver", ex); return false; }
    }
}
