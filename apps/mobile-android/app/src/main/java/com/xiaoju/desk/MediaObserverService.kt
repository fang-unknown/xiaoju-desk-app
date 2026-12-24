package com.xiaoju.desk

import android.content.ComponentName
import android.content.Context
import android.graphics.Bitmap
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.SystemClock
import android.provider.Settings
import android.service.notification.NotificationListenerService
import android.util.Base64
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.util.concurrent.atomic.AtomicInteger

/**
 * Listens to active Android MediaSessions (NetEase Cloud, QQ Music, Spotify, Apple Music, etc.)
 * so standalone mode can drive the OLED vinyl music stage with real track info, album art,
 * and play/pause/prev/next controls without a desktop PC.
 */
class MediaObserverService : NotificationListenerService() {

    private var sessionManager: MediaSessionManager? = null
    private var activeController: MediaController? = null
    private val coverSeq = AtomicInteger(1)
    private var lastCoverKey: String = ""
    private var lastCoverDataUrl: String = ""

    private val sessionsChangedListener =
        MediaSessionManager.OnActiveSessionsChangedListener { controllers ->
            selectController(controllers)
        }

    private val controllerCallback = object : MediaController.Callback() {
        override fun onPlaybackStateChanged(state: PlaybackState?) {
            emitCurrentSnapshot()
        }

        override fun onMetadataChanged(metadata: MediaMetadata?) {
            emitCurrentSnapshot()
        }

        override fun onSessionDestroyed() {
            refreshControllers()
        }
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        instance = this
        try {
            sessionManager = getSystemService(Context.MEDIA_SESSION_SERVICE) as? MediaSessionManager
            val comp = ComponentName(this, MediaObserverService::class.java)
            sessionManager?.addOnActiveSessionsChangedListener(sessionsChangedListener, comp)
            refreshControllers()
        } catch (_: Exception) {
        }
    }

    override fun onListenerDisconnected() {
        detachController()
        try {
            sessionManager?.removeOnActiveSessionsChangedListener(sessionsChangedListener)
        } catch (_: Exception) {
        }
        if (instance === this) instance = null
        super.onListenerDisconnected()
    }

    override fun onDestroy() {
        detachController()
        try {
            sessionManager?.removeOnActiveSessionsChangedListener(sessionsChangedListener)
        } catch (_: Exception) {
        }
        if (instance === this) instance = null
        super.onDestroy()
    }

    private fun refreshControllers() {
        try {
            val comp = ComponentName(this, MediaObserverService::class.java)
            val list = sessionManager?.getActiveSessions(comp)
            selectController(list)
        } catch (_: Exception) {
        }
    }

    private fun selectController(controllers: List<MediaController>?) {
        val list = controllers.orEmpty()
        val chosen = list.firstOrNull { isPlayingState(it.playbackState?.state) }
            ?: list.firstOrNull { it.playbackState?.state == PlaybackState.STATE_PAUSED }
            ?: list.firstOrNull()

        if (chosen?.sessionToken != activeController?.sessionToken) {
            detachController()
            activeController = chosen
            try {
                activeController?.registerCallback(controllerCallback)
            } catch (_: Exception) {
            }
        }
        emitCurrentSnapshot()
    }

    private fun detachController() {
        try {
            activeController?.unregisterCallback(controllerCallback)
        } catch (_: Exception) {
        }
        activeController = null
    }

    private fun isPlayingState(state: Int?): Boolean {
        return state == PlaybackState.STATE_PLAYING || state == PlaybackState.STATE_BUFFERING
    }

