package com.xiaoju.desk

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import java.net.Inet4Address
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Discovers the XiaoJu Desk desktop hub on the local Wi-Fi network via mDNS (_xiaoju-desk._tcp.).
 * Automatically transitions the mobile shell between standalone mode and paired desktop mode.
 */
class DesktopDiscovery(
    context: Context,
    private val onDesktopFound: (baseUrl: String) -> Unit,
    private val onDesktopLost: () -> Unit,
) {
    private val nsdManager = context.getSystemService(Context.NSD_SERVICE) as? NsdManager
    private val running = AtomicBoolean(false)
    private var activeServiceName: String? = null

    private val discoveryListener = object : NsdManager.DiscoveryListener {
        override fun onDiscoveryStarted(serviceType: String) {}

        override fun onServiceFound(serviceInfo: NsdServiceInfo) {
            if (!serviceInfo.serviceType.contains("xiaoju-desk")) return
            resolveService(serviceInfo)
        }

        override fun onServiceLost(serviceInfo: NsdServiceInfo) {
            if (serviceInfo.serviceName == activeServiceName) {
                activeServiceName = null
                onDesktopLost()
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
        val mgr = nsdManager ?: return
        try {
            mgr.resolveService(serviceInfo, object : NsdManager.ResolveListener {
                override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {}

                override fun onServiceResolved(info: NsdServiceInfo) {
                    val hostAddr = info.host?.let { addr ->
                        if (addr is Inet4Address) addr.hostAddress else addr.hostAddress
                    } ?: return
                    val port = info.port
                    if (port <= 0) return
                    activeServiceName = info.serviceName
                    val scheme = "http"
                    onDesktopFound("$scheme://$hostAddr:$port")
                }
            })
        } catch (_: Exception) {
        }
    }

    private val usbProbeRunning = AtomicBoolean(false)
    private var usbProbeThread: Thread? = null

    fun start() {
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
                if (activeServiceName == null) {
                    val reachable = probeStatus("$usbUrl/api/status")
                    if (reachable && !usbConnected) {
                        usbConnected = true
                        onDesktopFound(usbUrl)
                    } else if (!reachable && usbConnected) {
                        usbConnected = false
                        onDesktopLost()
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

    private fun probeStatus(urlStr: String): Boolean {
        return try {
            val conn = (java.net.URL(urlStr).openConnection() as java.net.HttpURLConnection).apply {
                connectTimeout = 600
                readTimeout = 600
                requestMethod = "GET"
            }
            val code = conn.responseCode
            conn.disconnect()
            code in 200..299
        } catch (_: Exception) {
            false
        }
    }

    companion object {
        const val SERVICE_TYPE = "_xiaoju-desk._tcp."
        const val DEFAULT_PORT = 8089
    }
}
