package com.xiaoju.desk

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedReader
import java.io.File
import java.io.FileOutputStream
import java.io.InputStreamReader
import java.io.OutputStreamWriter
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Zero-dependency anonymous install heartbeat + in-app update checker & APK installer for Android.
 * - Uses a random UUID v4 stored in SharedPreferences (never collects IMEI / Android ID / IP).
 * - Checks custom XIAOJU_UPDATE_ENDPOINT first (if configured), then falls back to GitHub Releases.
 * - Downloads APK via CN-accessible mirror (gh-proxy.com) first, falling back to direct GitHub.
 */
class TelemetryClient(context: Context) {

    private val appContext = context.applicationContext
    private val prefs = appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    private val executor = Executors.newSingleThreadExecutor()
    private val downloadExecutor = Executors.newSingleThreadExecutor()
    private val downloading = AtomicBoolean(false)

    @Volatile
    private var cachedResultJson: String = ""

    fun isEnabled(): Boolean = prefs.getBoolean(KEY_ENABLED, true)

    fun setEnabled(enabled: Boolean) {
        prefs.edit().putBoolean(KEY_ENABLED, enabled).apply()
    }

    fun getCachedUpdateJson(): String = cachedResultJson

    fun getAppVersion(): String = BuildConfig.VERSION_NAME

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

    private fun isNewerVersion(latest: String, current: String): Boolean {
        fun parse(s: String): List<Int> {
            val clean = s.trim().trimStart('v', 'V').substringBefore('-').substringBefore('+')
            return clean.split('.').map { it.toIntOrNull() ?: 0 }
        }
        val a = parse(latest)
        val b = parse(current)
        val n = maxOf(a.size, b.size)
        for (i in 0 until n) {
            val va = a.getOrElse(i) { 0 }
            val vb = b.getOrElse(i) { 0 }
            if (va != vb) return va > vb
        }
        return false
    }

    private fun checkGitHubLatestRelease(currentVer: String): JSONObject? {
        var conn: HttpURLConnection? = null
        return try {
            conn = (URL(GITHUB_RELEASES_LATEST_API).openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                connectTimeout = 6000
                readTimeout = 8000
                setRequestProperty("Accept", "application/vnd.github+json")
                setRequestProperty("User-Agent", "xiaoju-desk-android-updater")
            }
            val code = conn.responseCode
            if (code !in 200..299) return null
            val body = BufferedReader(InputStreamReader(conn.inputStream, Charsets.UTF_8)).use { it.readText() }
            if (body.isBlank()) return null
            val obj = JSONObject(body)
            val tag = obj.optString("tag_name", currentVer).trim()
            val latestVer = tag.trimStart('v', 'V').ifEmpty { currentVer }
            val hasUpdate = isNewerVersion(latestVer, currentVer)
            var apkUrl = ""
            val assets = obj.optJSONArray("assets")
            if (assets != null) {
                for (i in 0 until assets.length()) {
                    val a = assets.optJSONObject(i) ?: continue
                    val name = a.optString("name", "").lowercase()
                    val url = a.optString("browser_download_url", "")
                    if (name.endsWith(".apk") && url.isNotEmpty()) {
                        apkUrl = url
                        break
                    }
                }
            }
            val releaseUrl = obj.optString("html_url", "https://github.com/fang-unknown/xiaoju-desk-app/releases")
            val changelog = obj.optString("body", "").take(360)
            JSONObject()
                .put("current_ver", currentVer)
                .put("latest_ver", latestVer)
                .put("has_update", hasUpdate)
                .put("download_url", apkUrl)
                .put("release_url", releaseUrl)
                .put("changelog", changelog)
                .put("source", "github")
        } catch (_: Exception) {
            null
        } finally {
            conn?.disconnect()
        }
    }

