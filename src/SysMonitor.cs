using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace BarDock;

/// <summary>
/// CPU, memory and network speed for the bar (setting SystemMonitor). It samples every 2 seconds with cheap
/// system calls, and only between Start and Stop: when the setting is off nothing runs.
/// </summary>
internal sealed class SysMonitor : IDisposable
{
    private const int HistoryLength = 30;
    private static readonly TimeSpan Interval = TimeSpan.FromSeconds(2);

    private readonly Dispatcher _dispatcher;
    private DispatcherTimer? _timer;
    private readonly List<double> _history = new();

    // CPU: the system's idle/kernel/user times at the last sample.
    private ulong _idle, _kernel, _user;
    private bool _haveCpu;

    // Network: byte counters per interface at the last sample.
    private Dictionary<string, (long rx, long tx)> _net = new();
    private long _netAt;
    private NetworkInterface[] _nics = Array.Empty<NetworkInterface>();
    private int _nicAge;
    private bool _loggedCpu, _loggedMem, _loggedNet;

    public SysMonitor(Dispatcher dispatcher) => _dispatcher = dispatcher;

    /// <summary>Processor use, 0–100.</summary>
    public double Cpu { get; private set; }
    /// <summary>Memory in use, 0–100.</summary>
    public double Memory { get; private set; }
    public ulong MemoryUsedBytes { get; private set; }
    public ulong MemoryTotalBytes { get; private set; }
    /// <summary>Bytes per second received, all network adapters together.</summary>
    public double Down { get; private set; }
    /// <summary>Bytes per second sent.</summary>
    public double Up { get; private set; }
    /// <summary>The last 30 CPU samples (oldest first), for the sparkline.</summary>
    public IReadOnlyList<double> CpuHistory => _history;

    public bool Running => _timer != null;

    public event Action? Changed;

    public void Start()
    {
        if (_timer != null) return;
        _haveCpu = false;
        _net.Clear();
        _nicAge = int.MaxValue; // list the adapters on the first sample
        _timer = new DispatcherTimer(Interval, DispatcherPriority.Background, (_, _) => Sample(), _dispatcher);
        _timer.Start();
        Sample(); // memory shows at once; CPU and network need a second sample
    }

    public void Stop()
    {
        _timer?.Stop();
        _timer = null;
    }

    public void Dispose() => Stop();

    private void Sample()
    {
        SampleCpu();
        SampleMemory();
        SampleNetwork();
        try { Changed?.Invoke(); } catch (Exception ex) { Log.Write("sysmonitor: " + ex.Message); }
    }

    private void SampleCpu()
    {
        try
        {
            if (!GetSystemTimes(out var idleFt, out var kernelFt, out var userFt)) return;
            ulong idle = idleFt.Value, kernel = kernelFt.Value, user = userFt.Value;
            if (_haveCpu)
            {
                // Kernel time includes idle time.
                double total = (double)(kernel - _kernel) + (user - _user);
                double busy = total - (idle - _idle);
                if (total > 0)
                {
                    Cpu = Math.Clamp(busy / total * 100, 0, 100);
                    _history.Add(Cpu);
                    if (_history.Count > HistoryLength) _history.RemoveAt(0);
                }
            }
            _idle = idle; _kernel = kernel; _user = user;
            _haveCpu = true;
        }
        catch (Exception ex) { if (!_loggedCpu) { _loggedCpu = true; Log.Write("sysmonitor cpu: " + ex.Message); } }
    }

    private void SampleMemory()
    {
        try
        {
            var ms = new MEMORYSTATUSEX { dwLength = (uint)Marshal.SizeOf<MEMORYSTATUSEX>() };
            if (!GlobalMemoryStatusEx(ref ms) || ms.ullTotalPhys == 0) return;
            MemoryTotalBytes = ms.ullTotalPhys;
            MemoryUsedBytes = ms.ullTotalPhys - Math.Min(ms.ullAvailPhys, ms.ullTotalPhys);
            Memory = MemoryUsedBytes * 100.0 / MemoryTotalBytes;
        }
        catch (Exception ex) { if (!_loggedMem) { _loggedMem = true; Log.Write("sysmonitor memory: " + ex.Message); } }
    }

