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

// Install only a signed release matching both the GitHub digest and the installed APK signer.
class TelemetryClient(context: Context) {

    private val appContext = context.applicationContext
    private val prefs = appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    private val executor = Executors.newSingleThreadExecutor()
    private val downloadExecutor = Executors.newSingleThreadExecutor()
    private val downloading = AtomicBoolean(false)

    @Volatile
    private var cachedResultJson: String = ""

    fun isEnabled(): Boolean = prefs.getBoolean(KEY_ENABLED, BuildConfig.UPDATE_ENDPOINT.isNotBlank())

    private val dnt = System.getenv("DO_NOT_TRACK").orEmpty() in listOf("1", "true", "TRUE")
    fun statisticsAvailable() = !dnt && resolveEndpoint().startsWith("https://")

    fun needsStatisticsNotice() = BuildConfig.OFFICIAL_BUILD && statisticsAvailable() &&
        resolveEndpoint() == BuildConfig.UPDATE_ENDPOINT && isEnabled() && !prefs.contains("statistics_opt_in")

    fun statisticsEnabled() = prefs.getBoolean("statistics_opt_in", false)

    fun setStatisticsEnabled(enabled: Boolean) {
        val edit = prefs.edit().putBoolean("statistics_opt_in", enabled)
        edit.apply()
        if (enabled) heartbeat()
    }

