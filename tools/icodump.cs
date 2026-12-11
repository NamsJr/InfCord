// language: C#, file: tools/icodump.cs, target: .NET Framework 4.x (csc), Windows
// Writes a real multi-size .ico from an exe's RT_GROUP_ICON + RT_ICON resources.
// RT_ICON images are stored in the exact layout an .ico entry carries (DIB with
// doubled height, or a whole PNG), so the bytes are copied verbatim; only the
// directory is rebuilt, with file offsets replacing the resource ids.
// *Icon cache is keyed by path, so a shortcut pointed at a stable .ico keeps the
//  mark even when the exe beside it is rebuilt.*
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;

internal static class IcoDump
{
    private const uint LOAD_LIBRARY_AS_DATAFILE = 0x00000002;
    private static readonly IntPtr RT_ICON = new IntPtr(3);
    private static readonly IntPtr RT_GROUP_ICON = new IntPtr(14);

    [DllImport("kernel32", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr LoadLibraryEx(string file, IntPtr reserved, uint flags);
    [DllImport("kernel32")] private static extern bool FreeLibrary(IntPtr module);
    [DllImport("kernel32")] private static extern IntPtr FindResource(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32")] private static extern IntPtr LoadResource(IntPtr module, IntPtr res);
    [DllImport("kernel32")] private static extern IntPtr LockResource(IntPtr data);
    [DllImport("kernel32")] private static extern uint SizeofResource(IntPtr module, IntPtr res);
    [DllImport("kernel32")] private static extern IntPtr FindResource(IntPtr module, int name, IntPtr type);
    [DllImport("kernel32")] private static extern IntPtr FindResource(IntPtr module, string name, IntPtr type);

    private delegate bool EnumResNameProc(IntPtr module, IntPtr type, IntPtr name, IntPtr param);
    [DllImport("kernel32")]
    private static extern bool EnumResourceNames(IntPtr module, IntPtr type, EnumResNameProc callback, IntPtr param);

    private static byte[] Read(IntPtr module, IntPtr type, IntPtr name)
    {
        IntPtr res = FindResource(module, name, type);
        if (res == IntPtr.Zero) return null;
        uint size = SizeofResource(module, res);
        IntPtr data = LockResource(LoadResource(module, res));
        if (data == IntPtr.Zero || size == 0) return null;
        byte[] bytes = new byte[size];
        Marshal.Copy(data, bytes, 0, (int)size);
        return bytes;
    }

    private static int Main(string[] args)
    {
        if (args.Length < 1 || args.Length > 2)
        {
            Console.Error.WriteLine("usage: icodump <source.exe> [out.ico]");
            return 2;
        }
        string source = args[0];
        string output = args.Length == 2 ? args[1] : Path.ChangeExtension(source, ".ico");

        IntPtr module = LoadLibraryEx(source, IntPtr.Zero, LOAD_LIBRARY_AS_DATAFILE);
        if (module == IntPtr.Zero) { Console.Error.WriteLine("cannot open " + source); return 3; }

        IntPtr groupName = IntPtr.Zero;
        EnumResourceNames(module, RT_GROUP_ICON, delegate(IntPtr m, IntPtr t, IntPtr name, IntPtr p)
        {
            groupName = name;      // first group is the shell's choice
            return false;
        }, IntPtr.Zero);

        if (groupName == IntPtr.Zero) { Console.Error.WriteLine("no icon group"); FreeLibrary(module); return 4; }

        byte[] group = Read(module, RT_GROUP_ICON, groupName);
        if (group == null || group.Length < 6) { Console.Error.WriteLine("group unreadable"); FreeLibrary(module); return 5; }

        int count = BitConverter.ToUInt16(group, 4);
        List<byte[]> images = new List<byte[]>();
        List<byte[]> entries = new List<byte[]>();

        int at = 6;
        for (int i = 0; i < count; i++)
        {
            if (at + 14 > group.Length) break;
            int id = BitConverter.ToUInt16(group, at + 12);
            int bytes = (int)BitConverter.ToUInt32(group, at + 8);
            byte[] image = Read(module, RT_ICON, new IntPtr(id));
            if (image == null) { at += 14; continue; }

            byte[] entry = new byte[16];
            entry[0] = group[at];       // width
            entry[1] = group[at + 1];   // height
            entry[2] = group[at + 2];   // color count
            entry[3] = 0;               // reserved
            Array.Copy(group, at + 4, entry, 4, 2);   // planes
            Array.Copy(group, at + 6, entry, 6, 2);   // bit count
            Buffer.BlockCopy(BitConverter.GetBytes(image.Length), 0, entry, 8, 4);
            images.Add(image);
            entries.Add(entry);
            at += 14;
            if (bytes != image.Length) Console.Error.WriteLine("note: id " + id + " size differs from the group header");
        }
        FreeLibrary(module);

        int total = 6 + entries.Count * 16;
        foreach (byte[] image in images) total += image.Length;
        byte[] ico = new byte[total];

        ico[0] = 0; ico[1] = 0;                 // reserved
        ico[2] = 1; ico[3] = 0;                 // type: icon
        Buffer.BlockCopy(BitConverter.GetBytes((ushort)entries.Count), 0, ico, 4, 2);

        int offset = 6 + entries.Count * 16;
        for (int i = 0; i < entries.Count; i++)
        {
            Buffer.BlockCopy(entries[i], 0, ico, 6 + i * 16, 16);
            Buffer.BlockCopy(BitConverter.GetBytes(offset), 0, ico, 6 + i * 16 + 12, 4);
            Buffer.BlockCopy(images[i], 0, ico, offset, images[i].Length);
            offset += images[i].Length;
        }

        File.WriteAllBytes(output, ico);
        Console.WriteLine("wrote " + output + " (" + entries.Count + " images, " + ico.Length + " bytes)");
        return 0;
    }
}
