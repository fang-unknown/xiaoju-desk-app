import SwiftUI
import WebKit

struct OledWebView: UIViewRepresentable {
    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []

        let schemeHandler = OledSchemeHandler()
        config.setURLSchemeHandler(schemeHandler, forURLScheme: OledSchemeHandler.scheme)

        let bridge = context.coordinator.makeBridge()
        config.userContentController.add(bridge, name: XiaoJuNativeBridge.handlerName)
        config.userContentController.addUserScript(bridge.makeBootstrapUserScript())
        // SwiftUI already presents the OLED edge to edge. Browser fullscreen is redundant here.
        config.userContentController.addUserScript(WKUserScript(
            source: "document.querySelector('.fs-btn')?.remove();",
            injectionTime: .atDocumentEnd,
            forMainFrameOnly: true
        ))

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.isOpaque = false
        webView.backgroundColor = .black
        webView.scrollView.backgroundColor = .black
        webView.scrollView.bounces = false
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.navigationDelegate = context.coordinator
        webView.uiDelegate = context.coordinator

        context.coordinator.attach(webView: webView)

        let indexStr = "\(OledSchemeHandler.scheme)://oled/index.html"
        if let url = URL(string: indexStr) {
            webView.load(URLRequest(url: url))
        }
        return webView
    }

    func updateUIView(_ uiView: WKWebView, context: Context) {}

    static func dismantleUIView(_ uiView: WKWebView, coordinator: Coordinator) {
        uiView.configuration.userContentController.removeScriptMessageHandler(
            forName: XiaoJuNativeBridge.handlerName
        )
        coordinator.stopAll()
    }

    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        private weak var webView: WKWebView?
        private var bridge: XiaoJuNativeBridge?
        private var discovery: DesktopDiscovery?
        private var ambientMeter: AmbientAudioMeter?
        private var micStreamer: MicStreamHelper?
        private var motionHelper: MotionSensorHelper?
        private var faceTracker: FaceTrackerHelper?
        private var telemetryTimer: Timer?
        private var desktopProbe: Task<Void, Never>?
        private var verified: DesktopAccess?
        private var pendingCode: DesktopAccess?
        private var awaitingCode = false
        private var suspended = false
        private var lastBase = UserDefaults.standard.string(forKey: "xiaoju_verified_desktop") ?? ""
        private var probeGeneration = 0
        private var missedProbes = 0
        private let cameraHelper = CameraSnapshotHelper()

        private let stateLock = NSLock()
        private var currentMode: String = "standalone"
        private var desktopBaseUrl: String = ""
        private var detectedDesktopUrl: String = ""
        private var manualDesktopUrl: String = ""
        private var forceStandalone: Bool = false
        private var pairedMicEnabled: Bool = UserDefaults.standard.object(forKey: "xiaoju_paired_mic_enabled") as? Bool ?? true
        private var lanPairToken = ""
        private var lifecycleObservers: [NSObjectProtocol] = []

        private func readState<T>(_ block: () -> T) -> T {
            stateLock.lock()
            defer { stateLock.unlock() }
            return block()
        }

        private func writeState(_ block: () -> Void) {
            stateLock.lock()
            block()
            stateLock.unlock()
        }

        private static func jsQuote(_ raw: String) -> String {
            if let data = try? JSONSerialization.data(withJSONObject: [raw], options: []),
               let arr = String(data: data, encoding: .utf8),
               arr.count >= 2 {
                return String(arr.dropFirst().dropLast())
            }
            return "\"\""
        }

        func makeBridge() -> XiaoJuNativeBridge {
            let meter = AmbientAudioMeter { [weak self] energy, beat, bands in
                guard let self, self.readState({ self.currentMode == "standalone" }) else { return }
                let bandsStr = bands.map { String(format: "%.3f", $0) }.joined(separator: ",")
                let js = String(
                    format: "if(typeof window.liveBeat==='object'){Object.assign(window.liveBeat,{energy:%.3f,beat:%.3f,bands:[%@],ts:Date.now()/1000});}",
                    energy,
                    beat,
                    bandsStr
                )
                DispatchQueue.main.async {
                    self.webView?.evaluateJavaScript(js, completionHandler: nil)
                }
            }
            self.ambientMeter = meter

            let streamer = MicStreamHelper()
            streamer.onRevalidate = { [weak self] in
                guard let self else { return }
                self.cancelProbe()
                self.revokeAccess()
                self.checkDesktop()
            }
            self.micStreamer = streamer

            let b = XiaoJuNativeBridge(
                modeProvider: { [weak self] in self?.readState { self?.currentMode ?? "standalone" } ?? "standalone" },
                desktopUrlProvider: { [weak self] in self?.readState { self?.desktopBaseUrl ?? "" } ?? "" },
                detectedDesktopUrlProvider: { [weak self] in self?.readState { self?.detectedDesktopUrl ?? "" } ?? "" },
                pairedMicEnabledProvider: { [weak self] in self?.readState { self?.pairedMicEnabled ?? true } ?? true },
                onSetPairedMicEnabled: { [weak self] enabled in
                    guard let self else { return }
                    self.writeState { self.pairedMicEnabled = enabled }
                    UserDefaults.standard.set(enabled, forKey: "xiaoju_paired_mic_enabled")
                    if enabled {
                        self.ensurePairedMicStreaming()
                    } else {
                        self.micStreamer?.stop()
                    }
                },
                onStartAmbientFft: { [weak self] in self?.ambientMeter?.start() ?? false },
                onStopAmbientFft: { [weak self] in self?.ambientMeter?.stop() },
                onCaptureCamera: { [weak self] in
                    guard let self, let access = self.verified, !self.suspended else { return }
                    let generation = self.probeGeneration
                    self.faceTracker?.stop()
                    self.cameraHelper.captureJpegBase64 { b64 in
                        guard let b64, !b64.isEmpty else { return }
                        let escaped = b64.replacingOccurrences(of: "\"", with: "")
                        let js = "fetch('/api/camera/upload',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({image_b64:'\(escaped)'})});"
                        DispatchQueue.main.async {
                            guard self.probeGeneration == generation, self.verified == access,
                                  !self.suspended else { return }
                            self.webView?.evaluateJavaScript(js, completionHandler: nil)
                        }
                    }
                },
                onStartFaceTrack: { [weak self] ms in
                    self?.faceTracker?.start(durationMs: ms)
                },
                onStopFaceTrack: { [weak self] in
                    self?.faceTracker?.stop()
                },
                onStartMicStream: { [weak self] in self?.ensurePairedMicStreaming() ?? false },
                onStopMicStream: { [weak self] in self?.micStreamer?.stop() },
                onSetManualDesktopUrl: { [weak self] raw in
                    guard let self else { return }
                    let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
                    UserDefaults.standard.set(clean, forKey: "xiaoju_manual_desktop_url")
                    self.writeState {
                        self.manualDesktopUrl = clean
                        self.forceStandalone = clean.isEmpty
                    }
                    self.changeTarget(clean)
                },
                onReconnectDesktop: { [weak self] in
                    guard let self else { return }
                    self.writeState { self.forceStandalone = false }
                    self.discovery?.start()
                    let fallback = self.readState {
                        self.manualDesktopUrl.isEmpty ? self.detectedDesktopUrl : self.manualDesktopUrl
                    }
                    if !fallback.isEmpty { self.changeTarget(fallback) }
                },
                onScanDesktops: { [weak self] in
                    guard let self else { return }
                    self.discovery?.start()
                    let detected = self.readState { self.detectedDesktopUrl }
                    if !detected.isEmpty {
                        self.dispatchDesktopList([["name": "XiaoJu Desk", "url": detected]])
                    }
                },
                onProbeCampEndpoints: { [weak self] rawJson in
                    self?.probeCampEndpointsAsync(rawJson)
                },
                lanTokenProvider: { [weak self] in self?.readState { self?.lanPairToken ?? "" } ?? "" },
                onScanPairingQr: { [weak self] in
                    self?.presentQrScanner()
                },
                onUpdateResult: { [weak self] json in
                    DispatchQueue.main.async {
                        self?.webView?.evaluateJavaScript(
                            "window.dispatchEvent(new CustomEvent('xiaoju-update',{detail:\(json)}));",
                            completionHandler: nil
                        )
                    }
                }
            )
            self.bridge = b
            return b
        }

        func attach(webView: WKWebView) {
            self.webView = webView
            UIApplication.shared.isIdleTimerDisabled = true
            let saved = (UserDefaults.standard.string(forKey: "xiaoju_manual_desktop_url") ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !saved.isEmpty {
                self.writeState {
                    self.manualDesktopUrl = saved
                }
            }

            let disc = DesktopDiscovery(
                onDesktopFound: { [weak self] baseUrl in
                    guard let self else { return }
                    guard !self.suspended else { return }
                    self.dispatchDesktopList([["name": "XiaoJu Desk", "url": baseUrl]])
                    guard self.detectedDesktopUrl != baseUrl else { return }
                    self.writeState { self.detectedDesktopUrl = baseUrl }
                    guard self.manualDesktopUrl.isEmpty, !self.forceStandalone else { return }
                    self.changeTarget(self.lastBase.isEmpty || self.lastBase == baseUrl ? baseUrl : "")
                },
                onDesktopLost: { [weak self] in
                    guard let self else { return }
                    self.writeState { self.detectedDesktopUrl = "" }
                    let shouldDrop = self.readState { self.manualDesktopUrl.isEmpty }
                    if shouldDrop { self.changeTarget("") }
                }
            )
            disc.start()
            self.discovery = disc

            let motion = MotionSensorHelper(
                onTilt: { [weak self] x, y in
                    let js = String(format: "if(typeof window.onMotionTilt==='function'){window.onMotionTilt(%.3f,%.3f);}", x, y)
                    DispatchQueue.main.async {
                        self?.webView?.evaluateJavaScript(js, completionHandler: nil)
                    }
                },
                onShake: { [weak self] in
                    DispatchQueue.main.async {
                        self?.webView?.evaluateJavaScript("if(typeof window.onMotionShake==='function'){window.onMotionShake();}", completionHandler: nil)
                    }
                },
                onFaceDownChange: { [weak self] down in
                    let js = "if(typeof window.onFaceDownChange==='function'){window.onFaceDownChange(\(down ? "true" : "false"));}"
                    DispatchQueue.main.async {
                        self?.webView?.evaluateJavaScript(js, completionHandler: nil)
                    }
                }
            )
            motion.start()
            self.motionHelper = motion

            self.faceTracker = FaceTrackerHelper { [weak self] hasFace, nx, ny, size in
                let js = String(
                    format: "if(typeof window.onNativeFaceTrack==='function'){window.onNativeFaceTrack(%@,%.3f,%.3f,%.3f);}",
                    hasFace ? "true" : "false", nx, ny, size
                )
                DispatchQueue.main.async {
                    self?.webView?.evaluateJavaScript(js, completionHandler: nil)
                }
            }

            self.telemetryTimer?.invalidate()
            self.telemetryTimer = Timer.scheduledTimer(withTimeInterval: 5.0, repeats: true) { [weak self] _ in
                guard let self, let webView = self.webView, let bridge = self.bridge else { return }
                self.checkDesktop()
                let syncJs = bridge.syncStateScript()
                if !syncJs.isEmpty {
                    webView.evaluateJavaScript(syncJs, completionHandler: nil)
                }
            }

            let nc = NotificationCenter.default
            let bgObs = nc.addObserver(
                forName: UIApplication.didEnterBackgroundNotification,
                object: nil,
                queue: .main
            ) { [weak self] _ in
                self?.suspended = true
                self?.changeTarget("")
                self?.writeState { self?.detectedDesktopUrl = "" }
                self?.discovery?.stop()
                self?.ambientMeter?.stop()
                self?.micStreamer?.stop()
                self?.motionHelper?.stop()
                self?.faceTracker?.stop()
            }
            let fgObs = nc.addObserver(
                forName: UIApplication.willEnterForegroundNotification,
                object: nil,
                queue: .main
            ) { [weak self] _ in
                self?.suspended = false
                self?.discovery?.start()
                self?.motionHelper?.start()
                self?.checkDesktop()
                self?.notifyModeToWebView()
            }
            lifecycleObservers = [bgObs, fgObs]
            checkDesktop()
        }

        @discardableResult
        private func ensurePairedMicStreaming() -> Bool {
            guard !suspended, UIApplication.shared.applicationState != .background,
                  let access = verified, access.base == target,
                  readState({ currentMode == "paired" && pairedMicEnabled && desktopBaseUrl == access.base }) else {
                micStreamer?.stop()
                return false
            }
            return micStreamer?.start(access: access) ?? false
        }

        private func dispatchDesktopList(_ list: [[String: String]]) {
            guard let data = try? JSONSerialization.data(withJSONObject: list),
                  let json = String(data: data, encoding: .utf8) else { return }
            DispatchQueue.main.async { [weak self] in
                self?.webView?.evaluateJavaScript(
                    "window.dispatchEvent(new CustomEvent('xiaoju:desktops',{detail:\(json)}));",
                    completionHandler: nil
                )
            }
        }

        private func probeCampEndpointsAsync(_ rawJson: String) {
            guard let data = rawJson.data(using: .utf8),
                  let items = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]],
                  !items.isEmpty else { return }
            let group = DispatchGroup()
            let lock = NSLock()
            var results: [[String: Any]] = []
            for item in items.prefix(16) {
                let name = (item["name"] as? String) ?? "节点"
                let urlStr = (item["url"] as? String) ?? ""
                guard let url = URL(string: urlStr) else { continue }
                group.enter()
                let t0 = Date()
                var req = URLRequest(url: url, timeoutInterval: 2.5)
                req.httpMethod = "HEAD"
                URLSession.shared.dataTask(with: req) { _, resp, err in
                    let ms = max(1, Int(Date().timeIntervalSince(t0) * 1000))
                    let ok = (err == nil && resp != nil)
                    lock.lock()
                    results.append(["name": name, "ok": ok, "ms": ok ? ms : 0])
                    lock.unlock()
                    group.leave()
                }.resume()
            }
            group.notify(queue: .main) { [weak self] in
                guard let out = try? JSONSerialization.data(withJSONObject: results),
                      let json = String(data: out, encoding: .utf8) else { return }
                self?.webView?.evaluateJavaScript(
                    "window.dispatchEvent(new CustomEvent('xiaoju:camp-probe-results',{detail:\(json)}));",
                    completionHandler: nil
                )
            }
        }

        private static func pairingCode(_ input: String?) -> String? {
            let code = (input ?? "").filter { !$0.isWhitespace && $0 != "-" }
            guard code.utf8.count == 6, code.utf8.allSatisfy({ (48...57).contains($0) }) else {
                return nil
            }
            return code
        }

        // The bundled OLED page uses window.prompt after a pairing challenge.
        func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String,
                     defaultText: String?, initiatedByFrame frame: WKFrameInfo,
                     completionHandler: @escaping (String?) -> Void) {
            guard frame.isMainFrame, let url = webView.url,
                  url.scheme == OledSchemeHandler.scheme, url.host == "oled",
                  let root = webView.window?.rootViewController, root.presentedViewController == nil else {
                completionHandler(nil)
                return
            }
            let base = target
            let generation = probeGeneration
            presentCodeInput(root, message: "请输入电脑上显示的 6 位配对码。") { [weak self] code in
                // Keep the new PIN out of JS until native verification succeeds.
                completionHandler(nil)
                guard let self, let code, !base.isEmpty, self.target == base,
                      self.probeGeneration == generation else { return }
                self.changeTarget(base, code: code)
            }
        }

        private func presentCodeInput(_ root: UIViewController, message: String,
                                      completionHandler: @escaping (String?) -> Void) {
            let alert = UIAlertController(title: "输入配对码", message: message, preferredStyle: .alert)
            let confirm = UIAlertAction(title: "配对", style: .default) { [weak alert] _ in
                completionHandler(Self.pairingCode(alert?.textFields?.first?.text))
            }
            confirm.isEnabled = false
            alert.addTextField { field in
                field.keyboardType = .numberPad
                field.isSecureTextEntry = true
                field.addAction(UIAction { [weak field, weak confirm] _ in
                    confirm?.isEnabled = Self.pairingCode(field?.text) != nil
                }, for: .editingChanged)
            }
            alert.addAction(UIAlertAction(title: "取消", style: .cancel) { _ in completionHandler(nil) })
            alert.addAction(confirm)
            root.present(alert, animated: true)
        }

        private func presentQrScanner() {
            DispatchQueue.main.async { [weak self] in
                guard let self,
                      let root = self.webView?.window?.rootViewController,
                      root.presentedViewController == nil else {
                    return
                }
                let vc = QrScanViewController()
                vc.modalPresentationStyle = .fullScreen
                vc.onScanned = { [weak self] raw in
                    self?.handleScannedPairingQr(raw)
                }
                root.present(vc, animated: true)
            }
        }

        private func handleScannedPairingQr(_ raw: String) {
            var parsedToken = ""
            var parsedBaseUrl = ""
            if let comps = URLComponents(string: raw),
               let scheme = comps.scheme?.lowercased(),
               (scheme == "http" || scheme == "https"),
               let host = comps.host {
                parsedToken = comps.queryItems?.first(where: { $0.name == "token" })?.value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                let portPart = comps.port.map { ":\($0)" } ?? ""
                parsedBaseUrl = "\(scheme)://\(host)\(portPart)"
            } else {
                parsedToken = raw.replacingOccurrences(of: " ", with: "").replacingOccurrences(of: "-", with: "")
            }

            let code = Self.pairingCode(parsedToken)
            guard parsedToken.isEmpty || code != nil else { return }
            if !parsedBaseUrl.isEmpty {
                writeState {
                    self.forceStandalone = false
                    self.manualDesktopUrl = parsedBaseUrl
                }
                UserDefaults.standard.set(parsedBaseUrl, forKey: "xiaoju_manual_desktop_url")
                changeTarget(parsedBaseUrl, code: code)
            } else if let code, !target.isEmpty {
                changeTarget(target, code: code)
            }
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            notifyModeToWebView()
        }

        private func cancelProbe() {
            probeGeneration += 1
            desktopProbe?.cancel()
            desktopProbe = nil
        }

        private var target: String {
            readState { forceStandalone ? "" : (manualDesktopUrl.isEmpty ? detectedDesktopUrl : manualDesktopUrl) }
        }

        private func revokeAccess() {
            verified = nil
            micStreamer?.stop()
            guard readState({ currentMode == "paired" }) else { return }
            writeState {
                currentMode = "standalone"
                desktopBaseUrl = ""
                lanPairToken = ""
            }
            notifyModeToWebView()
        }

        private func changeTarget(_ base: String, code: String? = nil) {
            cancelProbe()
            revokeAccess()
            missedProbes = 0
            awaitingCode = false
            pendingCode = code.map { DesktopAccess(base: base, token: $0) }
            if !base.isEmpty { checkDesktop(explicit: true) }
        }

        private func checkDesktop(explicit: Bool = false) {
            guard !suspended, !awaitingCode, desktopProbe == nil,
                  UIApplication.shared.applicationState != .background else { return }
            let base = target
            guard !base.isEmpty else { return }
            // Bonjour may find a different computer after resume. Never silently switch.
            guard explicit || !manualDesktopUrl.isEmpty || lastBase.isEmpty || lastBase == base else { return }
            let saved = lastBase == base ? Self.pairingCode(UserDefaults.standard.string(forKey: "xiaoju_lan_token")) : nil
            let token = pendingCode?.base == base ? (pendingCode?.token ?? "") : (saved ?? "")
            let generation = probeGeneration
            desktopProbe = Task { @MainActor [weak self] in
                let result = await DesktopAccess.verify(base: base, token: token)
                guard let self, !Task.isCancelled, generation == self.probeGeneration else { return }
                self.desktopProbe = nil
                guard self.target == base, !self.suspended else { return }
                switch result {
                case .verified(let access):
                    self.missedProbes = 0
                    self.pendingCode = nil
                    guard self.verified != access else { return }
                    self.revokeAccess()
                    self.verified = access
                    self.lastBase = base
                    UserDefaults.standard.set(access.token, forKey: "xiaoju_lan_token")
                    UserDefaults.standard.set(base, forKey: "xiaoju_verified_desktop")
                    self.writeState {
                        self.currentMode = "paired"
                        self.desktopBaseUrl = base
                        self.lanPairToken = access.token
                    }
                    self.ambientMeter?.stop()
                    self.notifyModeToWebView()
                    self.ensurePairedMicStreaming()
                case .needsCode, .throttled:
                    self.revokeAccess()
                    self.pendingCode = nil
                    guard let root = self.webView?.window?.rootViewController,
                          root.presentedViewController == nil else { return }
                    self.awaitingCode = true
                    let message = result == .throttled ? "尝试次数过多，请稍后重试。" :
                        (token.isEmpty ? "请输入电脑上显示的 6 位配对码。" : "配对码无效，请核对后重试。")
                    self.presentCodeInput(root, message: message) { [weak self] code in
                        guard let self, self.probeGeneration == generation, self.target == base else { return }
                        if let code {
                            self.changeTarget(base, code: code)
                        } else {
                            self.webView?.evaluateJavaScript("document.getElementById('xj-btn-pair')?.replaceChildren('重试')")
                        }
                    }
                case .unavailable:
                    self.revokeAccess()
                    self.missedProbes += 1
                    if self.missedProbes == 1 {
                        self.webView?.evaluateJavaScript("window.dispatchEvent(new Event('xiaoju:connection-failed'))", completionHandler: nil)
                    }
                }
            }
        }

        func stopAll() {
            suspended = true
            cancelProbe()
            telemetryTimer?.invalidate()
            telemetryTimer = nil
            for obs in lifecycleObservers {
                NotificationCenter.default.removeObserver(obs)
            }
            lifecycleObservers.removeAll()
            discovery?.stop()
            ambientMeter?.stop()
            micStreamer?.stop()
            motionHelper?.stop()
            faceTracker?.stop()
            UIApplication.shared.isIdleTimerDisabled = false
        }

        private func notifyModeToWebView() {
            guard let webView, let bridge else { return }
            let syncJs = bridge.syncStateScript()
            let (mode, url) = readState { (self.currentMode, self.desktopBaseUrl) }
            let modeLit = Self.jsQuote(mode)
            let urlLit = Self.jsQuote(url)
            let token = Self.jsQuote(readState { lanPairToken })
            let notifyJs = """
            \(syncJs)
            if (window.XiaoJuBridge) {
                const bridge = window.XiaoJuBridge;
                if (\(modeLit) === 'standalone') bridge.onModeChange('standalone', '');
                if (bridge.getLanToken() !== \(token)) bridge.setLanToken(\(token));
                if (\(modeLit) === 'paired') bridge.onModeChange('paired', \(urlLit));
            }
            """
            webView.evaluateJavaScript(notifyJs, completionHandler: nil)
        }
    }
}
