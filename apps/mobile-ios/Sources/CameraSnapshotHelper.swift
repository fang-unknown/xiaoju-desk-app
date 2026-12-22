import AVFoundation
import Foundation

/// Silent one-shot JPEG capture using AVFoundation (zero self-signed HTTPS certificate needed).
/// Called when a paired desktop Agent invokes `xiaoju_look_camera`.
final class CameraSnapshotHelper: NSObject, AVCapturePhotoCaptureDelegate {
    private let session = AVCaptureSession()
    private let photoOutput = AVCapturePhotoOutput()
    private var completion: ((String?) -> Void)?

    func captureJpegBase64(completion: @escaping (String?) -> Void) {
        let status = AVCaptureDevice.authorizationStatus(for: .video)
        guard status == .authorized else {
            AVCaptureDevice.requestAccess(for: .video) { _ in }
            completion(nil)
            return
        }

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else {
                completion(nil)
                return
            }
            self.session.beginConfiguration()
            self.session.sessionPreset = .vga640x480

            guard let device = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back)
                    ?? AVCaptureDevice.default(for: .video),
                  let input = try? AVCaptureDeviceInput(device: device),
                  self.session.canAddInput(input),
                  self.session.canAddOutput(self.photoOutput) else {
                self.session.commitConfiguration()
                completion(nil)
                return
            }

            self.session.inputs.forEach { self.session.removeInput($0) }
            self.session.outputs.forEach { self.session.removeOutput($0) }
            self.session.addInput(input)
            self.session.addOutput(self.photoOutput)
            self.session.commitConfiguration()

            self.completion = completion
            self.session.startRunning()

            let settings = AVCapturePhotoSettings()
            self.photoOutput.capturePhoto(with: settings, delegate: self)
        }
    }

    func photoOutput(
        _ output: AVCapturePhotoOutput,
        didFinishProcessingPhoto photo: AVCapturePhoto,
        error: Error?
    ) {
        session.stopRunning()
        let callback = completion
        completion = nil
        if let data = photo.fileDataRepresentation(), error == nil {
            callback?(data.base64EncodedString())
        } else {
            callback?(nil)
        }
    }
}
