import AVFoundation
import UIKit

/// Native iOS QR code scanner using AVFoundation (zero third-party dependencies).
final class QrScanViewController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "com.xiaoju.desk.qr")
    private let hint = UILabel()
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var completed = false
    var onScanned: ((String) -> Void)?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        setupOverlay()

        let status = AVCaptureDevice.authorizationStatus(for: .video)
        if status == .authorized {
            setupCapture()
        } else {
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                DispatchQueue.main.async {
                    if granted {
                        self?.setupCapture()
                    } else {
                        self?.hint.text = "相机权限未开启。请在系统设置中允许访问，或取消后输入配对码。"
                    }
                }
            }
        }
    }

    private func setupCapture() {
        guard !completed else { return }
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device),
              session.canAddInput(input) else {
            hint.text = "相机不可用，请取消后输入配对码。"
            return
        }
        session.addInput(input)

        let output = AVCaptureMetadataOutput()
        guard session.canAddOutput(output) else {
            hint.text = "无法启动扫码，请取消后输入配对码。"
            return
        }
        session.addOutput(output)
        output.setMetadataObjectsDelegate(self, queue: DispatchQueue.main)
        output.metadataObjectTypes = [.qr]

        let layer = AVCaptureVideoPreviewLayer(session: session)
        layer.videoGravity = .resizeAspectFill
        layer.frame = view.bounds
        view.layer.insertSublayer(layer, at: 0)
        previewLayer = layer
        updatePreviewOrientation()

        sessionQueue.async { [session] in
            session.startRunning()
        }
    }

    private func setupOverlay() {
        hint.numberOfLines = 0
        hint.text = "对准电脑端二维码自动配对"
        hint.textColor = .white
        hint.font = .systemFont(ofSize: 15, weight: .medium)
        hint.textAlignment = .center
        hint.backgroundColor = UIColor.black.withAlphaComponent(0.6)
        hint.layer.cornerRadius = 18
        hint.clipsToBounds = true
        hint.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(hint)

        var config = UIButton.Configuration.filled()
        config.title = "取消"
        config.baseForegroundColor = .white
        config.baseBackgroundColor = UIColor(red: 0.12, green: 0.16, blue: 0.23, alpha: 0.85)
        config.cornerStyle = .capsule
        config.contentInsets = NSDirectionalEdgeInsets(top: 10, leading: 28, bottom: 10, trailing: 28)
        let cancel = UIButton(configuration: config)
        cancel.translatesAutoresizingMaskIntoConstraints = false
        cancel.addTarget(self, action: #selector(onCancel), for: .touchUpInside)
        view.addSubview(cancel)

        NSLayoutConstraint.activate([
            hint.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 24),
            hint.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            hint.widthAnchor.constraint(greaterThanOrEqualToConstant: 210),
            hint.widthAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.widthAnchor, constant: -32),
            hint.heightAnchor.constraint(greaterThanOrEqualToConstant: 36),
            cancel.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -32),
            cancel.centerXAnchor.constraint(equalTo: view.centerXAnchor),
        ])
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
        updatePreviewOrientation()
    }

    private func updatePreviewOrientation() {
        guard let conn = previewLayer?.connection, conn.isVideoOrientationSupported else { return }
        let orientation = view.window?.windowScene?.interfaceOrientation
        switch orientation {
        case .landscapeLeft:
            conn.videoOrientation = .landscapeLeft
        case .landscapeRight:
            conn.videoOrientation = .landscapeRight
        case .portraitUpsideDown:
            conn.videoOrientation = .portraitUpsideDown
        case .portrait:
            conn.videoOrientation = .portrait
        default:
            conn.videoOrientation = .landscapeRight
        }
    }

    @objc private func onCancel() {
        completed = true
        dismiss(animated: true)
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !completed,
              let obj = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              let val = obj.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              !val.isEmpty else { return }
        completed = true
        dismiss(animated: true) { [onScanned] in
            onScanned?(val)
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        sessionQueue.async { [session] in
            session.stopRunning()
        }
    }
}
