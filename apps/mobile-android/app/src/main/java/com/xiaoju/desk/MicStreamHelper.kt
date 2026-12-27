package com.xiaoju.desk

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.core.content.ContextCompat
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Streams 16kHz / 16-bit signed little-endian mono PCM chunks (~32 KB/s) over LAN
 * to the paired desktop hub (`/api/audio/chunk`) so an old Android phone works as a wireless mic.
 */
class MicStreamHelper(
    private val context: Context,
    private val desktopUrlProvider: () -> String,
    private val tokenProvider: () -> String = { "" },
) {
    private val running = AtomicBoolean(false)
    private var worker: Thread? = null
    private val http = SharedHttp.client.newBuilder()
        .connectTimeout(2, TimeUnit.SECONDS)
        .readTimeout(2, TimeUnit.SECONDS)
        .writeTimeout(2, TimeUnit.SECONDS)
        .build()
    private val pcmMediaType = "application/octet-stream".toMediaType()

    fun start(): Boolean {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO)
            != PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        val base = desktopUrlProvider().trimEnd('/')
        if (base.isEmpty()) return false
        if (!running.compareAndSet(false, true)) return true

        val sampleRate = 16000
        val chunkBytes = 3200 // 100ms of 16kHz 16-bit mono PCM (aligns with desktop KWS frame)
        val minBuf = AudioRecord.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            running.set(false)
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
            running.set(false)
            return false
        }

        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recorder.release()
            running.set(false)
            return false
        }

        worker = Thread {
            val buf = ByteArray(chunkBytes)
            try {
                recorder.startRecording()
                while (running.get()) {
                    val read = recorder.read(buf, 0, buf.size)
                    if (read <= 0) continue
                    val target = desktopUrlProvider().trimEnd('/')
                    if (target.isEmpty()) break
                    postPcmChunk("$target/api/audio/chunk", buf, read)
                }
            } catch (_: Exception) {
            } finally {
                try {
                    recorder.stop()
                } catch (_: Exception) {
                }
                recorder.release()
                running.set(false)
            }
        }.apply {
            name = "XiaoJuMicStream"
            isDaemon = true
            start()
        }
        return true
    }

    fun stop() {
        running.set(false)
        worker?.interrupt()
        worker = null
    }

    private fun postPcmChunk(endpoint: String, data: ByteArray, length: Int) {
        try {
            val rb = Request.Builder()
                .url(endpoint)
                .post(data.toRequestBody(pcmMediaType, 0, length))
            val tok = tokenProvider().trim()
            if (tok.isNotEmpty()) {
                rb.header("X-XiaoJu-Token", tok)
            }
            http.newCall(rb.build()).execute().use { it.body?.close() }
        } catch (_: Exception) {
        }
    }
}
