import AVFoundation
import Foundation
import Vision

/// Zero-dependency on-device face tracker powered by Apple Vision (`VNDetectFaceRectanglesRequest`).
/// Runs purely locally on Neural Engine, auto-stops after `durationMs` to protect battery.
final class FaceTrackerHelper: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate {
    private let session = AVCaptureSession()
    private let videoOutput = AVCaptureVideoDataOutput()
    private let queue = DispatchQueue(label: "com.xiaoju.desk.facetrack")
    private let onFaceUpdate: (Bool, Double, Double, Double) -> Void

    private var running = false
    private var stopWorkItem: DispatchWorkItem?
    private var lastProcessAt: TimeInterval = 0
    private var lastFaceSeenAt: TimeInterval = 0
    private var smoothX: Double = 0
    private var smoothY: Double = 0
    private var smoothSize: Double = 0

    init(onFaceUpdate: @escaping (Bool, Double, Double, Double) -> Void) {
        self.onFaceUpdate = onFaceUpdate
        super.init()
    }

    func start(durationMs: Int = 20_000) {
        let clampedSec = Double(max(3_000, min(60_000, durationMs))) / 1000.0
        let status = AVCaptureDevice.authorizationStatus(for: .video)
        guard status == .authorized else {
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                if granted { self?.start(durationMs: durationMs) }
            }
            return
        }

        queue.async { [weak self] in
            guard let self else { return }
            self.stopWorkItem?.cancel()
            let item = DispatchWorkItem { [weak self] in self?.stop() }
            self.stopWorkItem = item
            self.queue.asyncAfter(deadline: .now() + clampedSec, execute: item)

            if self.running { return }
            self.running = true
            self.lastFaceSeenAt = 0

            self.session.beginConfiguration()
            self.session.sessionPreset = .vga640x480
            self.session.inputs.forEach { self.session.removeInput($0) }
            self.session.outputs.forEach { self.session.removeOutput($0) }

            guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .front),
                  let input = try? AVCaptureDeviceInput(device: device),
                  self.session.canAddInput(input) else {
                self.session.commitConfiguration()
                self.running = false
                return
            }
            self.session.addInput(input)

            self.videoOutput.alwaysDiscardsLateVideoFrames = true
            self.videoOutput.setSampleBufferDelegate(self, queue: self.queue)
            if self.session.canAddOutput(self.videoOutput) {
                self.session.addOutput(self.videoOutput)
            }
            self.session.commitConfiguration()
            self.session.startRunning()
        }
    }

    func stop() {
        queue.async { [weak self] in
            guard let self, self.running else { return }
            self.running = false
            self.stopWorkItem?.cancel()
            self.stopWorkItem = nil
            self.session.stopRunning()
            self.onFaceUpdate(false, 0, 0, 0)
        }
    }

    func captureOutput(
        _ output: AVCaptureOutput,
        didOutput sampleBuffer: CMSampleBuffer,
        from connection: AVCaptureConnection
    ) {
        guard running else { return }
        let now = Date().timeIntervalSince1970
        guard now - lastProcessAt >= 0.08 else { return }
        lastProcessAt = now

        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
        let req = VNDetectFaceRectanglesRequest()
        let handler = VNImageRequestHandler(cvPixelBuffer: pixelBuffer, orientation: .upMirrored, options: [:])
        try? handler.perform([req])

        if let faces = req.results, !faces.isEmpty {
            let best = faces.max(by: { ($0.boundingBox.width * $0.boundingBox.height) < ($1.boundingBox.width * $1.boundingBox.height) })!
            let box = best.boundingBox
            let targetX = max(-1.0, min(1.0, (Double(box.midX) * 2.0 - 1.0)))
            let targetY = max(-1.0, min(1.0, ((1.0 - Double(box.midY)) * 2.0 - 1.0)))
            let size = max(0.0, min(1.0, Double(max(box.width, box.height))))
            if lastFaceSeenAt == 0 {
                smoothX = targetX
                smoothY = targetY
                smoothSize = size
            } else {
                smoothX += (targetX - smoothX) * 0.34
                smoothY += (targetY - smoothY) * 0.34
                smoothSize += (size - smoothSize) * 0.25
            }
            lastFaceSeenAt = now
            onFaceUpdate(true, smoothX, smoothY, smoothSize)
        } else if lastFaceSeenAt > 0 && (now - lastFaceSeenAt) > 0.9 {
            lastFaceSeenAt = 0
            onFaceUpdate(false, 0, 0, 0)
        }
    }
}
