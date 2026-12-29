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
    private let keyCheckedDay = "xiaoju.updates.checkedDay"
    private var sending = false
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
            defaults.set(!resolveEndpoint().isEmpty, forKey: keyEnabled)
        }
    }

    var statisticsAvailable: Bool { resolveEndpoint().hasPrefix("https://") }

    var needsStatisticsNotice: Bool {
        Bundle.main.object(forInfoDictionaryKey: "XiaoJuOfficialBuild") as? String == "1" &&
        ProcessInfo.processInfo.environment["DO_NOT_TRACK"] != "1" &&
        statisticsAvailable && isEnabled && defaults.object(forKey: "xiaoju.statistics.optIn") == nil
    }

    var statisticsEnabled: Bool {
        get { defaults.bool(forKey: "xiaoju.statistics.optIn") }
        set {
            defaults.set(newValue, forKey: "xiaoju.statistics.optIn")
            if newValue { heartbeat() }
        }
    }

    var isEnabled: Bool {
        get { defaults.bool(forKey: keyEnabled) }
        set {
            if !isEnabled && defaults.object(forKey: "xiaoju.statistics.optIn") == nil { statisticsEnabled = false }
            defaults.set(newValue, forKey: keyEnabled)
        }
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

    // Called on the main thread at foreground entry and while the display stays active.
    func heartbeat() {
        let today = utcDayStamp()
        guard !sending, statisticsEnabled, statisticsAvailable,
              ProcessInfo.processInfo.environment["DO_NOT_TRACK"] != "1",
              defaults.string(forKey: keyLastPingDay) != today,
              let url = URL(string: resolveEndpoint()) else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.timeoutInterval = 8
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try? JSONSerialization.data(withJSONObject: [
            "install_id": ensureInstallId(), "platform": "ios", "app_ver": currentAppVersion,
            "os_ver": "iOS \(UIDevice.current.systemVersion)"
        ])
        sending = true
        URLSession.shared.dataTask(with: req) { [weak self] _, response, _ in
            let ok = (200...299).contains((response as? HTTPURLResponse)?.statusCode ?? 0)
            DispatchQueue.main.async {
                guard let self else { return }
                self.sending = false
                if ok { self.defaults.set(today, forKey: self.keyLastPingDay) }
            }
        }.resume()
    }

    func checkForUpdates(manual: Bool = false, completion: ((String) -> Void)? = nil) {
        let curVer = currentAppVersion
        let endpoint = resolveEndpoint()
        let dnt = ProcessInfo.processInfo.environment["DO_NOT_TRACK"] == "1"
        let allowed = isEnabled && !dnt
        let today = utcDayStamp()

        if !endpoint.hasPrefix("https://") {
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
            if !allowed || defaults.string(forKey: keyCheckedDay) == today {
                return
            }
        }

        guard let url = URL(string: endpoint) else { return }
        let payload: [String: Any] = [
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
                    self.defaults.set(today, forKey: self.keyCheckedDay)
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
