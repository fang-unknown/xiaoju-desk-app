package com.xiaoju.desk

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.core.content.ContextCompat
import okhttp3.MediaType.Companion.toMediaType
import org.json.JSONObject
import okhttp3.Call
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.util.concurrent.TimeUnit

/**
 * Streams 16kHz / 16-bit signed little-endian mono PCM chunks (~32 KB/s) over LAN
 * to the paired desktop hub (`/api/audio/chunk`) so an old Android phone works as a wireless mic.
 */
class MicStreamHelper(
    private val context: Context,
    private val desktopUrlProvider: () -> String,
    private val tokenProvider: (String) -> String,
) {
    @Volatile private var worker: Thread? = null
    private var destination = ""
    private var sessionToken = ""
    private var pending: Call? = null
    private val http = SharedHttp.directClient.newBuilder()
        .followRedirects(false)
        .followSslRedirects(false)
        .connectTimeout(2, TimeUnit.SECONDS)
        .readTimeout(2, TimeUnit.SECONDS)
        .writeTimeout(2, TimeUnit.SECONDS)
        .build()
    private val pcmMediaType = "application/octet-stream".toMediaType()

    @Synchronized
    fun start(): Boolean {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO)
            != PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        val base = desktopUrlProvider().trimEnd('/')
        if (base.isEmpty()) return false
        val token = tokenProvider(base).trim()
        if (worker != null && destination == base && sessionToken == token) return true
        stop()

        val sampleRate = 16000
        val chunkBytes = 3200 // 100ms of 16kHz 16-bit mono PCM (aligns with desktop KWS frame)
        val minBuf = AudioRecord.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            return false
        }

        val recorder = try {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                sampleRate,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                maxOf(minBuf * 2, chunkBytes * 2),
            )
        } catch (_: SecurityException) {
            return false
        }

        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            return false
        }

        destination = base
        sessionToken = token
        val thread = Thread {
            val buf = ByteArray(chunkBytes)
            try {
                // Discovery pings are public. Check a protected, read-only endpoint
                // before capturing anything. This also works on older USB hubs.
                val credential = verifyDesktop(base, token) ?: return@Thread
                if (!ownsSession(base)) return@Thread
                recorder.startRecording()
                while (ownsSession(base)) {
                    val read = recorder.read(buf, 0, buf.size)
                    if (read < 0) break
                    if (read == 0) continue
                    val chunk = request(base, "/api/audio/chunk", credential)
                        .post(buf.toRequestBody(pcmMediaType, 0, read)).build()
                    if (execute(base, chunk) { it.isSuccessful } != true) break
                }
            } catch (_: Exception) {
            } finally {
                try {
                    recorder.stop()
                } catch (_: Exception) {
                }
                recorder.release()
                synchronized(this) {
                    if (worker === Thread.currentThread()) worker = null
                }
            }
        }.apply {
            name = "XiaoJuMicStream"
            isDaemon = true
        }
        worker = thread
        thread.start()
        return true
    }

    // An old recorder must never resume when a new connection starts.
    private fun ownsSession(base: String) =
        worker === Thread.currentThread() && desktopUrlProvider().trimEnd('/') == base

    @Synchronized
    fun stop() {
        val previous = worker
        worker = null
        sessionToken = ""
        pending?.cancel()
        pending = null
        previous?.interrupt()
    }

    private fun request(base: String, path: String, token: String) =
        Request.Builder().url(base + path).apply {
            if (token.isNotEmpty()) header("X-XiaoJu-Token", token)
        }

    private fun verifyDesktop(base: String, token: String): String? {
        val ping = execute(base, request(base, "/api/ping", "").build()) {
            if (it.isSuccessful) JSONObject(it.body?.string().orEmpty()) else null
        } ?: return null
        if (ping.optString("app") != "xiaoju-desk" || !ping.optBoolean("ok", true)) return null
        val required = ping.opt("auth_required") as? Boolean
        // The advertised policy is global. A trusted local connection can be
        // accepted without a token. Only the protected response decides.
        // Legacy desktops may omit auth_required. Only send the saved token
        // after a challenge, never to an open desktop or a redirect.
        val credentials = when {
            required == true -> listOf(token)
            required == false || token.isEmpty() -> listOf("")
            else -> listOf("", token)
        }
        for (credential in credentials) {
            val probe = request(base, "/api/display_env", credential).build()
            val status = execute(base, probe) {
                if (it.code == 200 && JSONObject(it.body?.string().orEmpty()).opt("dark_mode") !is Boolean) {
                    return@execute null
                }
                it.code
            }
            when (status) {
                200 -> return credential
                401 -> continue
                else -> return null
            }
        }
        return null
    }

    private fun <T> execute(base: String, request: Request, read: (okhttp3.Response) -> T): T? {
        val call = http.newCall(request)
        synchronized(this) {
            if (!ownsSession(base)) return null
            pending = call
        }
        return try {
            call.execute().use(read)
        } finally {
            synchronized(this) {
                if (pending === call) pending = null
            }
        }
    }
}
