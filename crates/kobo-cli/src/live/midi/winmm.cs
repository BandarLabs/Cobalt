// Windows PowerShell compiles this fixed bridge with the installed framework.
// Never play to an external MIDI output. The default audio device gets PCM.
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

public static class CobaltMidi {
    const int Block = 960; // 10 ms of mono 48 kHz signed 16-bit PCM
    const int Buffers = 3;
    const int ProductChars = 32;
    const int WaveHeaderSize = 48; // WAVEHDR on the x64 Windows release target

    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    struct Caps {
        public ushort manufacturer, product;
        public uint version;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst=ProductChars)] public string name;
        public uint support;
    }

    [StructLayout(LayoutKind.Sequential, Pack=2)]
    struct Format {
        public ushort tag, channels;
        public uint rate, bytes;
        public ushort align, bits, extra;
    }

    delegate void Incoming(IntPtr handle, uint message, UIntPtr instance, UIntPtr data, UIntPtr time);
    [DllImport("winmm.dll")] static extern uint midiInGetNumDevs();
    [DllImport("winmm.dll")] static extern uint midiInGetDevCapsW(UIntPtr id, out Caps caps, uint size);
    [DllImport("winmm.dll")] static extern uint midiInOpen(out IntPtr port, uint id, Incoming callback, UIntPtr state, uint flags);
    [DllImport("winmm.dll")] static extern uint midiInStart(IntPtr port);
    [DllImport("winmm.dll")] static extern uint midiInStop(IntPtr port);
    [DllImport("winmm.dll")] static extern uint midiInClose(IntPtr port);
    [DllImport("winmm.dll")] static extern uint waveOutOpen(out IntPtr device, uint id, ref Format format, IntPtr wake, UIntPtr state, uint flags);
    [DllImport("winmm.dll")] static extern uint waveOutPrepareHeader(IntPtr device, IntPtr header, uint size);
    [DllImport("winmm.dll")] static extern uint waveOutUnprepareHeader(IntPtr device, IntPtr header, uint size);
    [DllImport("winmm.dll")] static extern uint waveOutWrite(IntPtr device, IntPtr header, uint size);
    [DllImport("winmm.dll")] static extern uint waveOutReset(IntPtr device);
    [DllImport("winmm.dll")] static extern uint waveOutClose(IntPtr device);

    static readonly BlockingCollection<uint> notes = new BlockingCollection<uint>(128);
    static volatile bool overflow;
    static void Receive(IntPtr handle, uint message, UIntPtr state, UIntPtr data, UIntPtr time) {
        // Never call multimedia APIs or wait for a pipe from the MIDI callback.
        if (message == 0x3c3 && !notes.TryAdd((uint)data.ToUInt64())) overflow = true;
    }

    static void Check(uint code, string operation) {
        if (code != 0) throw new IOException(operation + " failed (WinMM " + code + ").");
    }

    static int Reader() {
        int found = -1;
        uint count = midiInGetNumDevs();
        for (uint i = 0; i < count; i++) {
            Caps caps;
            if (midiInGetDevCapsW((UIntPtr)i, out caps, (uint)Marshal.SizeOf(typeof(Caps))) != 0) continue;
            string name = caps.name;
            if (name != "Kobo reader" && !name.StartsWith("Cobalt on ", StringComparison.Ordinal)) continue;
            if (found >= 0) throw new IOException("Connect just one Cobalt reader to play.");
            found = (int)i;
        }
        return found;
    }

    public static void Run() {
        if (IntPtr.Size != 8) throw new PlatformNotSupportedException("Use 64-bit Windows PowerShell.");
        int id;
        while ((id = Reader()) < 0) Thread.Sleep(400);
        Incoming callback = Receive;
        IntPtr port;
        Check(midiInOpen(out port, (uint)id, callback, UIntPtr.Zero, 0x30000), "Opening the reader");
        try {
            Check(midiInStart(port), "Listening for MIDI");
            Console.Error.WriteLine("Listening to the Cobalt reader.");
            // The keyboard alone also exposes MIDI. Wait for MIDI activity.
            for (int idle = 0; notes.Count == 0; idle++) {
                if (idle % 40 == 0 && Reader() != id) return;
                Thread.Sleep(10);
            }
            using (var wake = new AutoResetEvent(false)) {
                var format = new Format { tag=1, channels=1, rate=48000, bytes=96000, align=2, bits=16 };
                IntPtr device;
                Check(waveOutOpen(out device, uint.MaxValue, ref format,
                    wake.SafeWaitHandle.DangerousGetHandle(), UIntPtr.Zero, 0x50000), "Opening the audio output");
                try { Play(id, device, wake); }
                finally { waveOutClose(device); }
            }
        } finally {
            midiInStop(port);
            midiInClose(port);
            GC.KeepAlive(callback);
        }
    }

    static void Play(int id, IntPtr device, AutoResetEvent wake) {
        var headers = new IntPtr[Buffers];
        var pcm = new byte[Block];
        var request = new byte[1 + 3*128];
        Stream output = Console.OpenStandardOutput(), input = Console.OpenStandardInput();
        int prepared = 0;
        try {
            for (int i = 0; i < Buffers; i++) {
                IntPtr h = headers[i] = Marshal.AllocHGlobal(WaveHeaderSize + Block);
                Marshal.Copy(new byte[WaveHeaderSize], 0, h, WaveHeaderSize);
                Marshal.WriteIntPtr(h, IntPtr.Add(h, WaveHeaderSize));
                Marshal.WriteInt32(h, 8, Block);
                Check(waveOutPrepareHeader(device, h, WaveHeaderSize), "Preparing audio");
                prepared++;
            }
            int check = 0;
            for (int i = 0; ; i = (i+1)%Buffers) {
                IntPtr h = headers[i];
                // dwFlags, WHDR_INQUEUE. Wait only for this buffer to come back.
                while ((Marshal.ReadInt32(h, 24) & 16) != 0) {
                    if (!wake.WaitOne(2000)) throw new IOException("Audio output stopped.");
                }
                if (check++ % 40 == 0 && Reader() != id) return;
                if (overflow) throw new IOException("MIDI input overflow.");
                int length = 1;
                uint data;
                while (length < request.Length && notes.TryTake(out data)) {
                    request[length++] = (byte)data;
                    request[length++] = (byte)(data >> 8);
                    request[length++] = (byte)(data >> 16);
                }
                request[0] = (byte)((length - 1) / 3);
                output.Write(request, 0, length);
                output.Flush();
                int used = 0;
                while (used < Block) {
                    int n = input.Read(pcm, used, Block - used);
                    if (n == 0) return;
                    used += n;
                }
                Marshal.Copy(pcm, 0, IntPtr.Add(h, WaveHeaderSize), Block);
                Check(waveOutWrite(device, h, WaveHeaderSize), "Playing audio");
            }
        } finally {
            waveOutReset(device);
            for (int i = 0; i < Buffers; i++) {
                if (i < prepared) waveOutUnprepareHeader(device, headers[i], WaveHeaderSize);
                if (headers[i] != IntPtr.Zero) Marshal.FreeHGlobal(headers[i]);
            }
        }
    }
}
