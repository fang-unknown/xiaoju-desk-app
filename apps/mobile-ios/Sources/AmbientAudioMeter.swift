import AVFoundation
import Foundation

/// Lightweight standalone ambient audio beat meter using AVAudioEngine
/// so the OLED music visualizer responds to room speakers when no PC is paired.
final class AmbientAudioMeter {
    private let engine = AVAudioEngine()
    private var running = false
    private var avgEnergy: Double = 0.05
    private let onBeatFrame: (Double, Double, [Double]) -> Void

    init(onBeatFrame: @escaping (Double, Double, [Double]) -> Void) {
        self.onBeatFrame = onBeatFrame
    }

    @discardableResult
    func start() -> Bool {
        guard !running else { return true }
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
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            return false
        }
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: 512, format: format) { [weak self] buffer, _ in
            guard let self, let channelData = buffer.floatChannelData?[0] else { return }
            let frameCount = Int(buffer.frameLength)
            guard frameCount > 0 else { return }

            var sumSq = 0.0
            var bands = Array(repeating: 0.0, count: 8)
            let chunk = max(1, frameCount / 8)

            for b in 0..<8 {
                var acc = 0.0
                let start = b * chunk
                let end = min(frameCount, start + chunk)
                for i in start..<end {
                    let s = Double(channelData[i])
                    sumSq += s * s
                    acc += abs(s)
                }
                let count = max(1, end - start)
                bands[b] = min(1.0, (acc / Double(count)) * 4.5)
            }

            let rms = sqrt(sumSq / Double(frameCount))
            let energy = min(1.0, rms * 3.8)
            self.avgEnergy = self.avgEnergy * 0.92 + energy * 0.08
            let beat = energy > self.avgEnergy * 1.35
                ? min(1.0, (energy - self.avgEnergy) * 3.0)
                : 0.0
            self.onBeatFrame(energy, beat, bands)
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
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        running = false
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
}
