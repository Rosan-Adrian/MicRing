using System;
using System.Diagnostics;
using System.Drawing;
using System.Text.RegularExpressions;
using System.Windows.Forms;

namespace MicRing
{
    // First-run window: the Client ID and Client Secret of the user's own Discord application.
    internal sealed class SetupForm : Form
    {
        private const string PortalUrl = "https://discord.com/developers/applications";

        private readonly TextBox clientIdBox = new TextBox();
        private readonly TextBox secretBox = new TextBox();
        private readonly Label error = new Label();
        private readonly bool hasSecret;
        private readonly string oldClientId;

        public SetupForm(string clientId, bool hasSecret)
        {
            this.hasSecret = hasSecret;
            oldClientId = clientId ?? "";

            Text = "MicRing — " + Lang.T("Discord app", "Aplicația Discord");
            Font = new Font("Segoe UI", 9f);
            AutoScaleDimensions = new SizeF(96f, 96f);
            AutoScaleMode = AutoScaleMode.Dpi;
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            MinimizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            ShowInTaskbar = true;
            TopMost = true;
            ClientSize = new Size(480, 392);
            Icon = IconArt.MakeIcon(32);

            var title = new Label();
            title.Text = Lang.T("Connect MicRing to Discord", "Leagă MicRing de Discord");
            title.Font = new Font("Segoe UI Semibold", 11f);
            title.AutoSize = true;
            title.Location = new Point(16, 12);
            Controls.Add(title);

            var steps = new Label();
            steps.AutoSize = false;
            steps.Location = new Point(16, 42);
            steps.Size = new Size(448, 112);
            steps.Text = Lang.T(
                "1. Open the Discord Developer Portal (link below) → New Application, any name (e.g. MicRing).\n" +
                "2. OAuth2 → Redirects → Add Redirect: http://localhost → Save Changes.\n" +
                "3. Copy the Client ID and the Client Secret (Reset Secret if it is hidden) into the boxes below.\n" +
                "4. After you save, Discord asks you to authorize MicRing: click Authorize.",
                "1. Deschide Discord Developer Portal (linkul de mai jos) → New Application, orice nume (ex. MicRing).\n" +
                "2. OAuth2 → Redirects → Add Redirect: http://localhost → Save Changes.\n" +
                "3. Copiază Client ID și Client Secret (Reset Secret dacă e ascuns) în căsuțele de mai jos.\n" +
                "4. După ce salvezi, Discord îți cere să autorizezi MicRing: apasă Authorize.");
            Controls.Add(steps);

            var portal = new LinkLabel();
            portal.Text = "discord.com/developers/applications";
            portal.AutoSize = true;
            portal.Location = new Point(16, 158);
            portal.LinkClicked += delegate { OpenPortal(); };
            Controls.Add(portal);

            var copy = new LinkLabel();
            copy.Text = Lang.T("copy http://localhost", "copiază http://localhost");
            copy.AutoSize = true;
            copy.Location = new Point(300, 158);
            copy.LinkClicked += delegate
            {
                try
                {
                    Clipboard.SetText(Settings.DefaultRedirectUri);
                    copy.Text = Lang.T("copied", "copiat");
                }
                catch (Exception)
                {
                    // Clipboard busy; not important.
                }
            };
            Controls.Add(copy);

            var idLabel = new Label();
            idLabel.Text = "Client ID";
            idLabel.AutoSize = true;
            idLabel.Location = new Point(16, 192);
            Controls.Add(idLabel);
            clientIdBox.Location = new Point(16, 212);
            clientIdBox.Width = 448;
            clientIdBox.Text = oldClientId;
            Controls.Add(clientIdBox);

            var secretLabel = new Label();
            secretLabel.Text = "Client Secret" + (hasSecret ? Lang.T("  (saved; leave empty to keep it)", "  (salvat; lasă gol ca să-l păstrezi)") : "");
            secretLabel.AutoSize = true;
            secretLabel.Location = new Point(16, 246);
            Controls.Add(secretLabel);
            secretBox.Location = new Point(16, 266);
            secretBox.Width = 448;
            secretBox.UseSystemPasswordChar = true;
            Controls.Add(secretBox);

            var note = new Label();
            note.AutoSize = false;
            note.Location = new Point(16, 296);
            note.Size = new Size(448, 34);
            note.ForeColor = Color.FromArgb(89, 99, 110);
            note.Text = Lang.T("The secret and the tokens are stored encrypted (Windows DPAPI) in %APPDATA%\\MicRing, readable only by your Windows account.",
                "Secretul și token-urile se păstrează criptate (Windows DPAPI) în %APPDATA%\\MicRing, doar pentru contul tău de Windows.");
            Controls.Add(note);

            error.AutoSize = false;
            error.Location = new Point(16, 332);
            error.Size = new Size(260, 44);
            error.ForeColor = Color.FromArgb(207, 34, 46);
            Controls.Add(error);

            var ok = new Button();
            ok.Text = Lang.T("Save", "Salvează");
            ok.Location = new Point(284, 348);
            ok.Size = new Size(88, 28);
            ok.Click += OnOk;
            Controls.Add(ok);

            var cancel = new Button();
            cancel.Text = Lang.T("Cancel", "Anulează");
            cancel.Location = new Point(376, 348);
            cancel.Size = new Size(88, 28);
            cancel.DialogResult = DialogResult.Cancel;
            Controls.Add(cancel);

            AcceptButton = ok;
            CancelButton = cancel;
        }

        public string ClientId
        {
            get { return clientIdBox.Text.Trim(); }
        }

        public string Secret
        {
            get { return secretBox.Text.Trim(); }
        }

        private void OnOk(object sender, EventArgs e)
        {
            if (!Regex.IsMatch(ClientId, @"^\d{15,22}$"))
            {
                error.Text = Lang.T("The Client ID is a long number (General Information → Application ID).",
                    "Client ID e un număr lung (General Information → Application ID).");
                clientIdBox.Focus();
                return;
            }
            bool keepsOldSecret = hasSecret && ClientId == oldClientId;
            if (Secret.Length == 0 && !keepsOldSecret)
            {
                error.Text = Lang.T("Paste the Client Secret (OAuth2 → Client Secret).", "Lipește Client Secret (OAuth2 → Client Secret).");
                secretBox.Focus();
                return;
            }
            if (Secret.Length > 0 && Secret.Length < 16)
            {
                error.Text = Lang.T("That does not look like a Client Secret.", "Nu pare un Client Secret.");
                secretBox.Focus();
                return;
            }
            DialogResult = DialogResult.OK;
            Close();
        }

        private static void OpenPortal()
        {
            try
            {
                Process.Start(PortalUrl);
            }
            catch (Exception)
            {
                // No default browser; the address is on screen.
            }
        }

        protected override void OnShown(EventArgs e)
        {
            base.OnShown(e);
            Activate();
            (clientIdBox.Text.Length == 0 ? clientIdBox : secretBox).Focus();
        }
    }
}
