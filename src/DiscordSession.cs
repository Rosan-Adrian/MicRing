using System;
using System.Collections.Generic;
using System.IO;
using System.Threading;

namespace MicRing
{
    internal enum LinkState
    {
        NeedsSetup,          // no Client ID / Client Secret yet
        Offline,             // Discord closed, or no pipe
        Connecting,
        WaitingForAuthorize, // Discord shows its Authorize window
        NeedsAuthorize,      // refused or failed; the user has to ask again from the menu
        Error,
        Ready
    }

    internal sealed class VoiceSnapshot
    {
        public LinkState Link = LinkState.Offline;
        public string Message = "";
        public string UserId = "";
        public string Username = "";
        public string AvatarHash = "";
        public string Discriminator = "";
        public bool InVoice;
        public bool SelfMute;
        public bool SelfDeaf;
        public bool ServerMute;
        public bool ServerDeaf;
        public bool Suppress;
        public bool Speaking;

        public bool Deafened
        {
            get { return SelfDeaf || ServerDeaf; }
        }

        // Deafened always means muted too, as in Discord.
        public bool Muted
        {
            get { return SelfMute || ServerMute || Suppress || Deafened; }
        }

        public VoiceSnapshot Clone()
        {
            return (VoiceSnapshot)MemberwiseClone();
        }
    }

    internal sealed class RpcErrorException : Exception
    {
        public readonly int Code;

        public RpcErrorException(string command, int code, string message)
            : base(command + " " + code + ": " + message)
        {
            Code = code;
        }
    }

    internal sealed class RpcClosedException : Exception
    {
        public readonly int Code;

        public RpcClosedException(int code, string message)
            : base("Discord closed the RPC connection (" + code + ": " + message + ")")
        {
            Code = code;
        }
    }

    // Talks to the Discord client over local RPC on its own thread:
    // handshake, AUTHORIZE / token / AUTHENTICATE, then voice settings, the selected channel and speaking events.
    internal sealed class DiscordSession : IDisposable
    {
        private const int RequestTimeoutMs = 10000;
        private const int AuthorizeTimeoutMs = 5 * 60 * 1000;
        private const int CloseInvalidClientId = 4000;
        private const int CloseTokenRevoked = 4003;
        private static readonly string[] Scopes = { "rpc", "rpc.voice.read" };
        private static readonly string[] ChannelEvents = { "SPEAKING_START", "SPEAKING_STOP", "VOICE_STATE_CREATE", "VOICE_STATE_UPDATE" };

        private readonly Settings settings;
        private readonly object gate = new object();
        private readonly AutoResetEvent wake = new AutoResetEvent(false);
        private readonly Queue<IpcFrame> deferred = new Queue<IpcFrame>();
        private readonly VoiceSnapshot state = new VoiceSnapshot();
        private Thread thread;
        private IpcConnection conn;
        private SecretStore secrets;
        private string channelId;
        private volatile bool stopping;
        private volatile bool kicked;
        private volatile bool authorizeRequested;
        private bool autoAuthorizeUsed;

        public event Action<VoiceSnapshot> Changed;
        public event Action<string, string, string> UserSeen; // user id, avatar hash, discriminator

        public DiscordSession(Settings settings)
        {
            this.settings = settings;
        }

        public VoiceSnapshot Snapshot
        {
            get
            {
                lock (gate)
                {
                    return state.Clone();
                }
            }
        }

        public void Start()
        {
            thread = new Thread(Run);
            thread.IsBackground = true;
            thread.Name = "MicRing Discord";
            thread.Start();
        }

        // Asks Discord for a fresh authorization (shows Discord's Authorize window).
        public void Reauthorize()
        {
            authorizeRequested = true;
            Kick();
        }

        // Reconnects, for example after the Client ID or secret changed.
        public void Restart()
        {
            Kick();
        }

        public void Dispose()
        {
            stopping = true;
            Kick();
            if (thread != null)
            {
                thread.Join(1500);
            }
        }

        private void Kick()
        {
            kicked = true;
            lock (gate)
            {
                if (conn != null)
                {
                    conn.Dispose();
                }
            }
            wake.Set();
        }

        private static string T(string english, string romanian)
        {
            return Lang.T(english, romanian);
        }

