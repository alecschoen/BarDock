using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Xml.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Media;
using System.Windows.Threading;
using System.Windows.Media.Imaging;

namespace BarDock;

/// <summary>Large, sharp app icons from the Windows shell (the same ones Explorer shows), cached by path.</summary>
internal static class IconCache
{
    private static readonly Dictionary<string, ImageSource?> Cache = new(StringComparer.OrdinalIgnoreCase);

    [ComImport, Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItemImageFactory
    {
        [PreserveSig] int GetImage(SIZE size, int flags, out IntPtr phbm);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct SIZE { public int cx, cy; }

    [StructLayout(LayoutKind.Sequential)]
    private struct BITMAP
    {
        public int bmType, bmWidth, bmHeight, bmWidthBytes;
        public ushort bmPlanes, bmBitsPixel;
        public IntPtr bmBits;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BITMAPINFOHEADER
    {
        public int biSize, biWidth, biHeight;
        public short biPlanes, biBitCount;
        public int biCompression, biSizeImage, biXPelsPerMeter, biYPelsPerMeter, biClrUsed, biClrImportant;
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = true)]
    private static extern int SHCreateItemFromParsingName(string path, IntPtr pbc, ref Guid riid, [MarshalAs(UnmanagedType.Interface)] out IShellItemImageFactory? item);

    [DllImport("gdi32.dll")] private static extern int GetObject(IntPtr h, int size, out BITMAP bmp);
    [DllImport("gdi32.dll")] private static extern int GetDIBits(IntPtr hdc, IntPtr hbm, uint start, uint lines, byte[] bits, ref BITMAPINFOHEADER bi, uint usage);
    [DllImport("user32.dll")] private static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr hwnd, IntPtr hdc);

    /// <summary>An image brush that scales smoothly (no jagged edges when a big icon is drawn small).</summary>
    public static ImageBrush Brush(ImageSource img)
    {
        var b = new ImageBrush(img) { Stretch = Stretch.Uniform };
        System.Windows.Media.RenderOptions.SetBitmapScalingMode(b, BitmapScalingMode.HighQuality);
        b.Freeze();
        return b;
    }

    public static ImageSource? Get(string path, int sizePx = 128)
    {
        if (string.IsNullOrEmpty(path)) return null;
        string key = path + "|" + sizePx;
        lock (Cache) if (Cache.TryGetValue(key, out var cached)) return cached;
        var img = StoreAppLogo(path, sizePx) ?? Load(path, sizePx);
        lock (Cache) Cache[key] = img;
        return img;
    }

    /// <summary>The icon if it's been loaded before; false when it hasn't (it may still be null when it has).</summary>
    public static bool TryCached(string path, int sizePx, out ImageSource? img)
    {
        img = null;
        if (string.IsNullOrEmpty(path)) return true;
        lock (Cache) return Cache.TryGetValue(path + "|" + sizePx, out img);
    }

    private static Dispatcher? _worker;

    /// <summary>
    /// The icon, loaded on a thread of its own so the bar and dock never wait for it. The first icon of a kind
    /// can take seconds: Windows loads the programs that draw those icons only when asked, and unloads them
    /// again after a while, and a disk that has gone to sleep has to wake up first.
    /// </summary>
    public static Task<ImageSource?> GetAsync(string path, int sizePx = 128)
    {
        if (TryCached(path, sizePx, out var img)) return Task.FromResult(img);
        return Worker().InvokeAsync(() =>
        {
            var sw = System.Diagnostics.Stopwatch.StartNew();
            var r = Get(path, sizePx);
            if (sw.ElapsedMilliseconds > 500) Log.Write($"icon for a {Path.GetExtension(path)} took {sw.ElapsedMilliseconds} ms");
            return r;
        }).Task;
    }

    /// <summary>The icon thread: an STA one with its own message loop, as the shell's icon code expects.</summary>
    private static Dispatcher Worker()
    {
        lock (Cache)
        {
            if (_worker != null) return _worker;
            using var ready = new ManualResetEventSlim();
            Dispatcher? d = null;
            var t = new Thread(() =>
            {
                d = Dispatcher.CurrentDispatcher;
                ready.Set();
                Dispatcher.Run();
            }) { IsBackground = true, Name = "BarDock icons" };
            t.SetApartmentState(ApartmentState.STA);
            t.Start();
            ready.Wait();
            return _worker = d!;
        }
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern uint PrivateExtractIcons(string file, int index, int cx, int cy, IntPtr[] icons, uint[]? ids, uint count, uint flags);
    [DllImport("user32.dll")] private static extern bool DestroyIcon(IntPtr h);

    /// <summary>
    /// An icon given the way the registry gives them, "file.dll,-55" (a negative number is a resource id,
    /// a positive one an index), at a large size.
    /// </summary>
    public static ImageSource? FromResource(string spec, int sizePx = 128)
    {
        string key = "res:" + spec + "|" + sizePx;
        lock (Cache) if (Cache.TryGetValue(key, out var cached)) return cached;
        ImageSource? img = null;
        IntPtr h = IntPtr.Zero;
        try
        {
            string file = spec, num = "0";
            int comma = spec.LastIndexOf(',');
            if (comma > 0) { file = spec[..comma]; num = spec[(comma + 1)..]; }
            file = Environment.ExpandEnvironmentVariables(file.Trim().Trim('"'));
            int index = int.TryParse(num.Trim(), out var n) ? n : 0;
            var icons = new IntPtr[1];
            if (PrivateExtractIcons(file, index, sizePx, sizePx, icons, null, 1, 0) > 0 && icons[0] != IntPtr.Zero)
            {
                h = icons[0];
                var src = System.Windows.Interop.Imaging.CreateBitmapSourceFromHIcon(h, System.Windows.Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                src.Freeze();
                img = src;
            }
        }
        catch (Exception ex) { Log.Write("icon " + spec + ": " + ex.Message); }
        finally { if (h != IntPtr.Zero) DestroyIcon(h); }
        lock (Cache) Cache[key] = img;
        return img;
    }

    /// <summary>Set from the theme: Store apps have separate logos for light backgrounds.</summary>
    public static bool Light { get; set; }

    /// <summary>
    /// Store apps (Settings, Calculator, Photos…): Windows hands out their icon "plated", on a coloured tile.
    /// The plain version the taskbar uses is a file in the app's folder: find it through the app's manifest.
    /// Works for "shell:AppsFolder\family!app" pins and for the exe of a running Store app.
    /// </summary>
    private static ImageSource? StoreAppLogo(string path, int sizePx)
    {
        try
        {
            string? folder = null, appId = null, exeName = null;
            const string apps = @"shell:AppsFolder\";
            if (path.StartsWith(apps, StringComparison.OrdinalIgnoreCase) && path.Contains('!'))
            {
                string aumid = path.Substring(apps.Length);
                string family = aumid[..aumid.IndexOf('!')];
                appId = aumid[(aumid.IndexOf('!') + 1)..];
                var pkg = new Windows.Management.Deployment.PackageManager().FindPackagesForUser("", family).FirstOrDefault();
                folder = pkg?.InstalledLocation?.Path;
            }
            else if (path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) && File.Exists(path))
            {
                // A packaged exe has AppxManifest.xml in its folder or a folder or two above.
                exeName = Path.GetFileName(path);
                for (var d = Path.GetDirectoryName(path); d != null && folder == null; d = Path.GetDirectoryName(d))
                {
                    if (File.Exists(Path.Combine(d, "AppxManifest.xml"))) folder = d;
                    if (d.Length <= 3 || Path.GetDirectoryName(path)!.Length - d.Length > 60) break;
                }
            }
            if (folder == null) return null;
            string manifest = Path.Combine(folder, "AppxManifest.xml");
            if (!File.Exists(manifest)) return null;

            var doc = XDocument.Load(manifest);
            var appsEl = doc.Descendants().Where(e => e.Name.LocalName == "Application").ToList();
            var app = appsEl.FirstOrDefault(e => appId != null && string.Equals((string?)e.Attribute("Id"), appId, StringComparison.OrdinalIgnoreCase))
                   ?? appsEl.FirstOrDefault(e => exeName != null && string.Equals(Path.GetFileName((string?)e.Attribute("Executable") ?? ""), exeName, StringComparison.OrdinalIgnoreCase))
                   ?? (appsEl.Count == 1 ? appsEl[0] : null);
            var visual = app?.Descendants().FirstOrDefault(e => e.Name.LocalName == "VisualElements");
            string? logo = (string?)visual?.Attribute("Square44x44Logo");
            if (logo == null) return null;

            string dir = Path.Combine(folder, Path.GetDirectoryName(logo) ?? "");
            string stem = Path.GetFileNameWithoutExtension(logo), ext = Path.GetExtension(logo);
            if (!Directory.Exists(dir)) return null;
            var sizeRx = new Regex(@"targetsize-(\d+)", RegexOptions.IgnoreCase);
            string[] kinds = Light ? new[] { "_altform-lightunplated", "_altform-unplated" } : new[] { "_altform-unplated" };
            foreach (var kind in kinds)
            {
                var best = Directory.EnumerateFiles(dir, stem + ".*" + ext)
                    .Where(f => Path.GetFileName(f).Contains(kind + ext, StringComparison.OrdinalIgnoreCase) || Path.GetFileName(f).Contains(kind + "_", StringComparison.OrdinalIgnoreCase))
                    .Where(f => !Path.GetFileName(f).Contains("contrast-", StringComparison.OrdinalIgnoreCase))
                    .Select(f => (File: f, Size: sizeRx.Match(f) is { Success: true } m ? int.Parse(m.Groups[1].Value) : 0))
                    .Where(x => x.Size > 0 && x.Size <= 256)
                    .OrderBy(x => x.Size >= sizePx / 2 ? 0 : 1).ThenByDescending(x => x.Size)
                    .FirstOrDefault();
                if (best.File == null) continue;
                var bmp = new BitmapImage();
                bmp.BeginInit();
                bmp.CacheOption = BitmapCacheOption.OnLoad;
                bmp.UriSource = new Uri(best.File);
                bmp.EndInit();
                bmp.Freeze();
                return bmp;
            }
        }
        catch (Exception ex)
        {
            Log.Write("store icon " + path + ": " + ex.Message);
        }
        return null;
    }

    private static ImageSource? Load(string path, int sizePx)
    {
        IntPtr hbm = IntPtr.Zero;
        try
        {
            var iid = typeof(IShellItemImageFactory).GUID;
            if (SHCreateItemFromParsingName(path, IntPtr.Zero, ref iid, out var factory) != 0 || factory == null) return null;
            // SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY
            int hr = factory.GetImage(new SIZE { cx = sizePx, cy = sizePx }, 0x1 | 0x4, out hbm);
            Marshal.ReleaseComObject(factory);
            if (hr != 0 || hbm == IntPtr.Zero) return null;

            GetObject(hbm, Marshal.SizeOf<BITMAP>(), out BITMAP bmp);
            int w = bmp.bmWidth, h = Math.Abs(bmp.bmHeight);
            if (w <= 0 || h <= 0) return null;
            var bi = new BITMAPINFOHEADER
            {
                biSize = Marshal.SizeOf<BITMAPINFOHEADER>(), biWidth = w, biHeight = -h, // negative: top-down rows
                biPlanes = 1, biBitCount = 32,
            };
            var bits = new byte[w * h * 4];
            IntPtr hdc = GetDC(IntPtr.Zero);
            GetDIBits(hdc, hbm, 0, (uint)h, bits, ref bi, 0);
            ReleaseDC(IntPtr.Zero, hdc);

            // The shell gives straight (not premultiplied) alpha. Reading it as premultiplied brightened every
            // soft edge into a white fringe, so tell WPF the truth and let it premultiply.
            // Old icons without an alpha channel come back fully transparent: make those opaque.
            bool anyAlpha = false;
            for (int i = 3; i < bits.Length; i += 4) if (bits[i] != 0) { anyAlpha = true; break; }
            if (!anyAlpha) for (int i = 3; i < bits.Length; i += 4) bits[i] = 255;
            var src = BitmapSource.Create(w, h, 96, 96, PixelFormats.Bgra32, null, bits, w * 4);
            src.Freeze();
            return src;
        }
        catch (Exception ex)
        {
            Log.Write("icon " + path + ": " + ex.Message);
            return null;
        }
        finally
        {
            if (hbm != IntPtr.Zero) Native.DeleteObject(hbm);
        }
    }
}
