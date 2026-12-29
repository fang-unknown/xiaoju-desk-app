import AVFoundation
import AudioToolbox
import Foundation
import Security
import UIKit
import WebKit

/// Injects `window.XiaoJuNative` into WKWebView with aligned JS API contract
/// for `apps/oled-display/bridge.js` across iOS and Android.
final class XiaoJuNativeBridge: NSObject, WKScriptMessageHandler {
    static let handlerName = "xiaojuNative"

    private let modeProvider: () -> String
    private let desktopUrlProvider: () -> String
    private let detectedDesktopUrlProvider: () -> String
    private let pairedMicEnabledProvider: () -> Bool
    private let onSetPairedMicEnabled: (Bool) -> Void
    private let onStartAmbientFft: () -> Bool
    private let onStopAmbientFft: () -> Void
    private let onCaptureCamera: () -> Void
    private let onStartFaceTrack: (Int) -> Void
    private let onStopFaceTrack: () -> Void
    private let onStartMicStream: () -> Bool
    private let onStopMicStream: () -> Void
    private let onSetManualDesktopUrl: (String) -> Void
    private let onReconnectDesktop: () -> Void
    private let onScanDesktops: () -> Void
    private let onProbeCampEndpoints: (String) -> Void
    private let lanTokenProvider: () -> String
    private let onSetLanToken: (String) -> Void
    private let onScanPairingQr: () -> Void
    private let onUpdateResult: (String) -> Void
    private let synthesizer = AVSpeechSynthesizer()
    private var ttsPlayer: AVAudioPlayer?

