# XiaoJu Desk Windows WASAPI Loopback Real-Time Audio Spectrum Watcher
# Zero-dependency native COM loopback capture for Windows 10/11 (no virtual cable required).
$ErrorActionPreference = 'SilentlyContinue'
$outJson = Join-Path $env:TEMP 'xiaoju_live_beat.json'

Add-Type -TypeDefinition @"
using System;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class XiaoJuWasapiLoopback {
    private const int CLSCTX_ALL = 23;
    private const int AUDCLNT_SHAREMODE_SHARED = 0;
    private const uint AUDCLNT_STREAMFLAGS_LOOPBACK = 0x00020000;
    private const int eRender = 0;
    private const int eConsole = 0;

    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    private class MMDeviceEnumeratorComObject {}

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("A95664D2-9614-4F35-A746-DE8DB63617E6")]
    private interface IMMDeviceEnumerator {
        int EnumAudioEndpoints(int dataFlow, int stateMask, out IntPtr devices);
        int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice endpoint);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("D666063F-1587-4E43-81F1-B948E807363F")]
    private interface IMMDevice {
        int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object interfacePointer);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("1CB9AD4C-DBFA-4c32-B178-C2F568A703B2")]
    private interface IAudioClient {
        int Initialize(int shareMode, uint streamFlags, long hnsBufferDuration, long hnsPeriodicity, IntPtr pFormat, IntPtr audioSessionGuid);
        int GetBufferSize(out uint numBufferFrames);
        int GetStreamLatency(out long phnsLatency);
        int GetCurrentPadding(out uint numPaddingFrames);
        int IsFormatSupported(int shareMode, IntPtr pFormat, out IntPtr ppClosestMatch);
        int GetMixFormat(out IntPtr ppDeviceFormat);
        int GetDevicePeriod(out long phnsDefaultDevicePeriod, out long phnsMinimumDevicePeriod);
        int Start();
        int Stop();
        int Reset();
        int SetEventHandle(IntPtr eventHandle);
        int GetService(ref Guid riid, [MarshalAs(UnmanagedType.IUnknown)] out object ppv);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("C8ADBD64-E71E-48a0-A4DE-185C395CD317")]
    private interface IAudioCaptureClient {
        int GetBuffer(out IntPtr data, out uint numFramesToRead, out uint flags, out ulong devicePosition, out ulong qpcPosition);
        int ReleaseBuffer(uint numFramesRead);
        int GetNextPacketSize(out uint numFramesInNextPacket);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct WAVEFORMATEX {
        public ushort wFormatTag;
        public ushort nChannels;
        public uint nSamplesPerSec;
        public uint nAvgBytesPerSec;
        public ushort nBlockAlign;
        public ushort wBitsPerSample;
        public ushort cbSize;
    }

    private static readonly double[] BandFreqs = new double[] {
        48, 72, 105, 150, 210, 300, 420, 580, 800,
        1100, 1500, 2100, 2900, 4000, 5500, 7600, 10500, 14000
    };

    public static void RunLoop(string outPath) {
        var enumerator = (IMMDeviceEnumerator)(new MMDeviceEnumeratorComObject());
        IMMDevice device;
        if (enumerator.GetDefaultAudioEndpoint(eRender, eConsole, out device) != 0 || device == null) {
            return;
        }
        Guid iidAudioClient = new Guid("1CB9AD4C-DBFA-4c32-B178-C2F568A703B2");
        object objClient;
        if (device.Activate(ref iidAudioClient, CLSCTX_ALL, IntPtr.Zero, out objClient) != 0 || objClient == null) {
            return;
        }
        var audioClient = (IAudioClient)objClient;
        IntPtr fmtPtr;
        if (audioClient.GetMixFormat(out fmtPtr) != 0 || fmtPtr == IntPtr.Zero) {
            return;
        }
        var fmt = Marshal.PtrToStructure<WAVEFORMATEX>(fmtPtr);
        int channels = Math.Max(1, (int)fmt.nChannels);
        int sampleRate = Math.Max(8000, (int)fmt.nSamplesPerSec);
        int bits = Math.Max(16, (int)fmt.wBitsPerSample);

        long hnsBuf = 1000000; // 100ms
        int hrInit = audioClient.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, hnsBuf, 0, fmtPtr, IntPtr.Zero);
        Marshal.FreeCoTaskMem(fmtPtr);
        if (hrInit != 0) return;

        Guid iidCapture = new Guid("C8ADBD64-E71E-48a0-A4DE-185C395CD317");
        object objCap;
        if (audioClient.GetService(ref iidCapture, out objCap) != 0 || objCap == null) return;
        var capture = (IAudioCaptureClient)objCap;
        if (audioClient.Start() != 0) return;

        const int N = 512;
        double[] ring = new double[N];
        int ringPos = 0;
        double[] win = new double[N];
        for (int i = 0; i < N; i++) {
            win[i] = 0.5 - 0.5 * Math.Cos(2.0 * Math.PI * i / (N - 1));
        }
        double[] coeffs = new double[BandFreqs.Length];
        for (int b = 0; b < BandFreqs.Length; b++) {
            double k = Math.Round((N * BandFreqs[b]) / sampleRate);
            double omega = (2.0 * Math.PI * k) / N;
            coeffs[b] = 2.0 * Math.Cos(omega);
        }

        double[] smooth = new double[BandFreqs.Length];
        double bassAvg = 0.08;
        long lastEmitMs = 0;
        var sw = System.Diagnostics.Stopwatch.StartNew();

        while (true) {
            uint packetLen = 0;
            capture.GetNextPacketSize(out packetLen);
            while (packetLen > 0) {
                IntPtr dataPtr;
                uint numFrames;
                uint flags;
                ulong devPos, qpcPos;
                if (capture.GetBuffer(out dataPtr, out numFrames, out flags, out devPos, out qpcPos) != 0) {
                    break;
                }
                bool silent = (flags & 0x2) != 0;
                int strideBytes = (bits / 8) * channels;
                for (uint f = 0; f < numFrames; f++) {
                    double sample = 0.0;
                    if (!silent && dataPtr != IntPtr.Zero) {
                        if (bits == 32) {
                            float[] tmp = new float[1];
                            Marshal.Copy(IntPtr.Add(dataPtr, (int)(f * strideBytes)), tmp, 0, 1);
                            sample = tmp[0];
                        } else if (bits == 16) {
                            short s = Marshal.ReadInt16(dataPtr, (int)(f * strideBytes));
                            sample = s / 32768.0;
                        }
                    }
                    ring[ringPos] = sample;
                    ringPos = (ringPos + 1) % N;
                }
                capture.ReleaseBuffer(numFrames);
                capture.GetNextPacketSize(out packetLen);
            }

            long nowMs = sw.ElapsedMilliseconds;
            if (nowMs - lastEmitMs >= 40) {
                lastEmitMs = nowMs;
                double[] samples = new double[N];
                double rmsSum = 0.0;
                for (int i = 0; i < N; i++) {
                    double v = ring[(ringPos + i) % N];
                    rmsSum += v * v;
                    samples[i] = v * win[i];
                }
                double rms = Math.Sqrt(rmsSum / N);
                double energy = Math.Min(1.0, rms * 3.8);

                var sb = new StringBuilder(256);
                sb.Append("{\"energy\":");
                sb.Append(energy.ToString("0.000", CultureInfo.InvariantCulture));
                double bassSum = 0.0;
                double[] curBands = new double[BandFreqs.Length];
                for (int b = 0; b < BandFreqs.Length; b++) {
                    double c = coeffs[b];
                    double s0 = 0.0, s1 = 0.0, s2 = 0.0;
                    for (int i = 0; i < N; i++) {
                        s0 = samples[i] + c * s1 - s2;
                        s2 = s1;
                        s1 = s0;
                    }
                    double power = s1 * s1 + s2 * s2 - c * s1 * s2;
                    double mag = Math.Sqrt(Math.Max(0.0, power)) / (N * 0.28);
                    double norm = Math.Min(1.0, Math.Pow(mag, 0.72));
                    smooth[b] = smooth[b] * 0.52 + norm * 0.48;
                    curBands[b] = smooth[b];
                    if (b < 3) bassSum += smooth[b];
                }
                double bass = bassSum / 3.0;
                bassAvg = bassAvg * 0.92 + bass * 0.08;
                double beat = Math.Min(1.0, Math.Max(0.0, (bass - bassAvg * 0.95) * 2.8));

                sb.Append(",\"beat\":");
                sb.Append(beat.ToString("0.000", CultureInfo.InvariantCulture));
                sb.Append(",\"bands\":[");
                for (int b = 0; b < curBands.Length; b++) {
                    if (b > 0) sb.Append(',');
                    sb.Append(curBands[b].ToString("0.000", CultureInfo.InvariantCulture));
                }
                double ts = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() / 1000.0;
                sb.Append("],\"ts\":");
                sb.Append(ts.ToString("0.000", CultureInfo.InvariantCulture));
                sb.Append('}');

                try {
                    File.WriteAllText(outPath, sb.ToString(), new UTF8Encoding(false));
                } catch {}
            }
            Thread.Sleep(15);
        }
    }
}
"@ -ErrorAction Stop

while ($true) {
    try {
        [XiaoJuWasapiLoopback]::RunLoop($outJson)
    } catch {}
    Start-Sleep -Seconds 2
}
