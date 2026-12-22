package com.xiaoju.desk

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.util.Base64
import androidx.core.content.ContextCompat
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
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
            return ""
        }

        val manager = context.getSystemService(Context.CAMERA_SERVICE) as? CameraManager ?: return ""
        val cameraId = manager.cameraIdList.firstOrNull { id ->
            val facing = manager.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING)
            facing == CameraCharacteristics.LENS_FACING_BACK
        } ?: manager.cameraIdList.firstOrNull() ?: return ""

        val thread = HandlerThread("XiaoJuCameraSnap").apply { start() }
        val handler = Handler(thread.looper)
        val latch = CountDownLatch(1)
        val resultRef = AtomicReference("")
        var cameraDevice: CameraDevice? = null
        val reader = ImageReader.newInstance(640, 480, ImageFormat.JPEG, 1)

        reader.setOnImageAvailableListener({ r ->
            val img = r.acquireLatestImage() ?: return@setOnImageAvailableListener
            try {
                val buf = img.planes[0].buffer
                val bytes = ByteArray(buf.remaining())
                buf.get(bytes)
                resultRef.set(Base64.encodeToString(bytes, Base64.NO_WRAP))
            } finally {
                img.close()
                latch.countDown()
            }
        }, handler)

        try {
            manager.openCamera(cameraId, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    cameraDevice = camera
                    try {
                        val target = reader.surface
                        val req = camera.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE).apply {
                            addTarget(target)
                            set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
                        }
                        @Suppress("DEPRECATION")
                        camera.createCaptureSession(
                            listOf(target),
                            object : CameraCaptureSession.StateCallback() {
                                override fun onConfigured(session: CameraCaptureSession) {
                                    try {
                                        session.capture(req.build(), null, handler)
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
            try {
                cameraDevice?.close()
            } catch (_: Exception) {
            }
            reader.close()
            thread.quitSafely()
        }

        return resultRef.get()
    }
}
