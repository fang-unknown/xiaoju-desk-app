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
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.net.URLEncoder
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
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

    private val lyricExecutor = Executors.newSingleThreadExecutor()
    private val lyricHttp = SharedHttp.client.newBuilder()
        .connectTimeout(6, TimeUnit.SECONDS)
        .readTimeout(8, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()
    private val lyricCache = LinkedHashMap<String, JSONArray>()
    @Volatile private var lyricTrackKey: String = ""
    @Volatile private var lyricInFlightKey: String = ""
    @Volatile private var currentLyrics: JSONArray = JSONArray()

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
        try {
            lyricExecutor.shutdownNow()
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

    private fun isValidMusicSession(ctrl: MediaController): Boolean {
        val pkg = ctrl.packageName.orEmpty()
        if (pkg == "com.android.bluetooth" || pkg == "com.android.server.telecom") return false
        val st = ctrl.playbackState?.state
        return st != PlaybackState.STATE_ERROR && st != PlaybackState.STATE_NONE
    }

    private fun selectController(controllers: List<MediaController>?) {
        val list = controllers.orEmpty().filter { isValidMusicSession(it) }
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
        val pkg = chosen?.packageName.orEmpty()
        if (pkg.isNotEmpty() && pkg != packageName) {
            try {
                getSharedPreferences("xiaoju_desk", Context.MODE_PRIVATE)
                    .edit()
                    .putString("last_music_pkg", pkg)
                    .apply()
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

    private fun parseLrcToJsonArray(raw: String): JSONArray {
        val pairs = ArrayList<Pair<Double, String>>()
        val tsRegex = Regex("""\[(\d{1,2}):(\d{2})(?:\.(\d{1,3}))?]""")
        for (line in raw.lines()) {
            val trimmed = line.trim()
            if (trimmed.isEmpty()) continue
            val matches = tsRegex.findAll(trimmed).toList()
            if (matches.isEmpty()) continue
            val text = trimmed.replace(tsRegex, "").trim()
            if (text.isEmpty()) continue
            for (m in matches) {
                val mins = m.groupValues[1].toDoubleOrNull() ?: continue
                val secs = m.groupValues[2].toDoubleOrNull() ?: continue
                val fracStr = m.groupValues[3]
                val frac = if (fracStr.isEmpty()) 0.0 else (fracStr.padEnd(3, '0').toDoubleOrNull() ?: 0.0) / 1000.0
                pairs.add((mins * 60.0 + secs + frac) to text)
            }
        }
        pairs.sortBy { it.first }
        val arr = JSONArray()
        for ((t, txt) in pairs) {
            arr.put(JSONArray().put(t).put(txt))
        }
        return arr
    }

    private fun httpGetJson(url: String, referer: String? = null): String? {
        return try {
            val rb = Request.Builder()
                .url(url)
                .header("User-Agent", "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/130.0.0.0 Mobile Safari/537.36")
            if (!referer.isNullOrEmpty()) rb.header("Referer", referer)
            lyricHttp.newCall(rb.build()).execute().use { resp ->
                if (!resp.isSuccessful) null else resp.body?.string()
            }
        } catch (_: Exception) {
            null
        }
    }

    private fun fetchLyricsNetEase(title: String, artist: String): String? {
        val q = URLEncoder.encode("$title $artist".trim(), "UTF-8")
        val referer = "https://music.163.com/"
        val searchBody = httpGetJson("https://music.163.com/api/search/get/web?s=$q&type=1&limit=3", referer) ?: return null
        val songs = try {
            JSONObject(searchBody).optJSONObject("result")?.optJSONArray("songs")
        } catch (_: Exception) {
            null
        } ?: return null
        val limit = minOf(songs.length(), 3)
        for (i in 0 until limit) {
            val id = songs.optJSONObject(i)?.optLong("id", 0L) ?: 0L
            if (id <= 0L) continue
            val lrcBody = httpGetJson("https://music.163.com/api/song/lyric?id=$id&lv=1", referer) ?: continue
            val lrc = try {
                JSONObject(lrcBody).optJSONObject("lrc")?.optString("lyric", "").orEmpty()
            } catch (_: Exception) {
                ""
            }
            if (lrc.isNotBlank() && parseLrcToJsonArray(lrc).length() > 0) return lrc
        }
        return null
    }

    private fun fetchLyricsLrcLib(title: String, artist: String, durationSec: Double): String? {
        val tEnc = URLEncoder.encode(title.trim(), "UTF-8")
        if (artist.isNotBlank()) {
            val aEnc = URLEncoder.encode(artist.trim(), "UTF-8")
            val durParam = if (durationSec > 1.0) "&duration=${Math.round(durationSec)}" else ""
            val body = httpGetJson("https://lrclib.net/api/get?track_name=$tEnc&artist_name=$aEnc$durParam")
            if (!body.isNullOrBlank()) {
                val synced = try { JSONObject(body).optString("syncedLyrics", "") } catch (_: Exception) { "" }
                if (synced.isNotBlank()) return synced
            }
        }
        val qEnc = URLEncoder.encode("$title $artist".trim(), "UTF-8")
        val searchBody = httpGetJson("https://lrclib.net/api/search?q=$qEnc") ?: return null
        val arr = try { JSONArray(searchBody) } catch (_: Exception) { null } ?: return null
        for (i in 0 until arr.length()) {
            val synced = arr.optJSONObject(i)?.optString("syncedLyrics", "").orEmpty()
            if (synced.isNotBlank()) return synced
        }
        return null
    }

    private fun ensureLyricsForTrack(title: String, artist: String, durationSec: Double) {
        val cleanTitle = title.trim()
        val cleanArtist = artist.trim()
        if (cleanTitle.isEmpty()) {
            lyricTrackKey = ""
            currentLyrics = JSONArray()
            return
        }
        val key = "$cleanTitle|$cleanArtist"
        if (key == lyricTrackKey) return
        lyricTrackKey = key
        synchronized(lyricCache) {
            lyricCache[key]?.let {
                currentLyrics = it
                return
            }
        }
        currentLyrics = JSONArray()
        if (lyricInFlightKey == key) return
        lyricInFlightKey = key
        lyricExecutor.execute {
            try {
                val hasCjk = (cleanTitle + cleanArtist).any { it in '\u4e00'..'\u9fff' }
                val rawLrc = if (hasCjk) {
                    fetchLyricsNetEase(cleanTitle, cleanArtist) ?: fetchLyricsLrcLib(cleanTitle, cleanArtist, durationSec)
                } else {
                    fetchLyricsLrcLib(cleanTitle, cleanArtist, durationSec) ?: fetchLyricsNetEase(cleanTitle, cleanArtist)
                }
                val parsed = if (!rawLrc.isNullOrBlank()) parseLrcToJsonArray(rawLrc) else JSONArray()
                synchronized(lyricCache) {
                    if (lyricCache.size > 40) {
                        val firstKey = lyricCache.keys.firstOrNull()
                        if (firstKey != null) lyricCache.remove(firstKey)
                    }
                    lyricCache[key] = parsed
                }
                if (lyricTrackKey == key) {
                    currentLyrics = parsed
                    if (parsed.length() > 0) {
                        emitCurrentSnapshot()
                    }
                }
            } catch (_: Exception) {
            } finally {
                if (lyricInFlightKey == key) lyricInFlightKey = ""
            }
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
        if (coverKey != lastCoverKey || lastCoverDataUrl.isEmpty()) {
            if (coverKey != lastCoverKey) {
                lastCoverKey = coverKey
                lastCoverDataUrl = ""
            }
            var bmp = meta?.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART)
                ?: meta?.getBitmap(MediaMetadata.METADATA_KEY_ART)
                ?: meta?.getBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON)
            var dataUrl = encodeCoverDataUrl(bmp)
            if (dataUrl.isEmpty()) {
                val uriStr = meta?.getString(MediaMetadata.METADATA_KEY_ALBUM_ART_URI)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_ART_URI)
                    ?: meta?.getString(MediaMetadata.METADATA_KEY_DISPLAY_ICON_URI)
                    ?: ""
                if (uriStr.startsWith("http://", true) || uriStr.startsWith("https://", true)) {
                    dataUrl = uriStr
                } else if (uriStr.startsWith("content://", true)) {
                    try {
                        contentResolver.openInputStream(android.net.Uri.parse(uriStr))?.use { stream ->
                            val decoded = android.graphics.BitmapFactory.decodeStream(stream)
                            dataUrl = encodeCoverDataUrl(decoded)
                            decoded?.recycle()
                        }
                    } catch (_: Exception) {
                    }
                }
            }
            if (dataUrl.isNotEmpty()) {
                lastCoverDataUrl = dataUrl
                coverSeq.incrementAndGet()
            }
        }
        val hasCover = lastCoverDataUrl.isNotEmpty() && stateStr != "stopped"
        if (stateStr != "stopped" && title.isNotBlank()) {
            ensureLyricsForTrack(title, artist, durationSec)
        } else {
            currentLyrics = JSONArray()
            lyricTrackKey = ""
        }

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
            .put("lyrics", currentLyrics)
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
        val act = action.lowercase()
        if (act == "pause" || act == "stop") {
            return pauseAllActive()
        }
        if (activeController == null) {
            refreshControllers()
        }
        val ctrl = activeController ?: return false
        val tc = ctrl.transportControls ?: return false
        return try {
            when (act) {
                "play", "resume" -> tc.play()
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

    private fun pauseAllActive(): Boolean {
        var pausedAny = false
        try {
            val comp = ComponentName(this, MediaObserverService::class.java)
            val list = sessionManager?.getActiveSessions(comp).orEmpty().filter { isValidMusicSession(it) }
            for (c in list) {
                try {
                    c.transportControls?.pause()
                    pausedAny = true
                } catch (_: Exception) {
                }
            }
        } catch (_: Exception) {
        }
        if (!pausedAny) {
            try {
                activeController?.transportControls?.pause()
                if (activeController != null) pausedAny = true
            } catch (_: Exception) {
            }
        }
        return pausedAny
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

        fun isCurrentlyPlaying(): Boolean {
            val inst = instance ?: return false
            if (inst.activeController == null) {
                inst.refreshControllers()
            }
            return inst.isPlayingState(inst.activeController?.playbackState?.state)
        }

        fun ensureRebind(context: Context) {
            if (instance != null) return
            if (!isNotificationAccessEnabled(context)) return
            try {
                val comp = ComponentName(context, MediaObserverService::class.java)
                requestRebind(comp)
            } catch (_: Exception) {
            }
        }
    }
}
