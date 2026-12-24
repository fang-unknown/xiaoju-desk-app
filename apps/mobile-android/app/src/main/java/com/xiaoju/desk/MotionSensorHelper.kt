package com.xiaoju.desk

import android.content.Context
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import kotlin.math.abs
import kotlin.math.sqrt

/**
 * Accelerometer-based motion helper for standalone physical interactions:
 * 1. Gentle tilt (tx, ty in [-1, 1]) -> subtle cat eye gaze parallax
 * 2. Shake impulse -> startled/dizzy cat reaction + haptic
 * 3. Face-down placement (z < -8.2 m/s^2 for >= 1.2s) -> pure-black OLED sleep
 */
class MotionSensorHelper(
    context: Context,
    private val onTilt: (Float, Float) -> Unit,
    private val onShake: () -> Unit,
    private val onFaceDownChanged: (Boolean) -> Unit,
) : SensorEventListener {

    private val sensorManager = context.getSystemService(Context.SENSOR_SERVICE) as? SensorManager
    private val accelerometer = sensorManager?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)

    private var gx = 0f
    private var gy = 0f
    private var gz = 9.8f
    private var initialized = false

    private var lastTiltEmitMs = 0L
    private var lastShakeMs = 0L
    private var faceDownSinceMs = 0L
    private var faceUpSinceMs = 0L
    private var isFaceDown = false
    private var running = false

    fun start() {
        if (running || accelerometer == null) return
        running = true
        initialized = false
        sensorManager?.registerListener(this, accelerometer, SensorManager.SENSOR_DELAY_UI)
    }

    fun stop() {
        if (!running) return
        running = false
        sensorManager?.unregisterListener(this)
        if (isFaceDown) {
            isFaceDown = false
            onFaceDownChanged(false)
        }
    }

    override fun onSensorChanged(event: SensorEvent) {
        if (!running || event.sensor.type != Sensor.TYPE_ACCELEROMETER) return
        val x = event.values[0]
        val y = event.values[1]
        val z = event.values[2]
        val now = System.currentTimeMillis()

        if (!initialized) {
            gx = x
            gy = y
            gz = z
            initialized = true
        } else {
            val alpha = 0.22f
            gx += alpha * (x - gx)
            gy += alpha * (y - gy)
            gz += alpha * (z - gz)
        }

        // High-pass linear acceleration for shake detection
        val lx = x - gx
        val ly = y - gy
        val lz = z - gz
        val linearMag = sqrt(lx * lx + ly * ly + lz * lz)
        if (linearMag > 13.5f && now - lastShakeMs > 1400L) {
            lastShakeMs = now
            onShake()
        }

        // Face-down detection with hysteresis
        if (gz < -8.2f && abs(gx) < 4.5f && abs(gy) < 4.5f) {
            faceUpSinceMs = 0L
            if (faceDownSinceMs == 0L) faceDownSinceMs = now
            if (!isFaceDown && now - faceDownSinceMs >= 1200L) {
                isFaceDown = true
                onFaceDownChanged(true)
            }
        } else if (gz > -5.5f) {
            faceDownSinceMs = 0L
            if (isFaceDown) {
                if (faceUpSinceMs == 0L) faceUpSinceMs = now
                if (now - faceUpSinceMs >= 350L) {
                    isFaceDown = false
                    onFaceDownChanged(false)
                }
            }
        }

        // Landscape tilt parallax throttled to ~12Hz
        if (!isFaceDown && now - lastTiltEmitMs >= 80L) {
            lastTiltEmitMs = now
            // In sensorLandscape, device Y maps horizontally and X maps vertically
            val tx = (gy / 6.5f).coerceIn(-1f, 1f)
            val ty = ((gx - 4.0f) / 6.5f).coerceIn(-1f, 1f)
            onTilt(tx, ty)
        }
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) = Unit
}
