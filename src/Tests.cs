using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.IO;
using System.Text;
using System.Windows.Forms;

namespace MicRing
{
    // Self-checks that run without Discord credentials:
    //   --render-test <folder> [--avatar <png>]   every state as PNG, on dark and light taskbars, 100 % and 150 %
    //   --demo <state|cycle> [--monitor main|second] [--exit-after <s>] [--report <file>]   the real window with a fixed state
    //   --ipc-test <file>   opens Discord's pipe and sends a handshake with an invalid client id (expects close 4000)
    internal static class Tests
    {
        public static readonly string[] States = { "offline", "setup", "away", "away-muted", "idle", "speaking", "muted", "deafened" };

        public static RingLook Look(string name)
        {
            var look = new RingLook();
            switch (name)
            {
                case "offline":
                    look.Offline = true;
                    break;
                case "setup":
                    look.Offline = true;
                    look.Warning = true;
                    break;
                case "away":
                    break;
                case "away-muted":
                    look.Muted = true;
                    break;
                case "idle":
                    look.InVoice = true;
                    break;
                case "speaking":
                    look.InVoice = true;
                    look.Speaking = true;
                    break;
                case "muted":
                    look.InVoice = true;
                    look.Muted = true;
                    break;
                case "deafened":
                    look.InVoice = true;
                    look.Muted = true;
                    look.Deafened = true;
                    break;
                default:
                    throw new ArgumentException("Unknown state " + name);
            }
            return look;
        }

        private static string Caption(string name)
        {
            switch (name)
            {
                case "offline": return "Discord închis";
                case "setup": return "de configurat";
                case "away": return "nu e în voce";
                case "away-muted": return "nu e în voce+mute";
                case "idle": return "liniștit";
                case "speaking": return "vorbește";
                case "muted": return "mute";
                case "deafened": return "deafen";
            }
            return name;
        }

        private static Bitmap TestAvatar(string path)
        {
            if (path != null)
            {
                using (var image = Image.FromFile(path))
                {
                    return new Bitmap(image);
                }
            }
            // Discord's own default avatar, through the same CDN code the app uses.
            return AvatarStore.Get("0", "", "0");
        }

        public static int RenderSheet(string folder, string avatarPath)
        {
            Directory.CreateDirectory(folder);
            if (Settings.Folder.StartsWith(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), StringComparison.OrdinalIgnoreCase))
            {
                Settings.UseFolder(Path.Combine(folder, "data"));
            }
            Bitmap avatar = TestAvatar(avatarPath);
            var report = new StringBuilder();
            report.AppendLine("avatar: " + (avatar == null ? "none (placeholder)" : avatar.Width + "x" + avatar.Height));

            int[] bars = { 48, 72 };
            Color[] backgrounds = { Color.FromArgb(32, 32, 32), Color.FromArgb(243, 243, 243) };
            int cell = 128;
            int label = 20;
            int height = 0;
            foreach (int bar in bars)
            {
                height += (bar + label) * backgrounds.Length;
            }
            using (var sheet = new Bitmap(cell * States.Length, height, PixelFormat.Format32bppArgb))
            using (Graphics g = Graphics.FromImage(sheet))
            using (var font = new Font("Segoe UI", 8.5f))
            {
                g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
                int y = 0;
                foreach (int bar in bars)
                {
                    int d = (int)Math.Round(bar * 0.667);
                    foreach (Color bg in backgrounds)
                    {
                        using (var brush = new SolidBrush(bg))
                        {
                            g.FillRectangle(brush, 0, y, sheet.Width, bar + label);
                        }
                        Color ink = bg.GetBrightness() < 0.5f ? Color.FromArgb(220, 220, 220) : Color.FromArgb(40, 40, 40);
                        for (int i = 0; i < States.Length; i++)
                        {
                            using (Bitmap ring = RingArt.Render(Look(States[i]), d, avatar))
                            {
                                int x = i * cell + (cell - ring.Width) / 2;
                                g.DrawImage(ring, x, y + (bar - ring.Height) / 2, ring.Width, ring.Height);
                                if (bg.GetBrightness() < 0.5f)
                                {
                                    ring.Save(Path.Combine(folder, States[i] + "_" + bar + ".png"), ImageFormat.Png);
                                }
                            }
                            TextRenderer.DrawText(g, Caption(States[i]) + " " + (bar * 100 / 48) + "%", font,
                                new Rectangle(i * cell, y + bar, cell, label), ink, TextFormatFlags.HorizontalCenter | TextFormatFlags.Top);
                        }
                        y += bar + label;
                    }
                }
                sheet.Save(Path.Combine(folder, "states.png"), ImageFormat.Png);

                // The 100 % dark row, four times bigger, to look at the pixels.
                int rowHeight = bars[0] + label;
                using (var zoom = new Bitmap(sheet.Width * 4 / 2, rowHeight * 4, PixelFormat.Format32bppArgb))
                using (Graphics z = Graphics.FromImage(zoom))
                {
                    z.InterpolationMode = InterpolationMode.NearestNeighbor;
                    z.PixelOffsetMode = PixelOffsetMode.Half;
                    z.DrawImage(sheet, new Rectangle(0, 0, zoom.Width, zoom.Height), new Rectangle(0, 0, sheet.Width / 2, rowHeight), GraphicsUnit.Pixel);
                    zoom.Save(Path.Combine(folder, "zoom_100_dark_a.png"), ImageFormat.Png);
                    z.Clear(Color.Black);
                    z.DrawImage(sheet, new Rectangle(0, 0, zoom.Width, zoom.Height), new Rectangle(sheet.Width / 2, 0, sheet.Width / 2, rowHeight), GraphicsUnit.Pixel);
                    zoom.Save(Path.Combine(folder, "zoom_100_dark_b.png"), ImageFormat.Png);
                }
            }

