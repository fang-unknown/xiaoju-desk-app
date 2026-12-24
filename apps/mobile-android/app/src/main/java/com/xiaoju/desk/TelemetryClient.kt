package com.xiaoju.desk

import android.content.Context
import android.os.Build
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.io.OutputStreamWriter
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID
import java.util.concurrent.Executors

/**
 * Zero-dependency anonymous install heartbeat + update checker for Android.
 * - Uses a random UUID v4 stored in SharedPreferences (never collects IMEI / Android ID / IP).
 * - Automatic startup check runs at most once per UTC day and skips if disabled or endpoint empty.
 */
class TelemetryClient(context: Context) {

    private val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    private val executor = Executors.newSingleThreadExecutor()

    @Volatile
    private var cachedResultJson: String = ""

    fun isEnabled(): Boolean = prefs.getBoolean(KEY_ENABLED, true)

    fun setEnabled(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_ENABLED, enabled).apply()
    }

    fun getCachedUpdateJson(): String = cachedResultJson

    private fun resolveEndpoint(): String {
        val override = prefs.getString(KEY_ENDPOINT, "")?.trim().orEmpty()
        if (override.isNotEmpty()) return override
        return BuildConfig.UPDATE_ENDPOINT.trim()
    }

    private fun ensureInstallId(): String {
        val existing = prefs.getString(KEY_INSTALL_ID, "")?.trim().orEmpty()
        if (existing.length >= 8) return existing
        val created = UUID.randomUUID().toString()
        prefs.edit().putString(KEY_INSTALL_ID, created).apply()
        return created
    }

    private fun utcDayStamp(): String = "day-${System.currentTimeMillis() / 86_400_000L}"

    fun checkForUpdatesAsync(manual: Boolean = false, onResult: ((String) -> Unit)? = null) {
        executor.execute {
            val currentVer = BuildConfig.VERSION_NAME
            val endpoint = resolveEndpoint()
            val allowed = isEnabled()
            val today = utcDayStamp()

            if (endpoint.isEmpty()) {
                val res = JSONObject()
                    .put("current_ver", currentVer)
                    .put("latest_ver", currentVer)
                    .put("has_update", false)
                    .put("error", if (manual) "未配置更新检查地址（本地开发版默认关闭）" else JSONObject.NULL)
                    .toString()
                cachedResultJson = res
                onResult?.invoke(res)
                return@execute
            }

            if (!manual) {
                if (!allowed || prefs.getString(KEY_LAST_PING_DAY, "") == today) {
                    return@execute
                }
            }

            val installId = if (allowed) ensureInstallId() else ""
            val payload = JSONObject()
                .put("install_id", installId)
                .put("platform", "android")
                .put("app_ver", currentVer)
                .put("os_ver", "Android ${Build.VERSION.RELEASE ?: Build.VERSION.SDK_INT}")
                .toString()

            var conn: HttpURLConnection? = null
            try {
                conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
                    requestMethod = "POST"
                    connectTimeout = 4000
                    readTimeout = 6000
                    doOutput = true
                    setRequestProperty("Content-Type", "application/json; charset=utf-8")
                }
                OutputStreamWriter(conn.outputStream, Charsets.UTF_8).use { it.write(payload) }

                val code = conn.responseCode
                val stream = if (code in 200..299) conn.inputStream else conn.errorStream
                val body = stream?.let { s ->
                    BufferedReader(InputStreamReader(s, Charsets.UTF_8)).use { it.readText() }
                }.orEmpty()

                if (code in 200..299 && body.isNotEmpty()) {
                    val obj = JSONObject(body)
                    obj.put("current_ver", currentVer)
                    val resStr = obj.toString()
                    cachedResultJson = resStr
                    if (allowed) {
                        prefs.edit().putString(KEY_LAST_PING_DAY, today).apply()
                    }
                    onResult?.invoke(resStr)
                } else if (manual) {
                    val err = JSONObject()
                        .put("current_ver", currentVer)
                        .put("latest_ver", currentVer)
                        .put("has_update", false)
                        .put("error", "HTTP $code")
                        .toString()
                    cachedResultJson = err
                    onResult?.invoke(err)
                }
            } catch (e: Exception) {
                if (manual) {
                    val err = JSONObject()
                        .put("current_ver", currentVer)
                        .put("latest_ver", currentVer)
                        .put("has_update", false)
                        .put("error", e.message ?: "网络请求失败")
                        .toString()
                    cachedResultJson = err
                    onResult?.invoke(err)
                }
            } finally {
                conn?.disconnect()
            }
        }
    }

    companion object {
        private const val PREFS_NAME = "xiaoju_telemetry"
        private const val KEY_ENABLED = "enabled"
        private const val KEY_INSTALL_ID = "install_id"
        private const val KEY_ENDPOINT = "endpoint"
        private const val KEY_LAST_PING_DAY = "last_ping_day"
    }
}
