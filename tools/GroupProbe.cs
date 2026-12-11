using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
internal static class GroupProbe {
  const uint LOAD_LIBRARY_AS_DATAFILE = 0x2;
  [DllImport("kernel32", SetLastError=true, CharSet=CharSet.Unicode)] static extern IntPtr LoadLibraryEx(string f, IntPtr r, uint fl);
  [DllImport("kernel32")] static extern bool FreeLibrary(IntPtr m);
  delegate bool Proc(IntPtr m, IntPtr t, IntPtr n, IntPtr p);
  [DllImport("kernel32")] static extern bool EnumResourceNames(IntPtr m, IntPtr t, Proc cb, IntPtr p);
  static List<string> Names(IntPtr m, IntPtr type) {
    var list = new List<string>();
    EnumResourceNames(m, type, (mm, tt, n, p) => { list.Add(Label(n)); return true; }, IntPtr.Zero);
    return list;
  }
  static string Label(IntPtr n) { return ((ulong)n >> 16) == 0 ? n.ToInt64().ToString() : Marshal.PtrToStringUni(n); }
  static int Main(string[] a) {
    foreach (var f in a) {
      IntPtr m = LoadLibraryEx(f, IntPtr.Zero, LOAD_LIBRARY_AS_DATAFILE);
      if (m == IntPtr.Zero) { Console.WriteLine(f + ": open failed"); continue; }
      Console.WriteLine(f);
      Console.WriteLine("  groups: " + string.Join(", ", Names(m, new IntPtr(14)).ToArray()));
      Console.WriteLine("  icons:  " + string.Join(", ", Names(m, new IntPtr(3)).ToArray()));
      FreeLibrary(m);
    }
    return 0;
  }
}