        private void Run()
        {
            while (!stopping)
            {
                int waitMs;
                try
                {
                    waitMs = RunOnce();
                }
                catch (RpcClosedException ex)
                {
                    Log.Write(ex.Message);
                    if (ex.Code == CloseInvalidClientId)
                    {
                        Reset(LinkState.Error, T("Discord does not know this Client ID. Right-click → Discord app.",
                            "Discord nu recunoaște Client ID-ul. Clic dreapta → Aplicația Discord."));
                        waitMs = Timeout.Infinite;
                    }
                    else
                    {
                        if (ex.Code == CloseTokenRevoked && secrets != null)
                        {
                            secrets.ForgetTokens();
                            TrySaveSecrets();
                        }
                        Reset(LinkState.Offline, T("Discord closed the connection", "Discord a închis conexiunea"));
                        waitMs = 3000;
                    }
                }
                catch (Exception ex)
                {
                    if (kicked || stopping)
                    {
                        waitMs = 0;
                    }
                    else if (ex is IOException || ex is ObjectDisposedException)
                    {
                        Log.Write("Lost Discord: " + ex.Message);
                        Reset(LinkState.Offline, T("Discord is not running", "Discord nu rulează"));
                        waitMs = 3000;
                    }
                    else
                    {
                        Log.Write("Session error: " + ex);
                        Reset(LinkState.Error, ex.Message);
                        waitMs = 10000;
                    }
                }
                finally
                {
                    lock (gate)
                    {
                        if (conn != null)
                        {
                            conn.Dispose();
                            conn = null;
                        }
                    }
                }
                if (stopping)
                {
                    break;
                }
                wake.WaitOne(waitMs);
            }
        }

        // One connection from start to end. Returns how long to wait before the next try.
        private int RunOnce()
        {
            kicked = false;
            deferred.Clear();
            channelId = null;
            string clientId = (settings.ClientId ?? "").Trim();
            secrets = SecretStore.Load();
            if (clientId.Length == 0 || secrets.ClientSecret.Length == 0)
            {
                Reset(LinkState.NeedsSetup, T("Set up your Discord app: right-click → Discord app",
                    "Configurează aplicația Discord: clic dreapta → Aplicația Discord"));
                return Timeout.Infinite;
            }

            IpcConnection c = IpcConnection.Open();
            if (c == null)
            {
                Reset(LinkState.Offline, T("Discord is not running", "Discord nu rulează"));
                return 3000;
            }
            lock (gate)
            {
                conn = c;
            }
            if (kicked || stopping)
            {
                return 0;
            }
            Log.Write("Connected to " + c.PipeName);
            Publish(s => { s.Link = LinkState.Connecting; s.Message = T("Connecting to Discord…", "Mă conectez la Discord…"); });

            c.Send(IpcFrame.OpHandshake, Json.Map("v", 1, "client_id", clientId));
            IpcFrame ready = Next(RequestTimeoutMs);
            if (ready == null)
            {
                throw new TimeoutException("Discord did not answer the handshake");
            }
            if (Json.Str(ready.Data, "evt") != "READY")
            {
                Log.Write("Unexpected first frame: " + Json.Str(ready.Data, "cmd") + " " + Json.Str(ready.Data, "evt"));
            }
            TakeUser(Json.Obj(Json.Obj(ready.Data, "data"), "user"));

            if (!Authenticate(clientId))
            {
                return Timeout.Infinite;
            }

            Subscribe("VOICE_SETTINGS_UPDATE", null);
            Subscribe("VOICE_CHANNEL_SELECT", null);
            ApplyVoiceSettings(Data(Request("GET_VOICE_SETTINGS", null, null, RequestTimeoutMs)));
            ApplyChannel(Data(Request("GET_SELECTED_VOICE_CHANNEL", null, null, RequestTimeoutMs)));
            Publish(s => { s.Link = LinkState.Ready; s.Message = ""; });
            Log.Write("Ready");

            while (!stopping)
            {
                IpcFrame f = Next(1000);
                if (f != null)
                {
                    Handle(f);
                }
            }
            return 0;
        }

