using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Pipes;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

namespace MicRing.Tools
{
    // A stand-in for the Discord client and its token endpoint, for MicRing's --session-test.
    //   FakeDiscord <pipe name> <http port> <log file>
    // Session 1: no token yet -> AUTHORIZE, code -> token, then a scripted voice session, then the pipe closes.
    // Session 2: the saved token is refused (expired) -> MicRing must refresh it, then mute, then close.
    internal static class FakeDiscord
    {
        private const string Me = "123456789012345678";
        private const string Secret = "SSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSS";
        private static readonly object WriteGate = new object();
        private static readonly object LogGate = new object();
        private static StreamWriter log;
        private static NamedPipeServerStream pipe;
        private static readonly HashSet<string> Subs = new HashSet<string>();
        private static bool mute, deaf;
        private static string channel;
        private static int session;

        private static int Main(string[] args)
        {
            string pipeName = args[0];
            int port = int.Parse(args[1]);
            log = new StreamWriter(args[2], false, Encoding.UTF8);
            log.AutoFlush = true;
            var http = new Thread(() => HttpServer(port));
            http.IsBackground = true;
            http.Start();
            for (session = 1; session <= 2; session++)
            {
                try
                {
                    RunSession(pipeName);
                }
                catch (Exception ex)
                {
                    Log("session " + session + " error: " + ex.Message);
                }
            }
            Log("done");
            return 0;
        }

        private static void Log(string text)
        {
            lock (LogGate)
            {
                log.WriteLine(DateTime.Now.ToString("HH:mm:ss.fff") + " " + text);
            }
        }

        private static void RunSession(string pipeName)
        {
            Subs.Clear();
            mute = deaf = false;
            channel = null;
            using (pipe = new NamedPipeServerStream(pipeName + "0", PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous))
            {
                Log("session " + session + ": waiting");
                pipe.WaitForConnection();
                int op;
                Dictionary<string, object> hello = Read(out op);
                Log("handshake op=" + op + " v=" + hello["v"] + " client_id=" + hello["client_id"]);
                Send(1, Map("cmd", "DISPATCH", "evt", "READY", "nonce", null,
                    "data", Map("v", 1, "user", Map("id", Me, "username", "tester", "discriminator", "0", "avatar", null))));
                bool scriptStarted = false;
                while (true)
                {
                    Dictionary<string, object> msg;
                    try
                    {
                        msg = Read(out op);
                    }
                    catch (Exception)
                    {
                        Log("session " + session + ": pipe closed");
                        return;
                    }
                    if (op == 4)
                    {
                        Log("PONG received");
                        continue;
                    }
                    string cmd = (string)msg["cmd"];
                    object nonce = msg["nonce"];
                    var args = msg.ContainsKey("args") ? msg["args"] as Dictionary<string, object> : null;
                    string evt = msg.ContainsKey("evt") ? msg["evt"] as string : null;
                    Log("<- " + cmd + (evt != null ? " " + evt : "") + (args != null && args.ContainsKey("channel_id") ? " channel=" + args["channel_id"] : ""));
                    switch (cmd)
                    {
                        case "AUTHORIZE":
                            Log("   scopes=" + string.Join(",", Strings(args["scopes"])) + " client_id=" + args["client_id"]);
                            Thread.Sleep(300);
                            Reply(cmd, nonce, Map("code", "fakecode"));
                            break;
                        case "AUTHENTICATE":
                            string token = (string)args["access_token"];
                            bool good = session == 1 ? token == "tok1" : token == "tok2";
                            Log("   token " + (good ? "accepted" : "refused") + " (" + token + ")");
                            if (good)
                            {
                                Reply(cmd, nonce, Map("user", Map("id", Me, "username", "tester", "discriminator", "0", "avatar", null), "scopes", new[] { "rpc", "rpc.voice.read" }));
                            }
                            else
                            {
                                Send(1, Map("cmd", cmd, "evt", "ERROR", "nonce", nonce, "data", Map("code", 4009, "message", "Invalid access token")));
                            }
                            break;
                        case "SUBSCRIBE":
                        case "UNSUBSCRIBE":
                            string key = evt + (args != null && args.ContainsKey("channel_id") ? ":" + args["channel_id"] : "");
                            if (cmd == "SUBSCRIBE") Subs.Add(key); else Subs.Remove(key);
                            Send(1, Map("cmd", cmd, "evt", evt, "nonce", nonce, "data", Map("evt", evt)));
                            if (cmd == "SUBSCRIBE" && evt == "VOICE_CHANNEL_SELECT" && !scriptStarted)
                            {
                                scriptStarted = true;
                                var t = new Thread(session == 1 ? (ThreadStart)ScriptOne : ScriptTwo);
                                t.IsBackground = true;
                                t.Start();
                            }
                            break;
                        case "GET_VOICE_SETTINGS":
                            Reply(cmd, nonce, Map("mute", mute, "deaf", deaf, "input", Map("volume", 100)));
                            break;
                        case "GET_SELECTED_VOICE_CHANNEL":
                        case "GET_CHANNEL":
                            Reply(cmd, nonce, channel == null ? null : Map("id", channel, "name", "Lounge", "type", 2,
                                "voice_states", new object[]
                                {
                                    Map("user", Map("id", "999"), "voice_state", Map("mute", true, "deaf", false, "suppress", false)),
                                    Map("user", Map("id", Me), "voice_state", Map("mute", false, "deaf", false, "suppress", false))
                                }));
                            break;
                        default:
                            Send(1, Map("cmd", cmd, "evt", "ERROR", "nonce", nonce, "data", Map("code", 4002, "message", "Unknown command")));
                            break;
                    }
                }
            }
        }