    private fun encodeCoverDataUrl(bmp: Bitmap?): String {
        if (bmp == null) return ""
        return try {
            val maxDim = 256
            val w = bmp.width.coerceAtLeast(1)
            val h = bmp.height.coerceAtLeast(1)
            val scale = minOf(maxDim.toFloat() / w, maxDim.toFloat() / h, 1f)
            val scaled = if (scale < 1f) {
                Bitmap.createScaledBitmap(
                    bmp,
                    (w * scale).toInt().coerceAtLeast(1),
                    (h * scale).toInt().coerceAtLeast(1),
                    true,
                )
            } else {
                bmp
            }
            val out = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.JPEG, 78, out)
            if (scaled !== bmp) scaled.recycle()
            val b64 = Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
            "data:image/jpeg;base64,$b64"
        } catch (_: Exception) {
            ""
        }
    }

    private fun buildSnapshotJson(): String {
        val ctrl = activeController
        val pb = ctrl?.playbackState
        val meta = ctrl?.metadata
        val rawState = pb?.state ?: PlaybackState.STATE_NONE

        val stateStr = when {
            isPlayingState(rawState) -> "playing"
            rawState == PlaybackState.STATE_PAUSED -> "paused"
            else -> "stopped"
        }

        val title = meta?.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty()
        val artist = meta?.getString(MediaMetadata.METADATA_KEY_ARTIST)
            ?: meta?.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST)
            ?: ""
        val album = meta?.getString(MediaMetadata.METADATA_KEY_ALBUM).orEmpty()
        val durationSec = ((meta?.getLong(MediaMetadata.METADATA_KEY_DURATION) ?: 0L) / 1000.0)
            .coerceAtLeast(0.0)

        var elapsedSec = ((pb?.position ?: 0L) / 1000.0).coerceAtLeast(0.0)
        if (stateStr == "playing" && pb != null && pb.lastPositionUpdateTime > 0L) {
            val deltaMs = (SystemClock.elapsedRealtime() - pb.lastPositionUpdateTime).coerceAtLeast(0L)
            val speed = if (pb.playbackSpeed > 0f) pb.playbackSpeed else 1f
            elapsedSec += (deltaMs * speed) / 1000.0
        }
        if (durationSec > 0.0) {
            elapsedSec = elapsedSec.coerceAtMost(durationSec)
        }

        val coverKey = "$title|$artist|$album"
        if (coverKey != lastCoverKey) {
            lastCoverKey = coverKey
            val bmp = meta?.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART)
                ?: meta?.getBitmap(MediaMetadata.METADATA_KEY_ART)
            lastCoverDataUrl = encodeCoverDataUrl(bmp)
            if (lastCoverDataUrl.isNotEmpty()) {
                coverSeq.incrementAndGet()
            }
        }
        val hasCover = lastCoverDataUrl.isNotEmpty() && stateStr != "stopped"

        return JSONObject()
            .put("state", if (title.isBlank() && stateStr != "playing") "stopped" else stateStr)
            .put("title", title)
            .put("artist", artist)
            .put("album", album)
            .put("duration", durationSec)
            .put("elapsed", elapsedSec)
            .put("has_cover", hasCover)
            .put("cover_id", if (hasCover) coverSeq.get() else 0)
            .put("cover_data_url", if (hasCover) lastCoverDataUrl else "")
            .put("media_kind", "audio")
            .put("ts", System.currentTimeMillis() / 1000.0)
            .toString()
    }

    private fun emitCurrentSnapshot() {
        val json = buildSnapshotJson()
        latestSnapshotJson = json
        onSnapshotListener?.invoke(json)
    }

    fun dispatchControl(action: String): Boolean {
        val ctrl = activeController ?: return false
        val tc = ctrl.transportControls ?: return false
        return try {
            when (action.lowercase()) {
                "play", "resume" -> tc.play()
                "pause" -> tc.pause()
                "stop" -> tc.stop()
                "next" -> tc.skipToNext()
                "prev", "previous" -> tc.skipToPrevious()
                "toggle" -> {
                    if (isPlayingState(ctrl.playbackState?.state)) tc.pause() else tc.play()
                }
                else -> return false
            }
            true
        } catch (_: Exception) {
            false
        }
    }

    companion object {
        @Volatile
        private var instance: MediaObserverService? = null

        @Volatile
        private var latestSnapshotJson: String = ""

        @Volatile
        private var onSnapshotListener: ((String) -> Unit)? = null

        fun isNotificationAccessEnabled(context: Context): Boolean {
            return try {
                val flat = Settings.Secure.getString(
                    context.contentResolver,
                    "enabled_notification_listeners",
                ) ?: return false
                flat.contains(context.packageName)
            } catch (_: Exception) {
                false
            }
        }

        fun setListener(listener: ((String) -> Unit)?) {
            onSnapshotListener = listener
            if (listener != null) {
                instance?.refreshControllers()
                val cached = latestSnapshotJson
                if (cached.isNotEmpty()) {
                    listener.invoke(cached)
                }
            }
        }

        fun sendControl(action: String): Boolean {
            return instance?.dispatchControl(action) ?: false
        }
    }
}
