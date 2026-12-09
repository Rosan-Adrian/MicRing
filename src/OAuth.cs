using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Text;

namespace MicRing
{
    internal sealed class OAuthException : Exception
    {
        public readonly string Error;

        public OAuthException(string error, string message)
            : base(message)
        {
            Error = error ?? "";
        }
    }

    // Swaps the code from Discord's AUTHORIZE for tokens, and refreshes them, at discord.com/api/oauth2/token.
    internal static class OAuth
    {
        // Only changed by the --session-test switch, to talk to tools\FakeDiscord instead of Discord.
        public static string TokenUrl = "https://discord.com/api/oauth2/token";

        public static void ExchangeCode(SecretStore secrets, string clientId, string code, string redirectUri)
        {
            var form = new Dictionary<string, string>();
            form["client_id"] = clientId;
            form["client_secret"] = secrets.ClientSecret;
            form["grant_type"] = "authorization_code";
            form["code"] = code;
            if (!string.IsNullOrEmpty(redirectUri))
            {
                form["redirect_uri"] = redirectUri;
            }
            try
            {
                Apply(secrets, Post(form));
            }
            catch (OAuthException ex)
            {
                // Codes from RPC are sometimes issued without a redirect URI; try once more without it.
                if (!form.ContainsKey("redirect_uri") || ex.Message.IndexOf("redirect", StringComparison.OrdinalIgnoreCase) < 0)
                {
                    throw;
                }
                Log.Write("Token exchange refused the redirect URI; trying without it.");
                form.Remove("redirect_uri");
                Apply(secrets, Post(form));
            }
        }

        public static void Refresh(SecretStore secrets, string clientId)
        {
            var form = new Dictionary<string, string>();
            form["client_id"] = clientId;
            form["client_secret"] = secrets.ClientSecret;
            form["grant_type"] = "refresh_token";
            form["refresh_token"] = secrets.RefreshToken;
            Apply(secrets, Post(form));
        }

        private static void Apply(SecretStore secrets, Dictionary<string, object> reply)
        {
            string access = Json.Str(reply, "access_token");
            if (string.IsNullOrEmpty(access))
            {
                throw new OAuthException("no_token", "Discord did not return an access token");
            }
            secrets.AccessToken = access;
            string refresh = Json.Str(reply, "refresh_token");
            if (!string.IsNullOrEmpty(refresh))
            {
                secrets.RefreshToken = refresh;
            }
            long seconds = Json.Long(reply, "expires_in", 604800);
            secrets.ExpiresUtc = DateTime.UtcNow.AddSeconds(seconds);
        }

        private static Dictionary<string, object> Post(Dictionary<string, string> form)
        {
            var body = new StringBuilder();
            foreach (KeyValuePair<string, string> pair in form)
            {
                if (body.Length > 0)
                {
                    body.Append('&');
                }
                body.Append(Uri.EscapeDataString(pair.Key)).Append('=').Append(Uri.EscapeDataString(pair.Value ?? ""));
            }
            byte[] bytes = Encoding.UTF8.GetBytes(body.ToString());

            var request = (HttpWebRequest)WebRequest.Create(TokenUrl);
            request.Method = "POST";
            request.ContentType = "application/x-www-form-urlencoded";
            request.Accept = "application/json";
            request.UserAgent = "MicRing/1.0";
            request.Timeout = 20000;
            request.ReadWriteTimeout = 20000;
            request.ContentLength = bytes.Length;
            try
            {
                using (Stream s = request.GetRequestStream())
                {
                    s.Write(bytes, 0, bytes.Length);
                }
                using (var response = (HttpWebResponse)request.GetResponse())
                using (var reader = new StreamReader(response.GetResponseStream(), Encoding.UTF8))
                {
                    return Json.Parse(reader.ReadToEnd()) ?? new Dictionary<string, object>();
                }
            }
            catch (WebException ex)
            {
                var response = ex.Response as HttpWebResponse;
                if (response == null)
                {
                    throw new OAuthException("network", ex.Message);
                }
                // Read everything we need from the response before it is disposed.
                int status = (int)response.StatusCode;
                string statusText = response.StatusDescription;
                string text;
                using (response)
                using (var reader = new StreamReader(response.GetResponseStream(), Encoding.UTF8))
                {
                    text = reader.ReadToEnd();
                }
                Dictionary<string, object> error = null;
                try
                {
                    error = Json.Parse(text);
                }
                catch (Exception)
                {
                    // Not JSON (for example a Cloudflare page).
                }
                string code = Json.Str(error, "error") ?? ("http_" + status);
                string description = Json.Str(error, "error_description") ?? Json.Str(error, "message") ?? ("HTTP " + status + " " + statusText);
                throw new OAuthException(code, code + ": " + description);
            }
        }
    }
}
