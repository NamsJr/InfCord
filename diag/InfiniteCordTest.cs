// InfiniteCordTest.cs - compiled diagnostic installer with version check.
// Runs the real install flow, writes a full log to
// Desktop\InfiniteCord-Debug-<timestamp>.txt (also opens it), and verifies the
// Phoenix build matches the one the runtime (phoenix.dll) was compiled for.
using System;
using System.IO;
using System.Text;
using System.Net;
using System.Diagnostics;
using System.Threading;

class InfiniteCordTest
{
    // The Phoenix build our phoenix.dll was compiled against.
    const string EXPECT_FILEVER = "0.1.0.2383";
    const string EXPECT_NATIVE  = "2383";
    const string EXPECT_CLIENT  = "678271";
    const string EXPECT_RELEASE = "0.1.0-dev.20261129150504.gef01fa9";

    static StringBuilder log = new StringBuilder();
    static string logPath;

    static void W(string s)
    {
        try { log.AppendLine(s); File.WriteAllText(logPath, log.ToString()); } catch { }
        try { Console.WriteLine(s); } catch { }
    }

    static string RunPS(string args)
    {
        try
        {
            ProcessStartInfo psi = new ProcessStartInfo("powershell.exe", args);
            psi.UseShellExecute = false;
            psi.RedirectStandardOutput = true;
            psi.RedirectStandardError = true;
            psi.CreateNoWindow = true;
            Process p = Process.Start(psi);
            string o = p.StandardOutput.ReadToEnd();
            string e = p.StandardError.ReadToEnd();
            p.WaitForExit();
            return string.Format("exit={0}\r\n[stdout]\r\n{1}\r\n[stderr]\r\n{2}", p.ExitCode, o, e);
        }
        catch (Exception ex) { return "EXC: " + ex.Message; }
    }

