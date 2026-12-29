package com.xiaoju.desk

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.Matrix
import android.hardware.display.DisplayManager
import android.graphics.ImageFormat
import android.graphics.SurfaceTexture
import android.graphics.drawable.GradientDrawable
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ImageReader
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.provider.Settings
import android.util.TypedValue
import android.view.Gravity
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.widget.Button
import android.widget.FrameLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import java.util.EnumMap
import java.util.concurrent.atomic.AtomicBoolean

class QrScanActivity : AppCompatActivity() {

    companion object {
        const val EXTRA_QR_TEXT = "qr_text"
        private const val REQ_CAMERA = 2001
    }

    private lateinit var textureView: TextureView
    private lateinit var hintText: TextView
    private var requestedCamera = false
    private var sensorOrientation = 90
    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) {}
        override fun onDisplayRemoved(displayId: Int) {}
        override fun onDisplayChanged(displayId: Int) {
            if (textureView.display?.displayId == displayId) updatePreviewTransform()
        }
    }

    // TextureView handles sensor orientation but not the display's rotation.
    private fun updatePreviewTransform() {
        val rotation = (textureView.display?.rotation ?: return) * 90
        val w = textureView.width.toFloat()
        val h = textureView.height.toFloat()
        if (w == 0f || h == 0f) return
        val portraitBuffer = sensorOrientation % 180 != 0
        val bw = if (portraitBuffer) 720f else 1280f
        val bh = if (portraitBuffer) 1280f else 720f
        val scale = if (rotation % 180 == 0) maxOf(w / bw, h / bh) else maxOf(w / bh, h / bw)
        textureView.setTransform(Matrix().apply {
            setScale(scale * bw / w, scale * bh / h, w / 2, h / 2)
            postRotate(-rotation.toFloat(), w / 2, h / 2)
        })
    }

    private var cameraThread: HandlerThread? = null
    private var cameraHandler: Handler? = null
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var imageReader: ImageReader? = null

    private val decoded = AtomicBoolean(false)
    private var lastDecodeMs = 0L

    private val qrReader = MultiFormatReader().apply {
        val hints = EnumMap<DecodeHintType, Any>(DecodeHintType::class.java)
        hints[DecodeHintType.POSSIBLE_FORMATS] = listOf(BarcodeFormat.QR_CODE)
        hints[DecodeHintType.TRY_HARDER] = true
        setHints(hints)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
        }

        textureView = TextureView(this)
        root.addView(
            textureView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        )

        val dp = resources.displayMetrics.density
        val height = resources.configuration.screenHeightDp
        val compact = height < 500
        val boxSize = (minOf(240, (height - if (compact) 168 else 220).coerceAtLeast(80),
            resources.configuration.screenWidthDp - 32) * dp).toInt()
        val scanFrame = View(this).apply {
            background = GradientDrawable().apply {
                setColor(Color.TRANSPARENT)
                setStroke((2.5f * dp).toInt(), Color.parseColor("#FF9F0A"))
                cornerRadius = 18 * dp
            }
        }
        root.addView(
            scanFrame,
            FrameLayout.LayoutParams(boxSize, boxSize, Gravity.CENTER)
        )

        hintText = TextView(this).apply {
            text = "对准电脑端二维码自动配对"
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            gravity = Gravity.CENTER
            setPadding((16 * dp).toInt(), (10 * dp).toInt(), (16 * dp).toInt(), (10 * dp).toInt())
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#99000000"))
                cornerRadius = 20 * dp
            }
        }
        root.addView(
            hintText,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.TOP or Gravity.CENTER_HORIZONTAL
            ).apply {
                topMargin = ((if (compact) 12 else 56) * dp).toInt()
            }
        )

        val cancelBtn = Button(this).apply {
            text = "取消"
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            isAllCaps = false
            setPadding((28 * dp).toInt(), (10 * dp).toInt(), (28 * dp).toInt(), (10 * dp).toInt())
            background = GradientDrawable().apply {
                setColor(Color.parseColor("#AA1E293B"))
                setStroke((1 * dp).toInt(), Color.parseColor("#55FFFFFF"))
                cornerRadius = 24 * dp
            }
            setOnClickListener {
                setResult(Activity.RESULT_CANCELED)
                finish()
            }
        }
        root.addView(
            cancelBtn,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL
            ).apply {
                bottomMargin = ((if (compact) 12 else 44) * dp).toInt()
            }
        )

        setContentView(root)
        textureView.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ -> updatePreviewTransform() }
    }

    override fun onResume() {
        super.onResume()
        getSystemService(DisplayManager::class.java).registerDisplayListener(displayListener, null)

        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA)
            != PackageManager.PERMISSION_GRANTED
        ) {
            if (requestedCamera) {
                showCameraRetry()
                return
            }
            requestedCamera = true
            ActivityCompat.requestPermissions(this, arrayOf(Manifest.permission.CAMERA), REQ_CAMERA)
        } else {
            attachSurfaceAndStart()
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_CAMERA) {
            if (grantResults.isNotEmpty() && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
                if (lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED)) attachSurfaceAndStart()
            } else {
                showCameraRetry()
            }
        }
    }

    private fun showCameraRetry() {
        val retry = shouldShowRequestPermissionRationale(Manifest.permission.CAMERA)
        hintText.text = if (retry) "需要相机权限才能扫码 · 点此重试" else "需要相机权限才能扫码 · 点此打开设置"
        hintText.setOnClickListener {
            if (retry) {
                ActivityCompat.requestPermissions(this, arrayOf(Manifest.permission.CAMERA), REQ_CAMERA)
            } else {
                try {
                    startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
                } catch (_: android.content.ActivityNotFoundException) {
                    hintText.text = "请在系统设置中允许小橘使用相机"
                }
            }
        }
    }

    private fun attachSurfaceAndStart() {
        hintText.setOnClickListener(null)
        hintText.isClickable = false
        hintText.text = "对准电脑端二维码自动配对"
        if (textureView.isAvailable) {
            openCamera()
        } else {
            textureView.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                override fun onSurfaceTextureAvailable(st: SurfaceTexture, width: Int, height: Int) {
                    openCamera()
                }
                override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, width: Int, height: Int) {}
                override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean = true
                override fun onSurfaceTextureUpdated(st: SurfaceTexture) {}
            }
        }
    }

    private fun openCamera() {
        if (cameraThread != null) return
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA)
            != PackageManager.PERMISSION_GRANTED
        ) return

        val thread = HandlerThread("XiaoJuQrScan").apply { start() }
        cameraThread = thread
        val handler = Handler(thread.looper)
        cameraHandler = handler

        val manager = getSystemService(Context.CAMERA_SERVICE) as CameraManager
        val camId = try {
            manager.cameraIdList.firstOrNull { id ->
                val facing = manager.getCameraCharacteristics(id)
                    .get(CameraCharacteristics.LENS_FACING)
                facing == CameraCharacteristics.LENS_FACING_BACK
            } ?: manager.cameraIdList.firstOrNull()
        } catch (_: Exception) {
            null
        } ?: return

        sensorOrientation = manager.getCameraCharacteristics(camId)
            .get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 90
        updatePreviewTransform()
        val reader = ImageReader.newInstance(640, 480, ImageFormat.YUV_420_888, 2)
        reader.setOnImageAvailableListener({ r ->
            val img = r.acquireLatestImage() ?: return@setOnImageAvailableListener
            try {
                if (decoded.get()) return@setOnImageAvailableListener
                val now = System.currentTimeMillis()
                if (now - lastDecodeMs < 110) return@setOnImageAvailableListener
                lastDecodeMs = now

                val w = img.width
                val h = img.height
                val yPlane = img.planes[0]
                val buf = yPlane.buffer
                val rowStride = yPlane.rowStride
                val data = ByteArray(w * h)
                if (rowStride == w) {
                    buf.get(data)
                } else {
                    val rowBuf = ByteArray(rowStride)
                    for (row in 0 until h) {
                        val remaining = buf.remaining()
                        val toRead = minOf(rowStride, remaining)
                        if (toRead <= 0) break
                        buf.get(rowBuf, 0, toRead)
                        System.arraycopy(rowBuf, 0, data, row * w, minOf(w, toRead))
                    }
                }

                val text = tryDecodeYuv(data, w, h)
                if (!text.isNullOrBlank() && decoded.compareAndSet(false, true)) {
                    runOnUiThread {
                        setResult(Activity.RESULT_OK, Intent().putExtra(EXTRA_QR_TEXT, text.trim()))
                        finish()
                    }
                }
            } catch (_: Exception) {
            } finally {
                img.close()
            }
        }, handler)
        imageReader = reader

        try {
            manager.openCamera(camId, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (cameraHandler !== handler) {
                        camera.close()
                        return
                    }
                    cameraDevice = camera
                    startPreview(camera, reader.surface, handler)
                }

                override fun onDisconnected(camera: CameraDevice) {
                    camera.close()
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    camera.close()
                }
            }, handler)
        } catch (_: Exception) {
            hintText.text = "打开相机失败"
        }
    }

    private var previewSurface: Surface? = null

    @Suppress("DEPRECATION")
    private fun startPreview(camera: CameraDevice, readerSurface: Surface, handler: Handler) {
        val st = textureView.surfaceTexture ?: return
        st.setDefaultBufferSize(1280, 720)
        previewSurface?.release()
        val surface = Surface(st)
        previewSurface = surface
        try {
            val reqBuilder = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                addTarget(surface)
                addTarget(readerSurface)
                set(
                    CaptureRequest.CONTROL_AF_MODE,
                    CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE
                )
            }
            camera.createCaptureSession(
                listOf(surface, readerSurface),
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        captureSession = session
                        try {
                            session.setRepeatingRequest(reqBuilder.build(), null, handler)
                        } catch (_: Exception) {
                        }
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) {}
                },
                handler
            )
        } catch (_: Exception) {
        }
    }

    private fun tryDecodeYuv(yData: ByteArray, w: Int, h: Int): String? {
        return try {
            val src = PlanarYUVLuminanceSource(yData, w, h, 0, 0, w, h, false)
            qrReader.decodeWithState(BinaryBitmap(HybridBinarizer(src))).text
        } catch (_: Exception) {
            null
        } finally {
            qrReader.reset()
        }
    }

    private fun closeCamera() {
        try { captureSession?.close() } catch (_: Exception) {}
        captureSession = null
        try { cameraDevice?.close() } catch (_: Exception) {}
        cameraDevice = null
        try { previewSurface?.release() } catch (_: Exception) {}
        previewSurface = null
        try { imageReader?.close() } catch (_: Exception) {}
        imageReader = null
        try { cameraThread?.quitSafely() } catch (_: Exception) {}
        cameraThread = null
        cameraHandler = null
    }

    override fun onPause() {
        super.onPause()
        getSystemService(DisplayManager::class.java).unregisterDisplayListener(displayListener)
        textureView.surfaceTextureListener = null
        closeCamera()
    }

    override fun onDestroy() {
        super.onDestroy()
        closeCamera()
    }
}
