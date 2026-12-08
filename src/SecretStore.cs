using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text;

namespace MicRing
{
    // The client secret and the Discord tokens, encrypted with DPAPI for the current Windows user
    // in %APPDATA%\MicRing\secrets.dat. Only this Windows account can read them back.
    internal sealed class SecretStore
    {
        private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("MicRing.secrets.v1");
        private static readonly object Gate = new object();

        public string ClientSecret = "";
        public string AccessToken = "";
        public string RefreshToken = "";
        public DateTime ExpiresUtc = DateTime.MinValue;

        private static string FilePath
        {
            get { return Path.Combine(Settings.Folder, "secrets.dat"); }
        }

        public bool HasToken
        {
            get { return AccessToken.Length > 0; }
        }

        public static SecretStore Load()
        {
            var s = new SecretStore();
            lock (Gate)
            {
                try
                {
                    if (!File.Exists(FilePath))
                    {
                        return s;
                    }
                    byte[] plain = ProtectedData.Unprotect(File.ReadAllBytes(FilePath), Entropy, DataProtectionScope.CurrentUser);
                    var values = new Dictionary<string, string>();
                    foreach (string line in Encoding.UTF8.GetString(plain).Split('\n'))
                    {
                        int eq = line.IndexOf('=');
                        if (eq > 0)
                        {
                            values[line.Substring(0, eq)] = line.Substring(eq + 1).Trim();
                        }
                    }
                    string text;
                    if (values.TryGetValue("ClientSecret", out text)) s.ClientSecret = text;
                    if (values.TryGetValue("AccessToken", out text)) s.AccessToken = text;
                    if (values.TryGetValue("RefreshToken", out text)) s.RefreshToken = text;
                    long ticks;
                    if (values.TryGetValue("ExpiresUtc", out text) && long.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out ticks)
                        && ticks > 0 && ticks < DateTime.MaxValue.Ticks)
                    {
                        s.ExpiresUtc = new DateTime(ticks, DateTimeKind.Utc);
                    }
                }
                catch (Exception ex)
                {
                    Log.Write("Could not read secrets.dat (" + ex.GetType().Name + "); starting without saved secrets.");
                }
            }
            return s;
        }

        public void Save()
        {
            lock (Gate)
            {
                Directory.CreateDirectory(Settings.Folder);
                var sb = new StringBuilder();
                sb.Append("ClientSecret=").Append(ClientSecret).Append('\n');
                sb.Append("AccessToken=").Append(AccessToken).Append('\n');
                sb.Append("RefreshToken=").Append(RefreshToken).Append('\n');
                sb.Append("ExpiresUtc=").Append(ExpiresUtc.Ticks.ToString(CultureInfo.InvariantCulture)).Append('\n');
                byte[] sealedBytes = ProtectedData.Protect(Encoding.UTF8.GetBytes(sb.ToString()), Entropy, DataProtectionScope.CurrentUser);
                string temp = FilePath + ".tmp";
                File.WriteAllBytes(temp, sealedBytes);
                if (File.Exists(FilePath))
                {
                    File.Replace(temp, FilePath, null);
                }
                else
                {
                    File.Move(temp, FilePath);
                }
            }
        }

        public void ForgetTokens()
        {
            AccessToken = "";
            RefreshToken = "";
            ExpiresUtc = DateTime.MinValue;
        }
    }
}
