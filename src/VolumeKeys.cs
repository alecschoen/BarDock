using System;
using System.Runtime.InteropServices;
using static BarDock.Native;

namespace BarDock;

/// <summary>
/// Answers the keyboard's volume keys (up, down, mute) instead of Windows, so Windows' own volume pop-up doesn't
/// appear and the bar's clock island shows the change. Only installed while the setting is on. The hook does the
/// least it can: it changes the volume straight away and lets every other key through untouched.
/// </summary>
internal sealed class VolumeKeys : IDisposable
{
    private const int WH_KEYBOARD_LL = 13, WM_KEYDOWN = 0x100, WM_SYSKEYDOWN = 0x104;
    private const int VK_VOLUME_MUTE = 0xAD, VK_VOLUME_DOWN = 0xAE, VK_VOLUME_UP = 0xAF;

    [StructLayout(LayoutKind.Sequential)]
    private struct KBDLLHOOKSTRUCT { public uint vkCode, scanCode, flags, time; public IntPtr extra; }

    private readonly AudioVolume _audio;
    private readonly LowLevelProc _proc;
    private IntPtr _hook;

    public VolumeKeys(AudioVolume audio)
    {
        _audio = audio;
        _proc = Proc;
        _hook = SetWindowsHookEx(WH_KEYBOARD_LL, _proc, GetModuleHandle(null), 0);
        if (_hook == IntPtr.Zero) Log.Write("volume keys: hook failed " + Marshal.GetLastWin32Error());
    }

    private IntPtr Proc(int code, IntPtr wParam, IntPtr lParam)
    {
        if (code >= 0)
        {
            var k = Marshal.PtrToStructure<KBDLLHOOKSTRUCT>(lParam);
            if (k.vkCode is VK_VOLUME_MUTE or VK_VOLUME_DOWN or VK_VOLUME_UP)
            {
                int msg = wParam.ToInt32();
                if (msg is WM_KEYDOWN or WM_SYSKEYDOWN)
                {
                    try
                    {
                        if (k.vkCode == VK_VOLUME_MUTE) _audio.Muted = !_audio.Muted;
                        else
                        {
                            int v = _audio.Level;
                            if (v >= 0)
                            {
                                // Like Windows: a step of 2, and turning it up unmutes.
                                if (k.vkCode == VK_VOLUME_UP && _audio.Muted) _audio.Muted = false;
                                _audio.Level = v + (k.vkCode == VK_VOLUME_UP ? 2 : -2);
                            }
                        }
                    }
                    catch (Exception ex) { Log.Write("volume keys: " + ex.Message); }
                }
                return new IntPtr(1); // handled: Windows doesn't see it, so no pop-up
            }
        }
        return CallNextHookEx(_hook, code, wParam, lParam);
    }

    public void Dispose()
    {
        if (_hook != IntPtr.Zero) UnhookWindowsHookEx(_hook);
        _hook = IntPtr.Zero;
    }
}
