package com.xiaoju.desk

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.webkit.WebViewAssetLoader
import org.json.JSONObject
import java.util.Locale

class MainActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var discovery: DesktopDiscovery
    private lateinit var ambientMeter: AmbientAudioMeter
    private lateinit var micStreamer: MicStreamHelper
    private lateinit var motionHelper: MotionSensorHelper
    private lateinit var faceTracker: FaceTrackerHelper
    private lateinit var telemetry: TelemetryClient
    private lateinit var standaloneSpeaker: StandaloneVoiceSpeaker
    private lateinit var standaloneVoice: StandaloneVoiceEngine
    private val mcpClient = StandaloneMcpClient()
    private var nativeBridge: XiaoJuNativeBridge? = null

    @Volatile private var lastStandaloneVoiceJson: String = ""
    @Volatile private var detectedDesktopUrl: String = ""

    @Volatile
    private var currentMode: String = "standalone"

    @Volatile
    private var desktopBaseUrl: String = ""

    @Volatile
    private var manualDesktopUrl: String = ""

    @Volatile
    private var lastDesktopUrl: String = ""

    @Volatile
    private var lanPairToken: String = ""

    private val lanPairTokenMap = java.util.concurrent.ConcurrentHashMap<String, String>()

    private fun loadLanTokenMap(prefs: android.content.SharedPreferences) {
        val raw = prefs.getString("lan_pair_tokens_json", "").orEmpty().trim()
        if (raw.startsWith("{")) {
            try {
                val o = JSONObject(raw)
                val it = o.keys()
                while (it.hasNext()) {
                    val k = it.next().trim().trimEnd('/')
                    val v = o.optString(k, "").trim()
                    if (k.isNotEmpty() && v.isNotEmpty()) lanPairTokenMap[k] = v
                }
            } catch (_: Exception) {}
        }
        val legacyUrl = manualDesktopUrl.ifEmpty { lastDesktopUrl }
        if (legacyUrl.isNotEmpty() && lanPairToken.isNotEmpty() && !lanPairTokenMap.containsKey(legacyUrl)) {
            lanPairTokenMap[legacyUrl] = lanPairToken
        }
    }

    private fun saveTokenForDesktop(prefs: android.content.SharedPreferences, url: String, tok: String) {
        val cleanTok = tok.trim()
        val cleanUrl = url.trim().trimEnd('/')
        lanPairToken = cleanTok
        val ed = prefs.edit().putString("lan_pair_token", cleanTok)
        if (cleanUrl.isNotEmpty()) {
            if (cleanTok.isEmpty()) lanPairTokenMap.remove(cleanUrl)
            else lanPairTokenMap[cleanUrl] = cleanTok
            val o = JSONObject()
            for ((k, v) in lanPairTokenMap) o.put(k, v)
            ed.putString("lan_pair_tokens_json", o.toString())
        }
        ed.apply()
    }

    private fun normalizeDesktopUrl(raw: String): String {
        val s = raw.trim().trimEnd('/')
        if (s.isEmpty()) return ""
        return if (s.startsWith("http://", ignoreCase = true) || s.startsWith("https://", ignoreCase = true)) {
            s
        } else {
            "http://$s"
        }
    }

    private fun activateTokenForDesktop(url: String) {
        val cleanUrl = normalizeDesktopUrl(url)
        if (cleanUrl.isEmpty()) return
        val saved = lanPairTokenMap[cleanUrl]
        if (!saved.isNullOrEmpty()) {
            lanPairToken = saved
            val tokEsc = JSONObject.quote(saved)
            runOnUiThread {
                if (::webView.isInitialized) {
                    webView.evaluateJavascript(
                        "if(window.XiaoJuBridge&&typeof window.XiaoJuBridge.setLanToken==='function'){window.XiaoJuBridge.setLanToken($tokEsc);}",
                        null,
                    )
                }
            }
        }
    }

    @Volatile
    private var forceStandalone: Boolean = false

    @Volatile
    private var pairedMicEnabled: Boolean = false
    @Volatile private var resumedForAudio = false

    @Volatile
    private var healthThreadRunning: Boolean = false
    @Volatile private var healthThread: Thread? = null

    @Volatile private var micPermissionRequested = false
    @Volatile private var pendingMicDesktop = ""
    private var awaitingMicSettings = false

    private val qrScanLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode == Activity.RESULT_OK) {
            val raw = result.data?.getStringExtra(QrScanActivity.EXTRA_QR_TEXT).orEmpty().trim()
            if (raw.isNotEmpty()) {
                handleScannedPairingQr(raw)
            }
        }
    }

    companion object {
        private const val REQ_RECORD_AUDIO = 1001
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        createOledView()
        configureImmersiveOledWindow()

        ambientMeter = AmbientAudioMeter(this) { energy, beat, bands ->
            if (currentMode != "standalone") return@AmbientAudioMeter
            val bandsJson = bands.joinToString(prefix = "[", postfix = "]") {
                String.format(Locale.US, "%.3f", it)
            }
            val js = String.format(
                Locale.US,
                "if(typeof window.liveBeat==='object'){Object.assign(window.liveBeat,{energy:%.3f,beat:%.3f,bands:%s,ts:Date.now()/1000});}",
                energy,
                beat,
                bandsJson,
            )
            runOnUiThread { webView.evaluateJavascript(js, null) }
        }

        val prefs = getSharedPreferences("xiaoju_prefs", MODE_PRIVATE)
        manualDesktopUrl = prefs.getString("manual_desktop_url", "").orEmpty().trim().trimEnd('/')
        lastDesktopUrl = prefs.getString("last_desktop_url", "").orEmpty().trim().trimEnd('/')
        lanPairToken = prefs.getString("lan_pair_token", "").orEmpty().trim()
        if (manualDesktopUrl.isNotEmpty()) {
            lastDesktopUrl = manualDesktopUrl
        }
        loadLanTokenMap(prefs)
        if (lastDesktopUrl.isNotEmpty()) {
            lanPairTokenMap[lastDesktopUrl]?.let { if (it.isNotEmpty()) lanPairToken = it }
        }

        micStreamer = MicStreamHelper(this, { if (canStreamMic()) desktopBaseUrl else "" }, { url -> lanPairTokenMap[url].orEmpty() })
        telemetry = TelemetryClient(this)
        standaloneSpeaker = StandaloneVoiceSpeaker(this) { speaking ->
            standaloneVoice.setSpeakingMuted(speaking)
            if (!speaking) {
                runOnUiThread {
                    webView.evaluateJavascript(
                        "if(typeof window.onStandaloneSpeakingDone==='function'){window.onStandaloneSpeakingDone();}",
                        null,
                    )
                }
            }
        }
        standaloneVoice = StandaloneVoiceEngine(
            context = this,
            onPhase = { phase, text ->
                val pEsc = JSONObject.quote(phase)
                val tEsc = JSONObject.quote(text)
                runOnUiThread {
                    webView.evaluateJavascript(
                        "if(typeof window.onStandaloneVoicePhase==='function'){window.onStandaloneVoicePhase($pEsc,$tEsc);}",
                        null,
                    )
                }
            },
            onTranscript = { transcript ->
                val tEsc = JSONObject.quote(transcript)
                runOnUiThread {
                    webView.evaluateJavascript(
                        "if(typeof window.onStandaloneVoiceTranscript==='function'){window.onStandaloneVoiceTranscript($tEsc);}",
                        null,
                    )
                }
            },
            onAsrModelStatus = { statusJson ->
                val js = "window.dispatchEvent(new CustomEvent('xiaoju:asr-model',{detail:$statusJson}));"
                runOnUiThread { webView.evaluateJavascript(js, null) }
            },
        )

        motionHelper = MotionSensorHelper(
            context = this,
            onTilt = { tx, ty ->
                val js = String.format(
                    Locale.US,
                    "if(typeof window.onMotionTilt==='function'){window.onMotionTilt(%.3f,%.3f);}",
                    tx,
                    ty,
                )
                runOnUiThread { webView.evaluateJavascript(js, null) }
            },
            onShake = {
                runOnUiThread {
                    webView.evaluateJavascript(
                        "if(typeof window.onMotionShake==='function'){window.onMotionShake();}",
                        null,
                    )
                }
            },
            onFaceDownChanged = { down ->
                runOnUiThread {
                    webView.evaluateJavascript(
                        "if(typeof window.onFaceDownChange==='function'){window.onFaceDownChange($down);}",
                        null,
                    )
                }
            },
        )

        faceTracker = FaceTrackerHelper(
            context = this,
            onFaceUpdate = { hasFace, nx, ny, size ->
                val js = String.format(
                    Locale.US,
                    "if(typeof window.onNativeFaceTrack==='function'){window.onNativeFaceTrack(%s,%.3f,%.3f,%.3f);}",
                    if (hasFace) "true" else "false",
                    nx,
                    ny,
                    size,
                )
                runOnUiThread { webView.evaluateJavascript(js, null) }
            },
        )

        // A saved desktop or RECORD_AUDIO permission is not consent to stream.
        pairedMicEnabled = prefs.getBoolean("paired_mic_enabled", false)

        val bridge = XiaoJuNativeBridge(
            activity = this,
            modeProvider = { currentMode },
            desktopUrlProvider = { desktopBaseUrl },
            onStartAmbientFft = {
                resumedForAudio && currentMode == "standalone" && hasAudioPermission() && ambientMeter.start()
            },
            onStopAmbientFft = { ambientMeter.stop() },
            onStartMicStream = { canStreamMic() && micStreamer.start() },
            onStopMicStream = { micStreamer.stop() },
            onStartFaceTrack = { ms -> faceTracker.start(ms) },
            onStopFaceTrack = { faceTracker.stop() },
            pairedMicEnabledProvider = { pairedMicEnabled },
            onRequestMicrophone = { requestMicrophone() },
            onSetPairedMicEnabled = { enabled ->
                if (enabled && !hasAudioPermission()) {
                    pendingMicDesktop = desktopBaseUrl
                    requestMicrophone()
                    return@XiaoJuNativeBridge
                }
                pendingMicDesktop = ""
                pairedMicEnabled = enabled
                prefs.edit().putBoolean("paired_mic_enabled", enabled).apply()
                if (enabled) {
                    ensurePairedMicStreaming()
                } else {
                    micStreamer.stop()
                }
            },
            onConfigureStandaloneVoice = { json ->
                lastStandaloneVoiceJson = json
                syncStandaloneVoiceState()
            },
            onTriggerStandaloneListen = {
                if (resumedForAudio && currentMode == "standalone" && hasAudioPermission()) {
                    standaloneVoice.triggerManualListen()
                }
            },
            onTriggerStandaloneFollowup = {
                if (currentMode == "standalone") {
                    standaloneVoice.triggerFollowupListen()
                }
            },
            onSpeakStandaloneVoice = { text, cfgJson ->
                val o = try { JSONObject(cfgJson) } catch (_: Exception) { JSONObject() }
                standaloneSpeaker.speak(
                    text = text,
                    engine = o.optString("engine", "edge_tts"),
                    voice = o.optString("voice", "zh-CN-XiaoxiaoNeural"),
                    baseUrl = o.optString("baseUrl", ""),
                    apiKey = o.optString("apiKey", ""),
                    model = o.optString("model", ""),
                )
            },
            offlineAsrStatusProvider = { standaloneVoice.getOfflineAsrStatusJson() },
            onDownloadOfflineAsr = { useCn ->
                val deskUrl = detectedDesktopUrl.ifEmpty { lastDesktopUrl.ifEmpty { desktopBaseUrl } }
                standaloneVoice.downloadOfflineAsrModel(useCn, deskUrl, lanPairToken)
            },
            onDeleteOfflineAsr = { standaloneVoice.deleteOfflineAsrModel() },
            onSetManualDesktopUrl = { raw ->
                val clean = normalizeDesktopUrl(raw)
                manualDesktopUrl = clean
                prefs.edit().putString("manual_desktop_url", clean).apply()
                if (clean.isNotEmpty()) {
                    forceStandalone = false
                    lastDesktopUrl = clean
                    prefs.edit().putString("last_desktop_url", clean).apply()
                    // The health probe is the single authority for manual connections.
                    probeManualTarget()
                } else {
                    if (desktopBaseUrl.isNotEmpty()) {
                        lastDesktopUrl = desktopBaseUrl
                        prefs.edit().putString("last_desktop_url", desktopBaseUrl).apply()
                    }
                    forceStandalone = true
                    currentMode = "standalone"
                    desktopBaseUrl = ""
                    micStreamer.stop()
                    syncStandaloneVoiceState()
                    notifyModeToWebView()
                }
            },
            onReconnectDesktop = {
                forceStandalone = false
                discovery.scanAllDesktops { list ->
                    notifyDesktopsToWebView(list)
                    val preferred = manualDesktopUrl.ifEmpty { lastDesktopUrl }
                    val picked = when {
                        list.size == 1 -> list[0].url
                        list.size > 1 && preferred.isNotEmpty() && list.any { it.url == preferred } -> preferred
                        else -> ""
                    }
                    if (picked.isNotEmpty() && probeDesktopPing(picked) && !forceStandalone) {
                        lastDesktopUrl = picked
                        prefs.edit().putString("last_desktop_url", picked).apply()
                        activateTokenForDesktop(picked)
                        currentMode = "paired"
                        desktopBaseUrl = picked
                        ambientMeter.stop()
                        standaloneVoice.stop()
                        notifyModeToWebView()
                        ensurePairedMicStreaming()
                    }
                }
            },
            onScanDesktops = {
                discovery.scanAllDesktops { list ->
                    notifyDesktopsToWebView(list)
                }
            },
            onDiscoverLanProbes = {
                discovery.scanLanCampProbes { list ->
                    notifyLanProbesToWebView(list)
                }
            },
            onProbeCampEndpoints = { json ->
                discovery.probeCampEndpoints(json) { resJson ->
                    val js = "window.dispatchEvent(new CustomEvent('xiaoju:camp-probe-results',{detail:$resJson}));"
                    runOnUiThread { webView.evaluateJavascript(js, null) }
                }
            },
            detectedDesktopUrlProvider = { detectedDesktopUrl },
            onFetchDesktopSyncConfig = { url ->
                val target = url.trim().ifEmpty { detectedDesktopUrl.ifEmpty { lastDesktopUrl } }
                mcpClient.fetchDesktopSyncConfig(target, lanPairToken)
            },
            lanTokenProvider = { lanPairToken },
            onSetLanToken = { tok ->
                val targetUrl = desktopBaseUrl.ifEmpty { manualDesktopUrl.ifEmpty { lastDesktopUrl } }
                saveTokenForDesktop(prefs, targetUrl, tok)
                if (canStreamMic() && hasAudioPermission()) micStreamer.start()
            },
            onScanPairingQr = {
                runOnUiThread {
                    qrScanLauncher.launch(Intent(this, QrScanActivity::class.java))
                }
            },
            onFetchMcpTools = { serversJson -> mcpClient.fetchToolsForServers(serversJson) },
            onCallMcpTool = { srvJson, toolName, argsJson -> mcpClient.callTool(srvJson, toolName, argsJson) },
            onWebSearch = { q -> mcpClient.webSearch(q) },
            onGetWeather = { city -> mcpClient.getWeather(city) },
            telemetry = telemetry,
            onUpdateResult = { json -> notifyUpdateToWebView(json) },
            onUpdateProgress = { json -> notifyUpdateProgressToWebView(json) },
        )
        nativeBridge = bridge
        bridge.statisticsWindowFocused = hasWindowFocus()
        loadOledPage(bridge)

        discovery = DesktopDiscovery(
            context = this,
            onDesktopFound = { baseUrl ->
                detectedDesktopUrl = baseUrl
                notifyDesktopAvailableToWebView(baseUrl)
                // 手动独立模式不自动劫持
                if (forceStandalone || !probeDesktopPing(baseUrl)) return@DesktopDiscovery
                // 若已有手动/扫码绑定的桌面端：只有当旧地址依然在线时才锁住；
                // 如果电脑切了 Wi-Fi 导致旧 IP 已经 ping 不通，则自动切到新发现的桌面端并提示！
                if (manualDesktopUrl.isNotEmpty() && manualDesktopUrl != baseUrl) {
                    if (currentMode == "paired" && probeDesktopPing(manualDesktopUrl)) {
                        return@DesktopDiscovery
                    }
                    if (!probeDesktopPing(manualDesktopUrl)) {
                        manualDesktopUrl = baseUrl
                        prefs.edit().putString("manual_desktop_url", baseUrl).apply()
                        notifyConnectionToast("发现电脑新地址", "已自动重连至桌面端")
                    } else {
                        return@DesktopDiscovery
                    }
                }
                // 已经连着另一台桌面端且它依然在线时：不切走；若旧连接已断则切到新 IP
                if (currentMode == "paired" && desktopBaseUrl.isNotEmpty() && desktopBaseUrl != baseUrl) {
                    if (probeDesktopPing(desktopBaseUrl)) {
                        return@DesktopDiscovery
                    }
                    notifyConnectionToast("电脑网络已切换", "已自动重连至新地址")
                }
                // 上次配对过另一台桌面端且它依然在线时：优先连回上次那台
                val target = if (lastDesktopUrl.isNotEmpty() && lastDesktopUrl != baseUrl && probeDesktopPing(lastDesktopUrl)) {
                    lastDesktopUrl
                } else {
                    baseUrl
                }
                if (forceStandalone) return@DesktopDiscovery
                lastDesktopUrl = target
                prefs.edit().putString("last_desktop_url", target).apply()
                activateTokenForDesktop(target)
                currentMode = "paired"
                desktopBaseUrl = target
                ambientMeter.stop()
                standaloneVoice.stop()
                notifyModeToWebView()
                ensurePairedMicStreaming()
            },
            onDesktopLost = { lostUrl ->
                if (detectedDesktopUrl == lostUrl) {
                    detectedDesktopUrl = ""
                    notifyDesktopAvailableToWebView("")
                }
                if (manualDesktopUrl.isNotEmpty()) return@DesktopDiscovery
                if (desktopBaseUrl.isNotEmpty() && lostUrl.isNotEmpty() && desktopBaseUrl != lostUrl) {
                    return@DesktopDiscovery
                }
                val wasPaired = currentMode == "paired"
                currentMode = "standalone"
                desktopBaseUrl = ""
                micStreamer.stop()
                notifyModeToWebView()
                syncStandaloneVoiceState()
                if (wasPaired) {
                    notifyConnectionToast("与电脑断开连接", "网络变更时将自动重连，或点设置重扫")
                }
            },
        )

        telemetry.checkForUpdatesAsync(manual = false) { json ->
            notifyUpdateToWebView(json, showToastIfAvailable = true)
        }
    }

    private fun notifyDesktopsToWebView(list: List<DiscoveredDesktop>) {
        val arr = org.json.JSONArray()
        for (d in list) {
            val o = JSONObject()
            o.put("name", d.name)
            o.put("url", d.url)
            o.put("via", d.via)
            arr.put(o)
        }
        val js = "window.dispatchEvent(new CustomEvent('xiaoju:desktops',{detail:${arr}}));"
        runOnUiThread { webView.evaluateJavascript(js, null) }
    }

    private fun notifyConnectionToast(title: String, subtitle: String) {
        val payload = JSONObject()
            .put("id", "conn-${System.currentTimeMillis()}")
            .put("kind", "connection")
            .put("priority", 1)
            .put("title", title)
            .put("subtitle", subtitle)
            .put("ttl_ms", 6000)
            .put("ts", System.currentTimeMillis() / 1000.0)
            .toString()
        val js = "if(typeof window.onAmbientNotice==='function'){window.onAmbientNotice($payload);}"
        runOnUiThread {
            if (::webView.isInitialized) webView.evaluateJavascript(js, null)
        }
    }

    private fun notifyUpdateToWebView(json: String, showToastIfAvailable: Boolean = false) {
        if (json.isBlank()) return
        val js = "window.dispatchEvent(new CustomEvent('xiaoju-update',{detail:$json}));"
        runOnUiThread {
            if (::webView.isInitialized) webView.evaluateJavascript(js, null)
        }
        if (showToastIfAvailable) {
            try {
                val obj = JSONObject(json)
                if (obj.optBoolean("has_update", false)) {
                    val ver = obj.optString("latest_ver", "").trim()
                    if (ver.isNotEmpty()) {
                        notifyConnectionToast("发现新版本 v$ver", "点右上角设置 → 立即下载安装")
                    }
                }
            } catch (_: Exception) {
            }
        }
    }

    private fun notifyUpdateProgressToWebView(json: String) {
        if (json.isBlank()) return
        val js = "window.dispatchEvent(new CustomEvent('xiaoju-update-progress',{detail:$json}));"
        runOnUiThread {
            if (::webView.isInitialized) webView.evaluateJavascript(js, null)
        }
    }

    private val heartbeatTick = object : Runnable {
        override fun run() {
            telemetry.heartbeat()
            webView.postDelayed(this, 15 * 60 * 1000L)
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        nativeBridge?.statisticsWindowFocused = hasFocus
    }

    override fun onResume() {
        super.onResume()
        resumedForAudio = true
        nativeBridge?.statisticsWindowFocused = hasWindowFocus()
        if (::webView.isInitialized) {
            webView.onResume()
            webView.removeCallbacks(heartbeatTick)
            webView.post(heartbeatTick)
        }
        configureImmersiveOledWindow()
        discovery.start()
        startManualHealthMonitor()
        motionHelper.start()
        applyPendingMicChoice()
        if (awaitingMicSettings) {
            awaitingMicSettings = false
            pendingMicDesktop = ""
        }
        ensurePairedMicStreaming()
        syncStandaloneVoiceState()
        MediaObserverService.ensureRebind(this)
        MediaObserverService.setListener { json ->
            if (currentMode != "standalone") return@setListener
            val js = "if(typeof window.onStandaloneMusicUpdate==='function'){window.onStandaloneMusicUpdate($json);}"
            runOnUiThread { webView.evaluateJavascript(js, null) }
        }
        runOnUiThread {
            webView.evaluateJavascript("if(typeof window.onXiaoJuAppResume==='function'){window.onXiaoJuAppResume();}", null)
        }
    }

    private fun probeDesktopPing(baseUrl: String): Boolean {
        val clean = baseUrl.trim().trimEnd('/')
        if (clean.isEmpty()) return false
        return try {
            val client = SharedHttp.directClient.newBuilder()
                .connectTimeout(1500, java.util.concurrent.TimeUnit.MILLISECONDS)
                .readTimeout(1500, java.util.concurrent.TimeUnit.MILLISECONDS)
                .build()
            val req = okhttp3.Request.Builder().url("$clean/api/ping").get().build()
            client.newCall(req).execute().use { resp ->
                resp.isSuccessful && (resp.body?.string()?.contains("\"xiaoju-desk\"") == true)
            }
        } catch (_: Exception) {
            false
        }
    }

    private fun probeManualTarget() = runOnUiThread {
        micStreamer.stop()
        currentMode = "standalone"
        desktopBaseUrl = ""
        notifyModeToWebView()
        startManualHealthMonitor()
    }

    private fun startManualHealthMonitor() {
        stopManualHealthMonitor()
        healthThreadRunning = true
        val t = Thread {
            var missCount = 0
            while (healthThreadRunning && healthThread === Thread.currentThread()) {
                val target = manualDesktopUrl.trim().trimEnd('/')
                if (!forceStandalone && target.isNotEmpty()) {
                    val alive = probeDesktopPing(target)
                    if (healthThread !== Thread.currentThread() || !healthThreadRunning) return@Thread
                    if (forceStandalone || manualDesktopUrl != target) continue
                    if (alive) {
                        missCount = 0
                        if (currentMode != "paired" || desktopBaseUrl != target) {
                            activateTokenForDesktop(target)
                            currentMode = "paired"
                            desktopBaseUrl = target
                            lastDesktopUrl = target
                            ambientMeter.stop()
                            standaloneVoice.stop()
                            notifyModeToWebView()
                            ensurePairedMicStreaming()
                        }
                    } else {
                        missCount += 1
                        if (missCount == 1 && currentMode == "standalone") {
                            runOnUiThread {
                                if (!forceStandalone && manualDesktopUrl == target && currentMode == "standalone") {
                                    webView.evaluateJavascript("window.dispatchEvent(new Event('xiaoju:connection-failed'))", null)
                                }
                            }
                        }
                        if (currentMode == "paired" && desktopBaseUrl == target && missCount >= 2) {
                            currentMode = "standalone"
                            desktopBaseUrl = ""
                            micStreamer.stop()
                            notifyModeToWebView()
                            syncStandaloneVoiceState()
                            notifyConnectionToast("与电脑断开连接", "如已切换 Wi-Fi，将自动发现新地址或请重扫")
                            // Immediately trigger mDNS/LAN discovery so switching Wi-Fi reconnects quickly
                            discovery.stop()
                            discovery.start()
                        }
                    }
                } else {
                    missCount = 0
                }
                try {
                    Thread.sleep(5000)
                } catch (_: InterruptedException) {
                    break
                }
            }
        }
        t.isDaemon = true
        healthThread = t
        t.start()
    }

    private fun stopManualHealthMonitor() {
        healthThreadRunning = false
        try {
            healthThread?.interrupt()
        } catch (_: Exception) {}
        healthThread = null
    }

    private fun canStreamMic() = resumedForAudio && pairedMicEnabled &&
        currentMode == "paired" && desktopBaseUrl.isNotEmpty()

    private fun ensurePairedMicStreaming() {
        if (!canStreamMic()) {
            micStreamer.stop()
            return
        }
        if (hasAudioPermission()) {
            micStreamer.start()
        } else {
            micStreamer.stop()
            if (!micPermissionRequested) requestMicrophone()
        }
    }

    private fun hasAudioPermission() =
        ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED

    // Return to system settings only after an explicit retry following denial.
    private fun requestMicrophone() = runOnUiThread {
        if (hasAudioPermission()) return@runOnUiThread
        if (micPermissionRequested && !shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)) {
            awaitingMicSettings = true
            nativeBridge?.openMicrophoneSettings()
            return@runOnUiThread
        }
        micPermissionRequested = true
        ActivityCompat.requestPermissions(this, arrayOf(Manifest.permission.RECORD_AUDIO), REQ_RECORD_AUDIO)
    }

    private fun applyPendingMicChoice() {
        if (pendingMicDesktop.isEmpty() || !hasAudioPermission()) return
        if (currentMode == "paired" && pendingMicDesktop == desktopBaseUrl) {
            pairedMicEnabled = true
            getSharedPreferences("xiaoju_prefs", MODE_PRIVATE).edit().putBoolean("paired_mic_enabled", true).apply()
        }
        pendingMicDesktop = ""
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQ_RECORD_AUDIO) return
        applyPendingMicChoice()
        pendingMicDesktop = ""
        ensurePairedMicStreaming()
        syncStandaloneVoiceState()
        webView.evaluateJavascript("window.onXiaoJuAppResume?.()", null)
    }

    private fun syncStandaloneVoiceState() {
        val raw = lastStandaloneVoiceJson
        val o = try {
            if (raw.isNotBlank()) JSONObject(raw) else JSONObject()
        } catch (_: Exception) {
            JSONObject()
        }
        val shouldRun = resumedForAudio && currentMode == "standalone"
        if (!shouldRun) {
            standaloneVoice.stop()
            return
        }
        val ready = if (o.optString("asrMode") == "online") {
            o.optString("asrBaseUrl").isNotBlank() && o.optString("asrModel").isNotBlank()
        } else {
            standaloneVoice.isOfflineAsrInstalled()
        }
        val wakeRequested = o.optBoolean("enabled", true)
        if (ready && wakeRequested && !hasAudioPermission() && !micPermissionRequested) requestMicrophone()
        val enabled = wakeRequested && ready && hasAudioPermission()
        standaloneVoice.configure(
            enabled = enabled,
            wakeWordRaw = o.optString("wakeWord", "小橘"),
            mode = o.optString("asrMode", "local"),
            baseUrl = o.optString("asrBaseUrl", ""),
            apiKey = o.optString("asrApiKey", ""),
            model = o.optString("asrModel", ""),
            shouldRunNow = true,
        )
    }

    override fun onPause() {
        resumedForAudio = false
        if (::webView.isInitialized) webView.removeCallbacks(heartbeatTick)
        nativeBridge?.statisticsWindowFocused = false
        super.onPause()
        stopManualHealthMonitor()
        discovery.stop()
        motionHelper.stop()
        faceTracker.stop()
        MediaObserverService.setListener(null)
        ambientMeter.stop()
        micStreamer.stop()
        standaloneVoice.stop()
        standaloneSpeaker.stop()
        if (::webView.isInitialized) webView.onPause()
    }

    override fun onDestroy() {
        standaloneVoice.releaseResources()
        standaloneSpeaker.shutdown()
        nativeBridge?.shutdown()
        if (::webView.isInitialized) {
            try { webView.removeJavascriptInterface("XiaoJuNative") } catch (_: Exception) {}
            try { webView.stopLoading() } catch (_: Exception) {}
            try { webView.destroy() } catch (_: Exception) {}
        }
        super.onDestroy()
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun createOledView() {
        webView = WebView(this).apply {
            setBackgroundColor(Color.BLACK)
            overScrollMode = View.OVER_SCROLL_NEVER
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.mediaPlaybackRequiresUserGesture = false
            settings.mixedContentMode = WebSettings.MIXED_CONTENT_ALWAYS_ALLOW
        }
        setContentView(webView)
    }

    private fun loadOledPage(bridge: XiaoJuNativeBridge) {
        webView.addJavascriptInterface(bridge, "XiaoJuNative")

        val assetLoader = WebViewAssetLoader.Builder()
            .addPathHandler("/assets/", WebViewAssetLoader.AssetsPathHandler(this))
            .build()

        webView.webChromeClient = object : android.webkit.WebChromeClient() {
            override fun onConsoleMessage(cm: android.webkit.ConsoleMessage): Boolean {
                val msg = cm.message()
                if (msg.contains("[XiaoJuVoice]")) {
                    android.util.Log.i("XiaoJuVoice", msg)
                } else if (cm.messageLevel() == android.webkit.ConsoleMessage.MessageLevel.ERROR) {
                    android.util.Log.e("XiaoJuWebView", "${cm.sourceId()}:${cm.lineNumber()} $msg")
                }
                return super.onConsoleMessage(cm)
            }
        }

        webView.webViewClient = object : WebViewClient() {
            override fun onRenderProcessGone(view: WebView, detail: android.webkit.RenderProcessGoneDetail): Boolean {
                view.removeCallbacks(heartbeatTick)
                (view.parent as? android.view.ViewGroup)?.removeView(view)
                view.destroy()
                if (view !== webView || isFinishing || isDestroyed) return true
                createOledView()
                if (lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED)) {
                    webView.post(heartbeatTick)
                }
                if (detail.didCrash()) {
                    // Avoid repeatedly loading a page that crashed its renderer.
                    val retry = android.widget.Button(this@MainActivity).apply {
                        text = "显示异常，点击重新加载"
                        setOnClickListener {
                            (parent as? android.view.ViewGroup)?.removeView(this)
                            loadOledPage(bridge)
                        }
                    }
                    addContentView(retry, android.widget.FrameLayout.LayoutParams(
                        android.view.ViewGroup.LayoutParams.WRAP_CONTENT,
                        android.view.ViewGroup.LayoutParams.WRAP_CONTENT,
                        android.view.Gravity.CENTER,
                    ))
                } else {
                    loadOledPage(bridge)
                }
                return true
            }

            override fun shouldInterceptRequest(
                view: WebView,
                request: WebResourceRequest,
            ): WebResourceResponse? {
                return assetLoader.shouldInterceptRequest(request.url)
            }

            override fun onPageFinished(view: WebView, url: String) {
                notifyModeToWebView()
            }
        }

        val localIndexUrl = listOf(
            "https",
            "://",
            "appassets.androidplatform.net/assets/oled-display/index.html",
        ).joinToString("")
        webView.loadUrl(localIndexUrl)
    }

    private fun configureImmersiveOledWindow() {
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        WindowCompat.setDecorFitsSystemWindows(window, false)
        androidx.core.view.ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { _, insets ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                val cutout = insets.displayCutout
                val density = resources.displayMetrics.density.coerceAtLeast(1f)
                val obj = JSONObject()
                val rects = org.json.JSONArray()
                if (cutout != null) {
                    obj.put("safeLeft", cutout.safeInsetLeft / density)
                    obj.put("safeTop", cutout.safeInsetTop / density)
                    obj.put("safeRight", cutout.safeInsetRight / density)
                    obj.put("safeBottom", cutout.safeInsetBottom / density)
                    for (r in cutout.boundingRects) {
                        val ro = JSONObject()
                        ro.put("left", r.left / density)
                        ro.put("top", r.top / density)
                        ro.put("right", r.right / density)
                        ro.put("bottom", r.bottom / density)
                        rects.put(ro)
                    }
                } else {
                    obj.put("safeLeft", 0)
                    obj.put("safeTop", 0)
                    obj.put("safeRight", 0)
                    obj.put("safeBottom", 0)
                }
                obj.put("cutouts", rects)
                val json = obj.toString()
                nativeBridge?.updateDisplayCutout(json)
                webView.post {
                    webView.evaluateJavascript(
                        "window.onDisplayCutoutUpdate&&window.onDisplayCutoutUpdate($json);",
                        null
                    )
                }
            }
            insets
        }
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(WindowInsetsCompat.Type.systemBars())
    }

    private fun handleScannedPairingQr(raw: String) {
        val prefs = getSharedPreferences("xiaoju_prefs", MODE_PRIVATE)
        var parsedToken = ""
        var parsedBaseUrl = ""
        if (raw.startsWith("http://", ignoreCase = true) || raw.startsWith("https://", ignoreCase = true)) {
            try {
                val uri = Uri.parse(raw)
                val tok = uri.getQueryParameter("token").orEmpty().trim()
                if (tok.isNotEmpty()) parsedToken = tok
                val scheme = uri.scheme ?: "http"
                val auth = uri.encodedAuthority.orEmpty()
                if (auth.isNotEmpty()) {
                    parsedBaseUrl = "$scheme://$auth"
                }
            } catch (_: Exception) {
            }
        } else {
            parsedToken = raw.replace(Regex("[\\s-]+"), "").trim()
        }

        if (parsedToken.isNotEmpty()) {
            val tokTarget = parsedBaseUrl.ifEmpty { desktopBaseUrl.ifEmpty { manualDesktopUrl.ifEmpty { lastDesktopUrl } } }
            saveTokenForDesktop(prefs, tokTarget, parsedToken)
        }
        if (parsedBaseUrl.isNotEmpty()) {
            forceStandalone = false
            manualDesktopUrl = parsedBaseUrl
            lastDesktopUrl = parsedBaseUrl
            prefs.edit()
                .putString("manual_desktop_url", parsedBaseUrl)
                .putString("last_desktop_url", parsedBaseUrl)
                .apply()
            probeManualTarget()
        }

        val tokEsc = JSONObject.quote(lanPairToken)
        runOnUiThread {
            if (lanPairToken.isNotEmpty()) {
                webView.evaluateJavascript(
                    "if(window.XiaoJuBridge&&typeof window.XiaoJuBridge.setLanToken==='function'){window.XiaoJuBridge.setLanToken($tokEsc);}",
                    null
                )
            }
            notifyModeToWebView()
        }
    }

    private fun notifyDesktopAvailableToWebView(url: String) {
        val uEsc = JSONObject.quote(url)
        val js = "window.dispatchEvent(new CustomEvent('xiaoju:desktop-available',{detail:{url:$uEsc}}));"
        runOnUiThread { webView.evaluateJavascript(js, null) }
    }

    private fun notifyLanProbesToWebView(list: List<DesktopDiscovery.DiscoveredLanProbe>) {
        val arr = org.json.JSONArray()
        for (item in list) {
            arr.put(
                JSONObject()
                    .put("name", item.name)
                    .put("hostPort", item.hostPort)
                    .put("ms", item.ms)
            )
        }
        val js = "window.dispatchEvent(new CustomEvent('xiaoju:lan-probes',{detail:$arr}));"
        runOnUiThread {
            webView.evaluateJavascript(js, null)
        }
    }

    private fun notifyModeToWebView() {
        val modeQuoted = JSONObject.quote(currentMode)
        val urlQuoted = JSONObject.quote(desktopBaseUrl)
        val js = "if(window.XiaoJuBridge&&typeof window.XiaoJuBridge.onModeChange==='function'){window.XiaoJuBridge.onModeChange($modeQuoted,$urlQuoted);}"
        runOnUiThread {
            webView.evaluateJavascript(js, null)
        }
    }
}
