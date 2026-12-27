import AVFoundation
import Foundation

/// Streams 16kHz / 16-bit signed little-endian mono PCM chunks (~32 KB/s) over LAN
/// to the paired desktop hub (`/api/audio/chunk`) so an old iPhone acts as a wireless mic.
final class MicStreamHelper {
    private let engine = AVAudioEngine()
    private let uploadQueue = DispatchQueue(label: "com.xiaoju.desk.micstream")
    private let desktopUrlProvider: () -> String
    private let tokenProvider: () -> String
    private var running = false
    private var accumulator = Data()

    init(
        desktopUrlProvider: @escaping () -> String,
        tokenProvider: @escaping () -> String = { "" }
    ) {
        self.desktopUrlProvider = desktopUrlProvider
        self.tokenProvider = tokenProvider
    }

    @discardableResult
    func start() -> Bool {
        guard !running else { return true }
        guard !desktopUrlProvider().trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return false
        }

        let session = AVAudioSession.sharedInstance()
        guard session.recordPermission == .granted else {
            session.requestRecordPermission { [weak self] granted in
                if granted {
                    DispatchQueue.main.async { _ = self?.start() }
                }
            }
            return false
        }

        do {
            try session.setCategory(.playAndRecord, mode: .measurement, options: [.mixWithOthers, .defaultToSpeaker])
            try session.setActive(true)
        } catch {
            return false
        }

        let input = engine.inputNode
        let hwFormat = input.outputFormat(forBus: 0)
        guard hwFormat.sampleRate > 0, hwFormat.channelCount > 0 else {
            return false
        }
        guard let targetFormat = AVAudioFormat(
            commonFormat: .pcmFormatInt16,
            sampleRate: 16000,
            channels: 1,
            interleaved: true
        ), let converter = AVAudioConverter(from: hwFormat, to: targetFormat) else {
            return false
        }

        uploadQueue.async {
            self.accumulator.removeAll(keepingCapacity: true)
        }
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: 1024, format: hwFormat) { [weak self] buffer, _ in
            guard let self else { return }
            let ratio = 16000.0 / hwFormat.sampleRate
            let outFrames = AVAudioFrameCount(Double(buffer.frameLength) * ratio) + 16
            guard let outBuf = AVAudioPCMBuffer(pcmFormat: targetFormat, frameCapacity: outFrames) else { return }

            var error: NSError?
            var consumed = false
            converter.convert(to: outBuf, error: &error) { _, outStatus in
                if consumed {
                    outStatus.pointee = .noDataNow
                    return nil
                }
                consumed = true
                outStatus.pointee = .haveData
                return buffer
            }

            if error == nil, let ptr = outBuf.int16ChannelData?[0], outBuf.frameLength > 0 {
                let byteCount = Int(outBuf.frameLength) * MemoryLayout<Int16>.size
                let chunk = Data(bytes: ptr, count: byteCount)
                self.uploadQueue.async {
                    guard self.running else { return }
                    self.accumulator.append(chunk)
                    if self.accumulator.count >= 6400 {
                        let payload = self.accumulator
                        self.accumulator = Data()
                        self.postChunk(payload)
                    }
                }
            }
        }

        do {
            try engine.start()
            running = true
            return true
        } catch {
            input.removeTap(onBus: 0)
            return false
        }
    }

    func stop() {
        guard running else { return }
        running = false
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        uploadQueue.async {
            self.accumulator.removeAll(keepingCapacity: true)
        }
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func postChunk(_ data: Data) {
        let base = desktopUrlProvider().trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        guard !base.isEmpty, let url = URL(string: "\(base)/api/audio/chunk") else { return }
        var req = URLRequest(url: url, timeoutInterval: 2.0)
        req.httpMethod = "POST"
        req.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        let tok = tokenProvider().trimmingCharacters(in: .whitespacesAndNewlines)
        if !tok.isEmpty {
            req.setValue(tok, forHTTPHeaderField: "X-XiaoJu-Token")
        }
        req.httpBody = data
        URLSession.shared.dataTask(with: req).resume()
    }
}
