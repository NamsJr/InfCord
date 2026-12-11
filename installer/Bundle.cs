// language: C#, file: installer/Bundle.cs, target: .NET Framework 4.x (csc, C# 5)
// InfiniteCord single-file installer.
//
// One exe, no loose files, no GitHub fetch of the worker: the PowerShell worker,
// the shim/loader, the seed loader, the manifest and the icon are embedded
// (gzip), unpacked into a temp staging folder, and the six stages run from there.
// *The staging folder is what $PSScriptRoot resolves to, so every "prefer the
//  copy beside the script" path in the worker finds the embedded payload - the
//  published loader never gets pulled by accident.*
//
// Phoenix missing: the 213 MB setup is not worth embedding, so it is fetched
// from the runtime prerelease into the same staging folder and the worker
// installs it from there.
using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Reflection;
using System.Threading;

internal static class Program
{
    private const string Repo = "NamsJr/InfCord";
    private const string SetupUrl =
        "https://github.com/" + Repo + "/releases/download/runtime/DiscordPhoenixSetup.exe";

    private static int Main()
    {
        try { Console.Title = "InfiniteCord"; } catch { }
        try { ServicePointManager.SecurityProtocol = (SecurityProtocolType)3072; } catch { }

        string stage = Path.Combine(Path.GetTempPath(), "InfiniteCord-bundle",
            Process.GetCurrentProcess().Id.ToString());

        Console.WriteLine("Checking If Phoenix Is Installed");
        string ps1;
        try
        {
            ps1 = Unpack(stage);
        }
        catch (Exception ex)
        {
            Console.WriteLine("  bundle could not be unpacked: " + ex.Message);
            Pause();
            return 3;
        }

        // A machine with no Phoenix needs the setup beside the worker; the worker
        // only looks for it in its own folder, so put it there.
        if (!PhoenixInstalled())
        {
            string setup = Path.Combine(stage, "DiscordPhoenixSetup.exe");
            try
            {
                Download(SetupUrl, setup);
                if (!File.Exists(setup) || new FileInfo(setup).Length < 1024 * 1024)
                {
                    Console.WriteLine("  Phoenix setup download was incomplete");
                    try { File.Delete(setup); } catch { }
                }
            }
            catch (Exception ex)
            {
                Console.WriteLine("  Phoenix is not installed and the setup could not be fetched: " + ex.Message);
            }
        }
        Thread.Sleep(600);

        Console.WriteLine("Checking If Phoenix Is Up To Date");
        Console.WriteLine("Updating Phoenix");
        RunStage(ps1, "update-phoenix");

        Console.WriteLine("Patching Phoenix");
        RunStage(ps1, "patch");

        Console.WriteLine("Adding InfiniteVoid");
        RunStage(ps1, "add");

        Console.WriteLine("Starting.");
        RunStage(ps1, "start");

        Thread.Sleep(1200);
        try { Directory.Delete(stage, true); } catch { }
        return 0;
    }

    private static bool PhoenixInstalled()
    {
        string app = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "DiscordPhoenix", "app");
        if (!Directory.Exists(app)) return false;
        return File.Exists(Path.Combine(app, "Discord.exe"))
            && File.Exists(Path.Combine(app, "Discord.real.exe"));
    }

    private static string Unpack(string stage)
    {
        Directory.CreateDirectory(stage);
        Assembly asm = Assembly.GetExecutingAssembly();
        string ps1 = Path.Combine(stage, "Install-InfCord.ps1");
        // Every embedded payload is "<file name>.gz"; the file name is the
        // resource name with the suffix removed. Whatever the build embedded --
        // the five required pieces, plus any extra files -- lands in the stage
        // folder, which is what $PSScriptRoot points at for the worker.
        foreach (string res in asm.GetManifestResourceNames())
        {
            if (!res.EndsWith(".gz", StringComparison.OrdinalIgnoreCase)) continue;
            string name = res.Substring(0, res.Length - 3);
            string dest = Path.Combine(stage, name);
            using (Stream raw = asm.GetManifestResourceStream(res))
            {
                if (raw == null) continue;
                using (GZipStream gz = new GZipStream(raw, CompressionMode.Decompress))
                using (FileStream dst = File.Create(dest))
                {
                    byte[] buffer = new byte[81920];
                    int read;
                    while ((read = gz.Read(buffer, 0, buffer.Length)) > 0)
                    {
                        dst.Write(buffer, 0, read);
                    }
                }
            }
        }
        if (!File.Exists(ps1)) throw new Exception("worker missing from the bundle");
        return ps1;
    }

    private static void Download(string url, string dest)
    {
        HttpWebRequest req = (HttpWebRequest)WebRequest.Create(url);
        req.UserAgent = "InfiniteCord";
        req.Timeout = 300000;
        req.ReadWriteTimeout = 300000;
        using (WebResponse resp = req.GetResponse())
        using (Stream src = resp.GetResponseStream())
        using (FileStream dst = File.Create(dest))
        {
            byte[] buffer = new byte[81920];
            int read;
            while ((read = src.Read(buffer, 0, buffer.Length)) > 0)
            {
                dst.Write(buffer, 0, read);
            }
        }
    }

    private static void RunStage(string ps1, string stage)
    {
        ProcessStartInfo psi = new ProcessStartInfo(
            "powershell.exe",
            "-NoProfile -ExecutionPolicy Bypass -File \"" + ps1 + "\" -Stage " + stage);
        psi.UseShellExecute = false;
        psi.CreateNoWindow = true;
        psi.WindowStyle = ProcessWindowStyle.Hidden;
        try
        {
            using (Process p = Process.Start(psi))
            {
                if (p != null) { p.WaitForExit(); }
            }
        }
        catch
        {
            // A failed stage still lets the next one run; the worker logs why.
        }
    }

    private static void Pause()
    {
        try { Console.WriteLine("Press Enter to close."); Console.ReadLine(); } catch { }
    }
}
