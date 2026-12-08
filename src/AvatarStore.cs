using System;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Net;

namespace MicRing
{
    // Gets the Discord avatar from cdn.discordapp.com once and keeps it in %APPDATA%\MicRing\avatars.
    internal static class AvatarStore
    {
        public static string Folder
        {
            get { return Path.Combine(Settings.Folder, "avatars"); }
        }

        public static string Url(string userId, string hash, string discriminator)
        {
            if (!string.IsNullOrEmpty(hash))
            {
                return "https://cdn.discordapp.com/avatars/" + userId + "/" + hash + ".png?size=128";
            }
            return "https://cdn.discordapp.com/embed/avatars/" + DefaultIndex(userId, discriminator).ToString(CultureInfo.InvariantCulture) + ".png";
        }

        private static int DefaultIndex(string userId, string discriminator)
        {
            int disc;
            if (!string.IsNullOrEmpty(discriminator) && discriminator != "0"
                && int.TryParse(discriminator, NumberStyles.Integer, CultureInfo.InvariantCulture, out disc))
            {
                return disc % 5;
            }
            ulong id;
            if (ulong.TryParse(userId, NumberStyles.Integer, CultureInfo.InvariantCulture, out id))
            {
                return (int)((id >> 22) % 6);
            }
            return 0;
        }

        private static string CachePath(string userId, string hash, string discriminator)
        {
            string tag = string.IsNullOrEmpty(hash) ? "default" + DefaultIndex(userId, discriminator) : hash;
            return Path.Combine(Folder, Safe(userId) + "-" + Safe(tag) + ".png");
        }

        // The cached picture if there is one; it never goes to the network.
        public static Bitmap LoadCached(string userId, string hash, string discriminator)
        {
            if (string.IsNullOrEmpty(userId))
            {
                return null;
            }
            string path = CachePath(userId, hash, discriminator);
            return File.Exists(path) ? LoadFile(path) : null;
        }

        // Cached picture, or downloads it first. Returns null when that fails.
        public static Bitmap Get(string userId, string hash, string discriminator)
        {
            if (string.IsNullOrEmpty(userId))
            {
                return null;
            }
            string path = CachePath(userId, hash, discriminator);
            if (!File.Exists(path))
            {
                try
                {
                    Download(Url(userId, hash, discriminator), path);
                    foreach (string old in Directory.GetFiles(Folder, Safe(userId) + "-*.png"))
                    {
                        if (!string.Equals(old, path, StringComparison.OrdinalIgnoreCase))
                        {
                            File.Delete(old);
                        }
                    }
                }
                catch (Exception ex)
                {
                    Log.Write("Avatar download failed: " + ex.Message);
                    return null;
                }
            }
            return LoadFile(path);
        }

        public static void Download(string url, string path)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            string temp = path + ".part";
            using (var client = new WebClient())
            {
                client.Headers[HttpRequestHeader.UserAgent] = "MicRing/1.0";
                client.DownloadFile(url, temp);
            }
            // Make sure it is a picture before keeping it.
            using (var check = LoadFile(temp))
            {
                if (check == null)
                {
                    File.Delete(temp);
                    throw new InvalidDataException("Not a picture: " + url);
                }
            }
            if (File.Exists(path))
            {
                File.Delete(path);
            }
            File.Move(temp, path);
        }

        private static Bitmap LoadFile(string path)
        {
            try
            {
                using (var ms = new MemoryStream(File.ReadAllBytes(path)))
                using (var image = Image.FromStream(ms))
                {
                    return new Bitmap(image);
                }
            }
            catch (Exception)
            {
                return null;
            }
        }

        private static string Safe(string text)
        {
            foreach (char c in Path.GetInvalidFileNameChars())
            {
                text = text.Replace(c, '_');
            }
            return text;
        }
    }
}
