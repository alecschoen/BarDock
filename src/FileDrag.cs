using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;

namespace BarDock;

/// <summary>
/// Dragging files out of the dock the way File Explorer does, so they can be dropped in a folder, on the
/// Recycle Bin, or in an app; plus the small file actions of the Downloads fan's menu.
/// </summary>
internal static class FileDrag
{
    private const uint DROPEFFECT_COPY = 1, DROPEFFECT_MOVE = 2, DROPEFFECT_LINK = 4;
    private const int DRAGDROP_S_DROP = 0x00040100;

    [ComImport, Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItem
    {
        [PreserveSig] int BindToHandler(IntPtr pbc, [In] ref Guid bhid, [In] ref Guid riid, out IntPtr ppv);
        // (the rest of IShellItem isn't needed)
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    private static extern void SHCreateItemFromParsingName(string path, IntPtr pbc, [In] ref Guid riid, out IShellItem item);

    [DllImport("shell32.dll")]
    private static extern int SHDoDragDrop(IntPtr hwnd, IntPtr pdata, IntPtr pdsrc, uint okEffects, out uint effect);

    private static Guid BHID_DataObject = new("B8C0BD9F-ED24-455c-83E6-D5390C4FE8C4");
    private static Guid IID_IDataObject = new("0000010e-0000-0000-C000-000000000046");
    private static Guid IID_IShellItem = new("43826d1e-e718-42ee-bc55-a1e261c37bfe");

    /// <summary>
    /// Drag a file or folder until it's dropped (this returns then). Windows' own file data is used, so a drop
    /// does exactly what it would from File Explorer: move within a drive, copy across drives, and so on.
    /// </summary>
    /// <returns>True if it was dropped somewhere that took it.</returns>
    public static bool Drag(DependencyObject source, IntPtr hwnd, string path)
    {
        IntPtr data = IntPtr.Zero;
        try
        {
            SHCreateItemFromParsingName(path, IntPtr.Zero, ref IID_IShellItem, out IShellItem item);
            int hr = item.BindToHandler(IntPtr.Zero, ref BHID_DataObject, ref IID_IDataObject, out data);
            Marshal.ReleaseComObject(item);
            if (hr >= 0 && data != IntPtr.Zero)
            {
                hr = SHDoDragDrop(hwnd, data, IntPtr.Zero, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, out uint effect);
                // A drop counts even when it reports no effect: File Explorer moves the file itself and says
                // "none" so the source doesn't delete it a second time.
                return hr == DRAGDROP_S_DROP;
            }
        }
        catch (Exception ex) { Log.Write("drag: " + ex.Message); }
        finally { if (data != IntPtr.Zero) Marshal.Release(data); }

        // Fallback: a plain file list.
        try
        {
            var obj = new DataObject(DataFormats.FileDrop, new[] { path });
            return DragDrop.DoDragDrop(source, obj, DragDropEffects.Copy | DragDropEffects.Move | DragDropEffects.Link) != DragDropEffects.None;
        }
        catch (Exception ex) { Log.Write("drag: " + ex.Message); return false; }
    }

    /// <summary>Files being dragged over the dock, if what's being dragged is files.</summary>
    public static string[]? Files(IDataObject data)
    {
        try { return data.GetDataPresent(DataFormats.FileDrop) ? data.GetData(DataFormats.FileDrop) as string[] : null; }
        catch { return null; }
    }

    /// <summary>Move files to the Recycle Bin (they can be put back from there).</summary>
    public static void Recycle(IEnumerable<string> paths)
    {
        foreach (var p in paths)
        {
            try
            {
                if (Directory.Exists(p))
                    Microsoft.VisualBasic.FileIO.FileSystem.DeleteDirectory(p, Microsoft.VisualBasic.FileIO.UIOption.OnlyErrorDialogs,
                        Microsoft.VisualBasic.FileIO.RecycleOption.SendToRecycleBin, Microsoft.VisualBasic.FileIO.UICancelOption.DoNothing);
                else if (File.Exists(p))
                    Microsoft.VisualBasic.FileIO.FileSystem.DeleteFile(p, Microsoft.VisualBasic.FileIO.UIOption.OnlyErrorDialogs,
                        Microsoft.VisualBasic.FileIO.RecycleOption.SendToRecycleBin, Microsoft.VisualBasic.FileIO.UICancelOption.DoNothing);
            }
            catch (Exception ex) { Log.Write("recycle " + p + ": " + ex.Message); }
        }
    }

    /// <summary>Windows' "How do you want to open this file?" window.</summary>
    public static void OpenWith(string path)
    {
        try { Process.Start(new ProcessStartInfo("rundll32.exe", "shell32.dll,OpenAs_RunDLL " + path) { UseShellExecute = false }); }
        catch (Exception ex) { Log.Write("open with: " + ex.Message); }
    }

    public static void Copy(string path)
    {
        try { Clipboard.SetFileDropList(new System.Collections.Specialized.StringCollection { path }); }
        catch (Exception ex) { Log.Write("copy: " + ex.Message); }
    }

    public static void CopyPath(string path)
    {
        try { Clipboard.SetText("\"" + path + "\""); }
        catch (Exception ex) { Log.Write("copy path: " + ex.Message); }
    }
}
