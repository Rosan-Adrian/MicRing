using System;
using System.IO;
using System.Net;
using System.Threading;
using System.Windows.Forms;

namespace MicRing
{
    internal static class Program
    {
        [STAThread]
        private static int Main(string[] args)
        {
            ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;

            string data = Arg(args, "--data");
            if (data != null)
            {
                Settings.UseFolder(data);
            }

            if (Has(args, "--render-test"))
            {
                return Tests.RenderSheet(Arg(args, "--render-test") ?? "render-test", Arg(args, "--avatar"));
            }
            if (Has(args, "--ipc-test"))
            {
                return Tests.IpcProbe(Arg(args, "--ipc-test") ?? "ipc-test.txt");
            }
            if (Has(args, "--session-test"))
            {
                return Tests.SessionTest(Arg(args, "--session-test") ?? "session-test.txt", Arg(args, "--seconds"),
                    Arg(args, "--pipe-prefix"), Arg(args, "--token-url"), Has(args, "--wrong-secret"));
            }

            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Application.SetUnhandledExceptionMode(UnhandledExceptionMode.CatchException);
            Application.ThreadException += (sender, e) => Log.Write("UI error: " + e.Exception);
            AppDomain.CurrentDomain.UnhandledException += (sender, e) => Log.Write("Fatal: " + e.ExceptionObject);

            Settings settings = Settings.Load();
            Lang.Init(settings);

            string demo = Arg(args, "--demo");
            if (demo != null)
            {
                return Tests.RunDemo(settings, demo, Arg(args, "--monitor"), Arg(args, "--exit-after"), Arg(args, "--report"), Arg(args, "--avatar"));
            }

            bool created;
            using (var mutex = new Mutex(true, @"Local\MicRing.SingleInstance", out created))
            {
                if (!created)
                {
                    MessageBox.Show(Lang.T("MicRing is already running: look for the circle next to the clock.",
                        "MicRing rulează deja: caută cercul de lângă ceas."), "MicRing");
                    return 1;
                }
                Log.Write("MicRing started from " + Application.ExecutablePath);
                bool needsSetup = settings.ClientId.Length == 0 || SecretStore.Load().ClientSecret.Length == 0;
                using (var session = new DiscordSession(settings))
                using (var overlay = new Overlay(settings, session))
                {
                    if (needsSetup)
                    {
                        overlay.Shown += delegate { overlay.BeginInvoke((Action)overlay.OpenSetup); };
                    }
                    Application.Run(overlay);
                }
                Log.Write("MicRing closed");
            }
            return 0;
        }

        private static bool Has(string[] args, string name)
        {
            return Array.IndexOf(args, name) >= 0;
        }

        private static string Arg(string[] args, string name)
        {
            int i = Array.IndexOf(args, name);
            if (i >= 0 && i + 1 < args.Length && !args[i + 1].StartsWith("--", StringComparison.Ordinal))
            {
                return args[i + 1];
            }
            return null;
        }
    }
}
