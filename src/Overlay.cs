using System;
using System.Drawing;
using System.Globalization;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

namespace MicRing
{
    // The small round window on the taskbar. Layered with per-pixel alpha, topmost, never activated,
    // no taskbar button. Hides while something runs full screen on its monitor.
    internal sealed class Overlay : Form
    {
        private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
        private const string RunValue = "MicRing";

        private readonly Settings settings;
        private readonly DiscordSession session;
        private readonly ToolTip tip = new ToolTip();
        private readonly ContextMenuStrip menu = new ContextMenuStrip();
        private readonly System.Windows.Forms.Timer zTimer = new System.Windows.Forms.Timer();
        private readonly System.Windows.Forms.Timer anchorTimer = new System.Windows.Forms.Timer();
        private readonly System.Windows.Forms.Timer relayoutTimer = new System.Windows.Forms.Timer();
        private readonly int taskbarCreated = Native.RegisterWindowMessage("TaskbarCreated");
        private readonly Native.WinEventProc foregroundProc;
        private IntPtr foregroundHook;

        private VoiceSnapshot voice = new VoiceSnapshot();
        private Bitmap avatar;
        private int avatarVersion;
        private RingLook forcedLook;

        private Screen screen;
        private IntPtr taskbar;
        private Rectangle taskbarRect;
        private TrayAnchor anchor;
        private bool anchorBusy;
        private int diameter;
        private Rectangle placed;
        private string drawnKey;
        private string tipText = "";
        private bool hiddenForFullscreen = true; // nothing is drawn until the first z-order check says the taskbar is visible
        private bool menuOpen;

        private bool mouseDown;
        private bool dragging;
        private Point downCursor;
        private Point downPos;

        // Test hooks: a fixed look instead of Discord, and a callback once the position is known.
        public Action<string> LayoutReport;
        private bool reported;

        public Overlay(Settings settings, DiscordSession session)
        {
            this.settings = settings;
            this.session = session;
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false;
            StartPosition = FormStartPosition.Manual;
            AutoScaleMode = AutoScaleMode.None;
            Text = "MicRing";
            Location = new Point(-32000, -32000);
            Size = new Size(1, 1);
            tip.ShowAlways = true;
            tip.InitialDelay = 300;

            zTimer.Interval = 250;
            zTimer.Tick += delegate { KeepOnTop(); };
            anchorTimer.Interval = 10000;
            anchorTimer.Tick += delegate { RefreshAnchor(); };
            relayoutTimer.Interval = 1200;
            relayoutTimer.Tick += delegate
            {
                relayoutTimer.Stop();
                LayoutRing();
                RefreshAnchor();
            };
            foregroundProc = OnForeground;
            menu.Closed += delegate { menuOpen = false; };

            avatar = AvatarStore.LoadCached(settings.LastUserId, settings.LastAvatarHash, settings.LastDiscriminator);
        }

        public RingLook ForcedLook
        {
            get { return forcedLook; }
            set
            {
                forcedLook = value;
                Redraw();
                UpdateTip();
            }
        }

        public void SetAvatar(Bitmap picture)
        {
            if (avatar != null)
            {
                avatar.Dispose();
            }
            avatar = picture;
            avatarVersion++;
            Redraw();
        }

        protected override CreateParams CreateParams
        {
            get
            {
                CreateParams cp = base.CreateParams;
                cp.Style = Native.WS_POPUP;
                cp.ExStyle |= Native.WS_EX_LAYERED | Native.WS_EX_TOOLWINDOW | Native.WS_EX_NOACTIVATE | Native.WS_EX_TOPMOST;
                return cp;
            }
        }

        protected override bool ShowWithoutActivation
        {
            get { return true; }
        }