            using (var icon = IconArt.Draw(64))
            {
                icon.Save(Path.Combine(folder, "icon_64.png"), ImageFormat.Png);
            }

            Lang.Romanian = true;
            using (var form = new SetupForm("", false))
            {
                // Shown fully transparent, so the controls exist and paint, without anything on screen.
                form.Opacity = 0;
                form.ShowInTaskbar = false;
                form.TopMost = false;
                form.Show();
                Application.DoEvents();
                using (var shot = new Bitmap(form.Width, form.Height))
                {
                    form.DrawToBitmap(shot, new Rectangle(0, 0, form.Width, form.Height));
                    shot.Save(Path.Combine(folder, "setup_form.png"), ImageFormat.Png);
                }
                form.Close();
            }

            if (avatar != null)
            {
                avatar.Dispose();
            }
            File.WriteAllText(Path.Combine(folder, "render-test.txt"), report.ToString(), Encoding.UTF8);
            return 0;
        }

        public static int RunDemo(Settings settings, string state, string monitor, string exitAfter, string reportPath, string avatarPath)
        {
            if (monitor != null)
            {
                bool wantMain = monitor == "main" || monitor == "primary";
                foreach (Screen s in Screen.AllScreens)
                {
                    if (s.Primary == wantMain)
                    {
                        settings.Monitor = s.DeviceName;
                        settings.CustomPosition = false;
                        break;
                    }
                }
            }
            Bitmap avatar = TestAvatar(avatarPath);
            var lines = new List<string>();
            using (var overlay = new Overlay(settings, null))
            {
                if (avatar != null)
                {
                    overlay.SetAvatar(avatar);
                }
                int index = 0;
                overlay.ForcedLook = Look(state == "cycle" ? States[0] : state);
                overlay.LayoutReport = text => lines.Add(text);

                var cycle = new System.Windows.Forms.Timer();
                cycle.Interval = 1500;
                cycle.Tick += delegate
                {
                    index = (index + 1) % States.Length;
                    overlay.ForcedLook = Look(States[index]);
                    lines.Add(DateTime.Now.ToString("HH:mm:ss.fff") + " state " + States[index]);
                };
                if (state == "cycle")
                {
                    cycle.Start();
                }

                var watch = new System.Windows.Forms.Timer();
                watch.Interval = 1000;
                bool lastHidden = false;
                watch.Tick += delegate
                {
                    if (overlay.HiddenForFullscreen != lastHidden)
                    {
                        lastHidden = overlay.HiddenForFullscreen;
                        lines.Add(DateTime.Now.ToString("HH:mm:ss.fff") + (lastHidden ? " hidden: full screen on this monitor" : " shown again"));
                    }
                };
                watch.Start();

                double seconds;
                if (exitAfter != null && double.TryParse(exitAfter, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out seconds))
                {
                    var stop = new System.Windows.Forms.Timer();
                    stop.Interval = Math.Max(500, (int)(seconds * 1000));
                    stop.Tick += delegate
                    {
                        stop.Stop();
                        lines.Add("final: " + overlay.Describe() + " hidden=" + overlay.HiddenForFullscreen);
                        overlay.Close();
                    };
                    stop.Start();
                }
                Application.Run(overlay);
                cycle.Dispose();
                watch.Dispose();
            }
            if (reportPath != null)
            {
                File.WriteAllLines(reportPath, lines.ToArray(), Encoding.UTF8);
            }
            return 0;
        }

