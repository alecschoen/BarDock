using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Collections.Specialized;
using System.ComponentModel;
using System.Windows.Media;
using ManagedShell.Interop;
using ManagedShell.WindowsTasks;

namespace BarDock;

/// <summary>
/// What apps send to "the taskbar" about their windows: a badge (overlay icon), progress, and asking for attention
/// (flashing). ManagedShell's task list receives these while BarDock runs. Only started when one of the dock
/// settings that shows them is on. Create on the UI thread after the tray; dispose after the tray (see App).
/// Only one per process.
/// </summary>
internal sealed class TaskSignals : IDisposable
{
    public enum ProgressKind { None, Indeterminate, Normal, Error, Paused }

    private readonly TasksService _svc = new();
    private readonly Tasks _tasks;
    private readonly ObservableCollection<ApplicationWindow> _all;
    private readonly Dictionary<IntPtr, ApplicationWindow> _byHwnd = new();

    /// <summary>A window's badge, progress or flashing changed (its hwnd). Raised on the UI thread.</summary>
    public event Action<IntPtr>? Changed;

    public TaskSignals()
    {
        _tasks = new Tasks(_svc);
        _all = (ObservableCollection<ApplicationWindow>)_tasks.GroupedWindows.SourceCollection;
        _all.CollectionChanged += OnWindows;
        _tasks.Initialize(withMultiMonTracking: false);
        foreach (var w in _all) Watch(w);
    }

    private void Watch(ApplicationWindow w)
    {
        if (_byHwnd.ContainsKey(w.Handle)) return;
        w.PropertyChanged += OnProp;
        _byHwnd[w.Handle] = w;
    }

    private void OnWindows(object? s, NotifyCollectionChangedEventArgs e)
    {
        if (e.Action == NotifyCollectionChangedAction.Reset)
        {
            foreach (var w in _byHwnd.Values) w.PropertyChanged -= OnProp;
            _byHwnd.Clear();
            foreach (var w in _all) Watch(w);
            return;
        }
        if (e.OldItems != null)
            foreach (ApplicationWindow w in e.OldItems)
            {
                w.PropertyChanged -= OnProp;
                _byHwnd.Remove(w.Handle);
                Changed?.Invoke(w.Handle);
            }
        if (e.NewItems != null)
            foreach (ApplicationWindow w in e.NewItems)
            {
                Watch(w);
                Changed?.Invoke(w.Handle);
            }
    }

    private void OnProp(object? s, PropertyChangedEventArgs e)
    {
        if (s is not ApplicationWindow w) return;
        // When an app sets or clears its badge, so a badge that seems to linger can be checked against the time.
        if (e.PropertyName == "OverlayIcon") Log.Write($"badge {(w.OverlayIcon != null ? "set" : "cleared")} by {AppName(w)}");
        else if (e.PropertyName == "OverlayIconDescription" && !string.IsNullOrEmpty(w.OverlayIconDescription))
            Log.Write($"badge text from {AppName(w)}: {Short(w.OverlayIconDescription)}");
        if (e.PropertyName is "OverlayIcon" or "ProgressState" or "ProgressValue" or "State")
            Changed?.Invoke(w.Handle);
    }

    private static string AppName(ApplicationWindow w)
    {
        try { return System.IO.Path.GetFileNameWithoutExtension(w.WinFileName) is { Length: > 0 } n ? n : "an app"; }
        catch { return "an app"; }
    }

    private static string Short(string s) => s.Length <= 80 ? s : s[..80] + "…";

    public ImageSource? Badge(IntPtr hwnd) => _byHwnd.TryGetValue(hwnd, out var w) ? w.OverlayIcon : null;

    /// <summary>The window's progress: its kind, and how far (0..1) for Normal, Error and Paused.</summary>
    public (ProgressKind kind, double value) Progress(IntPtr hwnd)
    {
        if (!_byHwnd.TryGetValue(hwnd, out var w)) return (ProgressKind.None, 0);
        double v = Math.Clamp(w.ProgressValue / 65534.0, 0, 1);
        return w.ProgressState switch
        {
            NativeMethods.TBPFLAG.TBPF_INDETERMINATE => (ProgressKind.Indeterminate, 0),
            NativeMethods.TBPFLAG.TBPF_NORMAL => (ProgressKind.Normal, v),
            NativeMethods.TBPFLAG.TBPF_ERROR => (ProgressKind.Error, v),
            NativeMethods.TBPFLAG.TBPF_PAUSED => (ProgressKind.Paused, v),
            _ => (ProgressKind.None, 0),
        };
    }

    public bool IsFlashing(IntPtr hwnd) =>
        _byHwnd.TryGetValue(hwnd, out var w) && w.State == ApplicationWindow.WindowState.Flashing;

    public void Dispose()
    {
        _all.CollectionChanged -= OnWindows;
        Changed = null;
        foreach (var w in _byHwnd.Values) w.PropertyChanged -= OnProp;
        _byHwnd.Clear();
        // Also disposes the service, which hands taskbar messages back to Explorer's taskbar.
        try { _tasks.Dispose(); } catch (Exception ex) { Log.Write("task signals: " + ex.Message); }
    }
}