    fun checkForUpdatesAsync(manual: Boolean = false, onResult: ((String) -> Unit)? = null) {
        executor.execute {
            val currentVer = BuildConfig.VERSION_NAME
            val endpoint = resolveEndpoint()
            val allowed = isEnabled()
            val today = utcDayStamp()

            var endpointObj: JSONObject? = null
            var endpointErr: String? = null

            if (endpoint.isNotEmpty()) {
                val shouldRecordHeartbeat = allowed && prefs.getString(KEY_LAST_PING_DAY, "") != today
                val installId = if (shouldRecordHeartbeat) ensureInstallId() else ""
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
                        connectTimeout = 4500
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
                        val latestVer = obj.optString("latest_ver", currentVer).trimStart('v', 'V')
                        val hasUpd = obj.optBoolean("has_update", isNewerVersion(latestVer, currentVer))
                        obj.put("current_ver", currentVer)
                        obj.put("latest_ver", latestVer)
                        obj.put("has_update", hasUpd)
                        endpointObj = obj
                        if (allowed) {
                            prefs.edit().putString(KEY_LAST_PING_DAY, today).apply()
                        }
                    } else {
                        endpointErr = "HTTP $code"
                    }
                } catch (e: Exception) {
                    endpointErr = e.message ?: "网络请求失败"
                } finally {
                    conn?.disconnect()
                }
            }

            // If custom endpoint already reports a newer version with download_url, use it;
            // otherwise fall back to GitHub Releases latest so newly published releases are always found.
            val finalObj: JSONObject = if (endpointObj != null &&
                endpointObj.optBoolean("has_update", false) &&
                endpointObj.optString("download_url", "").isNotBlank()
            ) {
                endpointObj
            } else {
                val ghObj = checkGitHubLatestRelease(currentVer)
                when {
                    ghObj != null -> ghObj
                    endpointObj != null -> endpointObj
                    else -> JSONObject()
                        .put("current_ver", currentVer)
                        .put("latest_ver", currentVer)
                        .put("has_update", false)
                        .put("error", if (manual) (endpointErr ?: "无法连接更新服务器，请检查网络") else JSONObject.NULL)
                }
            }