    private void SampleNetwork()
    {
        try
        {
            // Listing the adapters is the slow part: do it every 30 seconds; the counters are read each time.
            if (++_nicAge > 15)
            {
                _nicAge = 0;
                _nics = NetworkInterface.GetAllNetworkInterfaces()
                    .Where(n => n.OperationalStatus == OperationalStatus.Up
                             && n.NetworkInterfaceType != NetworkInterfaceType.Loopback
                             && n.NetworkInterfaceType != NetworkInterfaceType.Tunnel)
                    .ToArray();
            }
            long now = Stopwatch.GetTimestamp();
            var next = new Dictionary<string, (long rx, long tx)>(_nics.Length);
            long rx = 0, tx = 0;
            foreach (var n in _nics)
            {
                try
                {
                    var st = n.GetIPStatistics();
                    var cur = (st.BytesReceived, st.BytesSent);
                    next[n.Id] = cur;
                    // Only adapters seen last time count, so one coming up doesn't look like a burst.
                    if (_net.TryGetValue(n.Id, out var prev))
                    {
                        rx += Math.Max(0, cur.BytesReceived - prev.rx);
                        tx += Math.Max(0, cur.BytesSent - prev.tx);
                    }
                }
                catch { }
            }
            if (_net.Count > 0)
            {
                double secs = (now - _netAt) / (double)Stopwatch.Frequency;
                if (secs > 0.2) { Down = rx / secs; Up = tx / secs; }
            }
            _net = next;
            _netAt = now;
        }
        catch (Exception ex) { if (!_loggedNet) { _loggedNet = true; Log.Write("sysmonitor network: " + ex.Message); } }
    }

    /// <summary>A speed for the bar: "2.4 MB/s", "312 KB/s".</summary>
    public static string Speed(double bytesPerSec)
    {
        var c = CultureInfo.CurrentCulture;
        double kb = Math.Max(0, bytesPerSec) / 1024;
        if (kb < 999.5) return Math.Round(kb).ToString("0", c) + " KB/s";
        double mb = kb / 1024;
        if (mb < 99.95) return mb.ToString("0.0", c) + " MB/s";
        if (mb < 999.5) return mb.ToString("0", c) + " MB/s";
        return (mb / 1024).ToString("0.0", c) + " GB/s";
    }

    private static string Size(ulong bytes)
    {
        double gb = bytes / (1024.0 * 1024 * 1024);
        return gb.ToString(gb < 10 ? "0.0" : "0", CultureInfo.CurrentCulture) + " GB";
    }

    // ───────────────────────── the bar's pills ─────────────────────────

