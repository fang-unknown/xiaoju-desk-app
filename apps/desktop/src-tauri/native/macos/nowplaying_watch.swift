import CryptoKit
import Foundation

let outJson = "/tmp/mac_now_playing.json"
let outArt = "/tmp/mac_now_playing_art.bin"

guard let handle = dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_NOW) else {
    fputs("[nowplaying_watch] Failed to load MediaRemote\n", stderr)
    exit(1)
}

typealias GetPlayingFn = @convention(c) (DispatchQueue, @escaping (Bool) -> Void) -> Void
typealias GetInfoFn = @convention(c) (DispatchQueue, @escaping (NSDictionary?) -> Void) -> Void
typealias GetClientFn = @convention(c) (DispatchQueue, @escaping (AnyObject?) -> Void) -> Void
typealias ClientStrFn = @convention(c) (AnyObject) -> Unmanaged<CFString>?

guard let symGetPlaying = dlsym(handle, "MRMediaRemoteGetNowPlayingApplicationIsPlaying"),
      let symGetInfo = dlsym(handle, "MRMediaRemoteGetNowPlayingInfo"),
      let symGetClient = dlsym(handle, "MRMediaRemoteGetNowPlayingClient"),
      let symGetBundleId = dlsym(handle, "MRNowPlayingClientGetBundleIdentifier"),
      let symGetDisplayName = dlsym(handle, "MRNowPlayingClientGetDisplayName") else {
    fputs("[nowplaying_watch] Missing required MediaRemote symbols\n", stderr)
    exit(1)
}

let getPlaying = unsafeBitCast(symGetPlaying, to: GetPlayingFn.self)
let getInfo = unsafeBitCast(symGetInfo, to: GetInfoFn.self)
let getClient = unsafeBitCast(symGetClient, to: GetClientFn.self)
let getBundleId = unsafeBitCast(symGetBundleId, to: ClientStrFn.self)
let getDisplayName = unsafeBitCast(symGetDisplayName, to: ClientStrFn.self)

let q = DispatchQueue.global(qos: .utility)
var lastArtHash = ""
var lastJsonText = ""

func sha1Hex(_ data: Data) -> String {
    let digest = Insecure.SHA1.hash(data: data)
    return digest.map { String(format: "%02x", $0) }.joined()
}

while true {
    autoreleasepool {
        let g = DispatchGroup()
        var playing = false
        var infoDict: NSDictionary? = nil
        var bundleId = ""
        var displayName = ""

        g.enter()
        getPlaying(q) { p in
            playing = p
            g.leave()
        }

        g.enter()
        getInfo(q) { d in
            infoDict = d
            g.leave()
        }

        g.enter()
        getClient(q) { c in
            if let client = c {
                if let b = getBundleId(client)?.takeUnretainedValue() as String? {
                    bundleId = b
                }
                if let n = getDisplayName(client)?.takeUnretainedValue() as String? {
                    displayName = n
                }
            }
            g.leave()
        }

        _ = g.wait(timeout: .now() + 1.5)

        let title = (infoDict?["kMRMediaRemoteNowPlayingInfoTitle"] as? String) ?? ""
        let artist = (infoDict?["kMRMediaRemoteNowPlayingInfoArtist"] as? String) ?? ""
        let album = (infoDict?["kMRMediaRemoteNowPlayingInfoAlbum"] as? String) ?? ""
        let duration = (infoDict?["kMRMediaRemoteNowPlayingInfoDuration"] as? NSNumber)?.doubleValue ?? 0.0
        let elapsed = (infoDict?["kMRMediaRemoteNowPlayingInfoElapsedTime"] as? NSNumber)?.doubleValue ?? 0.0
        let rate = (infoDict?["kMRMediaRemoteNowPlayingInfoPlaybackRate"] as? NSNumber)?.doubleValue ?? 0.0
        let tsDate = infoDict?["kMRMediaRemoteNowPlayingInfoTimestamp"] as? Date
        let ts = tsDate?.timeIntervalSince1970 ?? 0.0
        let rawMediaType = (infoDict?["kMRMediaRemoteNowPlayingInfoMediaType"] as? String) ?? ""
        let mediaTypeLower = rawMediaType.lowercased()
        let mediaType = mediaTypeLower.contains("video") ? "video" : (mediaTypeLower.contains("music") || mediaTypeLower.contains("audio") ? "music" : "")

        var artHash = ""
        if let artData = infoDict?["kMRMediaRemoteNowPlayingInfoArtworkData"] as? Data, !artData.isEmpty {
            artHash = sha1Hex(artData)
            if artHash != lastArtHash {
                try? artData.write(to: URL(fileURLWithPath: outArt), options: .atomic)
                lastArtHash = artHash
            }
        }

        let payload: [String: Any] = [
            "is_playing": playing,
            "title": title,
            "artist": artist,
            "album": album,
            "duration": duration,
            "elapsed": elapsed,
            "rate": rate,
            "ts": ts,
            "art_hash": artHash,
            "client_bundle": bundleId,
            "client_name": displayName,
            "media_type": mediaType,
            "updated_at": Date().timeIntervalSince1970,
        ]

        if let data = try? JSONSerialization.data(withJSONObject: payload, options: []),
           let txt = String(data: data, encoding: .utf8) {
            if txt != lastJsonText {
                try? txt.write(toFile: outJson, atomically: true, encoding: .utf8)
                lastJsonText = txt
            }
        }
    }
    usleep(800_000)
}
