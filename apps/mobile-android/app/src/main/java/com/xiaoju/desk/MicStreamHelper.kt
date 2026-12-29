package com.xiaoju.desk

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.core.content.ContextCompat
import okhttp3.MediaType.Companion.toMediaType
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
    private var pending: Call? = null
    private val http = SharedHttp.client.newBuilder()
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
        if (worker != null && destination == base) return true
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
        val thread = Thread {
            val buf = ByteArray(chunkBytes)
            try {
                if (!ownsSession(base)) return@Thread
                recorder.startRecording()
                while (ownsSession(base)) {
                    val read = recorder.read(buf, 0, buf.size)
                    if (read < 0) break
                    if (read > 0 && ownsSession(base)) postPcmChunk(base, buf, read)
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
        pending?.cancel()
        pending = null
        previous?.interrupt()
    }

    private fun postPcmChunk(base: String, data: ByteArray, length: Int) {
        try {
            val rb = Request.Builder()
                .url("$base/api/audio/chunk")
                .post(data.toRequestBody(pcmMediaType, 0, length))
            val tok = tokenProvider(base).trim()
            if (tok.isNotEmpty()) {
                rb.header("X-XiaoJu-Token", tok)
            }
            val call = http.newCall(rb.build())
            synchronized(this) {
                if (!ownsSession(base)) return
                pending = call
            }
            try {
                call.execute().close()
            } finally {
                synchronized(this) {
                    if (pending === call) pending = null
                }
            }
        } catch (_: Exception) {
        }
    }
}
