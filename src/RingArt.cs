using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace MicRing
{
    internal enum Badge
    {
        None,
        Muted,
        Deafened,
        Warning
    }

    internal sealed class RingLook
    {
        public bool Offline;   // Discord closed or not connected: grey disc
        public bool Warning;   // setup or authorization needed: amber "!" on the grey disc
        public bool InVoice;   // false = faded avatar
        public bool Muted;
        public bool Deafened;
        public bool Speaking;

        public override string ToString()
        {
            return string.Format("offline={0} warn={1} voice={2} mute={3} deaf={4} speak={5}", Offline, Warning, InVoice, Muted, Deafened, Speaking);
        }
    }

    // Draws the Discord-style voice circle: the avatar, the ring (green when speaking, red when muted)
    // and a badge cut into the corner for muted / deafened.
    internal static class RingArt
    {
        public static readonly Color Green = Color.FromArgb(59, 165, 93);
        public static readonly Color Red = Color.FromArgb(242, 63, 67);
        public static readonly Color Amber = Color.FromArgb(240, 178, 50);
        public static readonly Color Grey = Color.FromArgb(128, 132, 142);
        public static readonly Color GreyGlyph = Color.FromArgb(62, 65, 72);
        public static readonly Color Blurple = Color.FromArgb(88, 101, 242);
        public static readonly Color Ink = Color.FromArgb(30, 31, 34);

        public static int Padding(int diameter)
        {
            return (int)Math.Ceiling(diameter * 0.14);
        }

        // Side of the square picture for a circle of this diameter (room for the badge).
        public static int Side(int diameter)
        {
            return diameter + 2 * Padding(diameter);
        }

        public static Bitmap Render(RingLook look, int diameter, Bitmap avatar)
        {
            int d = Math.Max(12, diameter);
            int side = Side(d);
            var bmp = new Bitmap(side, side, PixelFormat.Format32bppPArgb);
            float c = side / 2f;
            float r = d / 2f;
            float ringWidth = Math.Max(2f, d * 0.085f);
            float gap = Math.Max(1f, d * 0.05f);

            using (Graphics g = Graphics.FromImage(bmp))
            {
                Prepare(g);
                g.Clear(Color.Transparent);
                if (look.Offline)
                {
                    using (var brush = new SolidBrush(Grey))
                    {
                        g.FillEllipse(brush, c - r, c - r, d, d);
                    }
                    DrawMic(g, c, c + d * 0.02f, d * 0.56f, GreyGlyph, false, Grey);
                }
                else
                {
                    bool ring = look.InVoice && (look.Muted || look.Deafened || look.Speaking);
                    float avatarRadius = ring ? r - ringWidth - gap : r;
                    DrawAvatar(g, avatar, c, c, avatarRadius, !look.InVoice);
                    if (ring)
                    {
                        Color ringColor = look.Muted || look.Deafened ? Red : Green;
                        using (var pen = new Pen(ringColor, ringWidth))
                        {
                            float inset = ringWidth / 2f;
                            g.DrawEllipse(pen, c - r + inset, c - r + inset, d - ringWidth, d - ringWidth);
                        }
                    }
                }
            }

            Badge badge = BadgeFor(look);
            if (badge != Badge.None)
            {
                float br = d * 0.31f;
                float bx = (float)Math.Round(c + r * 0.64f);
                float by = bx;
                float cut = Math.Max(1.2f, d * 0.055f);
                CutCircle(bmp, bx, by, br + cut);
                using (Graphics g = Graphics.FromImage(bmp))
                {
                    Prepare(g);
                    DrawBadge(g, badge, bx, by, br);
                }
            }
            return bmp;
        }

        public static Badge BadgeFor(RingLook look)
        {
            if (look.Offline)
            {
                return look.Warning ? Badge.Warning : Badge.None;
            }
            if (look.Deafened)
            {
                return Badge.Deafened;
            }
            if (look.Muted)
            {
                return Badge.Muted;
            }
            return Badge.None;
        }

        public static void DrawBadge(Graphics g, Badge badge, float x, float y, float radius)
        {
            Color fill = badge == Badge.Warning ? Amber : Red;
            using (var brush = new SolidBrush(fill))
            {
                g.FillEllipse(brush, x - radius, y - radius, radius * 2, radius * 2);
            }
            float glyph = radius * 1.5f;
            if (badge == Badge.Muted)
            {
                DrawMic(g, x, y, glyph, Color.White, true, fill);
            }
            else if (badge == Badge.Deafened)
            {
                DrawHeadphones(g, x, y, glyph, Color.White, fill);
            }
            else if (badge == Badge.Warning)
            {
                DrawExclamation(g, x, y, glyph, Ink);
            }
        }

        private static void Prepare(Graphics g)
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.PixelOffsetMode = PixelOffsetMode.HighQuality;
            g.InterpolationMode = InterpolationMode.HighQualityBicubic;
            g.CompositingQuality = CompositingQuality.HighQuality;
        }

        private static void DrawAvatar(Graphics g, Bitmap avatar, float cx, float cy, float radius, bool faded)
        {
            int size = (int)Math.Ceiling(radius * 2) + 2;
            using (Bitmap scaled = ScaleAvatar(avatar, size, faded))
            using (var brush = new TextureBrush(scaled, WrapMode.Clamp))
            {
                brush.TranslateTransform(cx - size / 2f, cy - size / 2f);
                g.FillEllipse(brush, cx - radius, cy - radius, radius * 2, radius * 2);
            }
        }

        private static Bitmap ScaleAvatar(Bitmap avatar, int size, bool faded)
        {
            var result = new Bitmap(size, size, PixelFormat.Format32bppPArgb);
            using (Graphics g = Graphics.FromImage(result))
            {
                Prepare(g);
                g.Clear(Color.Transparent);
                if (avatar == null)
                {
                    DrawPlaceholder(g, size);
                }
                else
                {
                    using (var attributes = new ImageAttributes())
                    {
                        attributes.SetWrapMode(WrapMode.TileFlipXY);
                        g.DrawImage(avatar, new Rectangle(0, 0, size, size), 0, 0, avatar.Width, avatar.Height, GraphicsUnit.Pixel, attributes);
                    }
                }
            }
            if (!faded)
            {
                return result;
            }
            var dim = new Bitmap(size, size, PixelFormat.Format32bppPArgb);
            using (Graphics g = Graphics.FromImage(dim))
            using (var attributes = new ImageAttributes())
            {
                g.Clear(Color.Transparent);
                var matrix = new ColorMatrix(new[]
                {
                    new[] { 0.299f, 0.299f, 0.299f, 0f, 0f },
                    new[] { 0.587f, 0.587f, 0.587f, 0f, 0f },
                    new[] { 0.114f, 0.114f, 0.114f, 0f, 0f },
                    new[] { 0f, 0f, 0f, 0.42f, 0f },
                    new[] { 0f, 0f, 0f, 0f, 1f }
                });
                attributes.SetColorMatrix(matrix);
                g.DrawImage(result, new Rectangle(0, 0, size, size), 0, 0, size, size, GraphicsUnit.Pixel, attributes);
            }
            result.Dispose();
            return dim;
        }

        // Used until the real avatar arrives: a blurple disc with a person.
        private static void DrawPlaceholder(Graphics g, int size)
        {
            using (var brush = new SolidBrush(Blurple))
            {
                g.FillRectangle(brush, 0, 0, size, size);
            }
            float s = size;
            using (var white = new SolidBrush(Color.FromArgb(235, 255, 255, 255)))
            {
                g.FillEllipse(white, s * 0.36f, s * 0.2f, s * 0.28f, s * 0.28f);
                g.FillEllipse(white, s * 0.22f, s * 0.54f, s * 0.56f, s * 0.5f);
            }
        }

        // Stroke width for a glyph of this size: thin at 100 % so the small shapes stay apart.
        private static float Stroke(float size)
        {
            return size < 20 ? 1.5f : (float)Math.Round(size * 0.12f);
        }

        private static float Gap(float size)
        {
            return Math.Max(1.25f, size * 0.09f);
        }

        private static float Px(float value)
        {
            return (float)Math.Round(value);
        }

        // Microphone, optionally struck through, in a box of 'size' around (x, y).
        public static void DrawMic(Graphics g, float x, float y, float size, Color color, bool slash, Color background)
        {
            x = Px(x);
            y = Px(y);
            float stroke = Stroke(size);
            float gap = Gap(size);
            float capHalf = Math.Max(1.5f, Px(size * 0.15f));
            float capTop = y - Px(size * 0.46f);
            float capBottom = y + Px(size * 0.06f);
            float arcR = capHalf + gap + stroke / 2f;
            float arcCy = capBottom - capHalf;
            float stemBottom = y + Px(size * 0.46f);
            using (var brush = new SolidBrush(color))
            using (var pen = new Pen(color, stroke))
            {
                using (GraphicsPath capsule = Rounded(x - capHalf, capTop, capHalf * 2, capBottom - capTop, capHalf))
                {
                    g.FillPath(brush, capsule);
                }
                pen.StartCap = LineCap.Round;
                pen.EndCap = LineCap.Round;
                float arm = Px(size * 0.08f);
                g.DrawLine(pen, x - arcR, arcCy - arm, x - arcR, arcCy);
                g.DrawLine(pen, x + arcR, arcCy - arm, x + arcR, arcCy);
                g.DrawArc(pen, x - arcR, arcCy - arcR, arcR * 2, arcR * 2, 0, 180);
                pen.StartCap = LineCap.Flat;
                g.DrawLine(pen, x, arcCy + arcR, x, stemBottom);
            }
            if (slash)
            {
                Slash(g, x, y, size, stroke, gap, color, background);
            }
        }

        public static void DrawHeadphones(Graphics g, float x, float y, float size, Color color, Color background)
        {
            x = Px(x);
            y = Px(y);
            float stroke = Stroke(size);
            float gap = Gap(size);
            float bandR = Px(size * 0.36f);
            float bandCy = y + Px(size * 0.06f);
            float cupW = Math.Max(stroke + 1.5f, Px(size * 0.2f));
            float cupTop = bandCy - stroke / 2f;
            float cupBottom = y + Px(size * 0.44f);
            float outer = bandR + stroke / 2f;
            using (var brush = new SolidBrush(color))
            using (var pen = new Pen(color, stroke))
            {
                g.DrawArc(pen, x - bandR, bandCy - bandR, bandR * 2, bandR * 2, 180, 180);
                using (GraphicsPath left = Rounded(x - outer, cupTop, cupW, cupBottom - cupTop, cupW * 0.4f))
                using (GraphicsPath right = Rounded(x + outer - cupW, cupTop, cupW, cupBottom - cupTop, cupW * 0.4f))
                {
                    g.FillPath(brush, left);
                    g.FillPath(brush, right);
                }
            }
            Slash(g, x, y, size, stroke, gap, color, background);
        }

        public static void DrawExclamation(Graphics g, float x, float y, float size, Color color)
        {
            x = Px(x);
            y = Px(y);
            float stroke = Math.Max(2f, Px(size * 0.18f));
            using (var pen = new Pen(color, stroke))
            using (var brush = new SolidBrush(color))
            {
                pen.StartCap = LineCap.Round;
                pen.EndCap = LineCap.Round;
                g.DrawLine(pen, x, y - Px(size * 0.34f), x, y + Px(size * 0.06f));
                float dot = stroke * 0.62f;
                float dotY = y + Px(size * 0.32f);
                g.FillEllipse(brush, x - dot, dotY - dot, dot * 2, dot * 2);
            }
        }

        // A diagonal line with a gap around it in the background colour, as on Discord's icons.
        private static void Slash(Graphics g, float x, float y, float size, float stroke, float gap, Color color, Color background)
        {
            float a = Px(size * 0.4f);
            using (var gapPen = new Pen(background, stroke + 2 * gap))
            using (var pen = new Pen(color, stroke))
            {
                pen.StartCap = LineCap.Round;
                pen.EndCap = LineCap.Round;
                gapPen.StartCap = LineCap.Flat;
                gapPen.EndCap = LineCap.Flat;
                g.DrawLine(gapPen, x - a, y - a, x + a, y + a);
                g.DrawLine(pen, x - a, y - a, x + a, y + a);
            }
        }

        public static GraphicsPath Rounded(float x, float y, float w, float h, float radius)
        {
            float d = Math.Min(radius * 2, Math.Min(w, h));
            var path = new GraphicsPath();
            path.AddArc(x, y, d, d, 180, 90);
            path.AddArc(x + w - d, y, d, d, 270, 90);
            path.AddArc(x + w - d, y + h - d, d, d, 0, 90);
            path.AddArc(x, y + h - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }

        // Makes a soft-edged round hole, so the badge sits in its own cut-out like Discord's status dots.
        private static void CutCircle(Bitmap bmp, float cx, float cy, float radius)
        {
            var rect = new Rectangle(0, 0, bmp.Width, bmp.Height);
            BitmapData data = bmp.LockBits(rect, ImageLockMode.ReadWrite, PixelFormat.Format32bppPArgb);
            try
            {
                int stride = data.Stride;
                var bytes = new byte[stride * bmp.Height];
                Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
                int x0 = Math.Max(0, (int)Math.Floor(cx - radius - 1));
                int x1 = Math.Min(bmp.Width - 1, (int)Math.Ceiling(cx + radius + 1));
                int y0 = Math.Max(0, (int)Math.Floor(cy - radius - 1));
                int y1 = Math.Min(bmp.Height - 1, (int)Math.Ceiling(cy + radius + 1));
                for (int py = y0; py <= y1; py++)
                {
                    for (int px = x0; px <= x1; px++)
                    {
                        double dx = px + 0.5 - cx;
                        double dy = py + 0.5 - cy;
                        double keep = Math.Sqrt(dx * dx + dy * dy) - radius + 0.5;
                        if (keep >= 1)
                        {
                            continue;
                        }
                        if (keep < 0)
                        {
                            keep = 0;
                        }
                        int i = py * stride + px * 4;
                        for (int k = 0; k < 4; k++)
                        {
                            bytes[i + k] = (byte)Math.Round(bytes[i + k] * keep);
                        }
                    }
                }
                Marshal.Copy(bytes, 0, data.Scan0, bytes.Length);
            }
            finally
            {
                bmp.UnlockBits(data);
            }
        }
    }
}
