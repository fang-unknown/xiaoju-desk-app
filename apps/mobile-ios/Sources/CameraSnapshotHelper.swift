import AVFoundation
import Foundation

/// Silent one-shot JPEG capture using AVFoundation (zero self-signed HTTPS certificate needed).
/// Called when a paired desktop Agent invokes `xiaoju_look_camera`.
final class CameraSnapshotHelper: NSObject, AVCapturePhotoCaptureDelegate {
    private let session = AVCaptureSession()
    private let photoOutput = AVCapturePhotoOutput()
    private let queue = DispatchQueue(label: "com.xiaoju.desk.camera")
    private var completion: ((String?) -> Void)?
    private var capturing = false

    func captureJpegBase64(completion: @escaping (String?) -> Void) {
        let status = AVCaptureDevice.authorizationStatus(for: .video)
        guard status == .authorized else {
            AVCaptureDevice.requestAccess(for: .video) { granted in
                if granted {
                    self.captureJpegBase64(completion: completion)
                } else {
                    completion(nil)
                }
            }
            return
        }

        queue.async { [weak self] in
            guard let self else {
                completion(nil)
                return
            }
            if self.capturing {
                completion(nil)
                return
            }
            self.capturing = true
            self.session.beginConfiguration()
            self.session.sessionPreset = .vga640x480
            self.session.inputs.forEach { self.session.removeInput($0) }
            self.session.outputs.forEach { self.session.removeOutput($0) }

            guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back)
                    ?? AVCaptureDevice.default(for: .video),
                  let input = try? AVCaptureDeviceInput(device: device),
                  self.session.canAddInput(input),
                  self.session.canAddOutput(self.photoOutput) else {
                self.session.commitConfiguration()
                self.capturing = false
                completion(nil)
                return
            }

            self.session.addInput(input)
            self.session.addOutput(self.photoOutput)
            self.session.commitConfiguration()

            self.completion = completion
            self.session.startRunning()

            // Brief AE/AF warm-up so the first frame isn't underexposed/black
            self.queue.asyncAfter(deadline: .now() + 0.25) { [weak self] in
                guard let self, self.capturing else { return }
                let settings = AVCapturePhotoSettings()
                self.photoOutput.capturePhoto(with: settings, delegate: self)
            }

            // Safety timeout so camera hardware is never leaked if delegate doesn't fire
            self.queue.asyncAfter(deadline: .now() + 8.0) { [weak self] in
                guard let self, self.capturing else { return }
                self.session.stopRunning()
                self.capturing = false
                let cb = self.completion
                self.completion = nil
                cb?(nil)
            }
        }
    }

    func photoOutput(
        _ output: AVCapturePhotoOutput,
        didFinishProcessingPhoto photo: AVCapturePhoto,
        error: Error?
    ) {
        queue.async { [weak self] in
            guard let self else { return }
            self.session.stopRunning()
            self.capturing = false
            let callback = self.completion
            self.completion = nil
            if let data = photo.fileDataRepresentation(), error == nil {
                callback?(data.base64EncodedString())
            } else {
                callback?(nil)
            }
        }
    }
}
