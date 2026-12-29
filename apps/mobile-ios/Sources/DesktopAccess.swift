import Foundation

// Never forward pairing codes or audio to an HTTP redirect destination.
private final class DirectOnly: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

struct DesktopAccess: Equatable {
    let base: String
    let token: String

    enum Result: Equatable {
        case verified(DesktopAccess), needsCode, throttled, unavailable
    }

    static func session() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        return URLSession(configuration: config, delegate: DirectOnly(), delegateQueue: nil)
    }

    private struct Ping: Decodable {
        let app: String
        let auth_required: Bool?
        let ok: Bool?
    }
    private struct Presence: Decodable {
        let present: Bool
        let idle_sec: Double
    }

    // Only a protected response proves access. Older hubs may omit auth_required.
    static func verify(base: String, token: String) async -> Result {
        guard let origin = URLComponents(string: base),
              ["http", "https"].contains(origin.scheme), let host = origin.host, !host.isEmpty,
              origin.user == nil, origin.password == nil, origin.path.isEmpty,
              origin.query == nil, origin.fragment == nil,
              let pingURL = URL(string: base + "/api/ping"),
              let checkURL = URL(string: base + "/api/presence") else { return .unavailable }
        let client = session()
        defer { client.invalidateAndCancel() }
        do {
            let (body, response) = try await client.data(for: URLRequest(url: pingURL, timeoutInterval: 3))
            guard (response as? HTTPURLResponse)?.statusCode == 200,
                  let ping = try? JSONDecoder().decode(Ping.self, from: body),
                  ping.app == "xiaoju-desk", ping.ok != false else { return .unavailable }
            if ping.auth_required == true && token.isEmpty { return .needsCode }
            try Task.checkCancellation()
            // With no capability flag, try the legacy open endpoint before
            // disclosing a stored code. Only a challenge warrants a retry.
            var credential = ping.auth_required == true ? token : ""
            var request = URLRequest(url: checkURL, timeoutInterval: 3)
            if !credential.isEmpty { request.setValue(credential, forHTTPHeaderField: "X-XiaoJu-Token") }
            var (data, result) = try await client.data(for: request)
            if ping.auth_required == nil, !token.isEmpty,
               (result as? HTTPURLResponse)?.statusCode == 401 {
                try Task.checkCancellation()
                credential = token
                request.setValue(token, forHTTPHeaderField: "X-XiaoJu-Token")
                (data, result) = try await client.data(for: request)
            }
            switch (result as? HTTPURLResponse)?.statusCode {
            case 401, 403: return .needsCode
            case 429: return .throttled
            case 200:
                _ = try JSONDecoder().decode(Presence.self, from: data)
                return .verified(DesktopAccess(base: base, token: credential))
            default: return .unavailable
            }
        } catch {
            return .unavailable
        }
    }
}