    static string LocalAppData { get { return Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData); } }
    static string PhoenixApp { get { return Path.Combine(LocalAppData, @"DiscordPhoenix\app"); } }
    static string PhoenixExe { get { return Path.Combine(PhoenixApp, "Discord.exe"); } }
    static string LogsDir { get { return Path.Combine(LocalAppData, @"DiscordPhoenix\logs"); } }
    static string LocatorsPath { get { return Path.Combine(LocalAppData, @"DiscordPhoenix\sunbird\locators.json"); } }

    static string Between(string s, string a, string b)
    {
        if (s == null) return "";
        int i = s.IndexOf(a);
        if (i < 0) return "";
        i += a.Length;
        int j = s.IndexOf(b, i);
        if (j < 0) return "";
        return s.Substring(i, j - i);
    }

    static string ExtractNum(string s, string marker)
    {
        int i = s.IndexOf(marker);
        if (i < 0) return "";
        i += marker.Length;
        int j = i;
        while (j < s.Length && (char.IsDigit(s[j]) || s[j] == '.')) j++;
        return s.Substring(i, j - i);
    }

    static string LastLineContaining(string[] lines, string needle)
    {
        for (int i = lines.Length - 1; i >= 0; i--)
            if (lines[i].IndexOf(needle, StringComparison.Ordinal) >= 0) return lines[i];
        return "";
    }

    static string[] ReadAllLinesShared(string path)
    {
        using (FileStream fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        using (StreamReader sr = new StreamReader(fs))
        {
            System.Collections.Generic.List<string> list = new System.Collections.Generic.List<string>();
            string l;
            while ((l = sr.ReadLine()) != null) list.Add(l);
            return list.ToArray();
        }
    }

    static void DumpDiscord()
    {
        try
        {
            Process[] ps = Process.GetProcessesByName("Discord");
            bool any = false;
            foreach (Process p in ps)
            {
                string path = "";
                try { path = p.MainModule.FileName; } catch { }
                if (path != "" && path.IndexOf("DiscordPhoenix", StringComparison.OrdinalIgnoreCase) < 0) continue;
                any = true;
                bool loaded = false;
                string modErr = "";
                try { foreach (ProcessModule m in p.Modules) { if (string.Equals(m.ModuleName, "phoenix.dll", StringComparison.OrdinalIgnoreCase)) { loaded = true; break; } } }
                catch (Exception ex) { modErr = " (modules err: " + ex.Message + ")"; }
                W("  pid " + p.Id + "  phoenix.dll=" + loaded + "  path=" + path + modErr);
            }
            if (!any) W("  (no Phoenix processes)");
        }
        catch (Exception ex) { W("  enum err: " + ex.Message); }
    }

    static void VersionCheck()
    {
        W("== Phoenix version check (expected " + EXPECT_FILEVER + ") ==");
        bool fileOk = false;
        try
        {
            FileVersionInfo fv = FileVersionInfo.GetVersionInfo(PhoenixExe);
            W("  exe FileVersion    : " + fv.FileVersion);
            W("  exe ProductVersion : " + fv.ProductVersion);
            W("  exe ProductName    : " + fv.ProductName);
            fileOk = (fv.FileVersion == EXPECT_FILEVER || fv.ProductVersion == EXPECT_FILEVER);
            W("  FileVersion match  : " + fileOk);
        }
        catch (Exception ex) { W("  version read ERROR: " + ex.Message); }

        // build line from Discord's own log (most precise)
        string rel = "", nat = "", cli = "";
        try
        {
            string[] candidates = new string[] { "discord-desktop.log", "discord-desktop.log.1", "discord-desktop.log.2" };
            for (int c = 0; c < candidates.Length && rel == ""; c++)
            {
                string dl = Path.Combine(LogsDir, candidates[c]);
                if (!File.Exists(dl)) continue;
                string[] lines = ReadAllLinesShared(dl);
                string bl = LastLineContaining(lines, "\"message\":\"build\"");
                if (bl != "")
                {
                    rel = Between(bl, "\"release_version\":\"", "\"");
                    nat = ExtractNum(bl, "\"native_build_number\":");
                    cli = ExtractNum(bl, "\"client_build_number\":");
                }
            }
        }
        catch (Exception ex) { W("  build-line read ERROR: " + ex.Message); }
        string miss = "  [build line not found (rotated)]";
        W("  log release_version: " + (rel == "" ? miss.Trim() : rel + (rel == EXPECT_RELEASE ? "  [MATCH]" : "  [DIFF expected " + EXPECT_RELEASE + "]")));
        W("  log native_build   : " + nat + (nat == EXPECT_NATIVE ? "  [MATCH]" : "  [DIFF expected " + EXPECT_NATIVE + "]"));
        W("  log client_build   : " + cli + (cli == EXPECT_CLIENT ? "  [MATCH]" : "  [DIFF expected " + EXPECT_CLIENT + "]"));

        // FileVersion is the executable identity the runtime was built against.
        // native_build from the log confirms it; client_build is server-side and
        // matches across builds, so it is never used to decide a match.
        bool ok = fileOk && (nat == "" || nat == EXPECT_NATIVE);
        W("  >>> VERSION RESULT : " + (ok ? "MATCH - runtime should work" : "MISMATCH - runtime hooks will NOT install on this build; installer must align Phoenix to " + EXPECT_FILEVER));
        W("");
    }

    static void LocatorsCheck()
    {
        W("== runtime hooks (sunbird\\locators.json) ==");
        try
        {
            if (!File.Exists(LocatorsPath)) { W("  locators.json MISSING - runtime did not resolve any hooks (did not run?)"); W(""); return; }
            string j = File.ReadAllText(LocatorsPath);
            int ok = 0, err = 0, idx = 0;
            while (true)
            {
                int a = j.IndexOf("\"Ok\"", idx, StringComparison.Ordinal); if (a < 0) break; ok++; idx = a + 4;
            }
            idx = 0;
            while (true)
            {
                int a = j.IndexOf("\"Err\"", idx, StringComparison.Ordinal); if (a < 0) break; err++; idx = a + 5;
            }
            W("  size: " + new FileInfo(LocatorsPath).Length + " bytes   Ok=" + ok + "   Err=" + err);
            W("  " + (err == 0 && ok > 0 ? "all hooks resolved OK" : "some hooks FAILED to resolve (Err>0) - runtime will be partially/fully dead"));
            // copy it next to the log for inspection
            try { File.Copy(LocatorsPath, Path.Combine(Path.GetDirectoryName(logPath), "InfiniteCord-locators-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") + ".json"), true); W("  (copied locators.json next to this log)"); } catch { }
        }
        catch (Exception ex) { W("  locators read ERROR: " + ex.Message); }
        W("");
    }

    static void DiscordLogDigest()
    {
        W("== recent Discord log lines (phoenix/sunbird/hook/locator/panic) ==");
        try
        {
            string dl = Path.Combine(LogsDir, "discord-desktop.log");
            if (!File.Exists(dl)) { W("  (no discord-desktop.log)"); return; }
            string[] lines = ReadAllLinesShared(dl);
            int shown = 0;
            for (int i = lines.Length - 1; i >= 0 && shown < 25; i--)
            {
                string L = lines[i];
                if (L.IndexOf("phoenix", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    L.IndexOf("sunbird", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    L.IndexOf("locator", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    L.IndexOf("hook", StringComparison.OrdinalIgnoreCase) >= 0 ||
                    L.IndexOf("panic", StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    W("  " + (L.Length > 400 ? L.Substring(0, 400) + "..." : L));
                    shown++;
                }
            }
            if (shown == 0) W("  (no matching lines)");
        }
        catch (Exception ex) { W("  digest err: " + ex.Message); }
        W("");
    }

    static void CrashCheck()
    {
        W("== crash evidence ==");
        try
        {
            string crashDir = Path.Combine(LocalAppData, @"DiscordPhoenix\crashes");
            if (Directory.Exists(crashDir))
            {
                FileInfo newest = null;
                foreach (FileInfo f in new DirectoryInfo(crashDir).GetFiles("*", SearchOption.AllDirectories))
                    if (newest == null || f.LastWriteTime > newest.LastWriteTime) newest = f;
                if (newest != null)
                {
                    W("  newest crash file: " + newest.FullName);
                    W("  modified: " + newest.LastWriteTime.ToString("o") + "  size: " + newest.Length);
                }
                else W("  (crashes dir empty)");
            }
            else W("  (no crashes dir)");
        }
        catch (Exception ex) { W("  crash dir err: " + ex.Message); }

        try
        {
            string dl = Path.Combine(LogsDir, "discord-desktop.log");
            if (File.Exists(dl))
            {
                string[] lines = ReadAllLinesShared(dl);
                int shown = 0;
                for (int i = lines.Length - 1; i >= 0 && shown < 15; i--)
                {
                    string L = lines[i];
                    if (L.IndexOf("panic", StringComparison.OrdinalIgnoreCase) >= 0 ||
                        L.IndexOf("access violation", StringComparison.OrdinalIgnoreCase) >= 0 ||
                        L.IndexOf("0xc0000005", StringComparison.OrdinalIgnoreCase) >= 0 ||
                        L.IndexOf("exception", StringComparison.OrdinalIgnoreCase) >= 0 ||
                        L.IndexOf("segfault", StringComparison.OrdinalIgnoreCase) >= 0 ||
                        L.IndexOf("fatal", StringComparison.OrdinalIgnoreCase) >= 0)
                    {
                        W("  " + (L.Length > 400 ? L.Substring(0, 400) + "..." : L));
                        shown++;
                    }
                }
                if (shown == 0) W("  (no panic/exception lines in discord-desktop.log)");
            }
        }
        catch (Exception ex) { W("  crash log scan err: " + ex.Message); }
        W("");
    }

    static void Main()
    {
        string desktop = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
        logPath = Path.Combine(desktop, "InfiniteCord-Debug-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") + ".txt");

        W("InfiniteCord installer debug log");
        W("time    : " + DateTime.Now.ToString("o"));
        W("user    : " + Environment.UserName + "   64bitOS=" + Environment.Is64BitOperatingSystem + "   64bitProc=" + Environment.Is64BitProcess);
        W("os      : " + Environment.OSVersion.VersionString);
        W("logfile : " + logPath);
        W("");
        W("== paths ==");
        W("Phoenix exe   : " + PhoenixExe + "   exists=" + File.Exists(PhoenixExe));
        string setup = Path.Combine(PhoenixApp, "DiscordPhoenixSetup.exe");
        W("Phoenix setup : " + setup + "   exists=" + File.Exists(setup));
        string infcordDir = Path.Combine(LocalAppData, "InfCord");
        W("InfCord dir   : " + infcordDir + "   exists=" + Directory.Exists(infcordDir));
        string[] need = new string[] { "InfCord.exe", "phoenix.dll" };
        for (int i = 0; i < need.Length; i++)
        {
            string fp = Path.Combine(infcordDir, need[i]);
            if (File.Exists(fp)) { FileInfo fi = new FileInfo(fp); W("   " + need[i] + "  " + fi.Length + " bytes  " + fi.LastWriteTime.ToString("o")); }
            else W("   " + need[i] + "  MISSING");
        }
        W("");
        VersionCheck();
        W("== running Phoenix processes (before) ==");
        DumpDiscord();
        W("");

        try { ServicePointManager.SecurityProtocol = (SecurityProtocolType)3072; } catch { }

        W("== release check (NamsJr/InfCord releases/latest) ==");
        try
        {
            WebClient wc = new WebClient();
            wc.Headers["User-Agent"] = "InfiniteCord-Debug";
            wc.Headers["Accept"] = "application/vnd.github+json";
            string json = wc.DownloadString("https://api.github.com/repos/NamsJr/InfCord/releases/latest");
            W(json.Length > 1200 ? json.Substring(0, 1200) + " ...(truncated)" : json);
        }
        catch (Exception ex) { W("  release fetch ERROR: " + ex.Message); }
        W("");

        string ps1 = Path.Combine(Path.GetTempPath(), "InfiniteCord-install.ps1");
        W("== download installer script from raw main ==");
        try
        {
            WebClient wc = new WebClient();
            wc.Headers["User-Agent"] = "InfiniteCord-Debug";
            wc.DownloadFile("https://raw.githubusercontent.com/NamsJr/InfCord/main/dist/Install-InfCord.ps1", ps1);
            W("  saved " + ps1 + "  " + new FileInfo(ps1).Length + " bytes");
        }
        catch (Exception ex) { W("  ps1 download ERROR: " + ex.Message); }
        W("");

        bool phoenix = File.Exists(PhoenixExe);
        string[] stages = phoenix
            ? new string[] { "patch", "add", "start" }
            : new string[] { "install-phoenix", "patch", "add", "start" };

        for (int i = 0; i < stages.Length; i++)
        {
            W("== stage: " + stages[i] + " ==");
            if (File.Exists(ps1))
                W(RunPS("-NoProfile -ExecutionPolicy Bypass -File \"" + ps1 + "\" -Stage " + stages[i]));
            else
                W("  installer script missing; skipped");
            W("");
        }

        W("== waiting 14s for Phoenix + injection ==");
        Thread.Sleep(14000);

        W("== running Phoenix processes (after) ==");
        DumpDiscord();
        W("");
        VersionCheck();
        LocatorsCheck();
        DiscordLogDigest();
        CrashCheck();

        W("== tmp install log (%TEMP%\\InfiniteCord-install.log) ==");
        try
        {
            string tlog = Path.Combine(Path.GetTempPath(), "InfiniteCord-install.log");
            if (File.Exists(tlog)) W(File.ReadAllText(tlog));
            else W("  (none)");
        }
        catch (Exception ex) { W("  read err: " + ex.Message); }
        W("");
        W("DONE. Full log at: " + logPath);

        try { Process.Start("notepad.exe", "\"" + logPath + "\""); } catch { }
    }
}
