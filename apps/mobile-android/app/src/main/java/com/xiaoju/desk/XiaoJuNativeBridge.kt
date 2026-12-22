package com.xiaoju.desk

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.view.WindowManager
import android.webkit.JavascriptInterface
import org.json.JSONObject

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
) {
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
    fun getDeviceInfo(): String {
        val batteryIntent = activity.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = batteryIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = batteryIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val pct = if (level >= 0 && scale > 0) (level * 100) / scale else -1

        return JSONObject()
            .put("model", Build.MODEL ?: "Android")
            .put("sdk", Build.VERSION.SDK_INT)
            .put("battery_pct", pct)
            .put("mode", modeProvider())
            .toString()
    }
}
