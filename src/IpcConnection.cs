using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace MicRing
{
    internal sealed class IpcFrame
    {
        public const int OpHandshake = 0, OpFrame = 1, OpClose = 2, OpPing = 3, OpPong = 4;
        public const int OpPipeClosed = -1;

        public int Op;
        public Dictionary<string, object> Data;
    }

    // One connection to Discord's local RPC pipe (\\.\pipe\discord-ipc-N).
    // Each frame is [opcode int32 LE][length int32 LE][UTF-8 JSON]. A reader thread queues
    // incoming frames and answers PINGs; everything else is read with Take().
    internal sealed class IpcConnection : IDisposable
    {
        private const int ErrorFileNotFound = 2;

        // Only changed by the --session-test switch, to talk to tools\FakeDiscord instead of Discord.
        public static string PipePrefix = "discord-ipc-";
        private const int MaxFrame = 16 * 1024 * 1024;

        private readonly NamedPipeClientStream pipe;
        private readonly BlockingCollection<IpcFrame> inbox = new BlockingCollection<IpcFrame>();
        private readonly object writeGate = new object();
        private readonly Thread reader;
        private volatile bool disposed;

        public readonly string PipeName;

        private IpcConnection(NamedPipeClientStream pipe, string name)
        {
            this.pipe = pipe;
            PipeName = name;
            reader = new Thread(ReadLoop);
            reader.IsBackground = true;
            reader.Name = "MicRing IPC reader";
            reader.Start();
        }

        // Returns null when no Discord pipe is there (Discord closed).
        public static IpcConnection Open()
        {
            for (int i = 0; i < 10; i++)
            {
                string name = PipePrefix + i;
                if (!Native.WaitNamedPipe(@"\\.\pipe\" + name, 1) && Marshal.GetLastWin32Error() == ErrorFileNotFound)
                {
                    continue;
                }
                var pipe = new NamedPipeClientStream(".", name, PipeDirection.InOut, PipeOptions.Asynchronous);
                try
                {
                    pipe.Connect(1000);
                    return new IpcConnection(pipe, name);
                }
                catch (Exception)
                {
                    pipe.Dispose();
                }
            }
            return null;
        }

        public void Send(int op, object payload)
        {
            SendRaw(op, Encoding.UTF8.GetBytes(Json.Write(payload)));
        }

        private void SendRaw(int op, byte[] body)
        {
            var frame = new byte[8 + body.Length];
            BitConverter.GetBytes(op).CopyTo(frame, 0);
            BitConverter.GetBytes(body.Length).CopyTo(frame, 4);
            body.CopyTo(frame, 8);
            lock (writeGate)
            {
                pipe.Write(frame, 0, frame.Length);
                pipe.Flush();
            }
        }

        // Next frame, or null after timeoutMs. A closed pipe gives a frame with Op = OpPipeClosed.
        public IpcFrame Take(int timeoutMs)
        {
            IpcFrame frame;
            return inbox.TryTake(out frame, timeoutMs) ? frame : null;
        }

        private void ReadLoop()
        {
            try
            {
                var header = new byte[8];
                while (!disposed)
                {
                    ReadExact(header, 8);
                    int op = BitConverter.ToInt32(header, 0);
                    int length = BitConverter.ToInt32(header, 4);
                    if (length < 0 || length > MaxFrame)
                    {
                        throw new InvalidDataException("Bad frame length " + length);
                    }
                    var body = new byte[length];
                    ReadExact(body, length);
                    if (op == IpcFrame.OpPing)
                    {
                        SendRaw(IpcFrame.OpPong, body);
                        continue;
                    }
                    Dictionary<string, object> data = null;
                    try
                    {
                        data = Json.Parse(Encoding.UTF8.GetString(body));
                    }
                    catch (Exception ex)
                    {
                        Log.Write("Unreadable frame from Discord: " + ex.Message);
                    }
                    inbox.Add(new IpcFrame { Op = op, Data = data });
                }
            }
            catch (Exception ex)
            {
                if (!disposed)
                {
                    Log.Write("Discord pipe closed: " + ex.GetType().Name + " " + ex.Message);
                }
            }
            finally
            {
                try
                {
                    inbox.Add(new IpcFrame { Op = IpcFrame.OpPipeClosed });
                }
                catch (Exception)
                {
                    // Already disposed.
                }
            }
        }

        private void ReadExact(byte[] buffer, int count)
        {
            int done = 0;
            while (done < count)
            {
                int n = pipe.Read(buffer, done, count - done);
                if (n <= 0)
                {
                    throw new EndOfStreamException("Discord closed the pipe");
                }
                done += n;
            }
        }

        public void Dispose()
        {
            if (disposed)
            {
                return;
            }
            disposed = true;
            try
            {
                pipe.Dispose();
            }
            catch (Exception)
            {
                // Closing a broken pipe can throw; nothing to do about it.
            }
        }
    }
}
