using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace BarDock;

/// <summary>Shortcuts that work from any app ("Win+Ctrl+B"), registered with Windows on the bar's window.</summary>
internal static class Hotkeys
{
    public const int WM_HOTKEY = 0x0312;
    private const uint MOD_ALT = 1, MOD_CONTROL = 2, MOD_SHIFT = 4, MOD_WIN = 8, MOD_NOREPEAT = 0x4000;

    [DllImport("user32.dll", SetLastError = true)] private static extern bool RegisterHotKey(IntPtr hwnd, int id, uint mods, uint vk);
    [DllImport("user32.dll")] private static extern bool UnregisterHotKey(IntPtr hwnd, int id);

    /// <summary>Read "Win+Ctrl+B" into Windows' modifier flags and key code.</summary>
    public static bool TryParse(string? text, out uint mods, out uint vk)
    {
        mods = 0; vk = 0;
        if (string.IsNullOrWhiteSpace(text)) return false;
        foreach (var raw in text.Split('+'))
        {
            string p = raw.Trim();
            switch (p.ToLowerInvariant())
            {
                case "win": mods |= MOD_WIN; continue;
                case "ctrl": case "control": mods |= MOD_CONTROL; continue;
                case "alt": mods |= MOD_ALT; continue;
                case "shift": mods |= MOD_SHIFT; continue;
            }
            if (vk != 0) return false;
            if (p.Equals("Space", StringComparison.OrdinalIgnoreCase)) { vk = 0x20; continue; }
            if (Enum.TryParse<Key>(p, true, out var key) && key != Key.None) { vk = (uint)KeyInterop.VirtualKeyFromKey(key); continue; }
            return false;
        }
        return vk != 0 && mods != 0;
    }

    /// <summary>Register a shortcut; false when it's not valid or another app already has it.</summary>
    public static bool Register(IntPtr hwnd, int id, string? text)
    {
        UnregisterHotKey(hwnd, id);
        if (!TryParse(text, out uint mods, out uint vk)) return false;
        if (RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, vk)) return true;
        Log.Write($"shortcut {text}: taken by another app (error {Marshal.GetLastWin32Error()})");
        return false;
    }

    public static void Unregister(IntPtr hwnd, int id) => UnregisterHotKey(hwnd, id);

    /// <summary>How a key press reads as a shortcut, e.g. "Ctrl+Alt+K"; null for a lone modifier.</summary>
    public static string? Describe(ModifierKeys m, Key k)
    {
        if (k is Key.LeftCtrl or Key.RightCtrl or Key.LeftAlt or Key.RightAlt or Key.LeftShift or Key.RightShift
            or Key.LWin or Key.RWin or Key.System or Key.None) return null;
        var parts = new List<string>();
        if ((m & ModifierKeys.Windows) != 0) parts.Add("Win");
        if ((m & ModifierKeys.Control) != 0) parts.Add("Ctrl");
        if ((m & ModifierKeys.Alt) != 0) parts.Add("Alt");
        if ((m & ModifierKeys.Shift) != 0) parts.Add("Shift");
        if (parts.Count == 0) return null;
        parts.Add(k == Key.Space ? "Space" : k.ToString());
        return string.Join("+", parts);
    }

    /// <summary>
    /// A box showing a shortcut. Click it, then press the new keys; Esc keeps the old one.
    /// The Windows key can't be caught this way (Windows keeps it), so Win shortcuts are offered as a choice.
    /// </summary>
    public static FrameworkElement Editor(string current, Theme t, bool dark, Action<string> set)
    {
        var text = Ui.Text(current, Theme.Brush(t.Fg), 12, FontWeights.SemiBold);
        var box = new Border
        {
            MinWidth = 120, Height = 28, Padding = new Thickness(10, 0, 10, 0), CornerRadius = new CornerRadius(6),
            Background = Theme.Brush(Theme.WithAlpha(t.Fg, dark ? 0.08 : 0.06)), BorderBrush = Theme.Brush(t.Line), BorderThickness = new Thickness(1),
            Child = text, Cursor = Cursors.Hand, Focusable = true, ToolTip = "Click, then press the new shortcut (Esc to keep this one)",
        };
        text.VerticalAlignment = VerticalAlignment.Center;
        text.HorizontalAlignment = HorizontalAlignment.Center;
        bool listening = false;
        void Stop(string show) { listening = false; text.Text = show; box.BorderBrush = Theme.Brush(t.Line); }
        box.MouseLeftButtonUp += (_, e) =>
        {
            e.Handled = true;
            listening = true;
            text.Text = "Press keys…";
            box.BorderBrush = Theme.Brush(t.Accent);
            box.Focus();
        };
        box.LostKeyboardFocus += (_, _) => { if (listening) Stop(current); };
        box.PreviewKeyDown += (_, e) =>
        {
            if (!listening) return;
            e.Handled = true;
            var key = e.Key == Key.System ? e.SystemKey : e.Key;
            if (key == Key.Escape) { Stop(current); return; }
            var mods = Keyboard.Modifiers;
            if (Keyboard.IsKeyDown(Key.LWin) || Keyboard.IsKeyDown(Key.RWin)) mods |= ModifierKeys.Windows;
            string? s = Describe(mods, key);
            if (s == null) return;
            if (!TryParse(s, out uint _, out uint _)) { text.Text = "Try another"; return; }
            current = s;
            Stop(s);
            set(s);
        };
        return box;
    }
}