            val resStr = finalObj.toString()
            cachedResultJson = resStr
            onResult?.invoke(resStr)
        }
    }

    fun downloadAndInstallApkAsync(
        downloadUrl: String,
        onProgress: (String) -> Unit,
    ): Boolean {
        val rawUrl = downloadUrl.trim()
        if (!rawUrl.startsWith("https://")) {
            onProgress(
                JSONObject()
                    .put("state", "error")
                    .put("pct", 0)
                    .put("message", "无效的下载地址")
                    .toString(),
            )
            return false
        }
        if (!downloading.compareAndSet(false, true)) {
            return true
        }
        downloadExecutor.execute {
            try {
                // On Android 8+, check "install unknown apps" permission before downloading
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
                    !appContext.packageManager.canRequestPackageInstalls()
                ) {
                    onProgress(
                        JSONObject()
                            .put("state", "need_permission")
                            .put("pct", 0)
                            .put("message", "请先允许「安装未知应用」权限，授权后再次点击安装")
                            .toString(),
                    )
                    try {
                        val permIntent = Intent(
                            Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                            Uri.parse("package:${appContext.packageName}"),
                        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        appContext.startActivity(permIntent)
                    } catch (_: Exception) {
                    }
                    return@execute
                }

                val candidates = if (rawUrl.startsWith("https://github.com/fang-unknown/xiaoju-desk-app/")) {
                    GH_MIRROR_PREFIXES.map { "$it$rawUrl" } + rawUrl
                } else {
                    listOf(rawUrl)
                }

                val updatesDir = File(appContext.cacheDir, "updates").apply { mkdirs() }
                val apkFile = File(updatesDir, "xiaoju-update.apk")
                if (apkFile.exists()) apkFile.delete()

                var downloaded = false
                var lastErr = "下载失败"
                for ((idx, cand) in candidates.withIndex()) {
                    val label = if (candidates.size > 1 && idx < GH_MIRROR_PREFIXES.size) {
                        "国内加速节点 ${idx + 1}"
                    } else if (candidates.size > 1) {
                        "GitHub 直连"
                    } else {
                        "官方高速通道"
                    }
                    onProgress(
                        JSONObject()
                            .put("state", "downloading")
                            .put("pct", 0)
                            .put("message", "正在通过 $label 下载安装包…")
                            .toString(),
                    )
                    var conn: HttpURLConnection? = null
                    try {
                        conn = (URL(cand).openConnection() as HttpURLConnection).apply {
                            requestMethod = "GET"
                            instanceFollowRedirects = true
                            connectTimeout = 10000
                            readTimeout = 30000
                            setRequestProperty("User-Agent", "xiaoju-desk-android-updater")
                        }
                        val code = conn.responseCode
                        if (code !in 200..299) {
                            lastErr = "$label 返回 HTTP $code"
                            continue
                        }
                        val totalBytes = conn.contentLengthLong
                        var readBytes = 0L
                        var lastEmitPct = -1
                        var lastEmitAt = 0L
                        BufferedInputStream(conn.inputStream, 32 * 1024).use { input ->
                            FileOutputStream(apkFile).use { output ->
                                val buf = ByteArray(32 * 1024)
                                while (true) {
                                    val n = input.read(buf)
                                    if (n <= 0) break
                                    output.write(buf, 0, n)
                                    readBytes += n
                                    val now = System.currentTimeMillis()
                                    val pct = if (totalBytes > 0) ((readBytes * 100) / totalBytes).toInt().coerceIn(0, 99) else 0
                                    if (pct != lastEmitPct && (now - lastEmitAt >= 250 || pct >= 99)) {
                                        lastEmitPct = pct
                                        lastEmitAt = now
                                        val mb = String.format("%.1f", readBytes / (1024.0 * 1024.0))
                                        val msg = if (totalBytes > 0) "下载中 $pct%（${mb} MB）" else "已下载 ${mb} MB…"
                                        onProgress(
                                            JSONObject()
                                                .put("state", "downloading")
                                                .put("pct", pct)
                                                .put("message", msg)
                                                .toString(),
                                        )
                                    }
                                }
                            }
                        }
                        // Validate APK size (> 1 MB) and ZIP header ("PK")
                        if (apkFile.length() > 1024 * 1024) {
                            val hdr = ByteArray(2)
                            apkFile.inputStream().use { it.read(hdr) }
                            if (hdr[0] == 'P'.code.toByte() && hdr[1] == 'K'.code.toByte()) {
                                downloaded = true
                                break
                            }
                        }
                        lastErr = "$label 下载的安装包不完整"
                        apkFile.delete()
                    } catch (e: Exception) {
                        lastErr = "$label 失败: ${e.message ?: "网络异常"}"
                        apkFile.delete()
                    } finally {
                        conn?.disconnect()
                    }
                }

                if (!downloaded) {
                    onProgress(
                        JSONObject()
                            .put("state", "error")
                            .put("pct", 0)
                            .put("message", lastErr)
                            .toString(),
                    )
                    return@execute
                }

                onProgress(
                    JSONObject()
                        .put("state", "installing")
                        .put("pct", 100)
                        .put("message", "下载完成，正在调起系统安装器…")
                        .toString(),
                )

                val apkUri = FileProvider.getUriForFile(
                    appContext,
                    "${appContext.packageName}.fileprovider",
                    apkFile,
                )
                val installIntent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(apkUri, "application/vnd.android.package-archive")
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
                appContext.startActivity(installIntent)
            } catch (e: Exception) {
                onProgress(
                    JSONObject()
                        .put("state", "error")
                        .put("pct", 0)
                        .put("message", "安装启动失败: ${e.message ?: "未知错误"}")
                        .toString(),
                )
            } finally {
                downloading.set(false)
            }
        }
        return true
    }

    companion object {
        private const val PREFS_NAME = "xiaoju_telemetry"
        private const val KEY_ENABLED = "telemetry_enabled"
        private const val KEY_INSTALL_ID = "install_id"
        private const val KEY_LAST_PING_DAY = "last_ping_day"
        private const val KEY_ENDPOINT = "endpoint_override"
        private const val GITHUB_RELEASES_LATEST_API =
            "https://api.github.com/repos/fang-unknown/xiaoju-desk-app/releases/latest"
        private val GH_MIRROR_PREFIXES = listOf(
            "https://gh-proxy.com/",
            "https://ghproxy.net/",
            "https://wget.la/",
        )
    }
}
