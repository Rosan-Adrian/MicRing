using System;
using System.Globalization;

namespace MicRing
{
    internal static class Lang
    {
        private const int GeoClassNation = 16;
        private const int GeoRomania = 200;

        public static bool Romanian;

        public static void Init(Settings settings)
        {
            if (settings.Language == "ro")
            {
                Romanian = true;
            }
            else if (settings.Language == "en")
            {
                Romanian = false;
            }
            else
            {
                Romanian = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "ro"
                    || CultureInfo.CurrentCulture.TwoLetterISOLanguageName == "ro"
                    || HomeIsRomania();
            }
        }

        public static string T(string english, string romanian)
        {
            return Romanian ? romanian : english;
        }

        private static bool HomeIsRomania()
        {
            try
            {
                return Native.GetUserGeoID(GeoClassNation) == GeoRomania;
            }
            catch (Exception)
            {
                return false;
            }
        }
    }
}
