using System;
using System.Collections.Generic;
using System.Globalization;
using System.Web.Script.Serialization;

namespace MicRing
{
    // Thin helpers over JavaScriptSerializer: objects come back as Dictionary<string, object>, arrays as object[].
    internal static class Json
    {
        public static string Write(object value)
        {
            var serializer = new JavaScriptSerializer();
            serializer.MaxJsonLength = int.MaxValue;
            return serializer.Serialize(value);
        }

        public static Dictionary<string, object> Parse(string text)
        {
            var serializer = new JavaScriptSerializer();
            serializer.MaxJsonLength = int.MaxValue;
            return serializer.DeserializeObject(text) as Dictionary<string, object>;
        }

        public static Dictionary<string, object> Obj(Dictionary<string, object> d, string key)
        {
            object value;
            if (d != null && d.TryGetValue(key, out value))
            {
                return value as Dictionary<string, object>;
            }
            return null;
        }

        public static object[] Arr(Dictionary<string, object> d, string key)
        {
            object value;
            if (d != null && d.TryGetValue(key, out value))
            {
                var array = value as object[];
                if (array != null)
                {
                    return array;
                }
                var list = value as System.Collections.ArrayList;
                if (list != null)
                {
                    return list.ToArray();
                }
            }
            return new object[0];
        }

        public static string Str(Dictionary<string, object> d, string key)
        {
            object value;
            if (d != null && d.TryGetValue(key, out value) && value != null)
            {
                return Convert.ToString(value, CultureInfo.InvariantCulture);
            }
            return null;
        }

        public static bool Bool(Dictionary<string, object> d, string key)
        {
            object value;
            if (d != null && d.TryGetValue(key, out value) && value is bool)
            {
                return (bool)value;
            }
            return false;
        }

        public static long Long(Dictionary<string, object> d, string key, long fallback)
        {
            object value;
            if (d != null && d.TryGetValue(key, out value) && value != null)
            {
                try
                {
                    return Convert.ToInt64(value, CultureInfo.InvariantCulture);
                }
                catch (Exception)
                {
                    return fallback;
                }
            }
            return fallback;
        }

        public static Dictionary<string, object> Map(params object[] pairs)
        {
            var d = new Dictionary<string, object>();
            for (int i = 0; i + 1 < pairs.Length; i += 2)
            {
                d[(string)pairs[i]] = pairs[i + 1];
            }
            return d;
        }
    }
}
