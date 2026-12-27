package com.xiaoju.desk

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ImageReader
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.util.Base64
import android.view.Surface
import android.view.WindowManager
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import java.io.ByteArrayOutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

/**
 * Silent one-shot JPEG capture using Android Camera2 API (zero self-signed HTTPS certificate needed).
 * Called by `XiaoJuNativeBridge.captureCameraFrame()` when a paired desktop Agent invokes `xiaoju_look_camera`.
 */
class CameraSnapshotHelper(private val context: Context) {

    @SuppressLint("MissingPermission")
    fun captureJpegBase64(timeoutSec: Long = 8): String {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA)
            != PackageManager.PERMISSION_GRANTED
        ) {
            if (context is Activity) {
                context.runOnUiThread {
                    ActivityCompat.requestPermissions(
                        context,
                        arrayOf(Manifest.permission.CAMERA),
                        2002
                    )
                }
            }
            return ""
        }

        val manager = context.getSystemService(Context.CAMERA_SERVICE) as? CameraManager ?: return ""
        val cameraId = manager.cameraIdList.firstOrNull { id ->
            val facing = manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING)
            facing == CameraCharacteristics.LENS_FACING_FRONT
        } ?: manager.cameraIdList.firstOrNull() ?: return ""

        val chars = manager.getCameraCharacteristics(cameraId)
        val sensorOrientation = chars.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 270
        val isFront = chars.get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_FRONT
        val displayRotation = try {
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
        val rotateDeg = if (isFront) {
            (sensorOrientation + displayRotation) % 360
        } else {
            (sensorOrientation - displayRotation + 360) % 360
        }

        val thread = HandlerThread("XiaoJuCameraSnap").apply { start() }
        val handler = Handler(thread.looper)
        val latch = CountDownLatch(1)
        val resultRef = AtomicReference("")
        val finished = AtomicBoolean(false)
        val cameraRef = AtomicReference<CameraDevice?>(null)
        val sessionRef = AtomicReference<CameraCaptureSession?>(null)
        val reader = ImageReader.newInstance(640, 480, ImageFormat.JPEG, 3)
        val startedAtMs = System.currentTimeMillis()
        var frameCount = 0

        reader.setOnImageAvailableListener({ r ->
            val img = r.acquireLatestImage() ?: return@setOnImageAvailableListener
            try {
                if (finished.get()) return@setOnImageAvailableListener
                frameCount += 1
                val elapsedMs = System.currentTimeMillis() - startedAtMs
                // Warm up AE/AWB for a few frames (~500ms) so cold-start frames aren't dark/black.
                if (frameCount < 5 && elapsedMs < 550L) {
                    return@setOnImageAvailableListener
                }
                val buf = img.planes[0].buffer
                val rawBytes = ByteArray(buf.remaining())
                buf.get(rawBytes)
                val finalBytes = rotateJpegIfNeeded(rawBytes, rotateDeg)
                resultRef.set(Base64.encodeToString(finalBytes, Base64.NO_WRAP))
                finished.set(true)
                try { sessionRef.get()?.stopRepeating() } catch (_: Exception) {}
                latch.countDown()
            } finally {
                img.close()
            }
        }, handler)

        try {
            manager.openCamera(cameraId, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (finished.get()) {
                        try { camera.close() } catch (_: Exception) {}
                        return
                    }
                    cameraRef.set(camera)
                    try {
                        val target = reader.surface
                        val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                            addTarget(target)
                            set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
                            set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
                            set(CaptureRequest.CONTROL_AWB_MODE, CaptureRequest.CONTROL_AWB_MODE_AUTO)
                            set(CaptureRequest.JPEG_QUALITY, 82.toByte())
                        }
                        @Suppress("DEPRECATION")
                        camera.createCaptureSession(
                            listOf(target),
                            object : CameraCaptureSession.StateCallback() {
                                override fun onConfigured(session: CameraCaptureSession) {
                                    if (finished.get()) {
                                        try { session.close() } catch (_: Exception) {}
                                        return
                                    }
                                    sessionRef.set(session)
                                    try {
                                        session.setRepeatingRequest(req.build(), null, handler)
                                    } catch (_: Exception) {
                                        latch.countDown()
                                    }
                                }

                                override fun onConfigureFailed(session: CameraCaptureSession) {
                                    latch.countDown()
                                }
                            },
                            handler,
                        )
                    } catch (_: Exception) {
                        latch.countDown()
                    }
                }

                override fun onDisconnected(camera: CameraDevice) {
                    camera.close()
                    latch.countDown()
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    camera.close()
                    latch.countDown()
                }
            }, handler)

            latch.await(timeoutSec, TimeUnit.SECONDS)
        } catch (_: Exception) {
        } finally {
            finished.set(true)
            try {
                sessionRef.getAndSet(null)?.close()
            } catch (_: Exception) {
            }
            try {
                cameraRef.getAndSet(null)?.close()
            } catch (_: Exception) {
            }
            reader.close()
            thread.quitSafely()
        }

        return resultRef.get()
    }

    private fun rotateJpegIfNeeded(jpegBytes: ByteArray, degrees: Int): ByteArray {
        val deg = ((degrees % 360) + 360) % 360
        if (deg == 0) return jpegBytes
        return try {
            val src = BitmapFactory.decodeByteArray(jpegBytes, 0, jpegBytes.size) ?: return jpegBytes
            val matrix = Matrix().apply { postRotate(deg.toFloat()) }
            val rotated = Bitmap.createBitmap(src, 0, 0, src.width, src.height, matrix, true)
            if (rotated !== src) src.recycle()
            val out = ByteArrayOutputStream()
            rotated.compress(Bitmap.CompressFormat.JPEG, 82, out)
            rotated.recycle()
            out.toByteArray()
        } catch (_: Exception) {
            jpegBytes
        }
    }
}
