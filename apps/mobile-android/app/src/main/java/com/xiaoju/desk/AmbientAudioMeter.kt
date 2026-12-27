package com.xiaoju.desk

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import androidx.core.content.ContextCompat
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.sqrt

/**
 * Lightweight standalone ambient audio beat meter for OLED music visualization when
 * the phone is running without a paired PC.
 */
class AmbientAudioMeter(
    private val context: Context,
    private val onBeatFrame: (energy: Double, beat: Double, bands: DoubleArray) -> Unit,
) {
    private val running = AtomicBoolean(false)
    private var worker: Thread? = null

    fun start(): Boolean {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO)
            != PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        if (!running.compareAndSet(false, true)) return true

        val sampleRate = 16000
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
                MediaRecorder.AudioSource.MIC,
                sampleRate,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                minBuf * 2,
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
            val buf = ShortArray(512)
            val bands = DoubleArray(8)
            var avgEnergy = 0.05
            try {
                recorder.startRecording()
                while (running.get()) {
                    val read = recorder.read(buf, 0, buf.size)
                    if (read <= 0) continue

                    var sumSq = 0.0
                    val chunk = read / 8
                    for (b in 0 until 8) {
                        var bandAcc = 0.0
                        val start = b * chunk
                        val end = min(read, start + chunk)
                        for (i in start until end) {
                            val norm = buf[i] / 32768.0
                            sumSq += norm * norm
                            bandAcc += abs(norm)
                        }
                        val count = (end - start).coerceAtLeast(1)
                        bands[b] = min(1.0, (bandAcc / count) * 4.5)
                    }

                    val rms = sqrt(sumSq / read.coerceAtLeast(1))
                    val energy = min(1.0, rms * 3.8)
                    avgEnergy = avgEnergy * 0.92 + energy * 0.08
                    val beat = if (energy > avgEnergy * 1.35) min(1.0, (energy - avgEnergy) * 3.0) else 0.0
                    onBeatFrame(energy, beat, bands.copyOf())
                }
            } catch (_: Exception) {
            } finally {
                running.set(false)
                try {
                    recorder.stop()
                } catch (_: Exception) {
                }
                recorder.release()
            }
        }.apply {
            name = "XiaoJuAmbientAudio"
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
}
