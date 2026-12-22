import Foundation
import Network

/// Discovers the XiaoJu Desk macOS/desktop hub on LAN via Bonjour (`_xiaoju-desk._tcp`)
/// using Apple's native `Network.framework` (`NWBrowser`).
final class DesktopDiscovery {
    static let serviceType = "_xiaoju-desk._tcp"

    private let queue = DispatchQueue(label: "com.xiaoju.desk.discovery")
    private var browser: NWBrowser?
    private var activeEndpoint: NWEndpoint?
    private let onDesktopFound: (String) -> Void
    private let onDesktopLost: () -> Void

    init(
        onDesktopFound: @escaping (String) -> Void,
        onDesktopLost: @escaping () -> Void
    ) {
        self.onDesktopFound = onDesktopFound
        self.onDesktopLost = onDesktopLost
    }

    func start() {
        stop()
        let params = NWParameters()
        params.includePeerToPeer = true
        let descriptor = NWBrowser.Descriptor.bonjour(type: Self.serviceType, domain: "local.")
        let nwBrowser = NWBrowser(for: descriptor, using: params)

        nwBrowser.browseResultsChangedHandler = { [weak self] results, _ in
            guard let self else { return }
            if let first = results.first {
                if self.activeEndpoint != first.endpoint {
                    self.activeEndpoint = first.endpoint
                    self.resolve(endpoint: first.endpoint)
                }
            } else if self.activeEndpoint != nil {
                self.activeEndpoint = nil
                DispatchQueue.main.async {
                    self.onDesktopLost()
                }
            }
        }

        nwBrowser.start(queue: queue)
        self.browser = nwBrowser
    }

    func stop() {
        browser?.cancel()
        browser = nil
        activeEndpoint = nil
    }

    private func resolve(endpoint: NWEndpoint) {
        let conn = NWConnection(to: endpoint, using: .tcp)
        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                if let remote = conn.currentPath?.remoteEndpoint,
                   case let .hostPort(host, port) = remote {
                    let rawHost = Self.cleanHost("\(host)")
                    let scheme = "http"
                    let url = "\(scheme)://\(rawHost):\(port.rawValue)"
                    DispatchQueue.main.async {
                        self.onDesktopFound(url)
                    }
                }
                conn.cancel()
            case .failed, .cancelled:
                conn.cancel()
            default:
                break
            }
        }
        conn.start(queue: queue)
    }

    private static func cleanHost(_ raw: String) -> String {
        if let pct = raw.firstIndex(of: "%") {
            return String(raw[..<pct])
        }
        return raw
    }
}
