import Foundation
import UIKit

/// Zero-dependency anonymous install heartbeat + update checker for iOS.
/// - Generates a random UUID v4 stored in UserDefaults (never collects IDFA/IDFV or IP).
/// - Automatic startup check runs at most once per UTC day and skips if disabled or endpoint empty.
final class TelemetryClient {
    static let shared = TelemetryClient()

    private let defaults = UserDefaults.standard
    private let keyEnabled = "xiaoju.telemetry.enabled"
    private let keyInstallId = "xiaoju.telemetry.install_id"
    private let keyEndpoint = "xiaoju.telemetry.endpoint"
    private let keyLastPingDay = "xiaoju.telemetry.last_ping_day"

    private let cacheLock = NSLock()
    private var _cachedUpdateJSON: String = ""
    var cachedUpdateJSON: String {
        get {
            cacheLock.lock()
            defer { cacheLock.unlock() }
            return _cachedUpdateJSON
        }
        set {
            cacheLock.lock()
            _cachedUpdateJSON = newValue
            cacheLock.unlock()
        }
    }

    private init() {
        if defaults.object(forKey: keyEnabled) == nil {
            defaults.set(true, forKey: keyEnabled)
        }
    }

    var isEnabled: Bool {
        get { defaults.bool(forKey: keyEnabled) }
        set { defaults.set(newValue, forKey: keyEnabled) }
    }

    private var currentAppVersion: String {
        (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String) ?? "0.1.0"
    }

    private func resolveEndpoint() -> String {
        if let override = defaults.string(forKey: keyEndpoint)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !override.isEmpty {
            return override
        }
        if let plistVal = Bundle.main.infoDictionary?["XiaoJuUpdateEndpoint"] as? String {
            let trimmed = plistVal.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty && !trimmed.hasPrefix("$(") {
                return trimmed
            }
        }
        return ""
    }

    private func ensureInstallId() -> String {
        if let existing = defaults.string(forKey: keyInstallId), existing.count >= 8 {
            return existing
        }
        let created = UUID().uuidString.lowercased()
        defaults.set(created, forKey: keyInstallId)
        return created
    }

    private func utcDayStamp() -> String {
        let day = Int(Date().timeIntervalSince1970 / 86_400)
        return "day-\(day)"
    }

    func checkForUpdates(manual: Bool = false, completion: ((String) -> Void)? = nil) {
        let curVer = currentAppVersion
        let endpoint = resolveEndpoint()
        let allowed = isEnabled
        let today = utcDayStamp()

        if endpoint.isEmpty {
            if manual {
                let err = serializeJSON([
                    "current_ver": curVer,
                    "latest_ver": curVer,
                    "has_update": false,
                    "error": "未配置更新检查地址（本地开发版默认关闭）",
                ])
                cachedUpdateJSON = err
                completion?(err)
            }
            return
        }

        if !manual {
            if !allowed || defaults.string(forKey: keyLastPingDay) == today {
                return
            }
        }

        guard let url = URL(string: endpoint) else { return }
        let installId = allowed ? ensureInstallId() : ""
        let payload: [String: Any] = [
            "install_id": installId,
            "platform": "ios",
            "app_ver": curVer,
            "os_ver": "iOS \(UIDevice.current.systemVersion)",
        ]

        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.timeoutInterval = 6
        req.setValue("application/json; charset=utf-8", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONSerialization.data(withJSONObject: payload)

        URLSession.shared.dataTask(with: req) { [weak self] data, resp, err in
            guard let self else { return }
            if let err {
                if manual {
                    let msg = self.serializeJSON([
                        "current_ver": curVer,
                        "latest_ver": curVer,
                        "has_update": false,
                        "error": err.localizedDescription,
                    ])
                    self.cachedUpdateJSON = msg
                    completion?(msg)
                }
                return
            }
            let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if (200...299).contains(status), let data,
               var obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] {
                obj["current_ver"] = curVer
                let jsonStr = self.serializeJSON(obj)
                self.cachedUpdateJSON = jsonStr
                if allowed {
                    self.defaults.set(today, forKey: self.keyLastPingDay)
                }
                completion?(jsonStr)
            } else if manual {
                let msg = self.serializeJSON([
                    "current_ver": curVer,
                    "latest_ver": curVer,
                    "has_update": false,
                    "error": "HTTP \(status)",
                ])
                self.cachedUpdateJSON = msg
                completion?(msg)
            }
        }.resume()
    }

    private func serializeJSON(_ dict: [String: Any]) -> String {
        guard let data = try? JSONSerialization.data(withJSONObject: dict),
              let str = String(data: data, encoding: .utf8) else {
            return "{}"
        }
        return str
    }
}