        // Runs the real DiscordSession against tools\FakeDiscord (never against Discord itself) and writes every state change.
        public static int SessionTest(string reportPath, string seconds, string pipePrefix, string tokenUrl, bool wrongSecret)
        {
            if (pipePrefix == null || tokenUrl == null || pipePrefix.StartsWith("discord", StringComparison.OrdinalIgnoreCase))
            {
                File.WriteAllText(reportPath, "--session-test needs --pipe-prefix and --token-url of tools\\FakeDiscord", Encoding.UTF8);
                return 2;
            }
            IpcConnection.PipePrefix = pipePrefix;
            OAuth.TokenUrl = tokenUrl;
            Settings settings = Settings.Load();
            Lang.Init(settings);
            settings.ClientId = "111111111111111111";
            SecretStore secrets = SecretStore.Load();
            if (wrongSecret)
            {
                // FakeDiscord answers the token exchange with invalid_client, as Discord does for a wrong secret.
                secrets.ClientSecret = new string('X', 32);
                secrets.Save();
            }
            else if (secrets.ClientSecret.Length == 0)
            {
                secrets.ClientSecret = new string('S', 32);
                secrets.Save();
            }
            var lines = new List<string>();
            var gate = new object();
            DateTime start = DateTime.Now;
            using (var session = new DiscordSession(settings))
            {
                session.Changed += s =>
                {
                    string line = string.Format("{0,6} ms  {1,-19} voice={2} selfMute={3} selfDeaf={4} srvMute={5} speak={6}  ring: {7}  {8}",
                        (int)(DateTime.Now - start).TotalMilliseconds, s.Link, B(s.InVoice), B(s.SelfMute), B(s.SelfDeaf), B(s.ServerMute), B(s.Speaking),
                        Overlay.LookFor(s), s.Message);
                    lock (gate)
                    {
                        if (lines.Count == 0 || lines[lines.Count - 1].Substring(10) != line.Substring(10))
                        {
                            lines.Add(line);
                        }
                    }
                };
                session.UserSeen += (id, hash, disc) =>
                {
                    lock (gate)
                    {
                        lines.Add("user " + id + ", avatar " + AvatarStore.Url(id, hash, disc));
                    }
                };
                session.Start();
                double wait;
                System.Threading.Thread.Sleep(double.TryParse(seconds, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out wait)
                    ? (int)(wait * 1000) : 20000);
            }
            SecretStore after = SecretStore.Load();
            lock (gate)
            {
                lines.Add("secrets.dat after: access=" + after.AccessToken + " refresh=" + after.RefreshToken + " expires=" + after.ExpiresUtc.ToString("u"));
                File.WriteAllLines(reportPath, lines.ToArray(), Encoding.UTF8);
            }
            return 0;
        }

        private static string B(bool value)
        {
            return value ? "1" : "0";
        }

        public static int IpcProbe(string outFile)
        {
            var sb = new StringBuilder();
            try
            {
                using (IpcConnection c = IpcConnection.Open())
                {
                    if (c == null)
                    {
                        sb.AppendLine("No discord-ipc pipe (Discord closed?)");
                    }
                    else
                    {
                        sb.AppendLine("Connected to " + c.PipeName);
                        c.Send(IpcFrame.OpHandshake, Json.Map("v", 1, "client_id", "0"));
                        IpcFrame f = c.Take(5000);
                        if (f == null)
                        {
                            sb.AppendLine("No answer in 5 s");
                        }
                        else
                        {
                            sb.AppendLine("op=" + f.Op + " data=" + (f.Data == null ? "null" : Json.Write(f.Data)));
                            IpcFrame g = c.Take(2000);
                            sb.AppendLine("then: " + (g == null ? "nothing" : "op=" + g.Op));
                        }
                    }
                }
            }
            catch (Exception ex)
            {
                sb.AppendLine("Error: " + ex);
            }
            File.WriteAllText(outFile, sb.ToString(), Encoding.UTF8);
            return 0;
        }
    }
}