    init(
        modeProvider: @escaping () -> String,
        desktopUrlProvider: @escaping () -> String,
        detectedDesktopUrlProvider: @escaping () -> String = { "" },
        pairedMicEnabledProvider: @escaping () -> Bool = { true },
        onSetPairedMicEnabled: @escaping (Bool) -> Void = { _ in },
        onStartAmbientFft: @escaping () -> Bool,
        onStopAmbientFft: @escaping () -> Void,
        onCaptureCamera: @escaping () -> Void,
        onStartFaceTrack: @escaping (Int) -> Void = { _ in },
        onStopFaceTrack: @escaping () -> Void = {},
        onStartMicStream: @escaping () -> Bool,
        onStopMicStream: @escaping () -> Void,
        onSetManualDesktopUrl: @escaping (String) -> Void = { _ in },
        onReconnectDesktop: @escaping () -> Void = {},
        onScanDesktops: @escaping () -> Void = {},
        onProbeCampEndpoints: @escaping (String) -> Void = { _ in },
        lanTokenProvider: @escaping () -> String = { "" },
        onSetLanToken: @escaping (String) -> Void = { _ in },
        onScanPairingQr: @escaping () -> Void = {},
        onUpdateResult: @escaping (String) -> Void = { _ in }
    ) {
        self.modeProvider = modeProvider
        self.desktopUrlProvider = desktopUrlProvider
        self.detectedDesktopUrlProvider = detectedDesktopUrlProvider
        self.pairedMicEnabledProvider = pairedMicEnabledProvider
        self.onSetPairedMicEnabled = onSetPairedMicEnabled
        self.onStartAmbientFft = onStartAmbientFft
        self.onStopAmbientFft = onStopAmbientFft
        self.onCaptureCamera = onCaptureCamera
        self.onStartFaceTrack = onStartFaceTrack
        self.onStopFaceTrack = onStopFaceTrack
        self.onStartMicStream = onStartMicStream
        self.onStopMicStream = onStopMicStream
        self.onSetManualDesktopUrl = onSetManualDesktopUrl
        self.onReconnectDesktop = onReconnectDesktop
        self.onScanDesktops = onScanDesktops
        self.onProbeCampEndpoints = onProbeCampEndpoints
        self.lanTokenProvider = lanTokenProvider
        self.onSetLanToken = onSetLanToken
        self.onScanPairingQr = onScanPairingQr
        self.onUpdateResult = onUpdateResult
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
            detectedDesktopUrl: "",
            pairedMicEnabled: true,
            needsNotice: \(TelemetryClient.shared.needsStatisticsNotice),
            telemetryEnabled: \(TelemetryClient.shared.isEnabled),
            statisticsAvailable: \(TelemetryClient.shared.statisticsAvailable),
            statisticsEnabled: \(TelemetryClient.shared.statisticsEnabled),
            safeArea: { left: 0, right: 0, top: 0, bottom: 0 },
            model: "\(UIDevice.current.model)",
            os: "iOS \(UIDevice.current.systemVersion)"
          };
          window.XiaoJuNative = {
            setKeepScreenOn(enabled) { post("setKeepScreenOn", Boolean(enabled)); },
            setBrightness(level) { post("setBrightness", Number(level)); },
            haptic(style) { post("haptic", String(style || "light")); },
            playPetSound(event, count) { post("playPetSound", { event: String(event || ""), count: Number(count) || 1 }); },
            getMode() { return window.__xiaojuNativeState.mode || "standalone"; },
            getDesktopBaseUrl() { return window.__xiaojuNativeState.desktopBaseUrl || ""; },
            getDetectedDesktopUrl() { return window.__xiaojuNativeState.detectedDesktopUrl || ""; },
            startAmbientFft() { post("startAmbientFft", true); return true; },
            stopAmbientFft() { post("stopAmbientFft", true); },
            captureCameraFrame() { post("captureCameraFrame", true); return ""; },
            startFaceTrack(durationMs) { post("startFaceTrack", Number(durationMs) || 20000); return true; },
            stopFaceTrack() { post("stopFaceTrack", true); },
            startMicStream() { post("startMicStream", true); return true; },
            stopMicStream() { post("stopMicStream", true); },
            isPairedMicEnabled() { return window.__xiaojuNativeState.pairedMicEnabled !== false; },
            setPairedMicEnabled(enabled) {
              window.__xiaojuNativeState.pairedMicEnabled = Boolean(enabled);
              post("setPairedMicEnabled", Boolean(enabled));
            },
            setManualDesktopUrl(url) { post("setManualDesktopUrl", String(url || "")); },
            reconnectDesktop() { post("reconnectDesktop", true); return true; },
            scanDesktops() { post("scanDesktops", true); return true; },
            probeCampEndpoints(endpointsJson) { post("probeCampEndpoints", String(endpointsJson || "[]")); return true; },
            getDisplayCutout() { return JSON.stringify(window.__xiaojuNativeState.safeArea || { left: 0, right: 0, top: 0, bottom: 0 }); },
            getLanToken() { return window.__xiaojuNativeState.lanToken || ""; },
            setLanToken(tok) {
              const clean = String(tok || "").trim();
              window.__xiaojuNativeState.lanToken = clean;
              post("setLanToken", clean);
            },
            scanPairingQr() { post("scanPairingQr", true); },
            copyToClipboard(text) { post("copyToClipboard", String(text || "")); return true; },
            speakText(text) { post("speakText", String(text || "")); },
            speakStandaloneVoice(text, cfgJson) {
              post("speakStandaloneVoice", { text: String(text || ""), cfg: String(cfgJson || "{}") });
            },
            getOfflineAsrStatus() {
              return JSON.stringify({ installed: false, downloading: false, progressPct: 0, error: "" });
            },
            statisticsAvailable() { return !!window.__xiaojuNativeState.statisticsAvailable; },
            needsStatisticsNotice() { return !!window.__xiaojuNativeState.needsNotice; },
            isStatisticsEnabled() { return !!window.__xiaojuNativeState.statisticsEnabled; },
            setStatisticsEnabled(enabled) {
              window.__xiaojuNativeState.needsNotice = false;
              window.__xiaojuNativeState.statisticsEnabled = !!enabled;
              post("setStatisticsEnabled", !!enabled);
            },
            setTelemetryEnabled(enabled) { window.__xiaojuNativeState.telemetryEnabled = !!enabled; post("setTelemetryEnabled", Boolean(enabled)); },
            isTelemetryEnabled() { return window.__xiaojuNativeState.telemetryEnabled !== false; },
            checkForUpdates: window.__xiaojuNativeState.statisticsAvailable
              ? () => post("checkForUpdates", true) : undefined,
            getUpdateStatus() { return window.__xiaojuNativeState.lastUpdate || ""; },
            saveSecret(name, value) {
              const k = String(name || "").trim();
              if (!k) return false;
              const v = String(value || "");
              window.__xiaojuNativeState.secrets = window.__xiaojuNativeState.secrets || {};
              window.__xiaojuNativeState.secrets[k] = v;
              post("saveSecret", { name: k, value: v });
              return true;
            },
            loadSecret(name) {
              const k = String(name || "").trim();
              if (!k) return "";
              return (window.__xiaojuNativeState.secrets && window.__xiaojuNativeState.secrets[k]) || "";
            },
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
            case "playPetSound":
                AudioServicesPlaySystemSound(1104)
            case "copyToClipboard":
                let text = (body["payload"] as? String) ?? ""
                if !text.isEmpty {
                    UIPasteboard.general.string = text
                }
            case "startAmbientFft":
                _ = self.onStartAmbientFft()
            case "stopAmbientFft":
                self.onStopAmbientFft()
            case "captureCameraFrame":
                self.onCaptureCamera()
            case "startFaceTrack":
                let ms = (body["payload"] as? Int) ?? Int((body["payload"] as? Double) ?? 20000)
                self.onStartFaceTrack(ms)
            case "stopFaceTrack":
                self.onStopFaceTrack()
            case "startMicStream":
                _ = self.onStartMicStream()
            case "stopMicStream":
                self.onStopMicStream()
            case "setPairedMicEnabled":
                let enabled = (body["payload"] as? Bool) ?? false
                self.onSetPairedMicEnabled(enabled)
            case "setManualDesktopUrl":
                let url = (body["payload"] as? String) ?? ""
                self.onSetManualDesktopUrl(url)
            case "reconnectDesktop":
                self.onReconnectDesktop()
            case "scanDesktops":
                self.onScanDesktops()
            case "probeCampEndpoints":
                let raw = (body["payload"] as? String) ?? "[]"
                self.onProbeCampEndpoints(raw)
            case "setLanToken":
                let tok = (body["payload"] as? String) ?? ""
                self.onSetLanToken(tok)
            case "scanPairingQr":
                self.onScanPairingQr()
            case "speakText":
                let text = (body["payload"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                self.speakWithSystemTts(text)
            case "speakStandaloneVoice":
                if let obj = body["payload"] as? [String: Any] {
                    let text = (obj["text"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    let cfgStr = (obj["cfg"] as? String) ?? "{}"
                    self.speakStandalone(text: text, cfgJson: cfgStr)
                }
            case "setStatisticsEnabled":
                TelemetryClient.shared.statisticsEnabled = (body["payload"] as? Bool) ?? false
            case "setTelemetryEnabled":
                let enabled = (body["payload"] as? Bool) ?? true
                TelemetryClient.shared.isEnabled = enabled
            case "checkForUpdates":
                TelemetryClient.shared.checkForUpdates(manual: true) { [weak self] json in
                    if !json.isEmpty {
                        self?.onUpdateResult(json)
                    }
                }
            case "saveSecret":
                if let obj = body["payload"] as? [String: Any],
                   let name = obj["name"] as? String {
                    let val = obj["value"] as? String ?? ""
                    Self.saveKeychainSecret(account: name, value: val)
                }
            default:
                break
            }
        }
    }

    private func speakWithSystemTts(_ text: String) {
        guard !text.isEmpty else { return }
        if synthesizer.isSpeaking { synthesizer.stopSpeaking(at: .immediate) }
        let utt = AVSpeechUtterance(string: text)
        utt.voice = AVSpeechSynthesisVoice(language: "zh-CN")
        synthesizer.speak(utt)
    }

    private func speakStandalone(text: String, cfgJson: String) {
        guard !text.isEmpty else { return }
        if let data = cfgJson.data(using: .utf8),
           let cfg = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let engine = cfg["engine"] as? String,
           engine == "custom_api",
           let rawBase = (cfg["baseUrl"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawBase.isEmpty {
            let cleanBase = rawBase.hasPrefix("http") ? rawBase : "https://\(rawBase)"
            let urlStr = cleanBase.hasSuffix("/audio/speech")
                ? cleanBase
                : cleanBase.trimmingCharacters(in: CharacterSet(charactersIn: "/")) + "/audio/speech"
            guard let url = URL(string: urlStr) else {
                speakWithSystemTts(text)
                return
            }
            var req = URLRequest(url: url, timeoutInterval: 12)
            req.httpMethod = "POST"
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            if let key = (cfg["apiKey"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !key.isEmpty {
                req.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            }
            let model = (cfg["model"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "tts-1"
            let voice = (cfg["voice"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "alloy"
            req.httpBody = try? JSONSerialization.data(withJSONObject: [
                "model": model.isEmpty ? "tts-1" : model,
                "voice": voice.isEmpty ? "alloy" : voice,
                "input": text,
                "response_format": "mp3",
            ])
            URLSession.shared.dataTask(with: req) { [weak self] audioData, resp, _ in
                let ok = ((resp as? HTTPURLResponse)?.statusCode ?? 0) == 200
                if ok, let audioData, !audioData.isEmpty {
                    DispatchQueue.main.async {
                        do {
                            self?.ttsPlayer = try AVAudioPlayer(data: audioData)
                            self?.ttsPlayer?.play()
                        } catch {
                            self?.speakWithSystemTts(text)
                        }
                    }
                } else {
                    DispatchQueue.main.async {
                        self?.speakWithSystemTts(text)
                    }
                }
            }.resume()
            return
        }
        speakWithSystemTts(text)
    }

    private func currentMemoryStats() -> (pct: Int, usedGb: Double, totGb: Double) {
        let total = Double(ProcessInfo.processInfo.physicalMemory) / 1_073_741_824.0
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<mach_task_basic_info>.size) / 4
        let kerr: kern_return_t = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: 1) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        let used = (kerr == KERN_SUCCESS) ? Double(info.resident_size) / 1_073_741_824.0 : 0.0
        let pct = total > 0 ? min(100, max(1, Int((used / total) * 100.0))) : 0
        return (pct, (used * 10).rounded() / 10, (total * 10).rounded() / 10)
    }

    private func currentDiskStats() -> (pct: Int, freeGb: Int) {
        let homeUrl = URL(fileURLWithPath: NSHomeDirectory())
        guard let vals = try? homeUrl.resourceValues(forKeys: [.volumeTotalCapacityKey, .volumeAvailableCapacityKey]),
              let tot = vals.volumeTotalCapacity, tot > 0,
              let avail = vals.volumeAvailableCapacity else {
            return (0, 0)
        }
        let used = max(0, tot - avail)
        let pct = min(100, max(0, Int((Double(used) / Double(tot)) * 100.0)))
        let freeGb = max(0, Int(Double(avail) / 1_073_741_824.0))
        return (pct, freeGb)
    }

    private func currentSafeAreaDict() -> [String: Int] {
        guard let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene,
              let win = scene.windows.first(where: { $0.isKeyWindow }) ?? scene.windows.first else {
            return ["left": 0, "right": 0, "top": 0, "bottom": 0]
        }
        let insets = win.safeAreaInsets
        return [
            "safeLeft": Int(insets.left.rounded()),
            "safeRight": Int(insets.right.rounded()),
            "safeTop": Int(insets.top.rounded()),
            "safeBottom": Int(insets.bottom.rounded()),
            "cutouts": [] as [[String: Any]],
        ]
    }

    private static let keychainService = "com.xiaoju.desk.secrets"
    private static let managedSecretKeys = ["llmApiKey", "asrApiKey", "ttsApiKey"]

    private static func saveKeychainSecret(account: String, value: String) {
        let acct = account.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !acct.isEmpty else { return }
        let baseQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: keychainService,
            kSecAttrAccount as String: acct,
        ]
        SecItemDelete(baseQuery as CFDictionary)
        guard !value.isEmpty, let data = value.data(using: .utf8) else { return }
        var addQuery = baseQuery
        addQuery[kSecValueData as String] = data
        addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(addQuery as CFDictionary, nil)
    }

    private static func loadKeychainSecret(account: String) -> String {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: keychainService,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        guard status == errSecSuccess,
              let data = item as? Data,
              let str = String(data: data, encoding: .utf8) else {
            return ""
        }
        return str
    }

    private static func loadAllKeychainSecrets() -> [String: String] {
        var out: [String: String] = [:]
        for key in managedSecretKeys {
            let val = loadKeychainSecret(account: key)
            if !val.isEmpty {
                out[key] = val
            }
        }
        return out
    }

    func syncStateScript() -> String {
        let battery = UIDevice.current.batteryLevel >= 0
            ? Int(UIDevice.current.batteryLevel * 100)
            : -1
        let state = UIDevice.current.batteryState
        let charging = (state == .charging || state == .full)
        let mem = currentMemoryStats()
        let disk = currentDiskStats()
        let dict: [String: Any] = [
            "mode": modeProvider(),
            "desktopBaseUrl": desktopUrlProvider(),
            "detectedDesktopUrl": detectedDesktopUrlProvider(),
            "pairedMicEnabled": pairedMicEnabledProvider(),
            "lanToken": lanTokenProvider(),
            "model": UIDevice.current.model,
            "os": "iOS \(UIDevice.current.systemVersion)",
            "battery_pct": battery,
            "charging": charging,
            "plugged_in": charging,
            "mem_pct": mem.pct,
            "mem_used_gb": mem.usedGb,
            "mem_tot_gb": mem.totGb,
            "disk_pct": disk.pct,
            "free_gb": disk.freeGb,
            "wifi_ok": true,
            "safeArea": currentSafeAreaDict(),
            "needsNotice": TelemetryClient.shared.needsStatisticsNotice,
            "statisticsAvailable": TelemetryClient.shared.statisticsAvailable,
            "statisticsEnabled": TelemetryClient.shared.statisticsEnabled,
            "telemetryEnabled": TelemetryClient.shared.isEnabled,
            "lastUpdate": TelemetryClient.shared.cachedUpdateJSON,
            "secrets": Self.loadAllKeychainSecrets(),
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let json = String(data: data, encoding: .utf8) else {
            return ""
        }
        return "window.__xiaojuNativeState = \(json);"
    }
}
