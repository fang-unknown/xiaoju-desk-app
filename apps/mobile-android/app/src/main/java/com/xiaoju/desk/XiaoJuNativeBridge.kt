package com.xiaoju.desk

import android.app.Activity
import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import android.os.BatteryManager
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.provider.Settings
import android.speech.tts.TextToSpeech
import android.view.WindowManager
import android.webkit.JavascriptInterface
import org.json.JSONObject
import java.util.Locale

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
    private val onSetManualDesktopUrl: ((String) -> Unit)? = null,
    private val telemetry: TelemetryClient? = null,
    private val onUpdateResult: ((String) -> Unit)? = null,
) {
    private var tts: TextToSpeech? = null
    @Volatile private var ttsReady = false
    @Volatile private var pendingSpeech: String? = null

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
            tts?.stop()
            tts?.shutdown()
        } catch (_: Exception) {}
        tts = null
        ttsReady = false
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
        return CameraSnapshotHelper(activity).captureJpegBase64(8)
    }

    @JavascriptInterface
    fun startMicStream(): Boolean = onStartMicStream()

    @JavascriptInterface
    fun stopMicStream() {
        onStopMicStream()
    }

    @JavascriptInterface
    fun setTelemetryEnabled(enabled: Boolean) {
        telemetry?.setEnabled(enabled)
    }

    @JavascriptInterface
    fun isTelemetryEnabled(): Boolean = telemetry?.isEnabled() ?: true

    @JavascriptInterface
    fun checkForUpdates() {
        telemetry?.checkForUpdatesAsync(manual = true) { json ->
            onUpdateResult?.invoke(json)
        }
    }

    @JavascriptInterface
    fun getUpdateStatus(): String = telemetry?.getCachedUpdateJson().orEmpty()

    @JavascriptInterface
    fun setManualDesktopUrl(url: String) {
        onSetManualDesktopUrl?.invoke(url.trim())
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

    @JavascriptInterface
    fun sendMediaControl(action: String): Boolean {
        return MediaObserverService.sendControl(action)
    }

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
                }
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
            .put("wifi_ok", wifiOk)
            .put("wifi_rssi", wifiRssi)
            .put("net_name", netName)
            .put("notification_access", MediaObserverService.isNotificationAccessEnabled(activity))
            .put("mode", modeProvider())
            .toString()
    }
}
