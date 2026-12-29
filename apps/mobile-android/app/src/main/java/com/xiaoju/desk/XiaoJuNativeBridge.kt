package com.xiaoju.desk

import android.app.Activity
import android.app.ActivityManager
import android.app.ActivityOptions
import android.app.PendingIntent
import android.app.SearchManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.BatteryManager
import android.os.Build
import android.os.SystemClock
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.provider.MediaStore
import android.provider.Settings
import android.speech.tts.TextToSpeech
import android.view.KeyEvent
import android.view.WindowManager
import android.webkit.JavascriptInterface
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.net.URLEncoder
import java.util.Locale
import java.util.concurrent.TimeUnit

/**
 * Exposed to the embedded OLED WebView as `window.XiaoJuNative`.
 * Unlocks native Android hardware capabilities beyond browser PWA limits:
 * physical brightness, FLAG_KEEP_SCREEN_ON, linear motor haptics, ambient FFT, and mDNS mode state.
 */
class XiaoJuNativeBridge(
    private val activity: Activity,
    private val modeProvider: () -> String,
    private val desktopUrlProvider: () -> String,
    private val onStartAmbientFft: () -> Boolean,
    private val onStopAmbientFft: () -> Unit,
    private val onStartMicStream: () -> Boolean,
    private val onStopMicStream: () -> Unit,
    private val onStartFaceTrack: ((Long) -> Boolean)? = null,
    private val onStopFaceTrack: (() -> Unit)? = null,
    private val pairedMicEnabledProvider: () -> Boolean = { false },
    private val onRequestMicrophone: () -> Unit,
    private val onSetPairedMicEnabled: ((Boolean) -> Unit)? = null,
    private val onConfigureStandaloneVoice: ((String) -> Unit)? = null,
    private val onTriggerStandaloneListen: (() -> Unit)? = null,
    private val onTriggerStandaloneFollowup: (() -> Unit)? = null,
    private val onSpeakStandaloneVoice: ((String, String) -> Unit)? = null,
    private val offlineAsrStatusProvider: (() -> String)? = null,
    private val onDownloadOfflineAsr: ((Boolean) -> Unit)? = null,
    private val onDeleteOfflineAsr: (() -> Boolean)? = null,
    private val onSetManualDesktopUrl: ((String) -> Unit)? = null,
    private val onReconnectDesktop: (() -> Unit)? = null,
    private val onScanDesktops: (() -> Unit)? = null,
    private val onDiscoverLanProbes: (() -> Unit)? = null,
    private val onProbeCampEndpoints: ((String) -> Unit)? = null,
    private val detectedDesktopUrlProvider: (() -> String)? = null,
    private val onFetchDesktopSyncConfig: ((String) -> String)? = null,
    private val lanTokenProvider: (() -> String)? = null,
    private val onSetLanToken: ((String) -> Unit)? = null,
    private val onScanPairingQr: (() -> Unit)? = null,
    private val onFetchMcpTools: ((String) -> String)? = null,
    private val onCallMcpTool: ((String, String, String) -> String)? = null,
    private val onWebSearch: ((String) -> String)? = null,
    private val onGetWeather: ((String) -> String)? = null,
    private val telemetry: TelemetryClient? = null,
    private val onUpdateResult: ((String) -> Unit)? = null,
    private val onUpdateProgress: ((String) -> Unit)? = null,
) {
    private var tts: TextToSpeech? = null
    private var petPlayer: android.media.MediaPlayer? = null
    @Volatile private var ttsReady = false
    @Volatile private var pendingSpeech: String? = null
    @Volatile private var displayCutoutJson: String =
        """{"safeLeft":0,"safeTop":0,"safeRight":0,"safeBottom":0,"cutouts":[]}"""

    fun updateDisplayCutout(json: String) {
        displayCutoutJson = json
    }

    private fun getOrCreateKeystoreKey(): javax.crypto.SecretKey? {
        return try {
            val alias = "xiaoju_desk_secret_aes_v1"
            val ks = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            (ks.getKey(alias, null) as? javax.crypto.SecretKey) ?: run {
                val kg = javax.crypto.KeyGenerator.getInstance(
                    android.security.keystore.KeyProperties.KEY_ALGORITHM_AES,
                    "AndroidKeyStore",
                )
                val spec = android.security.keystore.KeyGenParameterSpec.Builder(
                    alias,
                    android.security.keystore.KeyProperties.PURPOSE_ENCRYPT or
                        android.security.keystore.KeyProperties.PURPOSE_DECRYPT,
                )
                    .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build()
                kg.init(spec)
                kg.generateKey()
            }
        } catch (_: Exception) {
            null
        }
    }

    @JavascriptInterface
    fun saveSecret(name: String, value: String): Boolean {
        val k = name.trim()
        if (k.isEmpty()) return false
        val prefs = activity.getSharedPreferences("xiaoju_secrets_enc", Context.MODE_PRIVATE)
        if (value.isEmpty()) {
            prefs.edit().remove(k).apply()
            return true
        }
        return try {
            val secretKey = getOrCreateKeystoreKey() ?: return false
            val cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(javax.crypto.Cipher.ENCRYPT_MODE, secretKey)
            val iv = cipher.iv
            val ct = cipher.doFinal(value.toByteArray(Charsets.UTF_8))
            val combined = ByteArray(1 + iv.size + ct.size)
            combined[0] = iv.size.toByte()
            System.arraycopy(iv, 0, combined, 1, iv.size)
            System.arraycopy(ct, 0, combined, 1 + iv.size, ct.size)
            val b64 = android.util.Base64.encodeToString(combined, android.util.Base64.NO_WRAP)
            prefs.edit().putString(k, b64).apply()
            true
        } catch (_: Exception) {
            false
        }
    }

    @JavascriptInterface
    fun loadSecret(name: String): String {
        val k = name.trim()
        if (k.isEmpty()) return ""
        val prefs = activity.getSharedPreferences("xiaoju_secrets_enc", Context.MODE_PRIVATE)
        val b64 = prefs.getString(k, "") ?: ""
        if (b64.isEmpty()) return ""
        return try {
            val secretKey = getOrCreateKeystoreKey() ?: return ""
            val raw = android.util.Base64.decode(b64, android.util.Base64.NO_WRAP)
            if (raw.size < 14) return ""
            val ivLen = raw[0].toInt() and 0xFF
            if (raw.size <= 1 + ivLen) return ""
            val iv = raw.copyOfRange(1, 1 + ivLen)
            val ct = raw.copyOfRange(1 + ivLen, raw.size)
            val cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(javax.crypto.Cipher.DECRYPT_MODE, secretKey, javax.crypto.spec.GCMParameterSpec(128, iv))
            String(cipher.doFinal(ct), Charsets.UTF_8)
        } catch (_: Exception) {
            ""
        }
    }

    @JavascriptInterface
    fun getDisplayCutout(): String = displayCutoutJson

    private fun ensureTts() {
        if (tts != null) return
        activity.runOnUiThread {
            if (tts != null) return@runOnUiThread
            tts = TextToSpeech(activity.applicationContext) { status ->
                if (status == TextToSpeech.SUCCESS) {
                    tts?.language = Locale.SIMPLIFIED_CHINESE
                    ttsReady = true
                    val pending = pendingSpeech
                    pendingSpeech = null
                    if (!pending.isNullOrBlank()) {
                        tts?.speak(pending, TextToSpeech.QUEUE_FLUSH, null, "xiaoju_standalone")
                    }
                }
            }
        }
    }

    fun shutdown() {
        try {
            petPlayer?.stop()
            petPlayer?.release()
        } catch (_: Exception) {}
        petPlayer = null
        try {
            tts?.stop()
            tts?.shutdown()
        } catch (_: Exception) {}
        tts = null
        ttsReady = false
    }

    @JavascriptInterface
    fun playPetSound(event: String, count: Int) {
        val idx = (count - 1).coerceAtLeast(0)
        val file = when (event) {
            "poke_eye", "poke_cat" -> "poke_${(idx % 4) + 1}.mp3"
            "pat_head", "pat_cat" -> "pat_${(idx % 3) + 1}.mp3"
            "chase_mouse" -> "chase_mouse.mp3"
            "welcome_back" -> "welcome_back.mp3"
            "hydrate" -> "hydrate.mp3"
            else -> return
        }
        activity.runOnUiThread {
            try {
                petPlayer?.stop()
                petPlayer?.release()
            } catch (_: Exception) {}
            petPlayer = null
            var mp: android.media.MediaPlayer? = null
            try {
                val afd = activity.assets.openFd("pet_voice/$file")
                mp = android.media.MediaPlayer()
                mp.setAudioAttributes(
                    android.media.AudioAttributes.Builder()
                        .setUsage(android.media.AudioAttributes.USAGE_MEDIA)
                        .setContentType(android.media.AudioAttributes.CONTENT_TYPE_SONIFICATION)
                        .build()
                )
                mp.setDataSource(afd.fileDescriptor, afd.startOffset, afd.length)
                afd.close()
                mp.setOnCompletionListener { p ->
                    try { p.release() } catch (_: Exception) {}
                    if (petPlayer === p) petPlayer = null
                }
                mp.prepare()
                mp.start()
                petPlayer = mp
            } catch (_: Exception) {
                try { mp?.release() } catch (_: Exception) {}
            }
        }
    }
    @JavascriptInterface
    fun setKeepScreenOn(enabled: Boolean) {
        activity.runOnUiThread {
            if (enabled) {
                activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            } else {
                activity.window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
        }
    }

    @JavascriptInterface
    fun setBrightness(level: Float) {
        activity.runOnUiThread {
            val lp = activity.window.attributes
            lp.screenBrightness = if (level < 0f) {
                WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
            } else {
                level.coerceIn(0.01f, 1.0f)
            }
            activity.window.attributes = lp
        }
    }

    @JavascriptInterface
    fun haptic(style: String) {
        val vibrator = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val mgr = activity.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager
            mgr?.defaultVibrator
        } else {
            @Suppress("DEPRECATION")
            activity.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
        } ?: return

        val (durationMs, amplitude) = when (style.lowercase()) {
            "heavy" -> 32L to 220
            "medium" -> 18L to 150
            else -> 10L to 90
        }
        try {
            vibrator.vibrate(VibrationEffect.createOneShot(durationMs, amplitude))
        } catch (_: Exception) {
        }
    }

    @JavascriptInterface
    fun getMode(): String = modeProvider()

    @JavascriptInterface
    fun getDesktopBaseUrl(): String = desktopUrlProvider()

    @JavascriptInterface
    fun startAmbientFft(): Boolean = onStartAmbientFft()

    @JavascriptInterface
    fun stopAmbientFft() {
        onStopAmbientFft()
    }

    @JavascriptInterface
    fun captureCameraFrame(): String {
        onStopFaceTrack?.invoke()
        return CameraSnapshotHelper(activity).captureJpegBase64(8)
    }

    @JavascriptInterface
    fun startFaceTrack(durationMs: Long): Boolean {
        return onStartFaceTrack?.invoke(durationMs) ?: false
    }

    @JavascriptInterface
    fun stopFaceTrack() {
        onStopFaceTrack?.invoke()
    }

    @JavascriptInterface
    fun startMicStream(): Boolean = onStartMicStream()

    @JavascriptInterface
    fun stopMicStream() {
        onStopMicStream()
    }

    @JavascriptInterface
    fun isPairedMicEnabled(): Boolean = pairedMicEnabledProvider()

    @JavascriptInterface
    fun setPairedMicEnabled(enabled: Boolean) {
        onSetPairedMicEnabled?.invoke(enabled)
    }

    @JavascriptInterface
    fun configureStandaloneVoice(json: String) {
        onConfigureStandaloneVoice?.invoke(json)
    }

    @JavascriptInterface
    fun requestMicrophone() = onRequestMicrophone()

    @JavascriptInterface
    fun hasMicrophonePermission(): Boolean =
        activity.checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) ==
            android.content.pm.PackageManager.PERMISSION_GRANTED

    @JavascriptInterface
    fun openMicrophoneSettings() {
        activity.runOnUiThread {
            val intent = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${activity.packageName}"))
            try {
                activity.startActivity(intent)
            } catch (_: android.content.ActivityNotFoundException) {
                android.widget.Toast.makeText(activity, "请在系统设置中允许小橘使用麦克风", android.widget.Toast.LENGTH_SHORT).show()
            }
        }
    }

    @JavascriptInterface
    fun triggerStandaloneListen() {
        onTriggerStandaloneListen?.invoke()
    }

    @JavascriptInterface
    fun triggerStandaloneFollowup() {
        onTriggerStandaloneFollowup?.invoke()
    }

    @JavascriptInterface
    fun speakStandaloneVoice(text: String, cfgJson: String) {
        onSpeakStandaloneVoice?.invoke(text, cfgJson)
    }

    @JavascriptInterface
    fun getOfflineAsrStatus(): String =
        offlineAsrStatusProvider?.invoke() ?: """{"installed":false,"downloading":false,"progressPct":0,"error":""}"""

    @JavascriptInterface
    fun downloadOfflineAsrModel(useCnMirror: Boolean) {
        onDownloadOfflineAsr?.invoke(useCnMirror)
    }

    @JavascriptInterface
    fun deleteOfflineAsrModel(): Boolean = onDeleteOfflineAsr?.invoke() ?: false

    @JavascriptInterface
    fun setTelemetryEnabled(enabled: Boolean) {
        telemetry?.setEnabled(enabled)
    }

    @JavascriptInterface
    fun isTelemetryEnabled(): Boolean = telemetry?.isEnabled() ?: true

    @Volatile var statisticsWindowFocused = false

    @JavascriptInterface
    fun isStatisticsWindowFocused(): Boolean = statisticsWindowFocused

    @JavascriptInterface
    fun statisticsAvailable(): Boolean = telemetry?.statisticsAvailable() == true

    @JavascriptInterface
    fun needsStatisticsNotice(): Boolean = telemetry?.needsStatisticsNotice() == true

    @JavascriptInterface
    fun isStatisticsEnabled(): Boolean = telemetry?.statisticsEnabled() == true

    @JavascriptInterface
    fun setStatisticsEnabled(enabled: Boolean) { telemetry?.setStatisticsEnabled(enabled) }

    @JavascriptInterface
    fun checkForUpdates() {
        telemetry?.checkForUpdatesAsync(manual = true) { json ->
            onUpdateResult?.invoke(json)
        }
    }

    @JavascriptInterface
    fun getUpdateStatus(): String = telemetry?.getCachedUpdateJson().orEmpty()

    @JavascriptInterface
    fun getAppVersion(): String = telemetry?.getAppVersion() ?: BuildConfig.VERSION_NAME

    @JavascriptInterface
    fun downloadAndInstallUpdate(url: String): Boolean {
        return telemetry?.downloadAndInstallApkAsync(url) { progressJson ->
            onUpdateProgress?.invoke(progressJson)
        } ?: false
    }

    @JavascriptInterface
    fun setManualDesktopUrl(url: String) {
        onSetManualDesktopUrl?.invoke(url.trim())
    }

    @JavascriptInterface
    fun reconnectDesktop() {
        onReconnectDesktop?.invoke()
    }

    @JavascriptInterface
    fun scanDesktops() {
        onScanDesktops?.invoke()
    }

    @JavascriptInterface
    fun discoverLanProbes() {
        onDiscoverLanProbes?.invoke()
    }

    @JavascriptInterface
    fun probeCampEndpoints(endpointsJson: String) {
        onProbeCampEndpoints?.invoke(endpointsJson)
    }

    @JavascriptInterface
    fun getDetectedDesktopUrl(): String = detectedDesktopUrlProvider?.invoke().orEmpty()

    @JavascriptInterface
    fun getLanToken(): String = lanTokenProvider?.invoke().orEmpty()

    @JavascriptInterface
    fun setLanToken(token: String) {
        onSetLanToken?.invoke(token.trim())
    }

    @JavascriptInterface
    fun scanPairingQr() {
        onScanPairingQr?.invoke()
    }

    @JavascriptInterface
    fun fetchDesktopSyncConfig(baseUrl: String): String =
        onFetchDesktopSyncConfig?.invoke(baseUrl) ?: """{"ok":false,"error":"不支持同步"}"""

    @JavascriptInterface
    fun fetchMcpTools(serversJson: String): String =
        onFetchMcpTools?.invoke(serversJson) ?: "[]"

    @JavascriptInterface
    fun callMcpTool(serverJson: String, toolName: String, argsJson: String): String =
        onCallMcpTool?.invoke(serverJson, toolName, argsJson) ?: """{"ok":false,"error":"不支持调用"}"""

    @JavascriptInterface
    fun webSearch(query: String): String =
        onWebSearch?.invoke(query) ?: """{"ok":false,"error":"不支持联网搜索"}"""

    @JavascriptInterface
    fun getWeather(city: String): String =
        onGetWeather?.invoke(city) ?: """{"ok":false,"error":"不支持天气查询"}"""

    @JavascriptInterface
    fun copyToClipboard(text: String): Boolean {
        val clean = text.trim()
        if (clean.isEmpty()) return false
        return try {
            val cm = activity.getSystemService(Context.CLIPBOARD_SERVICE) as? android.content.ClipboardManager
                ?: return false
            cm.setPrimaryClip(android.content.ClipData.newPlainText("XiaoJu Desk", clean))
            true
        } catch (_: Throwable) {
            false
        }
    }

    @JavascriptInterface
    fun speakText(text: String) {
        val clean = text.trim()
        if (clean.isEmpty()) return
        ensureTts()
        if (ttsReady) {
            activity.runOnUiThread {
                tts?.speak(clean, TextToSpeech.QUEUE_FLUSH, null, "xiaoju_standalone")
            }
        } else {
            pendingSpeech = clean
        }
    }

    @JavascriptInterface
    fun hasNotificationAccess(): Boolean {
        return MediaObserverService.isNotificationAccessEnabled(activity)
    }

    @JavascriptInterface
    fun openNotificationAccessSettings() {
        activity.runOnUiThread {
            try {
                val intent = Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                activity.startActivity(intent)
            } catch (_: Exception) {
            }
        }
    }

    private val knownMusicPackages = listOf(
        "com.metrolist.music",
        "com.zionhuang.music",
        "com.netease.cloudmusic",
        "com.tencent.qqmusic",
        "com.spotify.music",
        "com.google.android.apps.youtube.music",
        "com.apple.android.music",
        "fun.upup.musicfree",
        "com.kugou.android",
        "cn.kuwo.player",
        "com.meizu.media.music",
        "com.miui.player",
        "com.heytap.music",
        "com.huawei.music",
        "com.android.music",
    )

    private fun resolveMusicPackageByHint(hint: String): String? {
        val h = hint.lowercase().trim()
        if (h.isEmpty()) return null
        val map = listOf(
            listOf("metrolist", "metro list", "metro") to "com.metrolist.music",
            listOf("innertune", "outertune") to "com.zionhuang.music",
            listOf("网易云", "云音乐", "netease") to "com.netease.cloudmusic",
            listOf("qq音乐", "qq 音乐", "qqmusic") to "com.tencent.qqmusic",
            listOf("spotify", "声田") to "com.spotify.music",
            listOf("youtube", "yt music", "油管音乐") to "com.google.android.apps.youtube.music",
            listOf("apple", "苹果音乐") to "com.apple.android.music",
            listOf("musicfree", "music free") to "fun.upup.musicfree",
            listOf("酷狗", "kugou") to "com.kugou.android",
            listOf("酷我", "kuwo") to "cn.kuwo.player",
            listOf("魅族音乐") to "com.meizu.media.music",
        )
        for ((keys, pkg) in map) {
            if (keys.any { h.contains(it) }) return pkg
        }
        return null
    }

    private fun getSavedPreferredMusicPkg(): String {
        return try {
            activity.getSharedPreferences("xiaoju_desk", Context.MODE_PRIVATE)
                .getString("preferred_music_pkg", "").orEmpty().trim()
        } catch (_: Exception) {
            ""
        }
    }

    private fun getSavedLastMusicPkg(): String {
        return try {
            activity.getSharedPreferences("xiaoju_desk", Context.MODE_PRIVATE)
                .getString("last_music_pkg", "").orEmpty().trim()
        } catch (_: Exception) {
            ""
        }
    }

    @JavascriptInterface
    fun getPreferredMusicApp(): String = getSavedPreferredMusicPkg()

    @JavascriptInterface
    fun setPreferredMusicApp(pkg: String) {
        try {
            activity.getSharedPreferences("xiaoju_desk", Context.MODE_PRIVATE)
                .edit()
                .putString("preferred_music_pkg", pkg.trim())
                .apply()
        } catch (_: Exception) {
        }
    }

    @JavascriptInterface
    fun getInstalledMusicApps(): String {
        val pm = activity.packageManager
        val found = LinkedHashMap<String, String>()
        fun addIfInstalled(pkg: String) {
            val clean = pkg.trim()
            if (clean.isEmpty() || clean == activity.packageName || found.containsKey(clean)) return
            try {
                if (pm.getLaunchIntentForPackage(clean) == null) return
                val appInfo = pm.getApplicationInfo(clean, 0)
                val label = pm.getApplicationLabel(appInfo)?.toString()?.trim().orEmpty().ifEmpty { clean }
                found[clean] = label
            } catch (_: Exception) {
            }
        }

        // 1. Saved preferred & last-used apps first
        addIfInstalled(getSavedPreferredMusicPkg())
        addIfInstalled(getSavedLastMusicPkg())
        // 2. Curated popular music players (Metrolist, NetEase, QQ Music, Spotify, etc.)
        for (pkg in knownMusicPackages) addIfInstalled(pkg)
        // 3. Dynamically query any other installed apps declaring CATEGORY_APP_MUSIC or MEDIA_PLAY_FROM_SEARCH
        val discoveryIntents = listOf(
            Intent.makeMainSelectorActivity(Intent.ACTION_MAIN, Intent.CATEGORY_APP_MUSIC),
            Intent(MediaStore.INTENT_ACTION_MEDIA_PLAY_FROM_SEARCH),
        )
        for (intent in discoveryIntents) {
            try {
                val list = pm.queryIntentActivities(intent, 0)
                for (ri in list) {
                    val pkg = ri.activityInfo?.packageName.orEmpty()
                    addIfInstalled(pkg)
                }
            } catch (_: Exception) {
            }
        }

        val arr = org.json.JSONArray()
        for ((pkg, label) in found) {
            arr.put(JSONObject().put("pkg", pkg).put("label", label))
        }
        return arr.toString()
    }

    private fun launchMusicPlayerInternal(appHint: String = ""): Boolean {
        val pm = activity.packageManager
        val candidates = ArrayList<String>()
        resolveMusicPackageByHint(appHint)?.let { candidates.add(it) }
        val preferred = getSavedPreferredMusicPkg()
        if (preferred.isNotEmpty() && !candidates.contains(preferred)) candidates.add(preferred)
        val last = getSavedLastMusicPkg()
        if (last.isNotEmpty() && !candidates.contains(last)) candidates.add(last)
        for (pkg in knownMusicPackages) {
            if (!candidates.contains(pkg)) candidates.add(pkg)
        }
        for (pkg in candidates) {
            try {
                val intent = pm.getLaunchIntentForPackage(pkg) ?: continue
                intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                activity.startActivity(intent)
                return true
            } catch (_: Exception) {
            }
        }
        return try {
            val selector = Intent.makeMainSelectorActivity(Intent.ACTION_MAIN, Intent.CATEGORY_APP_MUSIC).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            activity.startActivity(selector)
            true
        } catch (_: Exception) {
            false
        }
    }

    @JavascriptInterface
    fun hasOverlayPermission(): Boolean {
        return try {
            Settings.canDrawOverlays(activity)
        } catch (_: Exception) {
            false
        }
    }

    @JavascriptInterface
    fun openOverlayPermissionSettings() {
        activity.runOnUiThread {
            try {
                val intent = Intent(
                    Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                    Uri.parse("package:${activity.packageName}"),
                ).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                activity.startActivity(intent)
            } catch (_: Exception) {
                try {
                    val fallback = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${activity.packageName}")).apply {
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    activity.startActivity(fallback)
                } catch (_: Exception) {
                }
            }
        }
    }

    private fun bringXiaoJuToFront() {
        val appCtx = activity.applicationContext
        val canOverlay = try { Settings.canDrawOverlays(appCtx) } catch (_: Exception) { false }
        android.util.Log.i("XiaoJuReturn", "bringXiaoJuToFront: canOverlay=$canOverlay hasFocus=${activity.hasWindowFocus()}")

        val backIntent = Intent(appCtx, MainActivity::class.java).apply {
            addFlags(
                Intent.FLAG_ACTIVITY_NEW_TASK or
                    Intent.FLAG_ACTIVITY_REORDER_TO_FRONT or
                    Intent.FLAG_ACTIVITY_SINGLE_TOP,
            )
        }

        // 1. Direct startActivity (explicitly exempted from BAL on Android 10-15 when SYSTEM_ALERT_WINDOW is granted)
        try {
            appCtx.startActivity(backIntent)
        } catch (e: Exception) {
            android.util.Log.w("XiaoJuReturn", "direct startActivity failed: ${e.message}")
        }

        // 2. Also ask ActivityManager to move our task to front
        try {
            val actMgr = appCtx.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            actMgr?.moveTaskToFront(activity.taskId, 0)
        } catch (e: Exception) {
            android.util.Log.w("XiaoJuReturn", "moveTaskToFront failed: ${e.message}")
        }

        // 3. On Android 14+, also send PendingIntent with explicit BAL opt-in
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            try {
                val pi = PendingIntent.getActivity(
                    appCtx,
                    9001,
                    backIntent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                )
                val opts = ActivityOptions.makeBasic()
                    .setPendingIntentBackgroundActivityStartMode(
                        ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED,
                    )
                pi.send(appCtx, 0, null, null, null, null, opts.toBundle())
            } catch (e: Exception) {
                android.util.Log.w("XiaoJuReturn", "PendingIntent send failed: ${e.message}")
            }
        }
    }

    private fun scheduleReturnToXiaoJu(delayMinMs: Long = 2200L, maxWaitMs: Long = 8000L) {
        Thread({
            try {
                val am = activity.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                Thread.sleep(delayMinMs)
                var waited = delayMinMs
                while (waited < maxWaitMs) {
                    if (MediaObserverService.isCurrentlyPlaying() || am?.isMusicActive == true) {
                        break
                    }
                    Thread.sleep(250)
                    waited += 250
                }
                // Wait 650ms after playback begins so splash-screen transitions finish first
                Thread.sleep(650)
                bringXiaoJuToFront()
                // Retry once after 1.2s in case the music app's splash screen pushed itself back on top
                Thread.sleep(1200)
                if (!activity.hasWindowFocus()) {
                    bringXiaoJuToFront()
                }
            } catch (_: Exception) {
            }
        }, "xiaoju-return-fg").apply {
            isDaemon = true
            start()
        }
    }

    @JavascriptInterface
    fun openMusicPlayer(appHint: String): Boolean {
        return launchMusicPlayerInternal(appHint)
    }

    private val songSearchHttp = SharedHttp.client.newBuilder()
        .connectTimeout(6, TimeUnit.SECONDS)
        .readTimeout(8, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()

    private fun isPackageInstalled(pkg: String): Boolean {
        return try {
            activity.packageManager.getLaunchIntentForPackage(pkg) != null
        } catch (_: Exception) {
            false
        }
    }

    private fun searchYouTubeMusicVideoId(query: String): String? {
        // 1. Try YouTube Music InnerTube search API (returns clean song videoId first)
        try {
            val payload = JSONObject().apply {
                put(
                    "context",
                    JSONObject().put(
                        "client",
                        JSONObject()
                            .put("clientName", "WEB_REMIX")
                            .put("clientVersion", "1.20241120.01.00")
                            .put("hl", "zh-CN")
                            .put("gl", "CN"),
                    ),
                )
                put("query", query)
                put("params", "EgWKAQIIAWoMEAMQBBAJEAoQBRAV")
            }.toString()
            val req = Request.Builder()
                .url("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
                .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36")
                .header("Origin", "https://music.youtube.com")
                .post(payload.toRequestBody("application/json; charset=utf-8".toMediaType()))
                .build()
            songSearchHttp.newCall(req).execute().use { resp ->
                if (resp.isSuccessful) {
                    val body = resp.body?.string().orEmpty()
                    val m = Regex(""""videoId"\s*:\s*"([a-zA-Z0-9_-]{11})"""").find(body)
                    if (m != null) return m.groupValues[1]
                }
            }
        } catch (_: Exception) {
        }
        // 2. Fallback: standard YouTube search HTML
        try {
            val encoded = URLEncoder.encode(query, "UTF-8")
            val req = Request.Builder()
                .url("https://www.youtube.com/results?search_query=$encoded")
                .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36")
                .build()
            songSearchHttp.newCall(req).execute().use { resp ->
                if (resp.isSuccessful) {
                    val body = resp.body?.string().orEmpty()
                    val m = Regex(""""videoId"\s*:\s*"([a-zA-Z0-9_-]{11})"""").find(body)
                    if (m != null) return m.groupValues[1]
                }
            }
        } catch (_: Exception) {
        }
        return null
    }

    private fun searchNetEaseSongId(query: String): Long? {
        return try {
            val encoded = URLEncoder.encode(query, "UTF-8")
            val req = Request.Builder()
                .url("https://music.163.com/api/search/get/web?s=$encoded&type=1&limit=3")
                .header("Referer", "https://music.163.com/")
                .header("User-Agent", "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/130.0.0.0 Mobile Safari/537.36")
                .build()
            songSearchHttp.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return null
                val body = resp.body?.string().orEmpty()
                val songs = JSONObject(body).optJSONObject("result")?.optJSONArray("songs") ?: return null
                if (songs.length() > 0) {
                    val id = songs.optJSONObject(0)?.optLong("id", 0L) ?: 0L
                    if (id > 0L) id else null
                } else {
                    null
                }
            }
        } catch (_: Exception) {
            null
        }
    }

    private fun openNetEaseSong(query: String): Boolean {
        val pkg = "com.netease.cloudmusic"
        if (!isPackageInstalled(pkg)) return false
        val songId = searchNetEaseSongId(query)
        val uris = ArrayList<String>()
        if (songId != null) {
            uris.add("orpheus://song/$songId")
        }
        val encoded = try { URLEncoder.encode(query, "UTF-8") } catch (_: Exception) { query }
        uris.add("orpheus://search?keyword=$encoded")
        for (u in uris) {
            try {
                val intent = Intent(Intent.ACTION_VIEW, Uri.parse(u)).apply {
                    setPackage(pkg)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                if (intent.resolveActivity(activity.packageManager) != null) {
                    activity.startActivity(intent)
                    return true
                }
            } catch (_: Exception) {
            }
        }
        return launchMusicPlayerInternal("netease")
    }

    @JavascriptInterface
    fun playSong(query: String): String {
        val q = query.trim()
        if (q.isEmpty()) {
            return JSONObject().put("ok", false).put("error", "请告诉我歌名或歌手").toString()
        }
        val preferredPkg = getSavedPreferredMusicPkg()
        val savedPkg = preferredPkg.ifEmpty { getSavedLastMusicPkg() }
        val ytClients = listOf("com.metrolist.music", "com.zionhuang.music", "com.google.android.apps.youtube.music")

        // 0. If user explicitly chose NetEase Cloud Music, open directly in NetEase (never hijack to Metrolist)
        if (preferredPkg == "com.netease.cloudmusic") {
            if (openNetEaseSong(q)) {
                scheduleReturnToXiaoJu()
                return JSONObject().put("ok", true).put("player", preferredPkg).put("query", q).toString()
            }
        }

        val preferredYtPkg = when {
            savedPkg in ytClients && isPackageInstalled(savedPkg) -> savedPkg
            savedPkg.isEmpty() -> ytClients.firstOrNull { isPackageInstalled(it) }
            else -> null
        }

        // 1. If Metrolist / InnerTune / YouTube Music is preferred (or auto-selected), deep-link with Radio queue (&list=RDAMVM<id>)
        if (preferredYtPkg != null) {
            val videoId = searchYouTubeMusicVideoId(q)
            if (!videoId.isNullOrEmpty()) {
                try {
                    val uri = Uri.parse("https://music.youtube.com/watch?v=$videoId&list=RDAMVM$videoId")
                    val intent = Intent(Intent.ACTION_VIEW, uri).apply {
                        setPackage(preferredYtPkg)
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    activity.startActivity(intent)
                    scheduleReturnToXiaoJu()
                    return JSONObject()
                        .put("ok", true)
                        .put("player", preferredYtPkg)
                        .put("query", q)
                        .put("videoId", videoId)
                        .toString()
                } catch (_: Exception) {
                }
            }
        }

        // 2. Standard Android MEDIA_PLAY_FROM_SEARCH (targeted to user's preferred player first)
        try {
            val pm = activity.packageManager
            val baseIntent = Intent(MediaStore.INTENT_ACTION_MEDIA_PLAY_FROM_SEARCH).apply {
                putExtra(MediaStore.EXTRA_MEDIA_FOCUS, "vnd.android.cursor.item/*")
                putExtra(SearchManager.QUERY, q)
                putExtra(MediaStore.EXTRA_MEDIA_TITLE, q)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            if (savedPkg.isNotEmpty()) {
                val targeted = Intent(baseIntent).setPackage(savedPkg)
                if (targeted.resolveActivity(pm) != null) {
                    activity.startActivity(targeted)
                    scheduleReturnToXiaoJu()
                    return JSONObject().put("ok", true).put("player", savedPkg).put("query", q).toString()
                }
            }
            if (preferredPkg.isEmpty() && baseIntent.resolveActivity(pm) != null) {
                activity.startActivity(baseIntent)
                scheduleReturnToXiaoJu()
                return JSONObject().put("ok", true).put("player", "system").put("query", q).toString()
            }
        } catch (_: Exception) {
        }

        // 3. If user explicitly selected a specific player (e.g. QQ Music / MusicFree / etc.), launch that player instead of hijacking to another app
        if (preferredPkg.isNotEmpty() && isPackageInstalled(preferredPkg)) {
            if (preferredPkg in ytClients) {
                val encoded = try { URLEncoder.encode(q, "UTF-8") } catch (_: Exception) { q }
                try {
                    val intent = Intent(Intent.ACTION_VIEW, Uri.parse("https://music.youtube.com/search?q=$encoded")).apply {
                        setPackage(preferredPkg)
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    activity.startActivity(intent)
                    return JSONObject().put("ok", true).put("player", preferredPkg).put("query", q).toString()
                } catch (_: Exception) {
                }
            }
            try {
                val launch = activity.packageManager.getLaunchIntentForPackage(preferredPkg)
                if (launch != null) {
                    launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    activity.startActivity(launch)
                    return JSONObject().put("ok", true).put("player", preferredPkg).put("query", q).toString()
                }
            } catch (_: Exception) {
            }
        }

        // 4. Auto-mode fallback: NetEase or any installed YouTube Music client
        if (savedPkg == "com.netease.cloudmusic" && openNetEaseSong(q)) {
            scheduleReturnToXiaoJu()
            return JSONObject().put("ok", true).put("player", savedPkg).put("query", q).toString()
        }
        val anyYtPkg = ytClients.firstOrNull { isPackageInstalled(it) }
        if (anyYtPkg != null) {
            val encoded = try { URLEncoder.encode(q, "UTF-8") } catch (_: Exception) { q }
            val fallbackUrl = "https://music.youtube.com/search?q=$encoded"
            try {
                val intent = Intent(Intent.ACTION_VIEW, Uri.parse(fallbackUrl)).apply {
                    setPackage(anyYtPkg)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                activity.startActivity(intent)
                return JSONObject().put("ok", true).put("player", anyYtPkg).put("query", q).toString()
            } catch (_: Exception) {
            }
        }

        return JSONObject().put("ok", false).put("error", "未找到支持语音点歌的音乐播放器").toString()
    }

    @JavascriptInterface
    fun sendMediaControl(action: String): Boolean {
        if (MediaObserverService.sendControl(action)) return true
        // Fallback: dispatch system hardware media key (works with Metrolist / Media3 / any player)
        val act = action.lowercase()
        val keyCode = when (act) {
            "play", "resume" -> KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE
            "pause" -> KeyEvent.KEYCODE_MEDIA_PAUSE
            "stop" -> KeyEvent.KEYCODE_MEDIA_STOP
            "next" -> KeyEvent.KEYCODE_MEDIA_NEXT
            "prev", "previous" -> KeyEvent.KEYCODE_MEDIA_PREVIOUS
            "toggle" -> KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE
            else -> return false
        }
        val am = activity.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return false
        if ((act == "play" || act == "resume") && am.isMusicActive) {
            return true
        }
        val dispatched = try {
            val now = SystemClock.uptimeMillis()
            am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0))
            am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, keyCode, 0))
            true
        } catch (_: Exception) {
            false
        }
        if (act == "play" || act == "resume") {
            // If no background media session resumed playback, launch the preferred music app and try playing
            Thread({
                try {
                    Thread.sleep(450)
                    if (!am.isMusicActive && !MediaObserverService.isCurrentlyPlaying()) {
                        if (launchMusicPlayerInternal("")) {
                            Thread.sleep(1500)
                            if (!am.isMusicActive && !MediaObserverService.isCurrentlyPlaying()) {
                                if (!MediaObserverService.sendControl("play")) {
                                    val t2 = SystemClock.uptimeMillis()
                                    am.dispatchMediaKeyEvent(KeyEvent(t2, t2, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, 0))
                                    am.dispatchMediaKeyEvent(KeyEvent(t2, t2, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, 0))
                                }
                            }
                            scheduleReturnToXiaoJu(600L, 2500L)
                        }
                    }
                } catch (_: Exception) {
                }
            }, "xiaoju-music-launch").start()
        }
        return dispatched
    }

    private var prevRxBytes: Long = -1L
    private var prevTxBytes: Long = -1L
    private var prevNetMs: Long = 0L

    @JavascriptInterface
    fun getDeviceInfo(): String {
        val batteryIntent = activity.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = batteryIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = batteryIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val pct = if (level >= 0 && scale > 0) (level * 100) / scale else -1
        val status = batteryIntent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
        val plugged = batteryIntent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING || status == BatteryManager.BATTERY_STATUS_FULL
        val pluggedIn = plugged != 0 || charging
        val tempTenths = batteryIntent?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, -1) ?: -1
        val tempC = if (tempTenths > 0) tempTenths / 10.0 else 0.0

        var memPct = 0
        var memUsedGb = 0.0
        var memTotGb = 0.0
        try {
            val am = activity.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            if (am != null) {
                val mi = ActivityManager.MemoryInfo()
                am.getMemoryInfo(mi)
                val tot = mi.totalMem.toDouble()
                val avail = mi.availMem.toDouble()
                if (tot > 0) {
                    val used = (tot - avail).coerceAtLeast(0.0)
                    memTotGb = Math.round((tot / 1073741824.0) * 10.0) / 10.0
                    memUsedGb = Math.round((used / 1073741824.0) * 10.0) / 10.0
                    memPct = ((used / tot) * 100.0).toInt().coerceIn(0, 100)
                }
            }
        } catch (_: Exception) {
        }

        var wifiOk = false
        var wifiRssi = -127
        var netName = "离线"
        try {
            val cm = activity.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            val activeNet = cm?.activeNetwork
            val caps = if (activeNet != null) cm.getNetworkCapabilities(activeNet) else null
            if (caps != null) {
                if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
                    wifiOk = true
                    netName = "Wi-Fi"
                    @Suppress("DEPRECATION")
                    val wm = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
                    @Suppress("DEPRECATION")
                    val info = wm?.connectionInfo
                    if (info != null && info.rssi > -120) {
                        wifiRssi = info.rssi
                    }
                } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) {
                    wifiOk = true
                    netName = "蜂窝网络"
                } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) {
                    wifiOk = true
                    netName = "有线网络"
                } else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) ||
                    caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                ) {
                    wifiOk = true
                    netName = "USB 网络"
                }
            }
        } catch (_: Exception) {
        }

        var diskPct = 0
        var freeGb = 0
        try {
            val sf = android.os.StatFs(android.os.Environment.getDataDirectory().path)
            val tot = sf.totalBytes.toDouble()
            val avail = sf.availableBytes.toDouble()
            if (tot > 0) {
                diskPct = (((tot - avail) / tot) * 100.0).toInt().coerceIn(0, 100)
                freeGb = (avail / 1073741824.0).toInt().coerceAtLeast(0)
            }
        } catch (_: Exception) {
        }

        var netRxBps = 0L
        var netTxBps = 0L
        try {
            val nowMs = System.currentTimeMillis()
            val curRx = android.net.TrafficStats.getTotalRxBytes()
            val curTx = android.net.TrafficStats.getTotalTxBytes()
            if (curRx >= 0 && curTx >= 0) {
                if (prevNetMs > 0 && prevRxBytes >= 0 && prevTxBytes >= 0) {
                    val dt = (nowMs - prevNetMs) / 1000.0
                    if (dt > 0.4) {
                        netRxBps = ((curRx - prevRxBytes).coerceAtLeast(0L) / dt).toLong()
                        netTxBps = ((curTx - prevTxBytes).coerceAtLeast(0L) / dt).toLong()
                    }
                }
                prevRxBytes = curRx
                prevTxBytes = curTx
                prevNetMs = nowMs
            }
        } catch (_: Exception) {
        }

        return JSONObject()
            .put("model", Build.MODEL ?: "Android")
            .put("sdk", Build.VERSION.SDK_INT)
            .put("battery_pct", pct)
            .put("charging", charging)
            .put("plugged_in", pluggedIn)
            .put("temp_c", tempC)
            .put("mem_pct", memPct)
            .put("mem_used_gb", memUsedGb)
            .put("mem_tot_gb", memTotGb)
            .put("disk_pct", diskPct)
            .put("free_gb", freeGb)
            .put("net_rx_bps", netRxBps)
            .put("net_tx_bps", netTxBps)
            .put("wifi_ok", wifiOk)
            .put("wifi_rssi", wifiRssi)
            .put("net_name", netName)
            .put("notification_access", MediaObserverService.isNotificationAccessEnabled(activity))
            .put("mode", modeProvider())
            .toString()
    }
}
