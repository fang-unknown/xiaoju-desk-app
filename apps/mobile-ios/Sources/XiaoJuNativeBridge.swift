import Foundation
import UIKit
import WebKit

/// Injects `window.XiaoJuNative` into WKWebView with the exact same JS API contract
/// as the Android shell so `apps/oled-display/bridge.js` works identically across both OSes.
final class XiaoJuNativeBridge: NSObject, WKScriptMessageHandler {
    static let handlerName = "xiaojuNative"

    private let modeProvider: () -> String
    private let desktopUrlProvider: () -> String
    private let onStartAmbientFft: () -> Bool
    private let onStopAmbientFft: () -> Void
    private let onCaptureCamera: () -> Void
    private let onStartMicStream: () -> Bool
    private let onStopMicStream: () -> Void

    init(
        modeProvider: @escaping () -> String,
        desktopUrlProvider: @escaping () -> String,
        onStartAmbientFft: @escaping () -> Bool,
        onStopAmbientFft: @escaping () -> Void,
        onCaptureCamera: @escaping () -> Void,
        onStartMicStream: @escaping () -> Bool,
        onStopMicStream: @escaping () -> Void
    ) {
        self.modeProvider = modeProvider
        self.desktopUrlProvider = desktopUrlProvider
        self.onStartAmbientFft = onStartAmbientFft
        self.onStopAmbientFft = onStopAmbientFft
        self.onCaptureCamera = onCaptureCamera
        self.onStartMicStream = onStartMicStream
        self.onStopMicStream = onStopMicStream
        super.init()
        UIDevice.current.isBatteryMonitoringEnabled = true
    }

    func makeBootstrapUserScript() -> WKUserScript {
        let js = """
        (function() {
          const post = (action, payload) => {
            try {
              window.webkit.messageHandlers.\(Self.handlerName).postMessage({ action, payload });
            } catch (_) {}
          };
          window.__xiaojuNativeState = {
            mode: "standalone",
            desktopBaseUrl: "",
            model: "\(UIDevice.current.model)",
            os: "iOS \(UIDevice.current.systemVersion)"
          };
          window.XiaoJuNative = {
            setKeepScreenOn(enabled) { post("setKeepScreenOn", Boolean(enabled)); },
            setBrightness(level) { post("setBrightness", Number(level)); },
            haptic(style) { post("haptic", String(style || "light")); },
            getMode() { return window.__xiaojuNativeState.mode || "standalone"; },
            getDesktopBaseUrl() { return window.__xiaojuNativeState.desktopBaseUrl || ""; },
            startAmbientFft() { post("startAmbientFft", true); return true; },
            stopAmbientFft() { post("stopAmbientFft", true); },
            captureCameraFrame() { post("captureCameraFrame", true); return ""; },
            startMicStream() { post("startMicStream", true); return true; },
            stopMicStream() { post("stopMicStream", true); },
            getDeviceInfo() { return JSON.stringify(window.__xiaojuNativeState); }
          };
        })();
        """
        return WKUserScript(source: js, injectionTime: .atDocumentStart, forMainFrameOnly: true)
    }

    func userContentController(
        _ userContentController: WKUserContentController,
        didReceive message: WKScriptMessage
    ) {
        guard let body = message.body as? [String: Any],
              let action = body["action"] as? String else { return }

        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            switch action {
            case "setKeepScreenOn":
                let enabled = (body["payload"] as? Bool) ?? true
                UIApplication.shared.isIdleTimerDisabled = enabled
            case "setBrightness":
                if let level = body["payload"] as? Double {
                    let clamped = CGFloat(max(0.01, min(1.0, level)))
                    UIScreen.main.brightness = clamped
                }
            case "haptic":
                let style = (body["payload"] as? String ?? "light").lowercased()
                let feedbackStyle: UIImpactFeedbackGenerator.FeedbackStyle
                switch style {
                case "heavy": feedbackStyle = .heavy
                case "medium": feedbackStyle = .medium
                default: feedbackStyle = .light
                }
                let gen = UIImpactFeedbackGenerator(style: feedbackStyle)
                gen.prepare()
                gen.impactOccurred()
            case "startAmbientFft":
                _ = self.onStartAmbientFft()
            case "stopAmbientFft":
                self.onStopAmbientFft()
            case "captureCameraFrame":
                self.onCaptureCamera()
            case "startMicStream":
                _ = self.onStartMicStream()
            case "stopMicStream":
                self.onStopMicStream()
            default:
                break
            }
        }
    }

    func syncStateScript() -> String {
        let battery = UIDevice.current.batteryLevel >= 0
            ? Int(UIDevice.current.batteryLevel * 100)
            : -1
        let dict: [String: Any] = [
            "mode": modeProvider(),
            "desktopBaseUrl": desktopUrlProvider(),
            "model": UIDevice.current.model,
            "os": "iOS \(UIDevice.current.systemVersion)",
            "battery_pct": battery,
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let json = String(data: data, encoding: .utf8) else {
            return ""
        }
        return "window.__xiaojuNativeState = \(json);"
    }
}
