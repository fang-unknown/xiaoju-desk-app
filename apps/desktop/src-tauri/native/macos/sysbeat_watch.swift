import Foundation
import ScreenCaptureKit
import CoreMedia
import AVFoundation
import Accelerate

let outPath = "/tmp/xiaoju_live_beat.json"
let tmpPath = outPath + ".tmp"

func writeJSON(_ dict: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: dict) else { return }
    _ = try? data.write(to: URL(fileURLWithPath: tmpPath))
    _ = try? FileManager.default.replaceItemAt(URL(fileURLWithPath: outPath), withItemAt: URL(fileURLWithPath: tmpPath))
}

final class BeatOutput: NSObject, SCStreamOutput {
    private let fftSize = 512
    private var ring = [Float](repeating: 0, count: 512)
    private var ringIdx = 0
    private var hann = [Float](repeating: 0, count: 512)
    private var fftSetup: FFTSetup?
    private var bandPeak = [Float](repeating: 0.05, count: 9)
    private var bandSmooth = [Float](repeating: 0, count: 9)
    private var bassAvg: Float = 0.01
    private var lastWrite: TimeInterval = 0

    // 9 log-spaced FFT bin ranges across 48kHz / 512 (93.75 Hz per bin):
    // B0: 1..1 (~94Hz sub-bass), B1: 2..2 (~188Hz kick), B2: 3..4 (280-375Hz),
    // B3: 5..7 (470-650Hz), B4: 8..12 (750-1.1kHz), B5: 13..22 (1.2-2.1kHz),
    // B6: 23..40 (2.1-3.8kHz), B7: 41..80 (3.8-7.5kHz), B8: 81..160 (7.5-15kHz)
    private let binRanges: [(Int, Int)] = [
        (1, 1), (2, 2), (3, 4), (5, 7), (8, 12), (13, 22), (23, 40), (41, 80), (81, 160)
    ]

    override init() {
        super.init()
        vDSP_hann_window(&hann, vDSP_Length(fftSize), Int32(vDSP_HANN_NORM))
        fftSetup = vDSP_create_fftsetup(vDSP_Length(9), FFTRadix(kFFTRadix2))
    }

    deinit {
        if let setup = fftSetup { vDSP_destroy_fftsetup(setup) }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .audio, let setup = fftSetup else { return }
        var abl = AudioBufferList(mNumberBuffers: 1, mBuffers: AudioBuffer(mNumberChannels: 1, mDataByteSize: 0, mData: nil))
        var blockBuf: CMBlockBuffer?
        let status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer,
            bufferListSizeNeededOut: nil,
            bufferListOut: &abl,
            bufferListSize: MemoryLayout<AudioBufferList>.size,
            blockBufferAllocator: nil,
            blockBufferMemoryAllocator: nil,
            flags: 0,
            blockBufferOut: &blockBuf
        )
        guard status == noErr, let dataPtr = abl.mBuffers.mData else { return }
        let nFloats = Int(abl.mBuffers.mDataByteSize) / MemoryLayout<Float>.size
        guard nFloats > 0 else { return }
        let floats = dataPtr.assumingMemoryBound(to: Float.self)
        for i in 0..<nFloats {
            ring[ringIdx] = floats[i]
            ringIdx = (ringIdx + 1) & 511
        }

        let now = Date().timeIntervalSince1970
        if now - lastWrite < 0.065 { return }
        lastWrite = now

        var ordered = [Float](repeating: 0, count: fftSize)
        for i in 0..<fftSize {
            ordered[i] = ring[(ringIdx + i) & 511] * hann[i]
        }

        let half = fftSize / 2
        var real = [Float](repeating: 0, count: half)
        var imag = [Float](repeating: 0, count: half)
        var mags = [Float](repeating: 0, count: half)