    /// <summary>
    /// The three pills for the bar: [sparkline CPU 12%] [Memory 41%] [↓ 2.4 MB/s]. They follow the monitor while
    /// they're on screen. <paramref name="onClick"/> (optional) runs when one is clicked, e.g. to open the card.
    /// </summary>
    public static FrameworkElement Pills(SysMonitor m, Theme t, Action? onClick = null)
    {
        var fg = Theme.Brush(t.Fg);
        var bg = Theme.Brush(Theme.WithAlpha(t.Fg, 0.12));
        var hover = Theme.Brush(Theme.WithAlpha(t.Fg, 0.2));
        var spark = Theme.Brush(Color.FromRgb(0x60, 0xA5, 0xFA));

        var line = new Polyline
        {
            Stroke = spark, StrokeThickness = 1.3, StrokeLineJoin = PenLineJoin.Round,
            StrokeStartLineCap = PenLineCap.Round, StrokeEndLineCap = PenLineCap.Round,
        };
        var chart = new Canvas { Width = 34, Height = 12, ClipToBounds = true, Margin = new Thickness(0, 0, 6, 0), VerticalAlignment = VerticalAlignment.Center };
        chart.Children.Add(line);

        var cpu = PillText(fg, "CPU 88%");
        var mem = PillText(fg, "Memory 88%");
        var net = PillText(fg, "↓ 88.8 MB/s");

        var cpuRow = new StackPanel { Orientation = Orientation.Horizontal };
        cpuRow.Children.Add(chart);
        cpuRow.Children.Add(cpu);

        var row = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var cpuPill = Pill(cpuRow, bg, hover, onClick, 0);
        var memPill = Pill(mem, bg, hover, onClick, 4);
        var netPill = Pill(net, bg, hover, onClick, 4);
        row.Children.Add(cpuPill);
        row.Children.Add(memPill);
        row.Children.Add(netPill);

        void Update()
        {
            cpu.Text = "CPU " + Math.Round(m.Cpu).ToString(CultureInfo.CurrentCulture) + "%";
            mem.Text = "Memory " + Math.Round(m.Memory).ToString(CultureInfo.CurrentCulture) + "%";
            net.Text = "↓ " + Speed(m.Down);
            memPill.ToolTip = m.MemoryTotalBytes > 0 ? Size(m.MemoryUsedBytes) + " of " + Size(m.MemoryTotalBytes) + " in use" : null;
            netPill.ToolTip = "Down " + Speed(m.Down) + "  ·  Up " + Speed(m.Up);
            Ui.AutomationName(cpuPill, cpu.Text);
            Ui.AutomationName(memPill, mem.Text);
            Ui.AutomationName(netPill, "Down " + Speed(m.Down) + ", up " + Speed(m.Up));

            var pts = new PointCollection();
            var h = m.CpuHistory;
            double step = 34.0 / (HistoryLength - 1);
            double x0 = 34 - (h.Count - 1) * step; // newest at the right edge
            for (int i = 0; i < h.Count; i++)
                pts.Add(new Point(x0 + i * step, 11.3 - Math.Clamp(h[i], 0, 100) / 100 * 10.6));
            if (pts.Count == 1) pts.Insert(0, new Point(pts[0].X - step, pts[0].Y));
            pts.Freeze();
            line.Points = pts;
        }

        // Follow the monitor only while on screen, so a removed row doesn't keep it alive.
        void OnChanged() => Update();
        row.Loaded += (_, _) => { m.Changed -= OnChanged; m.Changed += OnChanged; Update(); };
        row.Unloaded += (_, _) => m.Changed -= OnChanged;
        Update();
        return row;
    }

    private static TextBlock PillText(Brush fg, string widest)
    {
        var tb = Ui.Text("", fg, 12);
        System.Windows.Documents.Typography.SetNumeralAlignment(tb, FontNumeralAlignment.Tabular);
        tb.TextTrimming = TextTrimming.None;
        // Wide enough for the usual values, so the pills don't twitch as the numbers change.
        try
        {
            var ft = new FormattedText(widest, CultureInfo.CurrentCulture, FlowDirection.LeftToRight,
                new Typeface(tb.FontFamily, tb.FontStyle, tb.FontWeight, tb.FontStretch), tb.FontSize, fg, 1.0);
            tb.MinWidth = Math.Ceiling(ft.WidthIncludingTrailingWhitespace) + 1;
        }
        catch { }
        return tb;
    }

    private static Border Pill(UIElement content, Brush bg, Brush hover, Action? onClick, double gap)
    {
        var b = new Border
        {
            Child = content, CornerRadius = new CornerRadius(8), Background = bg, Padding = new Thickness(9, 3, 9, 3),
            Margin = new Thickness(gap, 0, 0, 0), VerticalAlignment = VerticalAlignment.Center, Cursor = Cursors.Arrow,
        };
        if (onClick != null)
        {
            b.MouseEnter += (_, _) => b.Background = hover;
            b.MouseLeave += (_, _) => b.Background = bg;
            b.MouseLeftButtonDown += (_, e) => e.Handled = true;
            b.MouseLeftButtonUp += (_, e) => { e.Handled = true; onClick(); };
        }
        return b;
    }

    // ───────────────────────── the Top apps card ─────────────────────────

    public static GlassMenu? Open_ { get; private set; }
    public static DateTime ClosedAt { get; private set; } = DateTime.MinValue;

    private sealed record Usage(string Name, double Cpu, long Memory);

