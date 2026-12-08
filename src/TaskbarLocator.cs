using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Windows.Automation;

namespace MicRing
{
    internal sealed class TrayAnchor
    {
        public IntPtr Taskbar;
        public int Left;            // left edge of the tray area (on a second monitor that is the clock itself)
        public Rectangle Clock;     // the clock button, Empty when not recognised
        public string Source = "";  // "uia" or "estimate"
    }

    // Finds each monitor's taskbar and, through UI Automation, where its clock / tray area starts.
    internal static class TaskbarLocator
    {
        public static List<IntPtr> AllTaskbars()
        {
            var list = new List<IntPtr>();
            foreach (string cls in new[] { "Shell_TrayWnd", "Shell_SecondaryTrayWnd" })
            {
                IntPtr h = IntPtr.Zero;
                while ((h = Native.FindWindowEx(IntPtr.Zero, h, cls, null)) != IntPtr.Zero)
                {
                    list.Add(h);
                }
            }
            return list;
        }

        public static IntPtr TaskbarOn(Rectangle monitor)
        {
            foreach (IntPtr h in AllTaskbars())
            {
                Rectangle r = Native.RectOf(h);
                var center = new Point(r.Left + r.Width / 2, r.Top + r.Height / 2);
                if (monitor.Contains(center))
                {
                    return h;
                }
            }
            return IntPtr.Zero;
        }

        public static bool IsMainTaskbar(IntPtr taskbar)
        {
            return taskbar != IntPtr.Zero && Native.ClassOf(taskbar) == "Shell_TrayWnd";
        }

        // When UI Automation finds nothing: Windows 11 puts the clock about 99 px (at 100 %) from the right
        // on a second monitor; on the main one the tray icons come first.
        public static TrayAnchor Estimate(IntPtr taskbar, Rectangle bar)
        {
            float scale = Math.Max(bar.Height, 1) / 48f;
            int fromRight = IsMainTaskbar(taskbar) ? 330 : 99;
            return new TrayAnchor { Taskbar = taskbar, Left = bar.Right - (int)Math.Round(fromRight * scale), Source = "estimate" };
        }

        // Asks UI Automation for the tray buttons (AutomationId "SystemTrayIcon") on the right half of the taskbar.
        public static TrayAnchor Find(IntPtr taskbar)
        {
            if (taskbar == IntPtr.Zero)
            {
                return null;
            }
            try
            {
                Rectangle bar = Native.RectOf(taskbar);
                int middle = bar.Left + bar.Width / 2;
                AutomationElement root = AutomationElement.FromHandle(taskbar);
                var condition = new PropertyCondition(AutomationElement.AutomationIdProperty, "SystemTrayIcon");
                AutomationElementCollection items = root.FindAll(TreeScope.Descendants, condition);
                int left = int.MaxValue;
                Rectangle clock = Rectangle.Empty;
                int best = 0;
                foreach (AutomationElement item in items)
                {
                    System.Windows.Rect b = item.Current.BoundingRectangle;
                    if (b.IsEmpty || b.Width < 1 || b.Height < 1)
                    {
                        continue;
                    }
                    var r = new Rectangle((int)Math.Round(b.X), (int)Math.Round(b.Y), (int)Math.Round(b.Width), (int)Math.Round(b.Height));
                    if (r.Left < middle || !bar.IntersectsWith(r))
                    {
                        continue;
                    }
                    left = Math.Min(left, r.Left);
                    int score = ClockScore(item.Current.Name, item.Current.ClassName);
                    if (score > best)
                    {
                        best = score;
                        clock = r;
                    }
                }
                if (left == int.MaxValue)
                {
                    return null;
                }
                return new TrayAnchor { Taskbar = taskbar, Left = left, Clock = clock, Source = "uia" };
            }
            catch (Exception ex)
            {
                Log.Write("UI Automation could not read the taskbar: " + ex.Message);
                return null;
            }
        }

        private static int ClockScore(string name, string className)
        {
            name = (name ?? "").Replace("‎", "").Replace("‏", "");
            int score = 0;
            DateTime now = DateTime.Now;
            foreach (DateTime t in new[] { now, now.AddMinutes(-1) })
            {
                foreach (string format in new[] { "h:mm", "H:mm" })
                {
                    if (name.Contains(t.ToString(format, CultureInfo.InvariantCulture)))
                    {
                        score = 4;
                    }
                }
            }
            if (name.StartsWith("Clock", StringComparison.OrdinalIgnoreCase) || name.StartsWith("Ceas", StringComparison.OrdinalIgnoreCase))
            {
                score += 2;
            }
            if (className != null && className.EndsWith("OmniButtonLeft", StringComparison.Ordinal))
            {
                score += 1;
            }
            return score;
        }
    }
}
