using System;
using System.IO;
using System.Text;

namespace MicRing
{
    // A small text log in the data folder. Secrets, tokens and codes never go in here.
    internal static class Log
    {
        private const long MaxBytes = 256 * 1024;
        private static readonly object Gate = new object();

        public static string FilePath
        {
            get { return Path.Combine(Settings.Folder, "micring.log"); }
        }

        public static void Write(string message)
        {
            lock (Gate)
            {
                try
                {
                    Directory.CreateDirectory(Settings.Folder);
                    var info = new FileInfo(FilePath);
                    if (info.Exists && info.Length > MaxBytes)
                    {
                        string text = File.ReadAllText(FilePath, Encoding.UTF8);
                        File.WriteAllText(FilePath, text.Substring(text.Length / 2), Encoding.UTF8);
                    }
                    File.AppendAllText(FilePath, DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss.fff") + "  " + message + Environment.NewLine, Encoding.UTF8);
                }
                catch (Exception)
                {
                    // Logging must never break the app.
                }
            }
        }
    }
}
