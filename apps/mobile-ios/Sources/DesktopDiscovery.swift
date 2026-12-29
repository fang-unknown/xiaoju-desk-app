import Foundation
import Network

/// Discovers the XiaoJu Desk macOS/desktop hub on LAN via Bonjour (`_xiaoju-desk._tcp`)
/// using Apple's native `Network.framework` (`NWBrowser`).
final class DesktopDiscovery {
    static let serviceType = "_xiaoju-desk._tcp"

    private let queue = DispatchQueue.main
    private var browser: NWBrowser?
    private var activeEndpoint: NWEndpoint?
    private var pendingConn: NWConnection?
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

        nwBrowser.browseResultsChangedHandler = { [weak self, weak nwBrowser] results, _ in
            guard let self, let nwBrowser, self.browser === nwBrowser else { return }
            if let first = results.first {
                if self.activeEndpoint != first.endpoint {
                    if self.activeEndpoint != nil { self.onDesktopLost() }
                    self.activeEndpoint = first.endpoint
                    self.resolve(endpoint: first.endpoint)
                }
            } else if self.activeEndpoint != nil {
                self.activeEndpoint = nil
                self.pendingConn?.cancel()
                self.pendingConn = nil
                self.onDesktopLost()
            }
        }

        nwBrowser.start(queue: queue)
        self.browser = nwBrowser
    }

    func stop() {
        pendingConn?.stateUpdateHandler = nil
        pendingConn?.cancel()
        pendingConn = nil
        browser?.cancel()
        browser = nil
        activeEndpoint = nil
    }

    private func resolve(endpoint: NWEndpoint) {
        pendingConn?.stateUpdateHandler = nil
        pendingConn?.cancel()
        let params = NWParameters.tcp
        if let ipOptions = params.defaultProtocolStack.internetProtocol as? NWProtocolIP.Options {
            ipOptions.version = .v4
        }
        let conn = NWConnection(to: endpoint, using: params)
        pendingConn = conn
        conn.stateUpdateHandler = { [weak self, weak conn] state in
            guard let self, let conn, self.pendingConn === conn else { return }
            switch state {
            case .ready:
                if let remote = conn.currentPath?.remoteEndpoint,
                   case let .hostPort(host, port) = remote {
                    let raw = "\(host)"
                    let clean = Self.cleanHost(raw)
                    if !clean.lowercased().hasPrefix("fe80:") {
                        let formattedHost = clean.contains(":") ? "[\(clean)]" : clean
                        let url = "http://\(formattedHost):\(port.rawValue)"
                        self.onDesktopFound(url)
                    }
                }
                conn.stateUpdateHandler = nil
                conn.cancel()
                if self.pendingConn === conn { self.pendingConn = nil }
            case .failed:
                if self.activeEndpoint == endpoint {
                    self.activeEndpoint = nil
                }
                conn.stateUpdateHandler = nil
                conn.cancel()
                if self.pendingConn === conn { self.pendingConn = nil }
            case .cancelled:
                conn.stateUpdateHandler = nil
                if self.pendingConn === conn { self.pendingConn = nil }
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