        protected override void OnLoad(EventArgs e)
        {
            base.OnLoad(e);
            LayoutRing();
            KeepOnTop();
            RefreshAnchor();
            zTimer.Start();
            anchorTimer.Start();
            SystemEvents.DisplaySettingsChanged += OnDisplayChanged;
            foregroundHook = Native.SetWinEventHook(Native.EVENT_SYSTEM_FOREGROUND, Native.EVENT_SYSTEM_FOREGROUND, IntPtr.Zero,
                foregroundProc, 0, 0, Native.WINEVENT_OUTOFCONTEXT);
            if (session != null)
            {
                session.Changed += OnVoiceChanged;
                session.UserSeen += OnUserSeen;
                voice = session.Snapshot;
                session.Start();
            }
            UpdateTip();
        }

        protected override void OnFormClosed(FormClosedEventArgs e)
        {
            zTimer.Stop();
            anchorTimer.Stop();
            relayoutTimer.Stop();
            SystemEvents.DisplaySettingsChanged -= OnDisplayChanged;
            if (foregroundHook != IntPtr.Zero)
            {
                Native.UnhookWinEvent(foregroundHook);
                foregroundHook = IntPtr.Zero;
            }
            if (session != null)
            {
                session.Changed -= OnVoiceChanged;
                session.UserSeen -= OnUserSeen;
            }
            base.OnFormClosed(e);
        }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == Native.WM_MOUSEACTIVATE)
            {
                m.Result = new IntPtr(Native.MA_NOACTIVATE);
                return;
            }
            if (m.Msg == Native.WM_DPICHANGED)
            {
                // We size ourselves from the taskbar; skip WinForms' own scaling.
                relayoutTimer.Stop();
                relayoutTimer.Start();
                m.Result = IntPtr.Zero;
                return;
            }
            if (m.Msg == Native.WM_DISPLAYCHANGE || m.Msg == Native.WM_SETTINGCHANGE || (taskbarCreated != 0 && m.Msg == taskbarCreated))
            {
                relayoutTimer.Stop();
                relayoutTimer.Start();
            }
            base.WndProc(ref m);
        }

        private void OnDisplayChanged(object sender, EventArgs e)
        {
            if (IsHandleCreated)
            {
                BeginInvoke((Action)delegate
                {
                    relayoutTimer.Stop();
                    relayoutTimer.Start();
                });
            }
        }

        private void OnForeground(IntPtr hook, uint eventType, IntPtr hwnd, int idObject, int idChild, uint thread, uint time)
        {
            KeepOnTop();
        }

        private void OnVoiceChanged(VoiceSnapshot snapshot)
        {
            try
            {
                BeginInvoke((Action)delegate
                {
                    voice = snapshot;
                    Redraw();
                    UpdateTip();
                });
            }
            catch (InvalidOperationException)
            {
                // Closing.
            }
        }

        private void OnUserSeen(string id, string hash, string discriminator)
        {
            ThreadPool.QueueUserWorkItem(delegate
            {
                Bitmap picture = AvatarStore.Get(id, hash, discriminator);
                if (picture == null)
                {
                    return;
                }
                try
                {
                    BeginInvoke((Action)delegate
                    {
                        settings.LastUserId = id;
                        settings.LastAvatarHash = hash;
                        settings.LastDiscriminator = discriminator;
                        settings.Save();
                        SetAvatar(picture);
                    });
                }
                catch (InvalidOperationException)
                {
                    picture.Dispose();
                }
            });
        }

        // ---- Look ----

        public static RingLook LookFor(VoiceSnapshot v)
        {
            var look = new RingLook();
            look.Offline = v.Link != LinkState.Ready;
            look.Warning = v.Link == LinkState.NeedsSetup || v.Link == LinkState.NeedsAuthorize
                || v.Link == LinkState.WaitingForAuthorize || v.Link == LinkState.Error;
            look.InVoice = v.InVoice;
            look.Muted = v.Muted;
            look.Deafened = v.Deafened;
            look.Speaking = v.Speaking && !v.Muted;
            return look;
        }

        private string DescribeState()
        {
            if (forcedLook != null)
            {
                return "MicRing (test) — " + forcedLook;
            }
            VoiceSnapshot v = voice;
            if (v.Link != LinkState.Ready)
            {
                return "MicRing — " + (string.IsNullOrEmpty(v.Message) ? Lang.T("Not connected to Discord", "Neconectat la Discord") : v.Message);
            }
            string text;
            if (!v.InVoice)
            {
                text = Lang.T("not in a voice channel", "nu ești într-un canal de voce");
                if (v.Deafened)
                {
                    text += Lang.T(" · deafened", " · deafen pornit");
                }
                else if (v.Muted)
                {
                    text += Lang.T(" · muted", " · pe mute");
                }
            }
            else if (v.Deafened)
            {
                text = Lang.T("DEAFENED (you hear nothing, nobody hears you)", "DEAFEN (nu auzi și nu te aude nimeni)");
            }
            else if (v.Muted)
            {
                text = Lang.T("MUTED (nobody hears you)", "PE MUTE (nu te aude nimeni)");
                if (v.ServerMute || v.Suppress)
                {
                    text += Lang.T(" — by the server", " — de la server");
                }
            }
            else if (v.Speaking)
            {
                text = Lang.T("speaking", "vorbești");
            }
            else
            {
                text = Lang.T("microphone on", "microfon pornit");
            }
            return "Discord: " + text;
        }

        private void UpdateTip()
        {
            string text = DescribeState();
            if (text != tipText)
            {
                tipText = text;
                tip.SetToolTip(this, text);
            }
        }

        // ---- Position ----

        private Screen PickScreen()
        {
            Screen[] all = Screen.AllScreens;
            if (!string.IsNullOrEmpty(settings.Monitor))
            {
                foreach (Screen s in all)
                {
                    if (s.DeviceName == settings.Monitor)
                    {
                        return s;
                    }
                }
                Rectangle saved;
                if (TryParseRect(settings.MonitorBounds, out saved))
                {
                    foreach (Screen s in all)
                    {
                        if (s.Bounds == saved)
                        {
                            return s;
                        }
                    }
                }
            }
            foreach (Screen s in all)
            {
                if (!s.Primary)
                {
                    return s;
                }
            }
            return Screen.PrimaryScreen;
        }

        private float DpiScale()
        {
            try
            {
                uint dpi = Native.GetDpiForWindow(Handle);
                return dpi > 0 ? dpi / 96f : 1f;
            }
            catch (EntryPointNotFoundException)
            {
                return 1f;
            }
        }

        private void LayoutRing()
        {
            if (!IsHandleCreated)
            {
                return;
            }
            screen = PickScreen();
            taskbar = TaskbarLocator.TaskbarOn(screen.Bounds);
            taskbarRect = taskbar != IntPtr.Zero ? Native.RectOf(taskbar) : Rectangle.Empty;
            bool horizontal = taskbarRect.Width >= taskbarRect.Height;
            int thickness = taskbarRect.IsEmpty ? (int)Math.Round(48 * DpiScale()) : (horizontal ? taskbarRect.Height : taskbarRect.Width);
            int d = Math.Max(16, (int)Math.Round(thickness * 0.667 * settings.SizePercent / 100.0));
            d = Math.Min(d, Math.Max(16, (int)(thickness * 0.8)));
            diameter = d;
            int side = RingArt.Side(d);

            Point p;
            if (settings.CustomPosition)
            {
                p = new Point(screen.Bounds.Left + settings.OffsetX, screen.Bounds.Top + settings.OffsetY);
            }
            else if (taskbarRect.IsEmpty)
            {
                Rectangle b = screen.Bounds;
                p = new Point(b.Right - side - (int)Math.Round(110 * DpiScale()), b.Bottom - side - (int)Math.Round(4 * DpiScale()));
            }
            else
            {
                TrayAnchor a = anchor != null && anchor.Taskbar == taskbar ? anchor : TaskbarLocator.Estimate(taskbar, taskbarRect);
                int gap = Math.Max(2, (int)Math.Round(thickness / 24.0));
                if (horizontal)
                {
                    p = new Point(a.Left - gap - side, taskbarRect.Top + (taskbarRect.Height - side) / 2);
                }
                else
                {
                    p = new Point(taskbarRect.Left + (taskbarRect.Width - side) / 2, taskbarRect.Bottom - side - (int)Math.Round(110 * DpiScale()));
                }
            }
            Rectangle area = screen.Bounds;
            p.X = Math.Max(area.Left, Math.Min(area.Right - side, p.X));
            p.Y = Math.Max(area.Top, Math.Min(area.Bottom - side, p.Y));
            placed = new Rectangle(p, new Size(side, side));
            drawnKey = null;
            Redraw();
        }

        private void RefreshAnchor()
        {
            if (anchorBusy || taskbar == IntPtr.Zero || !IsHandleCreated)
            {
                return;
            }
            anchorBusy = true;
            IntPtr bar = taskbar;
            ThreadPool.QueueUserWorkItem(delegate
            {
                TrayAnchor found = TaskbarLocator.Find(bar);
                try
                {
                    BeginInvoke((Action)delegate
                    {
                        anchorBusy = false;
                        ApplyAnchor(bar, found);
                    });
                }
                catch (InvalidOperationException)
                {
                    // Closing.
                }
            });
        }

        private void ApplyAnchor(IntPtr bar, TrayAnchor found)
        {
            if (bar != taskbar)
            {
                return;
            }
            if (found == null && !reported)
            {
                Log.Write("Clock not found through UI Automation; using an estimate");
            }
            int oldLeft = anchor != null && anchor.Taskbar == bar ? anchor.Left : int.MinValue;
            if (found != null)
            {
                anchor = found; // if UI Automation fails once, keep the last good answer
            }
            int newLeft = anchor != null && anchor.Taskbar == bar ? anchor.Left : int.MinValue;
            if (newLeft != oldLeft && !settings.CustomPosition)
            {
                LayoutRing();
            }
            if (!reported)
            {
                reported = true;
                string text = Describe();
                Log.Write(text);
                if (LayoutReport != null)
                {
                    LayoutReport(text);
                }
            }
        }

        public string Describe()
        {
            TrayAnchor a = anchor != null && anchor.Taskbar == taskbar ? anchor : (taskbar != IntPtr.Zero ? TaskbarLocator.Estimate(taskbar, taskbarRect) : null);
            return string.Format(CultureInfo.InvariantCulture,
                "Layout: monitor {0} {1} primary={2}; taskbar {3} {4}; anchor {5} left={6} clock={7}; ring diameter {8}, window {9} (actual {12}); custom={10}; dpi={11}",
                screen.DeviceName, screen.Bounds, screen.Primary,
                taskbar == IntPtr.Zero ? "none" : Native.ClassOf(taskbar), taskbarRect,
                a == null ? "none" : a.Source, a == null ? 0 : a.Left, a == null ? Rectangle.Empty : a.Clock,
                diameter, placed, settings.CustomPosition, Native.GetDpiForWindow(Handle), Native.RectOf(Handle));
        }

        private static bool TryParseRect(string text, out Rectangle rect)
        {
            rect = Rectangle.Empty;
            if (string.IsNullOrEmpty(text))
            {
                return false;
            }
            string[] parts = text.Split(',');
            int x, y, w, h;
            if (parts.Length == 4
                && int.TryParse(parts[0], NumberStyles.Integer, CultureInfo.InvariantCulture, out x)
                && int.TryParse(parts[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out y)
                && int.TryParse(parts[2], NumberStyles.Integer, CultureInfo.InvariantCulture, out w)
                && int.TryParse(parts[3], NumberStyles.Integer, CultureInfo.InvariantCulture, out h))
            {
                rect = new Rectangle(x, y, w, h);
                return true;
            }
            return false;
        }

        private static string RectText(Rectangle r)
        {
            return string.Format(CultureInfo.InvariantCulture, "{0},{1},{2},{3}", r.X, r.Y, r.Width, r.Height);
        }

        // ---- Drawing and z-order ----

        private void Redraw()
        {
            if (!IsHandleCreated || placed.IsEmpty || hiddenForFullscreen)
            {
                return;
            }
            RingLook look = forcedLook ?? LookFor(voice);
            string key = look + "|" + diameter + "|" + placed + "|" + avatarVersion;
            if (key == drawnKey)
            {
                return;
            }
            drawnKey = key;
            using (Bitmap picture = RingArt.Render(look, diameter, avatar))
            {
                Native.PushLayered(Handle, picture, placed.X, placed.Y);
            }
        }

        private void KeepOnTop()
        {
            if (!IsHandleCreated || dragging || menuOpen || screen == null)
            {
                return;
            }
            if (taskbar != IntPtr.Zero && !Native.IsWindow(taskbar))
            {
                LayoutRing();
                RefreshAnchor();
            }
            bool covered;
            bool raise;
            ScanZOrder(out covered, out raise);
            if (covered)
            {
                if (!hiddenForFullscreen)
                {
                    hiddenForFullscreen = true;
                    Native.ShowWindow(Handle, Native.SW_HIDE);
                }
                return;
            }
            if (hiddenForFullscreen)
            {
                hiddenForFullscreen = false;
                Native.ShowWindow(Handle, Native.SW_SHOWNOACTIVATE);
                drawnKey = null;
                Redraw();
                raise = true;
            }
            if (raise)
            {
                Native.SetWindowPos(Handle, Native.HWND_TOPMOST, 0, 0, 0, 0,
                    Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE | Native.SWP_NOOWNERZORDER);
            }
        }

        public bool HiddenForFullscreen
        {
            get { return hiddenForFullscreen; }
        }

        // Walks the windows from the top. Anything full screen above this monitor's taskbar means the taskbar
        // is covered (so we hide); the taskbar being above us means it was clicked (so we come back on top).
        private void ScanZOrder(out bool covered, out bool raise)
        {
            IntPtr me = Handle;
            IntPtr bar = taskbar;
            Rectangle monitor = screen.Bounds;
            if (bar == IntPtr.Zero)
            {
                covered = CoversMonitor(Native.GetForegroundWindow(), monitor, me);
                raise = true;
                return;
            }
            bool seenMe = false;
            bool foundCover = false;
            bool barAbove = false;
            Native.EnumWindows(delegate(IntPtr h, IntPtr unused)
            {
                if (h == me)
                {
                    seenMe = true;
                    return true;
                }
                if (h == bar)
                {
                    barAbove = !seenMe;
                    return false;
                }
                if (CoversMonitor(h, monitor, me))
                {
                    foundCover = true;
                    return false;
                }
                return true;
            }, IntPtr.Zero);
            covered = foundCover;
            raise = barAbove;
        }

        private static bool CoversMonitor(IntPtr h, Rectangle monitor, IntPtr me)
        {
            if (h == IntPtr.Zero || h == me || !Native.IsWindowVisible(h) || Native.IsIconic(h))
            {
                return false;
            }
            Rectangle r = Native.RectOf(h);
            if (r.Left > monitor.Left || r.Top > monitor.Top || r.Right < monitor.Right || r.Bottom < monitor.Bottom)
            {
                return false;
            }
            int ex = Native.GetWindowLong(h, Native.GWL_EXSTYLE);
            if ((ex & Native.WS_EX_TRANSPARENT) != 0)
            {
                return false; // click-through overlays (GPU overlays, Game Bar widgets)
            }
            string cls = Native.ClassOf(h);
            if (cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd")
            {
                return false;
            }
            return !Native.IsCloaked(h);
        }

        // ---- Mouse ----

        protected override void OnMouseDown(MouseEventArgs e)
        {
            base.OnMouseDown(e);
            if (e.Button == MouseButtons.Left)
            {
                mouseDown = true;
                dragging = false;
                downCursor = Cursor.Position;
                downPos = placed.Location;
                Capture = true;
            }
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            base.OnMouseMove(e);
            if (!mouseDown)
            {
                return;
            }
            Point now = Cursor.Position;
            int dx = now.X - downCursor.X;
            int dy = now.Y - downCursor.Y;
            if (!dragging && Math.Abs(dx) + Math.Abs(dy) < 4)
            {
                return;
            }
            dragging = true;
            placed.Location = new Point(downPos.X + dx, downPos.Y + dy);
            Native.SetWindowPos(Handle, IntPtr.Zero, placed.X, placed.Y, 0, 0, Native.SWP_NOSIZE | Native.SWP_NOZORDER | Native.SWP_NOACTIVATE);
        }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            if (e.Button == MouseButtons.Left && mouseDown)
            {
                mouseDown = false;
                Capture = false;
                if (dragging)
                {
                    dragging = false;
                    FinishDrag();
                }
            }
            else if (e.Button == MouseButtons.Right)
            {
                ShowMenu();
            }
        }

        private void FinishDrag()
        {
            var center = new Point(placed.X + placed.Width / 2, placed.Y + placed.Height / 2);
            Screen target = Screen.FromPoint(center);
            settings.Monitor = target.DeviceName;
            settings.MonitorBounds = RectText(target.Bounds);
            settings.CustomPosition = true;
            settings.OffsetX = placed.X - target.Bounds.Left;
            settings.OffsetY = placed.Y - target.Bounds.Top;
            settings.Save();
            LayoutRing();
            RefreshAnchor();
        }

        // ---- Menu ----

        private void ShowMenu()
        {
            BuildMenu();
            menuOpen = true;
            menu.Show(Cursor.Position);
        }

        private void BuildMenu()
        {
            menu.Items.Clear();
            var status = new ToolStripMenuItem(DescribeState());
            status.Enabled = false;
            menu.Items.Add(status);
            menu.Items.Add(new ToolStripSeparator());

            var monitors = new ToolStripMenuItem(Lang.T("Monitor", "Monitor"));
            Screen[] all = Screen.AllScreens;
            for (int i = 0; i < all.Length; i++)
            {
                Screen s = all[i];
                string label = string.Format(CultureInfo.InvariantCulture, "{0} {1}: {2}×{3}{4}", Lang.T("Monitor", "Monitorul"), i + 1,
                    s.Bounds.Width, s.Bounds.Height, s.Primary ? Lang.T(" (main)", " (principal)") : "");
                var item = new ToolStripMenuItem(label);
                item.Checked = screen != null && s.DeviceName == screen.DeviceName;
                item.Click += delegate
                {
                    settings.Monitor = s.DeviceName;
                    settings.MonitorBounds = RectText(s.Bounds);
                    settings.CustomPosition = false;
                    settings.Save();
                    anchor = null;
                    LayoutRing();
                    RefreshAnchor();
                };
                monitors.DropDownItems.Add(item);
            }
            menu.Items.Add(monitors);

            var nextToClock = new ToolStripMenuItem(Lang.T("Next to the clock", "Lângă ceas"));
            nextToClock.Checked = !settings.CustomPosition;
            nextToClock.Click += delegate
            {
                settings.CustomPosition = false;
                settings.Save();
                LayoutRing();
                RefreshAnchor();
            };
            menu.Items.Add(nextToClock);

            var size = new ToolStripMenuItem(Lang.T("Size", "Mărime"));
            AddSize(size, Lang.T("Small", "Mică"), Settings.SizeSmall);
            AddSize(size, Lang.T("Normal", "Normală"), Settings.SizeNormal);
            AddSize(size, Lang.T("Large", "Mare"), Settings.SizeLarge);
            menu.Items.Add(size);

            var autostart = new ToolStripMenuItem(Lang.T("Start with Windows", "Pornește cu Windows"));
            autostart.Checked = IsAutostart();
            autostart.Click += delegate
            {
                try
                {
                    SetAutostart(!IsAutostart());
                }
                catch (Exception ex)
                {
                    MessageBox.Show(ex.Message, "MicRing");
                }
            };
            menu.Items.Add(autostart);
            menu.Items.Add(new ToolStripSeparator());

            var reauth = new ToolStripMenuItem(Lang.T("Authorize again in Discord", "Reautorizează în Discord"));
            reauth.Enabled = session != null;
            reauth.Click += delegate { session.Reauthorize(); };
            menu.Items.Add(reauth);

            var setup = new ToolStripMenuItem(Lang.T("Discord app (Client ID / Secret)…", "Aplicația Discord (Client ID / Secret)…"));
            setup.Enabled = session != null;
            setup.Click += delegate { OpenSetup(); };
            menu.Items.Add(setup);

            var language = new ToolStripMenuItem(Lang.Romanian ? "Language: English" : "Limba: română");
            language.Click += delegate
            {
                Lang.Romanian = !Lang.Romanian;
                settings.Language = Lang.Romanian ? "ro" : "en";
                settings.Save();
                UpdateTip();
            };
            menu.Items.Add(language);
            menu.Items.Add(new ToolStripSeparator());

            var exit = new ToolStripMenuItem(Lang.T("Exit", "Ieșire"));
            exit.Click += delegate { Close(); };
            menu.Items.Add(exit);
        }

        private void AddSize(ToolStripMenuItem parent, string label, int percent)
        {
            var item = new ToolStripMenuItem(label);
            item.Checked = settings.SizePercent == percent;
            item.Click += delegate
            {
                settings.SizePercent = percent;
                settings.Save();
                LayoutRing();
            };
            parent.DropDownItems.Add(item);
        }

        public void OpenSetup()
        {
            SecretStore secrets = SecretStore.Load();
            using (var form = new SetupForm(settings.ClientId, secrets.ClientSecret.Length > 0))
            {
                if (form.ShowDialog() != DialogResult.OK)
                {
                    return;
                }
                bool changed = form.ClientId != settings.ClientId || form.Secret.Length > 0;
                settings.ClientId = form.ClientId;
                settings.Save();
                if (form.Secret.Length > 0)
                {
                    secrets.ClientSecret = form.Secret;
                }
                if (changed)
                {
                    secrets.ForgetTokens();
                }
                try
                {
                    secrets.Save();
                }
                catch (Exception ex)
                {
                    MessageBox.Show(ex.Message, "MicRing");
                    return;
                }
                if (session != null)
                {
                    if (changed)
                    {
                        session.Reauthorize();
                    }
                    else
                    {
                        session.Restart();
                    }
                }
            }
        }

        private static bool IsAutostart()
        {
            using (RegistryKey key = Registry.CurrentUser.OpenSubKey(RunKey))
            {
                return key != null && key.GetValue(RunValue) != null;
            }
        }

        private static void SetAutostart(bool on)
        {
            using (RegistryKey key = Registry.CurrentUser.CreateSubKey(RunKey))
            {
                if (on)
                {
                    key.SetValue(RunValue, "\"" + Application.ExecutablePath + "\"");
                }
                else
                {
                    key.DeleteValue(RunValue, false);
                }
            }
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                tip.Dispose();
                menu.Dispose();
                zTimer.Dispose();
                anchorTimer.Dispose();
                relayoutTimer.Dispose();
                if (avatar != null)
                {
                    avatar.Dispose();
                    avatar = null;
                }
            }
            base.Dispose(disposing);
        }
    }
}