        real.withUnsafeMutableBufferPointer { rBuf in
            imag.withUnsafeMutableBufferPointer { iBuf in
                var split = DSPSplitComplex(realp: rBuf.baseAddress!, imagp: iBuf.baseAddress!)
                ordered.withUnsafeBufferPointer { oBuf in
                    oBuf.baseAddress!.withMemoryRebound(to: DSPComplex.self, capacity: half) { cPtr in
                        vDSP_ctoz(cPtr, 2, &split, 1, vDSP_Length(half))
                    }
                }
                vDSP_fft_zrip(setup, &split, 1, vDSP_Length(9), FFTDirection(kFFTDirection_Forward))
                vDSP_zvmags(&split, 1, &mags, 1, vDSP_Length(half))
            }
        }

        var outBands = [Int](repeating: 0, count: 9)
        var rawBass: Float = 0
        for (bi, (lo, hi)) in binRanges.enumerated() {
            var sum: Float = 0
            for k in lo...hi {
                sum += sqrt(max(0, mags[k]))
            }
            let val = log1p((sum / Float(hi - lo + 1)) * 1.4)
            if bi <= 1 { rawBass += val }
            if val > bandPeak[bi] {
                bandPeak[bi] = bandPeak[bi] * 0.65 + val * 0.35
            } else {
                bandPeak[bi] = max(0.08, bandPeak[bi] * 0.992)
            }
            let norm = min(1.0, max(0.0, val / max(0.08, bandPeak[bi])))
            bandSmooth[bi] = bandSmooth[bi] * 0.35 + norm * 0.65
            outBands[bi] = min(99, max(0, Int(bandSmooth[bi] * 99.0)))
        }

        let bassVal = rawBass * 0.5
        bassAvg = bassAvg * 0.85 + bassVal * 0.15
        let beatHit = min(100, max(0, Int(((bassVal - bassAvg * 1.05) / max(0.15, bassAvg * 0.55)) * 100.0)))
        let totalEn = outBands.reduce(0, +) / 9

        writeJSON([
            "energy": totalEn,
            "beat": beatHit,
            "bands": outBands,
            "ts": (now * 100).rounded() / 100,
        ])
    }
}

final class Runner: NSObject, SCStreamDelegate {
    var stream: SCStream?
    let output = BeatOutput()
    let audioQueue = DispatchQueue(label: "xiaoju.sysbeat.audio", qos: .userInteractive)

    func start() {
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: false) { content, error in
            if let error = error {
                writeJSON(["error": error.localizedDescription, "ts": Date().timeIntervalSince1970])
                fputs("[sysbeat] SCShareableContent error: \(error.localizedDescription)\n", stderr)
                exit(2)
            }
            guard let display = content?.displays.first else {
                writeJSON(["error": "no_display", "ts": Date().timeIntervalSince1970])
                exit(1)
            }
            let filter = SCContentFilter(display: display, excludingWindows: [])
            let cfg = SCStreamConfiguration()
            cfg.capturesAudio = true
            cfg.excludesCurrentProcessAudio = true
            cfg.sampleRate = 48000
            cfg.channelCount = 1
            cfg.width = 2
            cfg.height = 2
            cfg.minimumFrameInterval = CMTime(value: 1, timescale: 1)

            let scStream = SCStream(filter: filter, configuration: cfg, delegate: self)
            do {
                try scStream.addStreamOutput(self.output, type: .audio, sampleHandlerQueue: self.audioQueue)
                scStream.startCapture { err in
                    if let err = err {
                        writeJSON(["error": err.localizedDescription, "ts": Date().timeIntervalSince1970])
                        fputs("[sysbeat] startCapture error: \(err.localizedDescription)\n", stderr)
                        exit(2)
                    }
                    fputs("[sysbeat] Capturing 9-band FFT system audio -> \(outPath)\n", stderr)
                }
                self.stream = scStream
            } catch {
                writeJSON(["error": error.localizedDescription, "ts": Date().timeIntervalSince1970])
                exit(2)
            }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        writeJSON(["error": error.localizedDescription, "ts": Date().timeIntervalSince1970])
        exit(1)
    }
}

let runner = Runner()
runner.start()
dispatchMain()
