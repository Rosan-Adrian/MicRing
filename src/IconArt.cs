using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;

namespace MicRing
{
    // The app icon: a white microphone on a blurple disc inside a green speaking ring.
    internal static class IconArt
    {
        public static Bitmap Draw(int size)
        {
            var bmp = new Bitmap(size, size, PixelFormat.Format32bppArgb);
            using (Graphics g = Graphics.FromImage(bmp))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                g.Clear(Color.Transparent);
                float ring = Math.Max(1.5f, size * 0.09f);
                float gap = Math.Max(1f, size * 0.05f);
                using (var pen = new Pen(RingArt.Green, ring))
                {
                    g.DrawEllipse(pen, ring / 2f, ring / 2f, size - ring, size - ring);
                }
                float inner = ring + gap;
                using (var brush = new SolidBrush(RingArt.Blurple))
                {
                    g.FillEllipse(brush, inner, inner, size - 2 * inner, size - 2 * inner);
                }
                RingArt.DrawMic(g, size / 2f, size / 2f + size * 0.02f, (size - 2 * inner) * 0.62f, Color.White, false, RingArt.Blurple);
            }
            return bmp;
        }

        public static Icon MakeIcon(int size)
        {
            using (Bitmap bmp = Draw(size))
            {
                IntPtr handle = bmp.GetHicon();
                try
                {
                    return (Icon)Icon.FromHandle(handle).Clone();
                }
                finally
                {
                    DestroyIcon(handle);
                }
            }
        }

        [System.Runtime.InteropServices.DllImport("user32.dll")]
        private static extern bool DestroyIcon(IntPtr icon);
    }
}