    /// <summary>
    /// The card under the system pills: which apps use the processor and memory most right now, refreshed every
    /// 2 seconds while it's open. Its right edge sits at <paramref name="rightPx"/>.
    /// </summary>
    public static GlassMenu ShowCard(SysMonitor m, Theme t, bool blur, int rightPx, int topPx, double scale)
    {
        Open_?.CloseMenu();
        var fg = Theme.Brush(t.Fg);
        var sub = Theme.Brush(t.Sub);
        var menu = new GlassMenu(t, blur, 280);

        var title = Ui.Text("Top apps", fg, 13, FontWeights.SemiBold);
        var summary = Ui.Text("", sub, 11);
        System.Windows.Documents.Typography.SetNumeralAlignment(summary, FontNumeralAlignment.Tabular);
        var head = new DockPanel { Margin = new Thickness(8, 5, 8, 6) };
        DockPanel.SetDock(summary, System.Windows.Controls.Dock.Right);
        head.Children.Add(summary);
        head.Children.Add(title);
        menu.AddContent(head);

        var cpuRows = Section(menu, "Processor", fg, sub);
        var memRows = Section(menu, "Memory", fg, sub);
        var wait = Ui.Text("Measuring…", sub, 12);
        wait.Margin = new Thickness(10, 0, 10, 6);
        menu.AddContent(wait);
        menu.Separator();
        menu.Item("Open Task Manager", MenuIcons.Open, () =>
        {
            try { Process.Start(new ProcessStartInfo("taskmgr.exe") { UseShellExecute = true }); }
            catch (Exception ex) { Log.Write("sysmonitor task manager: " + ex.Message); }
        });

        void Summary() => summary.Text = "CPU " + Math.Round(m.Cpu) + "%  ·  Memory " + Math.Round(m.Memory) + "%";
        void OnChanged() => Summary();
        Summary();
        m.Changed += OnChanged;

        // Measure on a background thread: listing processes takes a few tens of milliseconds.
        var stop = new CancellationTokenSource();
        var dispatcher = menu.Dispatcher;
        var worker = new Thread(() => Measure(stop.Token, (cpuTop, memTop) => dispatcher.BeginInvoke(new Action(() =>
        {
            if (stop.IsCancellationRequested) return;
            Fill(cpuRows, cpuTop.Select(u => (u.Name, u.Cpu.ToString(u.Cpu < 10 ? "0.0" : "0", CultureInfo.CurrentCulture) + "%")).ToList());
            Fill(memRows, memTop.Select(u => (u.Name, Mb(u.Memory))).ToList());
            wait.Visibility = Visibility.Collapsed;
            menu.Relayout();
        }))))
        { IsBackground = true, Priority = ThreadPriority.BelowNormal, Name = "BarDock top apps" };
        worker.Start();

        menu.Closed += (_, _) =>
        {
            stop.Cancel();
            m.Changed -= OnChanged;
            if (Open_ == menu) Open_ = null;
            ClosedAt = DateTime.Now;
        };
        Open_ = menu;
        menu.Open(rightPx, topPx, above: false, scale, alignRight: true);
        return menu;
    }

    private static string Mb(long bytes)
    {
        double mb = bytes / (1024.0 * 1024);
        return mb >= 1024
            ? (mb / 1024).ToString("0.0", CultureInfo.CurrentCulture) + " GB"
            : mb.ToString("0", CultureInfo.CurrentCulture) + " MB";
    }

    private static List<(TextBlock name, TextBlock value, FrameworkElement row)> Section(GlassMenu menu, string caption, Brush fg, Brush sub)
    {
        var cap = Ui.Text(caption, sub, 11, FontWeights.SemiBold);
        cap.Margin = new Thickness(8, 2, 8, 3);
        menu.AddContent(cap);
        var rows = new List<(TextBlock, TextBlock, FrameworkElement)>();
        for (int i = 0; i < 5; i++)
        {
            var name = Ui.Text("", fg, 12);
            var value = Ui.Text("", sub, 12);
            System.Windows.Documents.Typography.SetNumeralAlignment(value, FontNumeralAlignment.Tabular);
            value.Margin = new Thickness(10, 0, 0, 0);
            var row = new DockPanel { Margin = new Thickness(10, 2, 10, 2), Visibility = Visibility.Collapsed };
            DockPanel.SetDock(value, System.Windows.Controls.Dock.Right);
            row.Children.Add(value);
            row.Children.Add(name);
            menu.AddContent(row);
            rows.Add((name, value, row));
        }
        var space = new Border { Height = 6 };
        menu.AddContent(space);
        return rows;
    }