        private bool Authenticate(string clientId)
        {
            bool force = authorizeRequested;
            authorizeRequested = false;

            if (!force && secrets.HasToken)
            {
                if (secrets.RefreshToken.Length > 0 && secrets.ExpiresUtc < DateTime.UtcNow.AddDays(1))
                {
                    TryRefresh(clientId);
                }
                if (secrets.HasToken && TryAuthenticate())
                {
                    return true;
                }
                if (secrets.RefreshToken.Length > 0 && TryRefresh(clientId) && TryAuthenticate())
                {
                    return true;
                }
            }

            // Discord's Authorize window pops up by itself only once per run; after that the user asks for it.
            if (!force && autoAuthorizeUsed)
            {
                Reset(LinkState.NeedsAuthorize, T("Not authorized. Right-click → Authorize again",
                    "Neautorizat. Clic dreapta → Reautorizează în Discord"));
                return false;
            }
            autoAuthorizeUsed = true;

            Publish(s => { s.Link = LinkState.WaitingForAuthorize; s.Message = T("Click Authorize in Discord", "Apasă Authorize în Discord"); });
            Log.Write("Asking Discord for authorization");
            string code;
            try
            {
                Dictionary<string, object> reply = Request("AUTHORIZE", Json.Map("client_id", clientId, "scopes", Scopes), null, AuthorizeTimeoutMs);
                code = Json.Str(Data(reply), "code");
            }
            catch (RpcErrorException ex)
            {
                Log.Write("AUTHORIZE refused: " + ex.Message);
                if (ex.Message.IndexOf("redirect_uri", StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    // Discord needs exactly one redirect on the application to authorize over RPC.
                    Reset(LinkState.NeedsAuthorize, T("Add the redirect http://localhost to your Discord app (OAuth2 → Redirects), then right-click → Authorize again",
                        "Adaugă redirect-ul http://localhost în aplicația ta Discord (OAuth2 → Redirects), apoi clic dreapta → Reautorizează în Discord"));
                    return false;
                }
                Reset(LinkState.NeedsAuthorize, T("Authorization failed: ", "Autorizarea a eșuat: ") + ex.Message);
                return false;
            }
            catch (TimeoutException)
            {
                Reset(LinkState.NeedsAuthorize, T("No answer in Discord. Right-click → Authorize again",
                    "Niciun răspuns în Discord. Clic dreapta → Reautorizează în Discord"));
                return false;
            }
            if (string.IsNullOrEmpty(code))
            {
                throw new InvalidDataException("Discord sent no authorization code");
            }

            try
            {
                OAuth.ExchangeCode(secrets, clientId, code, settings.RedirectUri);
            }
            catch (OAuthException ex)
            {
                Log.Write("Token exchange failed: " + ex.Message);
                if (ex.Error == "invalid_client")
                {
                    Reset(LinkState.NeedsAuthorize, T("Discord does not accept the Client Secret. Right-click → Discord app (Client ID / Secret)… and paste it again",
                        "Discord nu acceptă Client Secret-ul. Clic dreapta → Aplicația Discord (Client ID / Secret)… și pune-l din nou"));
                    return false;
                }
                Reset(LinkState.NeedsAuthorize, T("Discord refused the token exchange (check the Client Secret and the redirect http://localhost): ",
                    "Discord a refuzat schimbul de token (verifică Client Secret și redirect-ul http://localhost): ") + ex.Message);
                return false;
            }
            TrySaveSecrets();
            Log.Write("Got a token, valid until " + secrets.ExpiresUtc.ToString("u"));

            if (!TryAuthenticate())
            {
                Reset(LinkState.NeedsAuthorize, T("Discord did not accept the new token", "Discord nu a acceptat token-ul nou"));
                return false;
            }
            return true;
        }

        private bool TryAuthenticate()
        {
            try
            {
                Dictionary<string, object> reply = Request("AUTHENTICATE", Json.Map("access_token", secrets.AccessToken), null, RequestTimeoutMs);
                TakeUser(Json.Obj(Data(reply), "user"));
                Log.Write("Authenticated");
                return true;
            }
            catch (RpcErrorException ex)
            {
                Log.Write("AUTHENTICATE refused: " + ex.Message);
                return false;
            }
        }

        private bool TryRefresh(string clientId)
        {
            try
            {
                OAuth.Refresh(secrets, clientId);
                TrySaveSecrets();
                Log.Write("Token refreshed, valid until " + secrets.ExpiresUtc.ToString("u"));
                return true;
            }
            catch (OAuthException ex)
            {
                Log.Write("Token refresh failed: " + ex.Message);
                if (ex.Error != "network")
                {
                    secrets.ForgetTokens();
                    TrySaveSecrets();
                }
                return false;
            }
        }

        private void TrySaveSecrets()
        {
            try
            {
                secrets.Save();
            }
            catch (Exception ex)
            {
                Log.Write("Could not save secrets: " + ex.Message);
            }
        }

        private void Handle(IpcFrame f)
        {
            if (f.Op != IpcFrame.OpFrame || Json.Str(f.Data, "cmd") != "DISPATCH")
            {
                return;
            }
            string evt = Json.Str(f.Data, "evt");
            Dictionary<string, object> data = Data(f.Data);
            try
            {
                switch (evt)
                {
                    case "VOICE_SETTINGS_UPDATE":
                        ApplyVoiceSettings(data);
                        break;
                    case "VOICE_CHANNEL_SELECT":
                        string id = Json.Str(data, "channel_id");
                        if (id != channelId)
                        {
                            Dictionary<string, object> channel = null;
                            if (id != null)
                            {
                                channel = Data(Request("GET_SELECTED_VOICE_CHANNEL", null, null, RequestTimeoutMs));
                                if (channel == null)
                                {
                                    channel = Data(Request("GET_CHANNEL", Json.Map("channel_id", id), null, RequestTimeoutMs));
                                }
                            }
                            ApplyChannel(channel);
                        }
                        break;
                    case "SPEAKING_START":
                    case "SPEAKING_STOP":
                        if (Json.Str(data, "user_id") == Snapshot.UserId)
                        {
                            bool on = evt == "SPEAKING_START";
                            Publish(s => s.Speaking = on && !s.Muted);
                        }
                        break;
                    case "VOICE_STATE_CREATE":
                    case "VOICE_STATE_UPDATE":
                        ApplyVoiceState(data);
                        break;
                }
            }
            catch (RpcErrorException ex)
            {
                Log.Write("While handling " + evt + ": " + ex.Message);
            }
        }

        private void ApplyVoiceSettings(Dictionary<string, object> data)
        {
            if (data == null || !data.ContainsKey("mute"))
            {
                return;
            }
            bool mute = Json.Bool(data, "mute");
            bool deaf = Json.Bool(data, "deaf");
            Publish(s =>
            {
                s.SelfMute = mute;
                s.SelfDeaf = deaf;
                if (s.Muted)
                {
                    s.Speaking = false;
                }
            });
        }

        private void ApplyChannel(Dictionary<string, object> channel)
        {
            string id = Json.Str(channel, "id");
            if (channelId != null && channelId != id)
            {
                foreach (string evt in ChannelEvents)
                {
                    TryCommand("UNSUBSCRIBE", evt, channelId);
                }
            }
            if (id != null && id != channelId)
            {
                foreach (string evt in ChannelEvents)
                {
                    TryCommand("SUBSCRIBE", evt, id);
                }
            }
            channelId = id;

            string me = Snapshot.UserId;
            bool serverMute = false, serverDeaf = false, suppress = false;
            foreach (object item in Json.Arr(channel, "voice_states"))
            {
                var entry = item as Dictionary<string, object>;
                if (Json.Str(Json.Obj(entry, "user"), "id") == me)
                {
                    Dictionary<string, object> vs = Json.Obj(entry, "voice_state");
                    serverMute = Json.Bool(vs, "mute");
                    serverDeaf = Json.Bool(vs, "deaf");
                    suppress = Json.Bool(vs, "suppress");
                }
            }
            Publish(s =>
            {
                s.InVoice = id != null;
                s.ServerMute = serverMute;
                s.ServerDeaf = serverDeaf;
                s.Suppress = suppress;
                s.Speaking = false;
            });
            Log.Write(id != null ? "In a voice channel" : "Not in a voice channel");
        }

        private void ApplyVoiceState(Dictionary<string, object> data)
        {
            if (Json.Str(Json.Obj(data, "user"), "id") != Snapshot.UserId)
            {
                return;
            }
            Dictionary<string, object> vs = Json.Obj(data, "voice_state");
            if (vs == null)
            {
                return;
            }
            bool serverMute = Json.Bool(vs, "mute");
            bool serverDeaf = Json.Bool(vs, "deaf");
            bool suppress = Json.Bool(vs, "suppress");
            Publish(s =>
            {
                s.ServerMute = serverMute;
                s.ServerDeaf = serverDeaf;
                s.Suppress = suppress;
                if (s.Muted)
                {
                    s.Speaking = false;
                }
            });
        }

        private void Subscribe(string evt, string channel)
        {
            TryCommand("SUBSCRIBE", evt, channel);
        }

        private void TryCommand(string cmd, string evt, string channel)
        {
            try
            {
                Dictionary<string, object> args = channel != null ? Json.Map("channel_id", channel) : null;
                Request(cmd, args, evt, RequestTimeoutMs);
            }
            catch (RpcErrorException ex)
            {
                Log.Write(cmd + " " + evt + " failed: " + ex.Message);
            }
        }

        private void TakeUser(Dictionary<string, object> user)
        {
            string id = Json.Str(user, "id");
            if (string.IsNullOrEmpty(id))
            {
                return;
            }
            string hash = Json.Str(user, "avatar") ?? "";
            string disc = Json.Str(user, "discriminator") ?? "";
            string name = Json.Str(user, "global_name") ?? Json.Str(user, "username") ?? "";
            bool changed = false;
            Publish(s =>
            {
                changed = s.UserId != id || s.AvatarHash != hash;
                s.UserId = id;
                s.AvatarHash = hash;
                s.Discriminator = disc;
                s.Username = name;
            });
            var handler = UserSeen;
            if (changed && handler != null)
            {
                handler(id, hash, disc);
            }
        }

        private Dictionary<string, object> Request(string cmd, Dictionary<string, object> args, string evt, int timeoutMs)
        {
            string nonce = Guid.NewGuid().ToString();
            Dictionary<string, object> payload = Json.Map("cmd", cmd, "args", args ?? new Dictionary<string, object>(), "nonce", nonce);
            if (evt != null)
            {
                payload["evt"] = evt;
            }
            conn.Send(IpcFrame.OpFrame, payload);
            DateTime deadline = DateTime.UtcNow.AddMilliseconds(timeoutMs);
            while (true)
            {
                if (stopping || kicked)
                {
                    throw new OperationCanceledException();
                }
                int left = (int)(deadline - DateTime.UtcNow).TotalMilliseconds;
                if (left <= 0)
                {
                    throw new TimeoutException("Discord did not answer " + cmd);
                }
                IpcFrame f = conn.Take(Math.Min(left, 1000));
                if (f == null)
                {
                    continue;
                }
                CheckClosed(f);
                if (Json.Str(f.Data, "nonce") == nonce)
                {
                    if (Json.Str(f.Data, "evt") == "ERROR")
                    {
                        Dictionary<string, object> error = Data(f.Data);
                        throw new RpcErrorException(cmd, (int)Json.Long(error, "code", 0), Json.Str(error, "message") ?? "error");
                    }
                    return f.Data;
                }
                deferred.Enqueue(f);
            }
        }

        // Next frame: first the ones queued while waiting for an answer, then the pipe.
        private IpcFrame Next(int timeoutMs)
        {
            IpcFrame f = deferred.Count > 0 ? deferred.Dequeue() : conn.Take(timeoutMs);
            if (f != null)
            {
                CheckClosed(f);
            }
            return f;
        }

        private static void CheckClosed(IpcFrame f)
        {
            if (f.Op == IpcFrame.OpPipeClosed)
            {
                throw new IOException("Discord closed the pipe");
            }
            if (f.Op == IpcFrame.OpClose)
            {
                throw new RpcClosedException((int)Json.Long(f.Data, "code", 0), Json.Str(f.Data, "message") ?? "closed");
            }
        }

        private static Dictionary<string, object> Data(Dictionary<string, object> payload)
        {
            return Json.Obj(payload, "data");
        }

        private void Reset(LinkState link, string message)
        {
            channelId = null;
            Publish(s =>
            {
                s.Link = link;
                s.Message = message;
                s.InVoice = false;
                s.SelfMute = false;
                s.SelfDeaf = false;
                s.ServerMute = false;
                s.ServerDeaf = false;
                s.Suppress = false;
                s.Speaking = false;
            });
        }

        private void Publish(Action<VoiceSnapshot> change)
        {
            VoiceSnapshot copy;
            lock (gate)
            {
                change(state);
                copy = state.Clone();
            }
            var handler = Changed;
            if (handler != null)
            {
                handler(copy);
            }
        }
    }
}
