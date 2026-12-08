using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;

namespace MicRing
{
    // Plain settings in %APPDATA%\MicRing\settings.ini. The client secret and the tokens live in SecretStore instead.
    internal sealed class Settings
    {
        public const string DefaultRedirectUri = "http://localhost";
        public const int SizeSmall = 85, SizeNormal = 100, SizeLarge = 120;

        private static string folderOverride;

        public string ClientId = "";
        public string RedirectUri = DefaultRedirectUri;
        public string Monitor = "";          // device name, e.g. \\.\DISPLAY2; empty = first monitor that is not the main one
        public string MonitorBounds = "";    // x,y,w,h of that monitor when it was picked, to find it again if the name changes
        public bool CustomPosition;          // false = next to the clock
        public int OffsetX, OffsetY;         // custom position, from the monitor's top-left corner, in pixels
        public int SizePercent = SizeNormal;
        public string Language = "";         // "", "en" or "ro"
        public string LastUserId = "";
        public string LastAvatarHash = "";
        public string LastDiscriminator = "";

        public static string Folder
        {
            get
            {
                return folderOverride ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "MicRing");
            }
        }

        public static void UseFolder(string folder)
        {
            folderOverride = Path.GetFullPath(folder);
        }

        private static string FilePath
        {
            get { return Path.Combine(Folder, "settings.ini"); }
        }

        public static Settings Load()
        {
            var s = new Settings();
            try
            {
                if (!File.Exists(FilePath))
                {
                    return s;
                }
                var values = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                foreach (string line in File.ReadAllLines(FilePath, Encoding.UTF8))
                {
                    int eq = line.IndexOf('=');
                    if (eq > 0)
                    {
                        values[line.Substring(0, eq).Trim()] = line.Substring(eq + 1).Trim();
                    }
                }
                s.ClientId = Read(values, "ClientId", s.ClientId);
                s.RedirectUri = Read(values, "RedirectUri", s.RedirectUri);
                if (s.RedirectUri.Length == 0)
                {
                    s.RedirectUri = DefaultRedirectUri;
                }
                s.Monitor = Read(values, "Monitor", s.Monitor);
                s.MonitorBounds = Read(values, "MonitorBounds", s.MonitorBounds);
                s.CustomPosition = Read(values, "CustomPosition", "0") == "1";
                s.OffsetX = ReadInt(values, "OffsetX", 0, -100000, 100000);
                s.OffsetY = ReadInt(values, "OffsetY", 0, -100000, 100000);
                s.SizePercent = ReadInt(values, "Size", SizeNormal, 50, 200);
                s.Language = Read(values, "Language", s.Language);
                s.LastUserId = Read(values, "LastUserId", s.LastUserId);
                s.LastAvatarHash = Read(values, "LastAvatarHash", s.LastAvatarHash);
                s.LastDiscriminator = Read(values, "LastDiscriminator", s.LastDiscriminator);
            }
            catch (Exception)
            {
                // A damaged file falls back to the defaults.
            }
            return s;
        }

        public void Save()
        {
            try
            {
                Directory.CreateDirectory(Folder);
                var sb = new StringBuilder();
                sb.AppendLine("ClientId=" + ClientId);
                sb.AppendLine("RedirectUri=" + RedirectUri);
                sb.AppendLine("Monitor=" + Monitor);
                sb.AppendLine("MonitorBounds=" + MonitorBounds);
                sb.AppendLine("CustomPosition=" + (CustomPosition ? "1" : "0"));
                sb.AppendLine("OffsetX=" + OffsetX.ToString(CultureInfo.InvariantCulture));
                sb.AppendLine("OffsetY=" + OffsetY.ToString(CultureInfo.InvariantCulture));
                sb.AppendLine("Size=" + SizePercent.ToString(CultureInfo.InvariantCulture));
                sb.AppendLine("Language=" + Language);
                sb.AppendLine("LastUserId=" + LastUserId);
                sb.AppendLine("LastAvatarHash=" + LastAvatarHash);
                sb.AppendLine("LastDiscriminator=" + LastDiscriminator);
                File.WriteAllText(FilePath, sb.ToString(), Encoding.UTF8);
            }
            catch (Exception ex)
            {
                Log.Write("Could not save settings: " + ex.Message);
            }
        }

        private static string Read(Dictionary<string, string> values, string key, string fallback)
        {
            string text;
            return values.TryGetValue(key, out text) ? text : fallback;
        }

        private static int ReadInt(Dictionary<string, string> values, string key, int fallback, int min, int max)
        {
            string text;
            int value;
            if (values.TryGetValue(key, out text) && int.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out value))
            {
                return Math.Max(min, Math.Min(max, value));
            }
            return fallback;
        }
    }
}
