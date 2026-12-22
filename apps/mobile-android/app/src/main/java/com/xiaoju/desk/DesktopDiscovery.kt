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

    fun start() {
        val mgr = nsdManager ?: return
        if (!running.compareAndSet(false, true)) return
        try {
            mgr.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, discoveryListener)
        } catch (_: Exception) {
            running.set(false)
        }
    }

    fun stop() {
        val mgr = nsdManager ?: return
        if (!running.compareAndSet(true, false)) return
        try {
            mgr.stopServiceDiscovery(discoveryListener)
        } catch (_: Exception) {
        }
    }

    companion object {
        const val SERVICE_TYPE = "_xiaoju-desk._tcp."
    }
}
