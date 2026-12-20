// Per-application CODEX_CLI_PATH entry point. Never change the user's global PATH.
using System;
using System.IO;
using System.Diagnostics;
using System.Text;
using System.Linq;

internal static class Cli {
    static string Quote(string s) {
        var result = new StringBuilder("\"");
        int slashes = 0;
        foreach (char c in s) {
            if (c == '\\') { slashes++; continue; }
            if (c == '"') result.Append('\\', slashes * 2 + 1);
            else result.Append('\\', slashes);
            result.Append(c);
            slashes = 0;
        }
        return result.Append('\\', slashes * 2).Append('"').ToString();
    }
    static bool IsStdio(string[] args) {
        int i = Array.IndexOf(args, "app-server");
        if (i < 0) return false;
        if (++i < args.Length && !args[i].StartsWith("-")) return false;
        return !args.Any(a => a.StartsWith("--listen") || a == "--print-startup-config" ||
            a == "--startup-oauth" || a == "--startup-sign-out" || a == "--help");
    }
    static int Main(string[] args) {
        var dir = AppDomain.CurrentDomain.BaseDirectory;
        var stock = Environment.GetEnvironmentVariable("ORCHESTER_CODEX_STOCK");
        if (String.IsNullOrEmpty(stock) || !Path.IsPathRooted(stock) ||
            !String.Equals(Path.GetFileName(stock), "codex.exe", StringComparison.OrdinalIgnoreCase) ||
            !File.Exists(stock)) return 2;
        var command = stock;
        if (IsStdio(args)) {
            command = File.ReadAllText(Path.Combine(dir, "node.path")).Trim();
            if (!Path.IsPathRooted(command) || !File.Exists(command)) return 3;
            args = new[] { Path.Combine(dir, "bridge.mjs"), stock }.Concat(args).ToArray();
        }
        var info = new ProcessStartInfo(command, String.Join(" ", args.Select(Quote))) {
            UseShellExecute = false
        };
        info.EnvironmentVariables.Remove("CODEX_CLI_PATH");
        info.EnvironmentVariables.Remove("ORCHESTER_CODEX_STOCK");
        info.EnvironmentVariables["CODEX_APP_RUNTIME_CLI_PATH"] = stock;
        using (var child = Process.Start(info)) {
            child.WaitForExit();
            return child.ExitCode;
        }
    }
}
