// Only this launch of the installed ChatGPT app opts into Orchester.
using System;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Windows.Forms;

internal static class StartChatGPT {
    static string ApplicationDirectory() {
        var ps = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
        var command = "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; " +
            "(Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1).InstallLocation";
        var info = new ProcessStartInfo(ps, "-NoProfile -NonInteractive -Command \"" + command + "\"") {
            UseShellExecute = false, RedirectStandardOutput = true, StandardOutputEncoding = Encoding.UTF8, CreateNoWindow = true
        };
        using (var proc = Process.Start(info)) {
            string path = proc.StandardOutput.ReadToEnd().Trim();
            proc.WaitForExit();
            if (proc.ExitCode != 0 || !Path.IsPathRooted(path)) throw new FileNotFoundException();
            return Path.Combine(path, "app");
        }
    }
    [STAThread]
    static int Main(string[] args) {
        bool check = args.Length == 1 && args[0] == "--check";
        try {
            var app = ApplicationDirectory();
            var dir = AppDomain.CurrentDomain.BaseDirectory;
            var exe = Path.Combine(app, "ChatGPT.exe");
            var stock = Path.Combine(app, "resources", "codex.exe");
            var cli = Path.Combine(dir, "Orchester.Cli.exe");
            foreach (var file in new [] {exe, stock, cli, Path.Combine(dir, "bridge.mjs"),
                File.ReadAllText(Path.Combine(dir, "node.path")).Trim()})
                if (!File.Exists(file)) throw new FileNotFoundException();
            if (check) return 0;
            var info = new ProcessStartInfo(exe) { UseShellExecute = false, WorkingDirectory = app };
            info.EnvironmentVariables["ORCHESTER_CODEX_STOCK"] = stock;
            info.EnvironmentVariables["CODEX_CLI_PATH"] = cli;
            info.EnvironmentVariables.Remove("CODEX_APP_SERVER_WS_URL");
            Process.Start(info);
            return 0;
        } catch {
            if (!check) MessageBox.Show("无法定位 ChatGPT、Node.js 或 Orchester 组件，请检查本机安装。", "Orchester");
            return 1;
        }
    }
}
