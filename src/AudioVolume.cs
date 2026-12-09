using System;
using System.Runtime.InteropServices;

namespace BarDock;

/// <summary>Master volume of the default speakers (Windows Core Audio).</summary>
internal sealed class AudioVolume
{
    // Created by CLSID, not through a [ComImport] class: the enumerator is one shared object, and a typed class in
    // two places makes whichever runs second fail its cast.
    private static readonly Type? EnumeratorType = Type.GetTypeFromCLSID(new Guid("BCDE0395-E52F-467C-8E3D-C4579291692E"));

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDeviceEnumerator
    {
        [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IntPtr devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice? device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IMMDevice
    {
        [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object? iface);
    }

    [ComImport, Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IAudioEndpointVolume
    {
        [PreserveSig] int RegisterControlChangeNotify(IntPtr notify);
        [PreserveSig] int UnregisterControlChangeNotify(IntPtr notify);
        [PreserveSig] int GetChannelCount(out uint count);
        [PreserveSig] int SetMasterVolumeLevel(float levelDb, ref Guid ctx);
        [PreserveSig] int SetMasterVolumeLevelScalar(float level, ref Guid ctx);
        [PreserveSig] int GetMasterVolumeLevel(out float levelDb);
        [PreserveSig] int GetMasterVolumeLevelScalar(out float level);
        [PreserveSig] int SetChannelVolumeLevel(uint channel, float levelDb, ref Guid ctx);
        [PreserveSig] int SetChannelVolumeLevelScalar(uint channel, float level, ref Guid ctx);
        [PreserveSig] int GetChannelVolumeLevel(uint channel, out float levelDb);
        [PreserveSig] int GetChannelVolumeLevelScalar(uint channel, out float level);
        [PreserveSig] int SetMute([MarshalAs(UnmanagedType.Bool)] bool mute, ref Guid ctx);
        [PreserveSig] int GetMute([MarshalAs(UnmanagedType.Bool)] out bool mute);
    }

    private IAudioEndpointVolume? _vol;
    private DateTime _acquiredAt;

    private IAudioEndpointVolume? Endpoint()
    {
        // The default device can change (headphones plugged in), so look it up again every few seconds.
        if (_vol != null && (DateTime.Now - _acquiredAt).TotalSeconds < 5) return _vol;
        try
        {
            var en = (IMMDeviceEnumerator)Activator.CreateInstance(EnumeratorType!)!;
            if (en.GetDefaultAudioEndpoint(0 /* eRender */, 1 /* eMultimedia */, out var dev) != 0 || dev == null) return _vol = null;
            var iid = typeof(IAudioEndpointVolume).GUID;
            dev.Activate(ref iid, 23 /* CLSCTX_ALL */, IntPtr.Zero, out var o);
            _vol = o as IAudioEndpointVolume;
            _acquiredAt = DateTime.Now;
        }
        catch (Exception ex) { Log.Write("audio: " + ex.Message); _vol = null; }
        return _vol;
    }

    /// <summary>Look the output up again next time: Windows just switched it.</summary>
    public void Forget() => _vol = null;

    /// <summary>Volume 0–100, or -1 if there is no output device.</summary>
    public int Level
    {
        get
        {
            var v = Endpoint();
            if (v == null || v.GetMasterVolumeLevelScalar(out float f) != 0) return -1;
            return (int)Math.Round(f * 100);
        }
        set
        {
            var v = Endpoint();
            if (v == null) return;
            var ctx = Guid.Empty;
            v.SetMasterVolumeLevelScalar(Math.Clamp(value, 0, 100) / 100f, ref ctx);
            if (value > 0 && Muted) v.SetMute(false, ref ctx);
        }
    }

    public bool Muted
    {
        get
        {
            var v = Endpoint();
            return v != null && v.GetMute(out bool m) == 0 && m;
        }
        set
        {
            var v = Endpoint();
            if (v == null) return;
            var ctx = Guid.Empty;
            v.SetMute(value, ref ctx);
        }
    }
}
