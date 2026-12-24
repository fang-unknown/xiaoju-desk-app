package com.xiaoju.desk

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.core.content.ContextCompat
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Streams 16kHz / 16-bit signed little-endian mono PCM chunks (~32 KB/s) over LAN
 * to the paired desktop hub (`/api/audio/chunk`) so an old Android phone works as a wireless mic.
 */
class MicStreamHelper(
    private val context: Context,
    private val desktopUrlProvider: () -> String,
) {
    private val running = AtomicBoolean(false)
    private var worker: Thread? = null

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
        var conn: HttpURLConnection? = null
        try {
            conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                connectTimeout = 2000
                readTimeout = 2000
                doOutput = true
                setRequestProperty("Content-Type", "application/octet-stream")
                setFixedLengthStreamingMode(length)
            }
            conn.outputStream.use { os ->
                os.write(data, 0, length)
            }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            stream?.use { it.readBytes() }
        } catch (_: Exception) {
        }
    }
}
