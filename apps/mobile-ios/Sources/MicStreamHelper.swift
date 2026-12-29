import AVFoundation
import Foundation

/// Streams 16kHz / 16-bit signed little-endian mono PCM chunks (~32 KB/s) over LAN
/// to the paired desktop hub (`/api/audio/chunk`) so an old iPhone acts as a wireless mic.
final class MicStreamHelper {
    private let engine = AVAudioEngine()
    // All stream state is owned by the main queue. Each tap captures its own
    // session, so delayed audio and permission callbacks cannot cross a reconnect.
    private var client: URLSession?
    private var permissionRequest: UUID?
    private var accumulator = Data()
    var onRevalidate: (() -> Void)?

    @discardableResult
    func start(access: DesktopAccess) -> Bool {
        guard client == nil else { return true }
        guard let url = URL(string: access.base + "/api/audio/chunk") else { return false }
        let session = AVAudioSession.sharedInstance()
        guard session.recordPermission == .granted else {
            guard session.recordPermission == .undetermined, permissionRequest == nil else { return false }
            let id = UUID()
            permissionRequest = id
            session.requestRecordPermission { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self, self.permissionRequest == id else { return }
                    self.permissionRequest = nil
                    if granted { self.onRevalidate?() } // Revalidate after the permission sheet.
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

        let stream = DesktopAccess.session()
        var request = URLRequest(url: url, timeoutInterval: 2)
        request.httpMethod = "POST"
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        if !access.token.isEmpty {
            request.setValue(access.token, forHTTPHeaderField: "X-XiaoJu-Token")
        }
        let template = request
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
                DispatchQueue.main.async {
                    guard self.client === stream else { return }
                    self.accumulator.append(chunk)
                    if self.accumulator.count >= 6400 {
                        var upload = template
                        upload.httpBody = self.accumulator
                        self.accumulator = Data()
                        stream.dataTask(with: upload) { [weak self] _, response, error in
                            guard error != nil || (response as? HTTPURLResponse)?.statusCode != 200 else { return }
                            DispatchQueue.main.async {
                                guard let self, self.client === stream else { return }
                                self.stop()
                                self.onRevalidate?()
                            }
                        }.resume()
                    }
                }
            }
        }

        do {
            try engine.start()
            client = stream
            return true
        } catch {
            stream.invalidateAndCancel()
            input.removeTap(onBus: 0)
            return false
        }
    }

    func stop() {
        permissionRequest = nil
        guard let stream = client else { return }
        client = nil
        stream.invalidateAndCancel()
        accumulator.removeAll(keepingCapacity: true)
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
}