    fun setEnabled(enabled: Boolean) {
        val edit = prefs.edit().putBoolean(KEY_ENABLED, enabled)
        if (!isEnabled() && !prefs.contains("statistics_opt_in")) edit.putBoolean("statistics_opt_in", false)
        edit.apply()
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
            var digest = ""
            val assets = obj.optJSONArray("assets")
            val suffix = if (Build.SUPPORTED_64_BIT_ABIS.firstOrNull() == "x86_64") "-x86_64" else ""
            val name = "XiaoJu-Desk-$tag-android$suffix.apk"
            if (assets != null) {
                for (i in 0 until assets.length()) {
                    val a = assets.optJSONObject(i) ?: continue
                    val url = a.optString("browser_download_url", "")
                    val hash = a.optString("digest")
                    if (tag.matches(Regex("v[0-9]+[.][0-9]+[.][0-9]+")) &&
                        url == "https://github.com/fang-unknown/xiaoju-desk-app/releases/download/$tag/$name" &&
                        hash.matches(Regex("sha256:[a-f0-9]{64}"))) {
                        digest = hash.removePrefix("sha256:")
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
                .put("sha256", digest)
                .put("release_url", releaseUrl)
                .put("changelog", changelog)
                .put("source", "github")
        } catch (_: Exception) {
            null
        } finally {
            conn?.disconnect()
        }
    }

    fun heartbeat() {
        if (!statisticsEnabled() || !statisticsAvailable()) return
        executor.execute {
            val endpoint = resolveEndpoint()
            val today = utcDayStamp()
            if (statisticsEnabled() && !dnt && endpoint.startsWith("https://") &&
                prefs.getString(KEY_LAST_PING_DAY, "") != today) {
                val installId = ensureInstallId()
                val payload = JSONObject()
                    .put("install_id", installId)
                    .put("platform", "android")
                    .put("arch", Build.SUPPORTED_ABIS.firstOrNull().orEmpty())
                    .put("app_ver", BuildConfig.VERSION_NAME)
                    .put("os_ver", "Android ${Build.VERSION.RELEASE ?: Build.VERSION.SDK_INT}")
                    .toString()

                var conn: HttpURLConnection? = null
                try {
                    conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
                        requestMethod = "POST"
                        connectTimeout = 4500
                        readTimeout = 6000
                        instanceFollowRedirects = false
                        doOutput = true
                        setRequestProperty("Content-Type", "application/json; charset=utf-8")
                    }
                    OutputStreamWriter(conn.outputStream, Charsets.UTF_8).use { it.write(payload) }
                    val code = conn.responseCode
                    if (code in 200..299) prefs.edit().putString(KEY_LAST_PING_DAY, today).apply()
                } catch (_: Exception) {
                    // Optional statistics must not prevent a manual update check.
                } finally {
                    conn?.disconnect()
                }
            }
        }
    }

    fun checkForUpdatesAsync(manual: Boolean = false, onResult: ((String) -> Unit)? = null) {
        executor.execute {
            val currentVer = BuildConfig.VERSION_NAME
            if (!manual && (!isEnabled() || dnt)) return@execute
            val finalObj = checkGitHubLatestRelease(currentVer) ?: JSONObject()
                .put("current_ver", currentVer)
                .put("has_update", false)
                .put("error", "无法连接 GitHub，请检查网络")
            val resStr = finalObj.toString()
            cachedResultJson = resStr
            onResult?.invoke(resStr)
        }
    }

    private fun releaseFile(url: String): ByteArray {
        val connection = URL(url).openConnection() as HttpURLConnection
        try {
            connection.connectTimeout = 6000
            connection.readTimeout = 10000
            return connection.inputStream.use { stream ->
                val buffer = java.io.ByteArrayOutputStream()
                val block = ByteArray(2048)
                while (true) {
                    val n = stream.read(block)
                    if (n < 0) break
                    check(buffer.size() + n <= 16384) { "签名文件过大" }
                    buffer.write(block, 0, n)
                }
                buffer.toByteArray()
            }
        } finally {
            connection.disconnect()
        }
    }

    private fun verifyRelease(url: String, expected: String) {
        val base = url.substringBeforeLast('/')
        val manifest = releaseFile("$base/SHA256SUMS")
        val signature = releaseFile("$base/SHA256SUMS.sig")
        val key = appContext.assets.open("oled-display/release-key.pem").bufferedReader().useLines {
            it.filterNot { line -> line.startsWith("-----") }.joinToString("")
        }
        val publicKey = java.security.KeyFactory.getInstance("RSA").generatePublic(
            java.security.spec.X509EncodedKeySpec(android.util.Base64.decode(key, android.util.Base64.DEFAULT))
        )
        val verifier = java.security.Signature.getInstance("SHA256withRSA")
        verifier.initVerify(publicKey)
        verifier.update(manifest)
        check(verifier.verify(signature) &&
            "$expected  ${url.substringAfterLast('/')}" in manifest.decodeToString().lines()) {
            "发行签名校验失败，已取消安装"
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
                val release = checkGitHubLatestRelease(BuildConfig.VERSION_NAME)
                    ?: error("无法获取官方发布信息")
                check(release.optBoolean("has_update") && release.optString("download_url") == rawUrl) {
                    "未找到匹配的官方新版安装包，请重新检查更新"
                }
                val expected = release.getString("sha256")
                verifyRelease(rawUrl, expected)
                // On Android 8+, check "install unknown apps" permission before downloading
                if (!appContext.packageManager.canRequestPackageInstalls()) {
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

                val updatesDir = File(appContext.cacheDir, "updates").apply { mkdirs() }
                val apkFile = File(updatesDir, "xiaoju-update.apk")
                if (apkFile.exists()) apkFile.delete()

                var downloaded = false
                var lastErr = "下载失败"
                val label = "GitHub"
                run download@{
                    onProgress(
                        JSONObject()
                            .put("state", "downloading")
                            .put("pct", 0)
                            .put("message", "正在通过 $label 下载安装包…")
                            .toString(),
                    )
                    var conn: HttpURLConnection? = null
                    try {
                        conn = (URL(rawUrl).openConnection() as HttpURLConnection).apply {
                            requestMethod = "GET"
                            instanceFollowRedirects = true
                            connectTimeout = 10000
                            readTimeout = 30000
                            setRequestProperty("User-Agent", "xiaoju-desk-android-updater")
                        }
                        val code = conn.responseCode
                        if (code !in 200..299) {
                            lastErr = "$label 返回 HTTP $code"
                            return@download
                        }
                        val digest = java.security.MessageDigest.getInstance("SHA-256")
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
                                    digest.update(buf, 0, n)
                                    output.write(buf, 0, n)
                                    readBytes += n
                                    val now = System.currentTimeMillis()
                                    val pct = if (totalBytes > 0) ((readBytes * 100) / totalBytes).toInt().coerceIn(0, 99) else 0
                                    if (pct != lastEmitPct && (now - lastEmitAt >= 250 || pct >= 99)) {
                                        lastEmitPct = pct
                                        lastEmitAt = now
                                        val mb = String.format(java.util.Locale.ROOT, "%.1f", readBytes / (1024.0 * 1024.0))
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
                        val actual = digest.digest().joinToString("") { "%02x".format(it) }
                        check(actual == expected) { "APK SHA-256 校验失败" }
                        val pm = appContext.packageManager
                        @Suppress("DEPRECATION")
                        val signatures = android.content.pm.PackageManager.GET_SIGNATURES
                        val archive = pm.getPackageArchiveInfo(apkFile.path, signatures)
                        val installed = pm.getPackageInfo(appContext.packageName, signatures)
                        @Suppress("DEPRECATION")
                        check(archive != null && archive.packageName == installed.packageName &&
                            archive.versionCode > installed.versionCode &&
                            !archive.signatures.isNullOrEmpty() &&
                            archive.signatures.contentEquals(installed.signatures)) {
                            "APK 包名、版本或签名与当前应用不兼容"
                        }
                        downloaded = true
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
    }
}
