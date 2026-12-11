// language: C#, file: tools/AddSunbirdPlugin.cs, target: .NET Framework 4.x (csc), Windows
// Adds JS plugins to the installed Sunbird plugin folder and clears them from
// plugins.json's disabled list, so dropping a .js beside this exe and running it
// is all an install takes.
// *plugins.json is rewritten wholesale; JavaScriptSerializer keeps the other
//  fields (settings map, staff, remote_shell) intact, so Phoenix's own choices
//  survive the edit.*
using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Web.Script.Serialization;

internal static class AddSunbirdPlugin
{
    private const string Marker = "// @name";

    private static int Main(string[] args)
    {
        string pluginsDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            @"DiscordPhoenix\sunbird\plugins");
        bool enable = true;
        List<string> given = new List<string>();

        for (int i = 0; i < args.Length; i++)
        {
            string a = args[i];
            if (a == "--dir" && i + 1 < args.Length) { pluginsDir = args[++i]; continue; }
            if (a == "--no-enable") { enable = false; continue; }
            if (a == "--help" || a == "-h")
            {
                Console.WriteLine("AddSunbirdPlugin [plugin.js | folder ...] [--dir <plugins dir>] [--no-enable]");
                Console.WriteLine("With no paths, installs every .js beside this exe.");
                return 0;
            }
            given.Add(a);
        }

        if (given.Count == 0)
        {
            string here = Path.GetDirectoryName(System.Reflection.Assembly.GetExecutingAssembly().Location);
            given.AddRange(Directory.GetFiles(here, "*.js"));
        }

        List<string> files = new List<string>();
        foreach (string s in given)
        {
            if (Directory.Exists(s)) { files.AddRange(Directory.GetFiles(s, "*.js")); continue; }
            if (File.Exists(s)) { files.Add(s); continue; }
            Console.WriteLine("missing: " + s);
        }
        if (files.Count == 0)
        {
            Console.WriteLine("no plugin found; drop a .js beside this exe or pass its path");
            return 1;
        }

        Directory.CreateDirectory(pluginsDir);

        int added = 0;
        int unchanged = 0;
        int failed = 0;

        foreach (string file in files)
        {
            string text;
            try { text = File.ReadAllText(file, Encoding.UTF8); }
            catch (Exception err) { Console.WriteLine("unreadable: " + file + " (" + err.Message + ")"); failed++; continue; }

            string name = HeaderName(text);
            if (name == null) { Console.WriteLine("skip (no \"" + Marker + "\" header): " + Path.GetFileName(file)); failed++; continue; }
            if (text.IndexOf("phoenix.", StringComparison.Ordinal) < 0)
            {
                Console.WriteLine("skip (does not touch the phoenix api): " + Path.GetFileName(file));
                failed++;
                continue;
            }

            string dest = Path.Combine(pluginsDir, name + ".js");
            bool same = false;
            try
            {
                if (File.Exists(dest))
                    same = string.Equals(File.ReadAllText(dest, Encoding.UTF8), text, StringComparison.Ordinal);
            }
            catch { }

            if (same)
            {
                Console.WriteLine("current  " + name);
                unchanged++;
            }
            else
            {
                try
                {
                    File.WriteAllText(dest, text, new UTF8Encoding(false));
                    Console.WriteLine("added    " + name + " (" + Encoding.UTF8.GetByteCount(text) + " bytes)");
                    added++;
                }
                catch (Exception err)
                {
                    Console.WriteLine("failed   " + name + " (" + err.Message + ") - close Discord Phoenix and retry");
                    failed++;
                    continue;
                }
            }

            if (enable)
            {
                string note = Enable(pluginsDir, name);
                if (note != null) Console.WriteLine("         " + note);
            }
        }

        Console.WriteLine();
        Console.WriteLine("plugins: " + pluginsDir);
        if (added > 0 || unchanged > 0) Console.WriteLine("restart Discord Phoenix (or toggle it in Settings > Plugins) to load it");
        return failed == 0 ? 0 : 2;
    }

    private static string HeaderName(string text)
    {
        using (StringReader reader = new StringReader(text))
        {
            for (int i = 0; i < 40; i++)
            {
                string line = reader.ReadLine();
                if (line == null) break;
                string t = line.Trim();
                if (t.StartsWith("//", StringComparison.Ordinal))
                {
                    string body = t.Substring(2).Trim();
                    if (body.StartsWith("@name", StringComparison.Ordinal))
                        return body.Substring(5).Trim();
                    continue;
                }
                if (t.Length == 0) continue;
                break; // first non-comment line ends the header
            }
        }
        return null;
    }

    private static string Enable(string pluginsDir, string name)
    {
        string file = Path.Combine(Path.GetDirectoryName(pluginsDir), "plugins.json");
        if (!File.Exists(file)) return null;

        JavaScriptSerializer json = new JavaScriptSerializer();
        Dictionary<string, object> root;
        try { root = json.Deserialize<Dictionary<string, object>>(File.ReadAllText(file)); }
        catch (Exception err) { return "plugins.json unreadable, left as is (" + err.Message + ")"; }
        if (root == null) return null;

        object raw;
        if (!root.TryGetValue("disabled", out raw) || raw == null) return "already on";

        ArrayList list = raw as ArrayList;
        if (list == null) return null;

        bool removed = false;
        for (int i = list.Count - 1; i >= 0; i--)
        {
            if (string.Equals(Convert.ToString(list[i]), name, StringComparison.Ordinal))
            {
                list.RemoveAt(i);
                removed = true;
            }
        }
        if (!removed) return "already on";

        try
        {
            File.WriteAllText(file, json.Serialize(root), new UTF8Encoding(false));
            return "re-enabled in plugins.json";
        }
        catch (Exception err) { return "plugins.json write failed (" + err.Message + ")"; }
    }
}