        private static void ScriptOne()
        {
            Step(600, "join channel 555", () => { channel = "555"; Event("VOICE_CHANNEL_SELECT", Map("channel_id", "555", "guild_id", "1")); });
            Step(800, "someone else speaks", () => ChannelEvent("SPEAKING_START", Map("channel_id", "555", "user_id", "999")));
            Step(500, "I speak", () => ChannelEvent("SPEAKING_START", Map("channel_id", "555", "user_id", Me)));
            Step(700, "I stop", () => ChannelEvent("SPEAKING_STOP", Map("channel_id", "555", "user_id", Me)));
            Step(600, "self mute", () => { mute = true; Event("VOICE_SETTINGS_UPDATE", Map("mute", true, "deaf", false)); });
            Step(600, "self deafen", () => { deaf = true; Event("VOICE_SETTINGS_UPDATE", Map("mute", true, "deaf", true)); });
            Step(600, "undeafen + unmute", () => { mute = deaf = false; Event("VOICE_SETTINGS_UPDATE", Map("mute", false, "deaf", false)); });
            Step(600, "server mute", () => ChannelEvent("VOICE_STATE_UPDATE", Map("user", Map("id", Me), "voice_state", Map("mute", true, "deaf", false, "suppress", false))));
            Step(600, "server unmute", () => ChannelEvent("VOICE_STATE_UPDATE", Map("user", Map("id", Me), "voice_state", Map("mute", false, "deaf", false, "suppress", false))));
            Step(400, "ping", () => Send(3, Map("ping", 1)));
            Step(600, "leave channel", () => { channel = null; Event("VOICE_CHANNEL_SELECT", Map("channel_id", null, "guild_id", null)); });
            Step(700, "Discord quits", () => pipe.Dispose());
        }

        private static void ScriptTwo()
        {
            Step(800, "self mute (not in voice)", () => { mute = true; Event("VOICE_SETTINGS_UPDATE", Map("mute", true, "deaf", false)); });
            Step(800, "Discord quits", () => pipe.Dispose());
        }

        private static void Step(int waitMs, string what, Action action)
        {
            Thread.Sleep(waitMs);
            Log("== " + what);
            try
            {
                action();
            }
            catch (Exception ex)
            {
                Log("   step failed: " + ex.Message);
            }
        }

        private static void ChannelEvent(string evt, Dictionary<string, object> data)
        {
            if (!Subs.Contains(evt + ":555"))
            {
                Log("   (not subscribed to " + evt + ":555, not sent)");
                return;
            }
            Event(evt, data);
        }

        private static void Event(string evt, Dictionary<string, object> data)
        {
            Send(1, Map("cmd", "DISPATCH", "evt", evt, "nonce", null, "data", data));
        }

        private static void Reply(string cmd, object nonce, object data)
        {
            Send(1, Map("cmd", cmd, "evt", null, "nonce", nonce, "data", data));
        }

        private static void Send(int op, object payload)
        {
            byte[] body = Encoding.UTF8.GetBytes(new JavaScriptSerializer().Serialize(payload));
            var frame = new byte[8 + body.Length];
            BitConverter.GetBytes(op).CopyTo(frame, 0);
            BitConverter.GetBytes(body.Length).CopyTo(frame, 4);
            body.CopyTo(frame, 8);
            lock (WriteGate)
            {
                pipe.Write(frame, 0, frame.Length);
                pipe.Flush();
            }
        }