    private static void Fill(List<(TextBlock name, TextBlock value, FrameworkElement row)> rows, List<(string name, string value)> items)
    {
        for (int i = 0; i < rows.Count; i++)
        {
            var (name, value, row) = rows[i];
            if (i < items.Count)
            {
                name.Text = items[i].name;
                value.Text = items[i].value;
                row.Visibility = Visibility.Visible;
            }
            else row.Visibility = Visibility.Collapsed;
        }
    }

    /// <summary>Snapshot processes, wait, snapshot again: the CPU time used in between, per app name.</summary>
    private static void Measure(CancellationToken stop, Action<List<Usage>, List<Usage>> report)
    {
        try
        {
            var prev = Snapshot();
            long prevAt = Stopwatch.GetTimestamp();
            int wait = 1000; // the first result after a second, then every 2
            while (!stop.WaitHandle.WaitOne(wait))
            {
                var cur = Snapshot();
                long now = Stopwatch.GetTimestamp();
                double secs = (now - prevAt) / (double)Stopwatch.Frequency;
                double cores = Math.Max(1, Environment.ProcessorCount);

                // Group by name, so an app made of many processes (a browser) counts once.
                var cpu = new Dictionary<string, double>(StringComparer.OrdinalIgnoreCase);
                var mem = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase);
                foreach (var (pid, p) in cur)
                {
                    mem[p.name] = mem.GetValueOrDefault(p.name) + p.ws;
                    if (p.cpu < 0 || !prev.TryGetValue(pid, out var old) || old.cpu < 0 || old.name != p.name) continue;
                    double used = Math.Max(0, (p.cpu - old.cpu) / (double)TimeSpan.TicksPerSecond);
                    cpu[p.name] = cpu.GetValueOrDefault(p.name) + used / (secs * cores) * 100;
                }
                var cpuTop = cpu.Where(kv => kv.Value >= 0.05).OrderByDescending(kv => kv.Value).Take(5)
                    .Select(kv => new Usage(kv.Key, Math.Min(100, kv.Value), 0)).ToList();
                var memTop = mem.OrderByDescending(kv => kv.Value).Take(5).Select(kv => new Usage(kv.Key, 0, kv.Value)).ToList();
                report(cpuTop, memTop);

                prev = cur;
                prevAt = now;
                wait = 2000;
            }
        }
        catch (Exception ex) { Log.Write("sysmonitor top apps: " + ex.Message); }
    }

    private static Dictionary<int, (string name, long cpu, long ws)> Snapshot()
    {
        var map = new Dictionary<int, (string, long, long)>();
        Process[] all;
        try { all = Process.GetProcesses(); } catch { return map; }
        foreach (var p in all)
        {
            try
            {
                int pid = p.Id;
                if (pid is 0 or 4) continue; // Idle and System
                string name = p.ProcessName;
                long ws = 0, cpu = -1;
                try { ws = p.WorkingSet64; } catch { }
                // Some system processes don't let anyone read their times: they're left out of the CPU list.
                try { cpu = p.TotalProcessorTime.Ticks; } catch { }
                map[pid] = (name, cpu, ws);
            }
            catch { }
            finally { p.Dispose(); }
        }
        return map;
    }

    // ───────────────────────── Windows ─────────────────────────

    [StructLayout(LayoutKind.Sequential)]
    private struct FILETIME
    {
        public uint Low, High;
        public ulong Value => ((ulong)High << 32) | Low;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MEMORYSTATUSEX
    {
        public uint dwLength, dwMemoryLoad;
        public ulong ullTotalPhys, ullAvailPhys, ullTotalPageFile, ullAvailPageFile, ullTotalVirtual, ullAvailVirtual, ullAvailExtendedVirtual;
    }

    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GetSystemTimes(out FILETIME idle, out FILETIME kernel, out FILETIME user);
    [DllImport("kernel32.dll", SetLastError = true)] private static extern bool GlobalMemoryStatusEx(ref MEMORYSTATUSEX status);
}
