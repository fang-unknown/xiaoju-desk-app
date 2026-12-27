package com.xiaoju.desk

import okhttp3.OkHttpClient
import java.util.concurrent.TimeUnit

/**
 * Process-wide shared OkHttpClient so all mobile subsystems reuse one connection pool & dispatcher.
 */
object SharedHttp {
    val client: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(6, TimeUnit.SECONDS)
            .readTimeout(20, TimeUnit.SECONDS)
            .writeTimeout(15, TimeUnit.SECONDS)
            .build()
    }

    /** Direct client bypassing system HTTP proxy for LAN/loopback (127.0.0.1 / 192.168.x.x) requests. */
    val directClient: OkHttpClient by lazy {
        client.newBuilder()
            .proxy(java.net.Proxy.NO_PROXY)
            .build()
    }
}
