package com.xiaoju.desk

import android.annotation.SuppressLint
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

    @Volatile
    private var currentMode: String = "standalone"

    @Volatile
    private var desktopBaseUrl: String = ""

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

        micStreamer = MicStreamHelper(this) { desktopBaseUrl }

        val bridge = XiaoJuNativeBridge(
            activity = this,
            modeProvider = { currentMode },
            desktopUrlProvider = { desktopBaseUrl },
            onStartAmbientFft = { ambientMeter.start() },
            onStopAmbientFft = { ambientMeter.stop() },
            onStartMicStream = { micStreamer.start() },
            onStopMicStream = { micStreamer.stop() },
        )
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
                currentMode = "paired"
                desktopBaseUrl = baseUrl
                ambientMeter.stop()
                notifyModeToWebView()
            },
            onDesktopLost = {
                currentMode = "standalone"
                desktopBaseUrl = ""
                micStreamer.stop()
                notifyModeToWebView()
            },
        )
    }

    override fun onResume() {
        super.onResume()
        configureImmersiveOledWindow()
        discovery.start()
    }

    override fun onPause() {
        super.onPause()
        discovery.stop()
        ambientMeter.stop()
        micStreamer.stop()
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
