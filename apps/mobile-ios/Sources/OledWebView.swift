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
        coordinator.stopAll()
    }

    final class Coordinator: NSObject, WKNavigationDelegate {
        private weak var webView: WKWebView?
        private var bridge: XiaoJuNativeBridge?
        private var discovery: DesktopDiscovery?
        private var ambientMeter: AmbientAudioMeter?
        private var micStreamer: MicStreamHelper?
        private let cameraHelper = CameraSnapshotHelper()

        private var currentMode: String = "standalone"
        private var desktopBaseUrl: String = ""
        private var manualDesktopUrl: String = ""

        func makeBridge() -> XiaoJuNativeBridge {
            let meter = AmbientAudioMeter { [weak self] energy, beat, bands in
                guard let self, self.currentMode == "standalone" else { return }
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

            let streamer = MicStreamHelper { [weak self] in self?.desktopBaseUrl ?? "" }
            self.micStreamer = streamer

            let b = XiaoJuNativeBridge(
                modeProvider: { [weak self] in self?.currentMode ?? "standalone" },
                desktopUrlProvider: { [weak self] in self?.desktopBaseUrl ?? "" },
                onStartAmbientFft: { [weak self] in self?.ambientMeter?.start() ?? false },
                onStopAmbientFft: { [weak self] in self?.ambientMeter?.stop() },
                onCaptureCamera: { [weak self] in
                    guard let self else { return }
                    self.cameraHelper.captureJpegBase64 { b64 in
                        guard let b64, !b64.isEmpty else { return }
                        let escaped = b64.replacingOccurrences(of: "\"", with: "")
                        let js = "fetch('/api/camera/upload',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({image_b64:'\(escaped)'})});"
                        DispatchQueue.main.async {
                            self.webView?.evaluateJavaScript(js, completionHandler: nil)
                        }
                    }
                },
                onStartMicStream: { [weak self] in self?.micStreamer?.start() ?? false },
                onStopMicStream: { [weak self] in self?.micStreamer?.stop() },
                onSetManualDesktopUrl: { [weak self] raw in
                    guard let self else { return }
                    let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "/"))
                    self.manualDesktopUrl = clean
                    UserDefaults.standard.set(clean, forKey: "xiaoju_manual_desktop_url")
                    if !clean.isEmpty {
                        self.currentMode = "paired"
                        self.desktopBaseUrl = clean
                        self.ambientMeter?.stop()
                    } else {
                        self.currentMode = "standalone"
                        self.desktopBaseUrl = ""
                        self.micStreamer?.stop()
                    }
                    self.notifyModeToWebView()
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
                self.manualDesktopUrl = saved
                self.currentMode = "paired"
                self.desktopBaseUrl = saved
            }

            let disc = DesktopDiscovery(
                onDesktopFound: { [weak self] baseUrl in
                    guard let self, self.manualDesktopUrl.isEmpty else { return }
                    self.currentMode = "paired"
                    self.desktopBaseUrl = baseUrl
                    self.ambientMeter?.stop()
                    self.notifyModeToWebView()
                },
                onDesktopLost: { [weak self] in
                    guard let self, self.manualDesktopUrl.isEmpty else { return }
                    self.currentMode = "standalone"
                    self.desktopBaseUrl = ""
                    self.micStreamer?.stop()
                    self.notifyModeToWebView()
                }
            )
            disc.start()
            self.discovery = disc
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            notifyModeToWebView()
        }

        func stopAll() {
            discovery?.stop()
            ambientMeter?.stop()
            micStreamer?.stop()
            UIApplication.shared.isIdleTimerDisabled = false
        }

        private func notifyModeToWebView() {
            guard let webView, let bridge else { return }
            let syncJs = bridge.syncStateScript()
            let modeEscaped = currentMode.replacingOccurrences(of: "\"", with: "\\\"")
            let urlEscaped = desktopBaseUrl.replacingOccurrences(of: "\"", with: "\\\"")
            let notifyJs = "\(syncJs) if(window.XiaoJuBridge&&typeof window.XiaoJuBridge.onModeChange==='function'){window.XiaoJuBridge.onModeChange(\"\(modeEscaped)\",\"\(urlEscaped)\");}"
            DispatchQueue.main.async {
                webView.evaluateJavaScript(notifyJs, completionHandler: nil)
            }
        }
    }
}
