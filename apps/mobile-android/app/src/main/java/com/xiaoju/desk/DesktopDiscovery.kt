package com.xiaoju.desk

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.net.wifi.WifiManager
import org.json.JSONObject
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.Socket
import java.util.Collections
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

data class DiscoveredDesktop(
    val name: String,
    val url: String,
    val via: String,
)

/**
 * Discovers the XiaoJu Desk desktop hub on the local Wi-Fi network via mDNS (_xiaoju-desk._tcp.).
 * Automatically transitions the mobile shell between standalone mode and paired desktop mode.
 */
class DesktopDiscovery(
    context: Context,
    private val onDesktopFound: (baseUrl: String) -> Unit,
    private val onDesktopLost: (lostUrl: String) -> Unit,
) {
    private val nsdManager = context.getSystemService(Context.NSD_SERVICE) as? NsdManager
    private val wifiManager = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
    private var multicastLock: WifiManager.MulticastLock? = null
    private val running = AtomicBoolean(false)
    private val resolving = AtomicBoolean(false)
    private val pendingResolves = ConcurrentLinkedQueue<NsdServiceInfo>()
    private val activeServices = java.util.concurrent.ConcurrentHashMap<String, String>()

    private val discoveryListener = object : NsdManager.DiscoveryListener {
        override fun onDiscoveryStarted(serviceType: String) {}

        override fun onServiceFound(serviceInfo: NsdServiceInfo) {
            if (!serviceInfo.serviceType.contains("xiaoju-desk")) return
            resolveService(serviceInfo)
        }

        override fun onServiceLost(serviceInfo: NsdServiceInfo) {
            val lostUrl = activeServices.remove(serviceInfo.serviceName)
            if (!lostUrl.isNullOrEmpty()) {
                onDesktopLost(lostUrl)
            }
        }

        override fun onDiscoveryStopped(serviceType: String) {
            running.set(false)
        }

        override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {
            running.set(false)
        }

        override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {
            running.set(false)
        }
    }

    @Suppress("DEPRECATION")
    private fun resolveService(serviceInfo: NsdServiceInfo) {
        pendingResolves.offer(serviceInfo)
        drainNextResolve()
    }

    @Suppress("DEPRECATION")
    private fun drainNextResolve() {
        val mgr = nsdManager ?: return
        if (!resolving.compareAndSet(false, true)) return
        val next = pendingResolves.poll()
        if (next == null) {
            resolving.set(false)
            return
        }
        try {
            mgr.resolveService(next, object : NsdManager.ResolveListener {
                override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {
                    resolving.set(false)
                    drainNextResolve()
                }

                override fun onServiceResolved(info: NsdServiceInfo) {
                    try {
                        val candidates = buildList {
                            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                                addAll(info.hostAddresses)
                            }
                            info.host?.let { add(it) }
                        }
                        val picked = candidates.firstOrNull { it is java.net.Inet4Address }
                            ?: candidates.firstOrNull { !it.isLinkLocalAddress }
                            ?: candidates.firstOrNull()
                        val hostFormatted = picked?.let { addr ->
                            val raw = addr.hostAddress ?: return@let null
                            if (addr is Inet6Address) {
                                if (addr.isLinkLocalAddress) {
                                    // Link-local IPv6 without interface scope is unroutable; skip so LAN/IPv4 fallback picks up
                                    return@let null
                                }
                                "[${raw.substringBefore('%')}]"
                            } else {
                                raw
                            }
                        }
                        val port = info.port
                        if (!hostFormatted.isNullOrEmpty() && port > 0) {
                            val scheme = "http"
                            val url = "$scheme://$hostFormatted:$port"
                            activeServices[info.serviceName] = url
                            onDesktopFound(url)
                        }
                    } finally {
                        resolving.set(false)
                        drainNextResolve()
                    }
                }
            })
        } catch (_: Exception) {
            resolving.set(false)
            drainNextResolve()
        }
    }

    private val usbProbeRunning = AtomicBoolean(false)
    private var usbProbeThread: Thread? = null

    fun start() {
        try {
            if (multicastLock == null) {
                multicastLock = wifiManager?.createMulticastLock("XiaoJuMdns")?.apply {
                    setReferenceCounted(false)
                }
            }
            if (multicastLock?.isHeld == false) {
                multicastLock?.acquire()
            }
        } catch (_: Exception) {
        }
        val mgr = nsdManager
        if (mgr != null && running.compareAndSet(false, true)) {
            try {
                mgr.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, discoveryListener)
            } catch (_: Exception) {
                running.set(false)
            }
        }
        startUsbLoopbackProbe()
    }

    fun stop() {
        val mgr = nsdManager
        if (mgr != null && running.compareAndSet(true, false)) {
            try {
                mgr.stopServiceDiscovery(discoveryListener)
            } catch (_: Exception) {
            }
        }
        pendingResolves.clear()
        activeServices.clear()
        resolving.set(false)
        try {
            if (multicastLock?.isHeld == true) {
                multicastLock?.release()
            }
        } catch (_: Exception) {
        }
        usbProbeRunning.set(false)
        usbProbeThread?.interrupt()
        usbProbeThread = null
    }

    private fun startUsbLoopbackProbe() {
        if (!usbProbeRunning.compareAndSet(false, true)) return
        usbProbeThread = Thread {
            val scheme = "http"
            val loopbackHost = "127.0.0.1"
            val usbUrl = "$scheme://$loopbackHost:$DEFAULT_PORT"
            var usbConnected = false
            while (usbProbeRunning.get()) {
                if (activeServices.isEmpty()) {
                    val reachable = probeStatus("$usbUrl/api/ping") || probeStatus("$usbUrl/api/status")
                    if (reachable && !usbConnected) {
                        usbConnected = true
                        onDesktopFound(usbUrl)
                    } else if (!reachable && usbConnected) {
                        usbConnected = false
                        onDesktopLost(usbUrl)
                    }
                }
                try {
                    Thread.sleep(3000)
                } catch (_: InterruptedException) {
                    break
                }
            }
        }.apply {
            isDaemon = true
            start()
        }
    }

    private data class ProbedHost(
        val name: String,
        val canonicalIp: String,
    )

    private fun probeDesktopInfo(baseUrl: String): ProbedHost? {
        for (path in arrayOf("/api/ping", "/api/status")) {
            try {
                val conn = (java.net.URL("$baseUrl$path").openConnection() as java.net.HttpURLConnection).apply {
                    connectTimeout = 500
                    readTimeout = 500
                    requestMethod = "GET"
                }
                val code = conn.responseCode
                val body = if (code in 200..299) {
                    conn.inputStream.bufferedReader().use { it.readText() }
                } else {
                    ""
                }
                conn.disconnect()
                if (code !in 200..299) continue
                try {
                    val j = JSONObject(body)
                    val locName = j.optJSONObject("local")?.optString("name", "")?.trim().orEmpty()
                    val name = if (locName.isNotEmpty()) locName else "XiaoJu Desk"
                    val lanIp = j.optString("lan_ip", "").trim()
                    return ProbedHost(name = name, canonicalIp = lanIp)
                } catch (_: Exception) {
                    return ProbedHost(name = "XiaoJu Desk", canonicalIp = "")
                }
            } catch (_: Exception) {
            }
        }
        return null
    }

    private fun probeStatus(urlStr: String): Boolean {
        return try {
            val conn = (java.net.URL(urlStr).openConnection() as java.net.HttpURLConnection).apply {
                connectTimeout = 500
                readTimeout = 500
                requestMethod = "GET"
            }
            val code = conn.responseCode
            val ok = code in 200..299
            conn.disconnect()
            ok
        } catch (_: Exception) {
            false
        }
    }

    private fun getLocalIpv4Prefixes(): List<String> {
        val preferred = mutableListOf<String>()
        val fallback = mutableListOf<String>()
        try {
            val ifaces = NetworkInterface.getNetworkInterfaces() ?: return emptyList()
            while (ifaces.hasMoreElements()) {
                val iface = ifaces.nextElement()
                val name = iface.name.orEmpty().lowercase()
                if (!iface.isUp || iface.isLoopback) continue
                if (name.startsWith("tun") || name.startsWith("ppp") || name.startsWith("rmnet") || name.startsWith("dummy")) continue
                val addrs = iface.inetAddresses
                while (addrs.hasMoreElements()) {
                    val addr = addrs.nextElement()
                    if (addr is Inet4Address && !addr.isLoopbackAddress) {
                        val ip = addr.hostAddress ?: continue
                        val parts = ip.split(".")
                        if (parts.size == 4) {
                            val prefix = "${parts[0]}.${parts[1]}.${parts[2]}"
                            if (name.startsWith("wlan") || name.startsWith("eth") || name.startsWith("en")) {
                                if (!preferred.contains(prefix)) preferred.add(prefix)
                            } else {
                                if (!fallback.contains(prefix)) fallback.add(prefix)
                            }
                        }
                    }
                }
            }
        } catch (_: Exception) {
        }
        return preferred + fallback
    }

    private val lanScanRunning = AtomicBoolean(false)
    private val campScanRunning = AtomicBoolean(false)

    data class DiscoveredLanProbe(
        val name: String,
        val hostPort: String,
        val ms: Int,
    )

    private data class ProbePortDef(
        val port: Int,
        val fallbackLabel: String,
        val scheme: String,
    )

    private fun extractHtmlTitle(raw: String): String? {
        val low = raw.lowercase()
        val s = low.indexOf("<title")
        if (s < 0) return null
        val gt = raw.indexOf('>', s)
        if (gt < 0) return null
        val e = low.indexOf("</title>", gt + 1)
        if (e < 0) return null
        val t = raw.substring(gt + 1, e)
            .replace("\n", " ").replace("\r", " ")
            .replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
            .trim()
        return if (t.isNotEmpty() && t.length <= 48) t else null
    }

    private fun fingerprintLanProbe(ip: String, def: ProbePortDef): String? {
        var raw = ""
        if (def.scheme == "http") {
            try {
                val conn = (java.net.URL("http://$ip:${def.port}/").openConnection() as java.net.HttpURLConnection).apply {
                    connectTimeout = 450
                    readTimeout = 450
                    instanceFollowRedirects = true
                    requestMethod = "GET"
                }
                val serverHdr = (conn.getHeaderField("Server") ?: "").lowercase()
                if (serverHdr.contains("airtunes")) {
                    conn.disconnect()
                    return null
                }
                val stream = try { conn.inputStream } catch (_: Exception) { conn.errorStream }
                if (stream != null) {
                    val buf = ByteArray(8192)
                    val n = stream.read(buf)
                    if (n > 0) raw = String(buf, 0, n, Charsets.UTF_8)
                    stream.close()
                }
                conn.disconnect()
            } catch (_: Exception) {
            }
        }
        val low = raw.lowercase()
        if (low.contains("server: airtunes") || low.contains("airtunes/")) return null
        val title = extractHtmlTitle(raw)
        val tLow = title?.lowercase().orEmpty()
        val lastOctet = ip.substringAfterLast('.', ip)

        val matched = when {
            tLow.contains("proxmox") || def.port == 8006 -> "Proxmox VE"
            tLow.contains("synology") || tLow.contains("diskstation") || tLow.contains("dsm") -> "群晖 DSM"
            tLow.contains("fnos") || tLow.contains("飞牛") || def.port == 5666 -> "飞牛 fnOS"
            tLow.contains("home assistant") || def.port == 8123 -> "Home Assistant"
            tLow.contains("jellyfin") -> "Jellyfin"
            tLow.contains("emby") -> "Emby"
            tLow.contains("plex") -> "Plex"
            tLow.contains("portainer") -> "Portainer"
            tLow.contains("uptime kuma") -> "Uptime Kuma"
            tLow.contains("alist") -> "AList"
            tLow.contains("immich") -> "Immich"
            tLow.contains("navidrome") -> "Navidrome"
            tLow.contains("vuetorrent") -> "qBittorrent"
            tLow.contains("qbittorrent") -> "qBittorrent"
            tLow.contains("transmission") -> "Transmission"
            tLow.contains("moviepilot") -> "MoviePilot"
            tLow.contains("sonarr") -> "Sonarr"
            tLow.contains("radarr") -> "Radarr"
            tLow.contains("lidarr") -> "Lidarr"
            tLow.contains("prowlarr") -> "Prowlarr"
            tLow.contains("bazarr") -> "Bazarr"
            tLow.contains("overseerr") || tLow.contains("jellyseerr") -> "Overseerr"
            tLow.contains("grafana") -> "Grafana"
            tLow.contains("adguard") -> "AdGuard"
            tLow.contains("gitea") -> "Gitea"
            tLow.contains("glances") || def.port == 61208 -> "Glances"
            tLow.contains("netdata") || def.port == 19999 -> "Netdata"
            low.contains("ollama is running") || def.port == 11434 -> "Ollama AI"
            low.contains("cgi-bin/luci") || tLow.contains("openwrt") || tLow.contains("luci") || tLow.contains("ikuai") -> "路由器"
            !title.isNullOrBlank() -> title.take(18)
            def.port == 80 -> if (ip.endsWith(".1")) "路由器" else "Web"
            def.port == 5000 || def.port == 5001 -> if (raw.isEmpty() && def.scheme == "http") return null else def.fallbackLabel
            else -> def.fallbackLabel
        }
        return "$matched($lastOctet)"
    }

    /**
     * Two-stage LAN discovery matching desktop's full 38-port list:
     *   Stage 1: Fast host liveness sweep across local /24 (ICMP/TCP on common ports) -> active IPs
     *   Stage 2: Scan all 38 desktop ports on every active host + HTTP title fingerprinting
     */
    fun scanLanCampProbes(onComplete: (List<DiscoveredLanProbe>) -> Unit) {
        if (!campScanRunning.compareAndSet(false, true)) return
        Thread {
            val results = Collections.synchronizedList(mutableListOf<DiscoveredLanProbe>())
            try {
                val prefixes = getLocalIpv4Prefixes()
                if (prefixes.isNotEmpty()) {
                    val prefix = prefixes.first()
                    val activeHosts = Collections.synchronizedSet(mutableSetOf<String>())
                    activeHosts.add("$prefix.1")
                    activeHosts.add("$prefix.254")

                    // Stage 1: Fast active host discovery (~1.6s)
                    val livenessPorts = intArrayOf(80, 443, 22, 8080, 5000, 5666, 8006, 8123, 8096, 9000, 3000, 8089)
                    val stage1Pool = Executors.newFixedThreadPool(32)
                    try {
                        for (host in 1..254) {
                            val ip = "$prefix.$host"
                            stage1Pool.submit {
                                try {
                                    if (java.net.InetAddress.getByName(ip).isReachable(120)) {
                                        activeHosts.add(ip)
                                        return@submit
                                    }
                                } catch (_: Exception) {
                                }
                                for (p in livenessPorts) {
                                    try {
                                        Socket().use { sock ->
                                            sock.connect(InetSocketAddress(ip, p), 110)
                                        }
                                        activeHosts.add(ip)
                                        return@submit
                                    } catch (_: Exception) {
                                    }
                                }
                            }
                        }
                        stage1Pool.shutdown()
                        stage1Pool.awaitTermination(2600, java.util.concurrent.TimeUnit.MILLISECONDS)
                    } finally {
                        stage1Pool.shutdownNow()
                    }

                    // Stage 2: Full 38-port scan on discovered active hosts (~1.5s)
                    val defs = listOf(
                        ProbePortDef(8006, "Proxmox VE", "https"),
                        ProbePortDef(5000, "Web 服务 (5000)", "http"),
                        ProbePortDef(5001, "HTTPS 服务 (5001)", "https"),
                        ProbePortDef(5666, "飞牛 fnOS", "http"),
                        ProbePortDef(5678, "n8n / AList", "http"),
                        ProbePortDef(61208, "Glances", "http"),
                        ProbePortDef(19999, "Netdata", "http"),
                        ProbePortDef(8090, "Beszel", "http"),
                        ProbePortDef(9100, "Node Exporter", "http"),
                        ProbePortDef(8123, "Home Assistant", "http"),
                        ProbePortDef(9000, "Portainer", "http"),
                        ProbePortDef(9443, "Portainer HTTPS", "https"),
                        ProbePortDef(3001, "Uptime Kuma", "http"),
                        ProbePortDef(3000, "Web (3000)", "http"),
                        ProbePortDef(8096, "Jellyfin / Emby", "http"),
                        ProbePortDef(32400, "Plex", "http"),
                        ProbePortDef(4533, "Navidrome", "http"),
                        ProbePortDef(2283, "Immich", "http"),
                        ProbePortDef(5244, "AList", "http"),
                        ProbePortDef(8080, "Web (8080)", "http"),
                        ProbePortDef(8081, "Web (8081)", "http"),
                        ProbePortDef(8082, "Web (8082)", "http"),
                        ProbePortDef(8083, "Web (8083)", "http"),
                        ProbePortDef(8084, "Web (8084)", "http"),
                        ProbePortDef(8085, "qBittorrent", "http"),
                        ProbePortDef(8086, "Web (8086)", "http"),
                        ProbePortDef(8088, "Web (8088)", "http"),
                        ProbePortDef(8686, "Lidarr", "http"),
                        ProbePortDef(8989, "Sonarr", "http"),
                        ProbePortDef(7878, "Radarr", "http"),
                        ProbePortDef(9696, "Prowlarr", "http"),
                        ProbePortDef(9091, "Transmission", "http"),
                        ProbePortDef(6767, "Bazarr", "http"),
                        ProbePortDef(5055, "Overseerr", "http"),
                        ProbePortDef(8384, "Syncthing", "http"),
                        ProbePortDef(11434, "Ollama AI", "http"),
                        ProbePortDef(7860, "AI WebUI", "http"),
                        ProbePortDef(80, "Web 服务", "http"),
                    )
                    val openHits = Collections.synchronizedList(mutableListOf<Triple<String, ProbePortDef, Int>>())
                    val hostSnap = activeHosts.toList().take(32)
                    val stage2Pool = Executors.newFixedThreadPool(32)
                    try {
                        for (ip in hostSnap) {
                            for (def in defs) {
                                stage2Pool.submit {
                                    val t0 = System.currentTimeMillis()
                                    try {
                                        Socket().use { sock ->
                                            sock.connect(InetSocketAddress(ip, def.port), 350)
                                        }
                                        val ms = (System.currentTimeMillis() - t0).toInt().coerceAtLeast(1)
                                        openHits.add(Triple(ip, def, ms))
                                    } catch (_: Exception) {
                                    }
                                }
                            }
                        }
                        stage2Pool.shutdown()
                        stage2Pool.awaitTermination(3200, java.util.concurrent.TimeUnit.MILLISECONDS)
                    } finally {
                        stage2Pool.shutdownNow()
                    }

                    // Stage 3: Fingerprint open hits in parallel
                    val fpPool = Executors.newFixedThreadPool(16)
                    try {
                        for ((ip, def, ms) in openHits.take(48)) {
                            fpPool.submit {
                                val label = fingerprintLanProbe(ip, def) ?: return@submit
                                results.add(DiscoveredLanProbe(name = label, hostPort = "$ip:${def.port}", ms = ms))
                            }
                        }
                        fpPool.shutdown()
                        fpPool.awaitTermination(2200, java.util.concurrent.TimeUnit.MILLISECONDS)
                    } finally {
                        fpPool.shutdownNow()
                    }
                }
            } finally {
                campScanRunning.set(false)
                val deduped = results
                    .distinctBy { it.hostPort }
                    .sortedWith(compareBy<DiscoveredLanProbe> { it.hostPort })
                    .take(36)
                onComplete(deduped)
            }
        }.apply {
            isDaemon = true
            start()
        }
    }

    /**
     * Fast parallel TCP liveness probe for configured camp endpoints (works with HTTP & self-signed HTTPS).
     */
    fun probeCampEndpoints(endpointsJson: String, onComplete: (String) -> Unit) {
        Thread {
            val outArr = org.json.JSONArray()
            try {
                val arr = org.json.JSONArray(endpointsJson)
                val resMap = Collections.synchronizedMap(mutableMapOf<Int, JSONObject>())
                val pool = Executors.newFixedThreadPool(8)
                try {
                    for (i in 0 until arr.length()) {
                        val item = arr.optJSONObject(i) ?: continue
                        val name = item.optString("name", "节点${i + 1}")
                        val rawUrl = item.optString("url", "").trim()
                        pool.submit {
                            var ok = false
                            var ms = 0
                            try {
                                val normalized = if (rawUrl.startsWith("http://") || rawUrl.startsWith("https://")) rawUrl else "http://$rawUrl"
                                val u = java.net.URL(normalized)
                                val host = u.host
                                val port = if (u.port > 0) u.port else if (u.protocol == "https") 443 else 80
                                val t0 = System.currentTimeMillis()
                                Socket().use { sock ->
                                    sock.connect(InetSocketAddress(host, port), 1500)
                                }
                                ok = true
                                ms = (System.currentTimeMillis() - t0).toInt().coerceAtLeast(1)
                            } catch (_: Exception) {
                            }
                            resMap[i] = JSONObject().put("name", name).put("ok", ok).put("ms", ms)
                        }
                    }
                    pool.shutdown()
                    pool.awaitTermination(2200, java.util.concurrent.TimeUnit.MILLISECONDS)
                } finally {
                    pool.shutdownNow()
                }
                for (i in 0 until arr.length()) {
                    resMap[i]?.let { outArr.put(it) }
                }
            } catch (_: Exception) {
            }
            onComplete(outArr.toString())
        }.apply {
            isDaemon = true
            start()
        }
    }

    /**
     * Fast parallel scan on port 8089 returning ALL reachable XiaoJu Desk instances (USB + LAN).
     */
    fun scanAllDesktops(onComplete: (List<DiscoveredDesktop>) -> Unit) {
        if (!lanScanRunning.compareAndSet(false, true)) return
        Thread {
            val results = Collections.synchronizedList(mutableListOf<Pair<String, DiscoveredDesktop>>())
            try {
                // 1. Check USB loopback
                val usbUrl = "http://127.0.0.1:$DEFAULT_PORT"
                probeDesktopInfo(usbUrl)?.let { info ->
                    val hostKey = info.canonicalIp.ifEmpty { info.name }
                    results.add(hostKey to DiscoveredDesktop(name = info.name, url = usbUrl, via = "USB"))
                }
                // 2. Parallel TCP + HTTP /api/ping scan across local /24 subnet(s)
                val prefixes = getLocalIpv4Prefixes()
                if (prefixes.isNotEmpty()) {
                    val pool = Executors.newFixedThreadPool(32)
                    try {
                        for (prefix in prefixes) {
                            for (host in 1..254) {
                                val ip = "$prefix.$host"
                                pool.submit {
                                    try {
                                        Socket().use { sock ->
                                            sock.connect(InetSocketAddress(ip, DEFAULT_PORT), 260)
                                        }
                                        val base = "http://$ip:$DEFAULT_PORT"
                                        val info = probeDesktopInfo(base)
                                        if (info != null) {
                                            val hostKey = info.canonicalIp.ifEmpty { info.name }
                                            val preferredUrl = if (info.canonicalIp.isNotEmpty()) {
                                                "http://${info.canonicalIp}:$DEFAULT_PORT"
                                            } else {
                                                base
                                            }
                                            results.add(hostKey to DiscoveredDesktop(name = info.name, url = preferredUrl, via = "LAN"))
                                        }
                                    } catch (_: Exception) {
                                    }
                                }
                            }
                        }
                        pool.shutdown()
                        pool.awaitTermination(3200, java.util.concurrent.TimeUnit.MILLISECONDS)
                    } finally {
                        pool.shutdownNow()
                    }
                }
            } finally {
                lanScanRunning.set(false)
                // Deduplicate same desktop machine across multiple NICs (e.g. Ethernet + Wi-Fi),
                // preferring USB loopback if available, otherwise canonical LAN IP.
                val byHost = LinkedHashMap<String, DiscoveredDesktop>()
                for ((key, item) in results) {
                    val existing = byHost[key]
                    if (existing == null || (item.via == "USB" && existing.via != "USB")) {
                        byHost[key] = item
                    }
                }
                onComplete(byHost.values.distinctBy { it.url })
            }
        }.apply {
            isDaemon = true
            start()
        }
    }

    companion object {
        const val SERVICE_TYPE = "_xiaoju-desk._tcp."
        const val DEFAULT_PORT = 8089
    }
}
