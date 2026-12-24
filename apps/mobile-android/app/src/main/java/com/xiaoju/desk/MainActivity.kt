package com.xiaoju.desk

import android.Manifest
import android.annotation.SuppressLint
import android.content.pm.PackageManager
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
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
    private lateinit var telemetry: TelemetryClient
    private var nativeBridge: XiaoJuNativeBridge? = null

    @Volatile
    private var currentMode: String = "standalone"

    @Volatile
    private var desktopBaseUrl: String = ""

    @Volatile
    private var manualDesktopUrl: String = ""

    private var micPermissionRequested = false

    companion object {
        private const val REQ_RECORD_AUDIO = 1001
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        configureImmersiveOledWindow()

        webView = WebView(this).apply {
            setBackgroundColor(Color.BLACK)
            overScrollMode = View.OVER_SCROLL_NEVER
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.mediaPlaybackRequiresUserGesture = false
            settings.mixedContentMode = WebSettings.MIXED_CONTENT_ALWAYS_ALLOW
        }
        setContentView(webView)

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
        if (manualDesktopUrl.isNotEmpty()) {
            currentMode = "paired"
            desktopBaseUrl = manualDesktopUrl
        }

        micStreamer = MicStreamHelper(this) { desktopBaseUrl }
        telemetry = TelemetryClient(this)

        motionHelper = MotionSensorHelper(
            context = this,
            onTilt = { tx, ty ->
                if (currentMode != "standalone") return@MotionSensorHelper
                val js = String.format(
                    Locale.US,
                    "if(typeof window.onMotionTilt==='function'){window.onMotionTilt(%.3f,%.3f);}",
                    tx,
                    ty,
                )
                runOnUiThread { webView.evaluateJavascript(js, null) }
            },
            onShake = {
                if (currentMode != "standalone") return@MotionSensorHelper
                runOnUiThread {
                    webView.evaluateJavascript(
                        "if(typeof window.onMotionShake==='function'){window.onMotionShake();}",
                        null,
                    )
                }
            },
            onFaceDownChanged = { down ->
                if (currentMode != "standalone") return@MotionSensorHelper
                runOnUiThread {
                    webView.evaluateJavascript(
                        "if(typeof window.onFaceDownChange==='function'){window.onFaceDownChange($down);}",
                        null,
                    )
                }
            },
        )

        val bridge = XiaoJuNativeBridge(
            activity = this,
            modeProvider = { currentMode },
            desktopUrlProvider = { desktopBaseUrl },
            onStartAmbientFft = { ambientMeter.start() },
            onStopAmbientFft = { ambientMeter.stop() },
            onStartMicStream = { micStreamer.start() },
            onStopMicStream = { micStreamer.stop() },
            onSetManualDesktopUrl = { raw ->
                val clean = raw.trim().trimEnd('/')
                manualDesktopUrl = clean
                prefs.edit().putString("manual_desktop_url", clean).apply()
                if (clean.isNotEmpty()) {
                    currentMode = "paired"
                    desktopBaseUrl = clean
                    ambientMeter.stop()
                    ensurePairedMicStreaming()
                } else {
                    currentMode = "standalone"
                    desktopBaseUrl = ""
                    micStreamer.stop()
                }
                notifyModeToWebView()
            },
            telemetry = telemetry,
            onUpdateResult = { json -> notifyUpdateToWebView(json) },
        )
        nativeBridge = bridge
        webView.addJavascriptInterface(bridge, "XiaoJuNative")

        val assetLoader = WebViewAssetLoader.Builder()
            .addPathHandler("/assets/", WebViewAssetLoader.AssetsPathHandler(this))
            .build()

        webView.webViewClient = object : WebViewClient() {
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

        discovery = DesktopDiscovery(
            context = this,
            onDesktopFound = { baseUrl ->
                if (manualDesktopUrl.isNotEmpty()) return@DesktopDiscovery
                currentMode = "paired"
                desktopBaseUrl = baseUrl
                ambientMeter.stop()
                notifyModeToWebView()
                ensurePairedMicStreaming()
            },
            onDesktopLost = {
                if (manualDesktopUrl.isNotEmpty()) return@DesktopDiscovery
                currentMode = "standalone"
                desktopBaseUrl = ""
                micStreamer.stop()
                notifyModeToWebView()
            },
        )

        telemetry.checkForUpdatesAsync(manual = false) { json ->
            notifyUpdateToWebView(json)
        }
    }

    private fun notifyUpdateToWebView(json: String) {
        if (json.isBlank()) return
        val js = "window.dispatchEvent(new CustomEvent('xiaoju-update',{detail:$json}));"
        runOnUiThread { webView.evaluateJavascript(js, null) }
    }

    override fun onResume() {
        super.onResume()
        configureImmersiveOledWindow()
        discovery.start()
        motionHelper.start()
        ensurePairedMicStreaming()
        MediaObserverService.setListener { json ->
            if (currentMode != "standalone") return@setListener
            val js = "if(typeof window.onStandaloneMusicUpdate==='function'){window.onStandaloneMusicUpdate($json);}"
            runOnUiThread { webView.evaluateJavascript(js, null) }
        }
    }

    private fun ensurePairedMicStreaming() {
        if (currentMode != "paired" || desktopBaseUrl.isEmpty()) return
        val granted = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (granted) {
            micStreamer.start()
        } else if (!micPermissionRequested) {
            micPermissionRequested = true
            runOnUiThread {
                ActivityCompat.requestPermissions(
                    this,
                    arrayOf(Manifest.permission.RECORD_AUDIO),
                    REQ_RECORD_AUDIO,
                )
            }
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_RECORD_AUDIO &&
            grantResults.isNotEmpty() &&
            grantResults[0] == PackageManager.PERMISSION_GRANTED
        ) {
            ensurePairedMicStreaming()
        }
    }

    override fun onPause() {
        super.onPause()
        discovery.stop()
        motionHelper.stop()
        MediaObserverService.setListener(null)
        ambientMeter.stop()
        micStreamer.stop()
    }

    override fun onDestroy() {
        nativeBridge?.shutdown()
        super.onDestroy()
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
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(WindowInsetsCompat.Type.systemBars())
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
