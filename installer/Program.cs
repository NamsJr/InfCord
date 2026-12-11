// language: C#, file: installer/Program.cs, target: .NET Framework 4.x (csc, C# 5)
// InfiniteCord installer: the .cmd bootstrap compiled into a single exe.
// It shows the same six status lines, fetches the staged PowerShell worker from
// raw main, and runs the same stages in order. No admin, no bundled payloads.
using System;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Threading;

internal static class Program
{
    private const string Repo = "NamsJr/InfCord";
    private const string PsUrl = "https://raw.githubusercontent.com/" + Repo + "/main/dist/Install-InfCord.ps1";

    private static int Main()
    {
        try { Console.Title = "InfiniteCord"; } catch { }
        // TLS 1.2 without naming the enum member (keeps this compiling on old csc).
        try { ServicePointManager.SecurityProtocol = (SecurityProtocolType)3072; } catch { }

        string ps1 = Path.Combine(Path.GetTempPath(), "InfiniteCord-install.ps1");
        string beside = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "Install-InfCord.ps1");
        bool bundled = File.Exists(beside);
        if (bundled) { ps1 = beside; }

        Console.WriteLine("Checking If Phoenix Is Installed");
        if (!bundled) { try { Download(PsUrl, ps1); } catch { } }
        Thread.Sleep(800);

        Console.WriteLine("Checking If Phoenix Is Up To Date");

        Console.WriteLine("Updating Phoenix");
        RunStage(ps1, "update-phoenix");

        Console.WriteLine("Patching Phoenix");
        RunStage(ps1, "patch");

        Console.WriteLine("Adding InfiniteVoid");
        RunStage(ps1, "add");

        Console.WriteLine("Starting.");
        RunStage(ps1, "start");

        Thread.Sleep(1500);
        return 0;
    }

    private static void Download(string url, string dest)
    {
        HttpWebRequest req = (HttpWebRequest)WebRequest.Create(url);
        req.UserAgent = "InfiniteCord";
        req.Timeout = 60000;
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
}
