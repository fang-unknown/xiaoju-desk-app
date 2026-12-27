package com.xiaoju.desk

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.graphics.Rect
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.CaptureResult
import android.hardware.camera2.TotalCaptureResult
import android.media.ImageReader
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import android.view.WindowManager
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Zero-dependency on-device face tracker powered by Android Camera2 ISP hardware face detection.
 * Runs purely locally (no frames saved or uploaded), auto-stops after `durationMs` to protect battery.
 */
class FaceTrackerHelper(
    private val context: Context,
    private val onFaceUpdate: (hasFace: Boolean, nx: Float, ny: Float, size: Float) -> Unit,
) {
    private val running = AtomicBoolean(false)
    private var thread: HandlerThread? = null
    private var handler: Handler? = null
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var imageReader: ImageReader? = null
    private var stopRunnable: Runnable? = null

    private var smoothX = 0f
    private var smoothY = 0f
    private var smoothSize = 0f
    private var lastEmitMs = 0L
    private var lastFaceSeenMs = 0L

    @SuppressLint("MissingPermission")
    fun start(durationMs: Long = 20_000L): Boolean {
        val clampedMs = durationMs.coerceIn(3_000L, 60_000L)
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA)
            != PackageManager.PERMISSION_GRANTED
        ) {
            if (context is Activity) {
                context.runOnUiThread {
                    ActivityCompat.requestPermissions(
                        context,
                        arrayOf(Manifest.permission.CAMERA),
                        2003,
                    )
                }
            }
            return false
        }

        if (running.get()) {
            // Extend existing tracking session
            val h = handler
            stopRunnable?.let { h?.removeCallbacks(it) }
            val r = Runnable { stop() }
            stopRunnable = r
            h?.postDelayed(r, clampedMs)
            return true
        }

        val manager = context.getSystemService(Context.CAMERA_SERVICE) as? CameraManager ?: return false
        val cameraId = manager.cameraIdList.firstOrNull { id ->
            manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING) ==
                CameraCharacteristics.LENS_FACING_FRONT
        } ?: return false

        val chars = manager.getCameraCharacteristics(cameraId)
        val activeArray: Rect = chars.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE)
            ?: Rect(0, 0, 1000, 1000)
        val modes = chars.get(CameraCharacteristics.STATISTICS_INFO_AVAILABLE_FACE_DETECT_MODES)
            ?: intArrayOf()
        val faceMode = when {
            modes.contains(CaptureRequest.STATISTICS_FACE_DETECT_MODE_SIMPLE) ->
                CaptureRequest.STATISTICS_FACE_DETECT_MODE_SIMPLE
            modes.contains(CaptureRequest.STATISTICS_FACE_DETECT_MODE_FULL) ->
                CaptureRequest.STATISTICS_FACE_DETECT_MODE_FULL
            else -> return false
        }
        val sensorOrientation = chars.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 270
        val displayRotation = getDisplayRotationDeg()
        val totalRot = (sensorOrientation + displayRotation) % 360

        running.set(true)
        lastEmitMs = 0L
        lastFaceSeenMs = 0L
        val ht = HandlerThread("XiaoJuFaceTrack").apply { start() }
        val h = Handler(ht.looper)
        thread = ht
        handler = h

        val reader = ImageReader.newInstance(320, 240, ImageFormat.YUV_420_888, 2)
        reader.setOnImageAvailableListener({ r ->
            r.acquireLatestImage()?.close()
        }, h)
        imageReader = reader

        val autoStop = Runnable { stop() }
        stopRunnable = autoStop
        h.postDelayed(autoStop, clampedMs)

        val captureCb = object : CameraCaptureSession.CaptureCallback() {
            override fun onCaptureCompleted(
                session: CameraCaptureSession,
                request: CaptureRequest,
                result: TotalCaptureResult,
            ) {
                if (!running.get()) return
                val now = System.currentTimeMillis()
                if (now - lastEmitMs < 65L) return
                lastEmitMs = now

                val faces = result.get(CaptureResult.STATISTICS_FACES)
                if (faces != null && faces.isNotEmpty()) {
                    var best = faces[0]
                    var bestArea = best.bounds.width().toLong() * best.bounds.height().toLong()
                    for (i in 1 until faces.size) {
                        val area = faces[i].bounds.width().toLong() * faces[i].bounds.height().toLong()
                        if (area > bestArea) {
                            best = faces[i]
                            bestArea = area
                        }
                    }
                    val aw = activeArray.width().coerceAtLeast(1).toFloat()
                    val ah = activeArray.height().coerceAtLeast(1).toFloat()
                    val sx = ((best.bounds.centerX() - activeArray.left) / aw).coerceIn(0f, 1f)
                    val sy = ((best.bounds.centerY() - activeArray.top) / ah).coerceIn(0f, 1f)

                    // Map sensor coordinates into screen coordinates (front camera mirrored naturally)
                    val (dispX, dispY) = when (totalRot) {
                        90 -> Pair(1f - sy, sx)
                        180 -> Pair(1f - sx, 1f - sy)
                        270 -> Pair(sy, 1f - sx)
                        else -> Pair(sx, sy)
                    }
                    // Mirror horizontally so moving your head left makes the eyes look left toward you
                    val targetX = ((1f - dispX) * 2f - 1f).coerceIn(-1f, 1f)
                    val targetY = (dispY * 2f - 1f).coerceIn(-1f, 1f)
                    val size = (best.bounds.width().toFloat() / aw)
                        .coerceAtLeast(best.bounds.height().toFloat() / ah)
                        .coerceIn(0f, 1f)

                    if (lastFaceSeenMs == 0L) {
                        smoothX = targetX
                        smoothY = targetY
                        smoothSize = size
                    } else {
                        smoothX += (targetX - smoothX) * 0.34f
                        smoothY += (targetY - smoothY) * 0.34f
                        smoothSize += (size - smoothSize) * 0.25f
                    }
                    lastFaceSeenMs = now
                    onFaceUpdate(true, smoothX, smoothY, smoothSize)
                } else if (lastFaceSeenMs > 0L && now - lastFaceSeenMs > 900L) {
                    lastFaceSeenMs = 0L
                    onFaceUpdate(false, 0f, 0f, 0f)
                }
            }
        }

        try {
            manager.openCamera(cameraId, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (!running.get()) {
                        try { camera.close() } catch (_: Exception) {}
                        return
                    }
                    cameraDevice = camera
                    try {
                        val surface = reader.surface
                        val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                            addTarget(surface)
                            set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
                            set(CaptureRequest.STATISTICS_FACE_DETECT_MODE, faceMode)
                        }
                        @Suppress("DEPRECATION")
                        camera.createCaptureSession(
                            listOf(surface),
                            object : CameraCaptureSession.StateCallback() {
                                override fun onConfigured(session: CameraCaptureSession) {
                                    if (!running.get()) {
                                        try { session.close() } catch (_: Exception) {}
                                        return
                                    }
                                    captureSession = session
                                    try {
                                        session.setRepeatingRequest(req.build(), captureCb, h)
                                    } catch (_: Exception) {
                                        stop()
                                    }
                                }

                                override fun onConfigureFailed(session: CameraCaptureSession) {
                                    stop()
                                }
                            },
                            h,
                        )
                    } catch (_: Exception) {
                        stop()
                    }
                }

                override fun onDisconnected(camera: CameraDevice) {
                    stop()
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    stop()
                }
            }, h)
            return true
        } catch (_: Exception) {
            stop()
            return false
        }
    }

    fun stop() {
        if (!running.getAndSet(false)) return
        try { stopRunnable?.let { handler?.removeCallbacks(it) } } catch (_: Exception) {}
        stopRunnable = null
        try { captureSession?.stopRepeating() } catch (_: Exception) {}
        try { captureSession?.close() } catch (_: Exception) {}
        captureSession = null
        try { cameraDevice?.close() } catch (_: Exception) {}
        cameraDevice = null
        try { imageReader?.close() } catch (_: Exception) {}
        imageReader = null
        try { thread?.quitSafely() } catch (_: Exception) {}
        thread = null
        handler = null
        onFaceUpdate(false, 0f, 0f, 0f)
    }

    private fun getDisplayRotationDeg(): Int {
        return try {
            val rot = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                context.display?.rotation ?: Surface.ROTATION_0
            } else {
                @Suppress("DEPRECATION")
                (context.getSystemService(Context.WINDOW_SERVICE) as? WindowManager)?.defaultDisplay?.rotation
                    ?: Surface.ROTATION_0
            }
            when (rot) {
                Surface.ROTATION_90 -> 90
                Surface.ROTATION_180 -> 180
                Surface.ROTATION_270 -> 270
                else -> 0
            }
        } catch (_: Exception) {
            0
        }
    }
}
