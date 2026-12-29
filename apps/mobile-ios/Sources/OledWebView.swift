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

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.isOpaque = false
        webView.backgroundColor = .black
        webView.scrollView.backgroundColor = .black
        webView.scrollView.bounces = false
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.navigationDelegate = context.coordinator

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

    final class Coordinator: NSObject, WKNavigationDelegate {
        private weak var webView: WKWebView?
        private var bridge: XiaoJuNativeBridge?
        private var discovery: DesktopDiscovery?
        private var ambientMeter: AmbientAudioMeter?
        private var micStreamer: MicStreamHelper?
        private var motionHelper: MotionSensorHelper?
        private var faceTracker: FaceTrackerHelper?
        private var telemetryTimer: Timer?
        private var desktopProbe: URLSessionDataTask?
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
        private var lanPairToken: String = UserDefaults.standard.string(forKey: "xiaoju_lan_token") ?? ""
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

            let streamer = MicStreamHelper(
                desktopUrlProvider: { [weak self] in self?.readState { self?.desktopBaseUrl ?? "" } ?? "" },
                tokenProvider: { [weak self] in self?.readState { self?.lanPairToken ?? "" } ?? "" }
            )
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
                    guard let self else { return }
                    self.faceTracker?.stop()
                    self.cameraHelper.captureJpegBase64 { b64 in
                        guard let b64, !b64.isEmpty else { return }
                        let escaped = b64.replacingOccurrences(of: "\"", with: "")
                        let js = "fetch('/api/camera/upload',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({image_b64:'\(escaped)'})});"
                        DispatchQueue.main.async {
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
                onStartMicStream: { [weak self] in
                    guard let self, self.readState({ self.currentMode == "paired" && self.pairedMicEnabled }) else { return false }
                    return self.micStreamer?.start() ?? false
                },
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
                        !self.detectedDesktopUrl.isEmpty ? self.detectedDesktopUrl : self.manualDesktopUrl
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
                onSetLanToken: { [weak self] raw in
                    guard let self else { return }
                    let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                    self.writeState { self.lanPairToken = clean }
                    UserDefaults.standard.set(clean, forKey: "xiaoju_lan_token")
                },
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
                    self.writeState { self.detectedDesktopUrl = baseUrl }
                    self.dispatchDesktopList([["name": "XiaoJu Desk", "url": baseUrl]])
                    let shouldAccept = self.readState {
                        self.manualDesktopUrl.isEmpty
                            && !self.forceStandalone
                            && !(self.currentMode == "paired" && !self.desktopBaseUrl.isEmpty && self.desktopBaseUrl != baseUrl)
                    }
                    if shouldAccept { self.changeTarget(baseUrl) }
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
                self?.cancelProbe()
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
                self?.discovery?.start()
                self?.motionHelper?.start()
                self?.checkDesktop()
                self?.ensurePairedMicStreaming()
                self?.notifyModeToWebView()
            }
            lifecycleObservers = [bgObs, fgObs]
            checkDesktop()
        }

        private func ensurePairedMicStreaming() {
            let shouldStream = readState { self.currentMode == "paired" && self.pairedMicEnabled && !self.desktopBaseUrl.isEmpty }
            if shouldStream {
                _ = micStreamer?.start()
            } else {
                micStreamer?.stop()
            }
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

        private func presentQrScanner() {
            DispatchQueue.main.async { [weak self] in
                guard let self,
                      let scene = UIApplication.shared.connectedScenes.first as? UIWindowScene,
                      let root = scene.windows.first(where: { $0.isKeyWindow })?.rootViewController else {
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

            if !parsedToken.isEmpty {
                writeState { self.lanPairToken = parsedToken }
                UserDefaults.standard.set(parsedToken, forKey: "xiaoju_lan_token")
            }
            if !parsedBaseUrl.isEmpty {
                writeState {
                    self.forceStandalone = false
                    self.manualDesktopUrl = parsedBaseUrl
                }
                UserDefaults.standard.set(parsedBaseUrl, forKey: "xiaoju_manual_desktop_url")
                changeTarget(parsedBaseUrl)
            }
            let tokLit = Self.jsQuote(readState { self.lanPairToken })
            DispatchQueue.main.async { [weak self] in
                self?.webView?.evaluateJavaScript(
                    "if(window.XiaoJuBridge&&typeof window.XiaoJuBridge.setLanToken==='function'){window.XiaoJuBridge.setLanToken(\(tokLit));}",
                    completionHandler: nil
                )
                self?.notifyModeToWebView()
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

        private func changeTarget(_ target: String) {
            cancelProbe()
            missedProbes = 0
            if readState({ currentMode == "paired" && desktopBaseUrl != target }) {
                micStreamer?.stop()
                writeState {
                    currentMode = "standalone"
                    desktopBaseUrl = ""
                }
                notifyModeToWebView()
            }
            if !target.isEmpty { checkDesktop() }
        }

        // Manual URLs and scanned codes can outlive a desktop session or a network change.
        private func checkDesktop() {
            guard desktopProbe == nil, UIApplication.shared.applicationState != .background else { return }
            let target = readState { forceStandalone ? "" : (manualDesktopUrl.isEmpty ? detectedDesktopUrl : manualDesktopUrl) }
            guard !target.isEmpty, let url = URL(string: target + "/api/ping") else { return }
            let generation = probeGeneration
            let request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 3)
            let task = URLSession.shared.dataTask(with: request) { [weak self] data, response, _ in
                let json = data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
                let alive = (response as? HTTPURLResponse)?.statusCode == 200 && json?["app"] as? String == "xiaoju-desk"
                DispatchQueue.main.async {
                    guard let self, self.probeGeneration == generation else { return }
                    self.desktopProbe = nil
                    let paired = self.readState { self.currentMode == "paired" }
                    self.missedProbes = alive ? 0 : self.missedProbes + 1
                    if !alive && !paired && self.missedProbes == 1 {
                        self.webView?.evaluateJavaScript("window.dispatchEvent(new Event('xiaoju:connection-failed'))", completionHandler: nil)
                    }
                    if alive {
                        if !paired {
                            self.writeState {
                                self.currentMode = "paired"
                                self.desktopBaseUrl = target
                            }
                            self.ambientMeter?.stop()
                            self.notifyModeToWebView()
                            self.ensurePairedMicStreaming()
                        }
                    } else if paired && self.missedProbes >= 2 {
                        self.changeTarget("")
                    }
                }
            }
            desktopProbe = task
            task.resume()
        }

        func stopAll() {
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
            let notifyJs = "\(syncJs) if(window.XiaoJuBridge&&typeof window.XiaoJuBridge.onModeChange==='function'){window.XiaoJuBridge.onModeChange(\(modeLit),\(urlLit));}"
            DispatchQueue.main.async {
                webView.evaluateJavaScript(notifyJs, completionHandler: nil)
            }
        }
    }
}