        private static Dictionary<string, object> Read(out int op)
        {
            var header = new byte[8];
            ReadExact(header);
            op = BitConverter.ToInt32(header, 0);
            var body = new byte[BitConverter.ToInt32(header, 4)];
            ReadExact(body);
            return (Dictionary<string, object>)new JavaScriptSerializer().DeserializeObject(Encoding.UTF8.GetString(body));
        }

        private static void ReadExact(byte[] buffer)
        {
            int done = 0;
            while (done < buffer.Length)
            {
                int n = pipe.Read(buffer, done, buffer.Length - done);
                if (n <= 0) throw new EndOfStreamException();
                done += n;
            }
        }

        private static IEnumerable<string> Strings(object value)
        {
            foreach (object o in (object[])value) yield return (string)o;
        }

        private static Dictionary<string, object> Map(params object[] pairs)
        {
            var d = new Dictionary<string, object>();
            for (int i = 0; i + 1 < pairs.Length; i += 2) d[(string)pairs[i]] = pairs[i + 1];
            return d;
        }

        private static void HttpServer(int port)
        {
            var listener = new TcpListener(IPAddress.Loopback, port);
            listener.Start();
            while (true)
            {
                using (TcpClient client = listener.AcceptTcpClient())
                using (NetworkStream stream = client.GetStream())
                {
                    var reader = new StreamReader(stream, Encoding.ASCII);
                    string requestLine = reader.ReadLine();
                    int length = 0;
                    string line;
                    while (!string.IsNullOrEmpty(line = reader.ReadLine()))
                    {
                        if (line.StartsWith("Content-Length:", StringComparison.OrdinalIgnoreCase)) length = int.Parse(line.Substring(15).Trim());
                    }
                    var buf = new char[length];
                    int got = 0;
                    while (got < length) got += reader.Read(buf, got, length - got);
                    var form = new Dictionary<string, string>();
                    foreach (string pair in new string(buf).Split('&'))
                    {
                        int eq = pair.IndexOf('=');
                        if (eq > 0) form[Uri.UnescapeDataString(pair.Substring(0, eq))] = Uri.UnescapeDataString(pair.Substring(eq + 1));
                    }
                    string grant = Get(form, "grant_type");
                    bool secretOk = Get(form, "client_secret") == Secret;
                    Log("HTTP " + requestLine + " grant=" + grant + " secret_ok=" + secretOk + " redirect_uri=" + (Get(form, "redirect_uri") ?? "(none)")
                        + " code=" + Get(form, "code") + " refresh=" + Get(form, "refresh_token"));
                    int status = 200;
                    string json;
                    if (!secretOk)
                    {
                        status = 401;
                        json = "{\"error\":\"invalid_client\"}";
                    }
                    else if (grant == "authorization_code" && Get(form, "code") == "fakecode")
                    {
                        json = "{\"access_token\":\"tok1\",\"token_type\":\"Bearer\",\"expires_in\":604800,\"refresh_token\":\"ref1\",\"scope\":\"rpc rpc.voice.read\"}";
                    }
                    else if (grant == "refresh_token" && Get(form, "refresh_token") == "ref1")
                    {
                        json = "{\"access_token\":\"tok2\",\"token_type\":\"Bearer\",\"expires_in\":604800,\"refresh_token\":\"ref2\",\"scope\":\"rpc rpc.voice.read\"}";
                    }
                    else
                    {
                        status = 400;
                        json = "{\"error\":\"invalid_grant\",\"error_description\":\"Invalid \\\"code\\\" in request.\"}";
                    }
                    byte[] body = Encoding.UTF8.GetBytes(json);
                    string head = "HTTP/1.1 " + status + (status == 200 ? " OK" : " Bad Request") + "\r\nContent-Type: application/json\r\nContent-Length: " + body.Length + "\r\nConnection: close\r\n\r\n";
                    byte[] headBytes = Encoding.ASCII.GetBytes(head);
                    stream.Write(headBytes, 0, headBytes.Length);
                    stream.Write(body, 0, body.Length);
                }
            }
        }

        private static string Get(Dictionary<string, string> form, string key)
        {
            string value;
            return form.TryGetValue(key, out value) ? value : null;
        }
    }
}
