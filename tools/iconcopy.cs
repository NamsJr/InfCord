// language: C#, file: tools/iconcopy.cs, target: .NET Framework 4.x
// Copies every RT_ICON / RT_GROUP_ICON resource from a source PE into a target
// PE, so an exe that replaced another can keep the same icon.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

internal static class IconCopy
{
    private const uint LOAD_LIBRARY_AS_DATAFILE = 0x00000002;
    private static readonly IntPtr RT_ICON = new IntPtr(3);
    private static readonly IntPtr RT_GROUP_ICON = new IntPtr(14);

    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr LoadLibraryEx(string file, IntPtr reserved, uint flags);
    [DllImport("kernel32", SetLastError = true)]
    private static extern bool FreeLibrary(IntPtr module);
    [DllImport("kernel32", SetLastError = true)]
    private static extern IntPtr FindResource(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32", SetLastError = true)]
    private static extern IntPtr LoadResource(IntPtr module, IntPtr res);
    [DllImport("kernel32", SetLastError = true)]
    private static extern IntPtr LockResource(IntPtr data);
    [DllImport("kernel32", SetLastError = true)]
    private static extern uint SizeofResource(IntPtr module, IntPtr res);

    private delegate bool EnumResNameProc(IntPtr module, IntPtr type, IntPtr name, IntPtr param);
    [DllImport("kernel32", SetLastError = true)]
    private static extern bool EnumResourceNames(IntPtr module, IntPtr type, EnumResNameProc callback, IntPtr param);

    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr BeginUpdateResource(string file, bool deleteExisting);
    [DllImport("kernel32", SetLastError = true)]
    private static extern bool UpdateResource(IntPtr update, IntPtr type, IntPtr name, ushort lang, byte[] data, uint size);
    [DllImport("kernel32", SetLastError = true)]
    private static extern bool EndUpdateResource(IntPtr update, bool discard);

    private struct Entry { public IntPtr Type; public IntPtr Name; public byte[] Data; }

    private static List<Entry> Read(IntPtr mod, IntPtr type)
    {
        List<Entry> found = new List<Entry>();
        EnumResourceNames(mod, type, delegate(IntPtr m, IntPtr t, IntPtr name, IntPtr p)
        {
            IntPtr res = FindResource(m, name, t);
            if (res == IntPtr.Zero) { return true; }
            uint size = SizeofResource(m, res);
            IntPtr data = LockResource(LoadResource(m, res));
            if (data == IntPtr.Zero || size == 0) { return true; }
            byte[] bytes = new byte[size];
            Marshal.Copy(data, bytes, 0, (int)size);
            found.Add(new Entry { Type = t, Name = name, Data = bytes });
            return true;
        }, IntPtr.Zero);
        return found;
    }

    private static int Main(string[] args)
    {
        if (args.Length != 2)
        {
            Console.Error.WriteLine("usage: iconcopy <source.exe> <target.exe>");
            return 2;
        }
        IntPtr src = LoadLibraryEx(args[0], IntPtr.Zero, LOAD_LIBRARY_AS_DATAFILE);
        if (src == IntPtr.Zero) { Console.Error.WriteLine("cannot open source"); return 3; }

        List<Entry> icons = Read(src, RT_ICON);
        List<Entry> groups = Read(src, RT_GROUP_ICON);
        FreeLibrary(src);
        if (groups.Count == 0) { Console.Error.WriteLine("source has no icon group"); return 4; }

        IntPtr upd = BeginUpdateResource(args[1], false);
        if (upd == IntPtr.Zero) { Console.Error.WriteLine("cannot open target for update"); return 5; }
        foreach (Entry e in icons)
        {
            UpdateResource(upd, e.Type, e.Name, 0, e.Data, (uint)e.Data.Length);
        }
        foreach (Entry e in groups)
        {
            UpdateResource(upd, e.Type, e.Name, 0, e.Data, (uint)e.Data.Length);
        }
        if (!EndUpdateResource(upd, false)) { Console.Error.WriteLine("update failed"); return 6; }
        Console.WriteLine("copied " + icons.Count + " icon image(s) and " + groups.Count + " group(s)");
        return 0;
    }
}
