import CoreMotion
import Foundation

/// Lightweight CoreMotion accelerometer helper for iOS:
/// - Smooth tilt parallax with stationary deadzone (avoids redundant JS bridge calls)
/// - Shake gesture detection
/// - Face-down OLED sleep trigger
final class MotionSensorHelper {
    private let manager = CMMotionManager()
    private let queue = OperationQueue()
    private var running = false

    private var smoothX: Double = 0
    private var smoothY: Double = 0
    private var lastSentX: Double = 0
    private var lastSentY: Double = 0
    private var lastShakeAt: TimeInterval = 0
    private var faceDownSince: TimeInterval = 0
    private var isFaceDown = false

    private let onTilt: (Double, Double) -> Void
    private let onShake: () -> Void
    private let onFaceDownChange: (Bool) -> Void

    init(
        onTilt: @escaping (Double, Double) -> Void,
        onShake: @escaping () -> Void,
        onFaceDownChange: @escaping (Bool) -> Void
    ) {
        self.onTilt = onTilt
        self.onShake = onShake
        self.onFaceDownChange = onFaceDownChange
        self.queue.name = "com.xiaoju.desk.motion"
        self.queue.maxConcurrentOperationCount = 1
    }

    func start() {
        guard !running, manager.isAccelerometerAvailable else { return }
        running = true
        manager.accelerometerUpdateInterval = 0.1 // 10 Hz
        manager.startAccelerometerUpdates(to: queue) { [weak self] data, _ in
            guard let self, let acc = data?.acceleration else { return }
            let now = Date().timeIntervalSince1970

            // Face-down detection (z > 0.85 on iOS accelerometer means screen facing down)
            if acc.z > 0.85 && abs(acc.x) < 0.35 && abs(acc.y) < 0.35 {
                if self.faceDownSince == 0 {
                    self.faceDownSince = now
                } else if !self.isFaceDown && (now - self.faceDownSince) >= 1.5 {
                    self.isFaceDown = true
                    self.onFaceDownChange(true)
                }
            } else {
                self.faceDownSince = 0
                if self.isFaceDown {
                    self.isFaceDown = false
                    self.onFaceDownChange(false)
                }
            }

            // Shake detection
            let mag = sqrt(acc.x * acc.x + acc.y * acc.y + acc.z * acc.z)
            if mag > 2.35 && (now - self.lastShakeAt) > 1.2 {
                self.lastShakeAt = now
                self.onShake()
            }

            // Low-pass tilt with deadzone to avoid flooding JS when phone sits flat on desk
            let tx = max(-1.0, min(1.0, acc.y))
            let ty = max(-1.0, min(1.0, acc.x))
            self.smoothX = self.smoothX * 0.72 + tx * 0.28
            self.smoothY = self.smoothY * 0.72 + ty * 0.28

            if abs(self.smoothX - self.lastSentX) > 0.025 || abs(self.smoothY - self.lastSentY) > 0.025 {
                self.lastSentX = self.smoothX
                self.lastSentY = self.smoothY
                self.onTilt(self.smoothX, self.smoothY)
            }
        }
    }

    func stop() {
        guard running else { return }
        running = false
        manager.stopAccelerometerUpdates()
    }
}
