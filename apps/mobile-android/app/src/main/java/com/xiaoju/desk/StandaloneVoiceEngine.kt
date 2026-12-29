package com.xiaoju.desk

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.MediaRecorder
import android.media.ToneGenerator
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.NoiseSuppressor
import android.os.SystemClock
import android.util.Log
import android.view.KeyEvent
import androidx.core.content.ContextCompat
import com.k2fsa.sherpa.onnx.FeatureConfig
import com.k2fsa.sherpa.onnx.KeywordSpotter
import com.k2fsa.sherpa.onnx.KeywordSpotterConfig
import com.k2fsa.sherpa.onnx.OfflineModelConfig
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OfflineRecognizerConfig
import com.k2fsa.sherpa.onnx.OfflineSenseVoiceModelConfig
import com.k2fsa.sherpa.onnx.OnlineModelConfig
import com.k2fsa.sherpa.onnx.OnlineTransducerModelConfig
import com.k2fsa.sherpa.onnx.SileroVadModelConfig
import com.k2fsa.sherpa.onnx.Vad
import com.k2fsa.sherpa.onnx.VadModelConfig
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.sqrt

/**
 * Embedded Sherpa-ONNX offline wake-word (KWS) + VAD utterance recorder +
 * dual-mode ASR:
 *   - "local": on-demand downloaded SenseVoice int8 offline model (no network needed)
 *   - "online": OpenAI-compatible `/v1/audio/transcriptions`
 */
class StandaloneVoiceEngine(
    private val context: Context,
    private val onPhase: (phase: String, text: String) -> Unit,
    private val onTranscript: (transcript: String) -> Unit,
    private val onAsrModelStatus: ((String) -> Unit)? = null,
) {
    private val running = AtomicBoolean(false)
    private val sessionGen = AtomicLong(0L)
    private val manualTrigger = AtomicBoolean(false)
    private val followupTrigger = AtomicBoolean(false)
    private val speakingMute = AtomicBoolean(false)
    private val downloadingAsr = AtomicBoolean(false)
    private var worker: Thread? = null

    @Volatile private var wakeEnabled: Boolean = true
    @Volatile private var wakeWord: String = "小橘"
    @Volatile private var asrMode: String = "local"
    @Volatile private var asrBaseUrl: String = ""
    @Volatile private var asrApiKey: String = ""
    @Volatile private var asrModel: String = ""
    @Volatile private var asrProgressPct: Int = 0
    @Volatile private var asrLastError: String = ""

    private val offlineAsrLock = Any()
    private var offlineRecognizer: OfflineRecognizer? = null
    private val vadLock = Any()
    private var sileroVad: Vad? = null
    @Volatile private var vadInitFailed = false
    private var audioFocusReq: AudioFocusRequest? = null
    private val audioFocusListener = AudioManager.OnAudioFocusChangeListener { }

    private val http = SharedHttp.client.newBuilder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(180, TimeUnit.SECONDS)
        .followRedirects(true)
        .followSslRedirects(true)
        .build()

    companion object {
        private const val TAG = "StandaloneVoice"
        private const val SAMPLE_RATE = 16000
        private const val CHUNK_SAMPLES = 1600 // 100ms
        private const val HF_REPO = "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17"

        private val INITIALS = listOf(
            "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l",
            "g", "k", "h", "j", "q", "x", "r", "z", "c", "s", "y", "w",
        )

        private val FALLBACK_PINYIN_MAP = mapOf(
            "小橘" to "x iǎo j ú",
            "小橘子" to "x iǎo j ú z i",
            "你好小橘" to "n ǐ h ǎo x iǎo j ú",
            "小粉" to "x iǎo f ěn",
            "你好小粉" to "n ǐ h ǎo x iǎo f ěn",
            "小蓝" to "x iǎo l án",
            "你好小蓝" to "n ǐ h ǎo x iǎo l án",
            "小爱" to "x iǎo ài",
            "小美" to "x iǎo m ěi",
            "小艺" to "x iǎo y ì",
        )
    }

    private fun asrDir(): File = File(context.filesDir, "asr-sense-voice")
    private fun asrModelFile(): File = File(asrDir(), "model.int8.onnx")
    private fun asrTokensFile(): File = File(asrDir(), "tokens.txt")

    private fun completeAsr(dir: File): Boolean {
        val model = File(dir, "model.int8.onnx")
        val tokens = File(dir, "tokens.txt")
        return model.isFile && model.length() > 50_000_000L &&
            tokens.isFile && tokens.length() > 1024L
    }

    private fun previousAsr() = File(context.filesDir, "asr-sense-voice.previous")

    private fun restoreAsrIfInterrupted(): Boolean =
        asrDir().exists() || !previousAsr().exists() || previousAsr().renameTo(asrDir())

    fun isOfflineAsrInstalled(): Boolean = synchronized(offlineAsrLock) {
        restoreAsrIfInterrupted() && completeAsr(asrDir())
    }

    private fun installAsr(stage: File) = synchronized(offlineAsrLock) {
        check(completeAsr(stage)) { "模型文件缺失或不完整" }
        check(restoreAsrIfInterrupted()) { "无法恢复旧语音模型" }
        val dir = asrDir()
        val old = previousAsr()
        check(!old.exists() || old.deleteRecursively()) { "无法清理旧语音模型" }
        check(!dir.exists() || dir.renameTo(old)) { "无法备份语音模型" }
        if (!stage.renameTo(dir)) {
            restoreAsrIfInterrupted()
            error("保存语音模型失败")
        }
        runCatching { offlineRecognizer?.release() }
        offlineRecognizer = null
        old.deleteRecursively()
    }

    fun getOfflineAsrStatusJson(): String {
        val obj = JSONObject()
        obj.put("installed", isOfflineAsrInstalled())
        obj.put("downloading", downloadingAsr.get())
        obj.put("progressPct", asrProgressPct)
        obj.put("error", asrLastError)
        return obj.toString()
    }

    private fun emitAsrStatus() {
        onAsrModelStatus?.invoke(getOfflineAsrStatusJson())
    }

    fun downloadOfflineAsrModel(
        useCnMirror: Boolean = true,
        desktopBaseUrl: String = "",
        lanToken: String = "",
    ) {
        if (!downloadingAsr.compareAndSet(false, true)) return
        asrProgressPct = 1
        asrLastError = ""
        emitAsrStatus()

        Thread({
            try {
                val baseClean = desktopBaseUrl.trim().trimEnd('/')
                val sources = mutableListOf<Pair<String, String>>()
                if (baseClean.isNotEmpty()) {
                    sources.add(
                        "$baseClean/api/voice/asr_file/tokens.txt" to
                            "$baseClean/api/voice/asr_file/model.int8.onnx",
                    )
                }
                if (useCnMirror) {
                    val msRepo = "fengge2024/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17"
                    sources.add(
                        "https://modelscope.cn/models/$msRepo/resolve/master/tokens.txt" to
                            "https://modelscope.cn/models/$msRepo/resolve/master/model.int8.onnx",
                    )
                }
                sources.add(
                    "https://huggingface.co/$HF_REPO/resolve/main/tokens.txt" to
                        "https://huggingface.co/$HF_REPO/resolve/main/model.int8.onnx",
                )

                var lastErr: Exception? = null
                var ok = false
                for ((tokUrl, modUrl) in sources) {
                    val stage = File(context.filesDir, "asr-sense-voice.pending")
                    try {
                        check(!stage.exists() || stage.deleteRecursively()) { "无法清理下载目录" }
                        check(stage.mkdir()) { "无法创建下载目录" }
                        Log.i(TAG, "Downloading offline ASR from $modUrl")
                        val hdrToken = if (baseClean.isNotEmpty() && tokUrl == "$baseClean/api/voice/asr_file/tokens.txt") lanToken else ""
                        downloadFile(tokUrl, File(stage, "tokens.txt"), 0, 5, hdrToken)
                        downloadFile(modUrl, File(stage, "model.int8.onnx"), 5, 100, hdrToken)
                        installAsr(stage)
                        ok = true
                        break
                    } catch (e: Exception) {
                        Log.w(TAG, "Source failed ($modUrl): ${e.message}")
                        lastErr = e
                    } finally {
                        stage.deleteRecursively()
                    }
                }
                if (!ok) {
                    throw lastErr ?: RuntimeException("所有下载源均失败")
                }
                asrProgressPct = 100
                asrLastError = ""
            } catch (e: Exception) {
                Log.e(TAG, "Offline ASR download failed", e)
                asrLastError = e.message ?: "下载失败"
            } finally {
                downloadingAsr.set(false)
                emitAsrStatus()
            }
        }, "xiaoju-asr-dl").start()
    }

    private fun downloadFile(url: String, dst: File, pctStart: Int, pctEnd: Int, lanToken: String = "") {
        val tmp = File(dst.parentFile, "${dst.name}.part")
        val rb = Request.Builder().url(url)
        val tok = lanToken.trim()
        if (tok.isNotEmpty()) rb.header("X-XiaoJu-Token", tok)
        val req = rb.build()
        try {
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) throw RuntimeException("HTTP ${resp.code}")
                val body = resp.body ?: throw RuntimeException("空响应")
                val total = body.contentLength()
                var copied = 0L
                var lastEmitPct = -1
                body.byteStream().use { inp ->
                    FileOutputStream(tmp).use { out ->
                        val buf = ByteArray(65536)
                        while (true) {
                            val n = inp.read(buf)
                            if (n <= 0) break
                            out.write(buf, 0, n)
                            copied += n
                            if (total > 0) {
                                val pct = pctStart + ((copied * (pctEnd - pctStart)) / total).toInt()
                                if (pct != lastEmitPct) {
                                    lastEmitPct = pct
                                    asrProgressPct = pct.coerceIn(1, 99)
                                    emitAsrStatus()
                                }
                            }
                        }
                    }
                }
            }
            if (dst.exists()) dst.delete()
            if (!tmp.renameTo(dst)) throw RuntimeException("保存模型文件失败")
        } catch (e: Exception) {
            try { tmp.delete() } catch (_: Exception) {}
            throw e
        }
    }

    fun deleteOfflineAsrModel(): Boolean {
        synchronized(offlineAsrLock) {
            if (downloadingAsr.get()) return false
            if (!restoreAsrIfInterrupted()) return false
            try {
                offlineRecognizer?.release()
            } catch (_: Exception) {
            }
            offlineRecognizer = null
            asrModelFile().delete()
            asrTokensFile().delete()
        }
        asrLastError = ""
        asrProgressPct = 0
        emitAsrStatus()
        return true
    }

    fun setSpeakingMuted(muted: Boolean) {
        speakingMute.set(muted)
    }

    @Synchronized
    fun configure(
        enabled: Boolean,
        wakeWordRaw: String,
        mode: String,
        baseUrl: String,
        apiKey: String,
        model: String,
        shouldRunNow: Boolean,
    ) {
        val cleanWake = wakeWordRaw.trim().ifEmpty { "小橘" }
        val wakeChanged = cleanWake != wakeWord || enabled != wakeEnabled
        wakeEnabled = enabled
        wakeWord = cleanWake
        asrMode = if (mode == "online") "online" else "local"
        asrBaseUrl = baseUrl.trim()
        asrApiKey = apiKey.trim()
        asrModel = model.trim()

        if (!shouldRunNow || !wakeEnabled) {
            stop()
        } else if (!running.get() || wakeChanged) {
            stop()
            start()
        }
    }

    fun triggerManualListen() {
        followupTrigger.set(false)
        manualTrigger.set(true)
        if (!running.get()) {
            start()
        }
    }

    fun triggerFollowupListen() {
        if (!running.get()) return
        followupTrigger.set(true)
    }

    fun cancelFollowupListen() {
        followupTrigger.set(false)
    }

    @Synchronized
    fun start(): Boolean {
        if (running.get() && worker?.isAlive == true) return true
        val granted = ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        if (!granted) return false

        val gen = sessionGen.incrementAndGet()
        running.set(true)
        worker = Thread({ runLoop(gen) }, "xiaoju-standalone-voice-$gen").apply {
            isDaemon = true
            start()
        }
        return true
    }

    @Synchronized
    fun stop() {
        sessionGen.incrementAndGet()
        running.set(false)
        manualTrigger.set(false)
        followupTrigger.set(false)
        try {
            worker?.interrupt()
            worker?.join(250)
        } catch (_: Exception) {
        }
        worker = null
    }

    @Synchronized
    fun releaseResources() {
        stop()
        synchronized(offlineAsrLock) {
            try {
                offlineRecognizer?.release()
            } catch (_: Exception) {
            }
            offlineRecognizer = null
        }
        synchronized(vadLock) {
            try {
                sileroVad?.release()
            } catch (_: Exception) {
            }
            sileroVad = null
        }
    }

    private fun ensureSileroVad(): Vad? {
        if (vadInitFailed) return null
        synchronized(vadLock) {
            sileroVad?.let { return it }
            return try {
                val cfg = VadModelConfig(
                    sileroVadModelConfig = SileroVadModelConfig(
                        model = "vad-model/silero_vad.onnx",
                        threshold = 0.35f,
                        minSilenceDuration = 0.35f,
                        minSpeechDuration = 0.15f,
                        windowSize = 512,
                        maxSpeechDuration = 15.0f,
                    ),
                    sampleRate = SAMPLE_RATE,
                    numThreads = 1,
                    provider = "cpu",
                    debug = false,
                )
                val v = Vad(assetManager = context.assets, config = cfg)
                sileroVad = v
                Log.i(TAG, "Silero VAD initialized from assets (vad-model/silero_vad.onnx)")
                v
            } catch (e: Exception) {
                vadInitFailed = true
                Log.w(TAG, "Silero VAD init failed, falling back to RMS gate", e)
                null
            }
        }
    }

    private fun loadKwsTokens(tokensFile: File): Set<String> {
        val set = HashSet<String>(512)
        try {
            tokensFile.forEachLine(Charsets.UTF_8) { line ->
                val tok = line.trim().split(Regex("\\s+")).firstOrNull()
                if (!tok.isNullOrEmpty()) set.add(tok)
            }
        } catch (_: Exception) {
        }
        return set
    }

    private fun splitSyllable(syl: String, tokens: Set<String>): List<String> {
        val cleaned = java.text.Normalizer.normalize(syl.lowercase(), java.text.Normalizer.Form.NFC)
            .filter { it.isLetter() }
        if (cleaned.isEmpty()) return emptyList()
        if (tokens.contains(cleaned)) return listOf(cleaned)
        for (ini in INITIALS) {
            if (cleaned.startsWith(ini)) {
                val fin = cleaned.removePrefix(ini)
                if (fin.isNotEmpty() && tokens.contains(ini) && tokens.contains(fin)) {
                    return listOf(ini, fin)
                }
            }
        }
        return listOf(cleaned)
    }

    private fun wordToKwsLine(word: String, tokens: Set<String>): String? {
        FALLBACK_PINYIN_MAP[word]?.let { return "$it @$word" }
        val syllables = mutableListOf<String>()
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
            try {
                val tr = android.icu.text.Transliterator.getInstance("Han-Latin")
                val latin = tr.transliterate(word)
                for (part in latin.split(Regex("[\\s']+"))) {
                    val p = part.trim()
                    if (p.isNotEmpty()) syllables.add(p)
                }
            } catch (e: Exception) {
                Log.w(TAG, "ICU Han-Latin failed for $word", e)
            }
        }
        val toks = mutableListOf<String>()
        for (s in syllables) {
            toks.addAll(splitSyllable(s, tokens))
        }
        val valid = toks.filter { tokens.contains(it) }
        return if (valid.isNotEmpty()) "${valid.joinToString(" ")} @$word" else null
    }

    private fun prepareKwsFiles(): File? {
        val dir = File(context.filesDir, "kws-model")
        if (!dir.exists()) dir.mkdirs()
        val files = listOf(
            "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            "tokens.txt",
        )
        for (name in files) {
            val dst = File(dir, name)
            if (!dst.exists() || dst.length() == 0L) {
                try {
                    context.assets.open("kws-model/$name").use { inp ->
                        dst.outputStream().use { out -> inp.copyTo(out) }
                    }
                } catch (e: Exception) {
                    Log.e(TAG, "Failed extracting KWS asset $name", e)
                    return null
                }
            }
        }
        val tokens = loadKwsTokens(File(dir, "tokens.txt"))
        val kwLines = wakeWord
            .replace('，', ',')
            .replace('/', ',')
            .replace('|', ',')
            .split(',')
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .mapNotNull { w -> wordToKwsLine(w, tokens) }
            .ifEmpty { listOf("x iǎo j ú @小橘") }
        val kwContent = kwLines.joinToString("\n") + "\n"
        Log.i(TAG, "Prepared KWS keywords for '$wakeWord': ${kwLines.joinToString(" | ")}")
        File(dir, "keywords.txt").writeText(kwContent, Charsets.UTF_8)
        return dir
    }

    private fun ensureOfflineRecognizer(): OfflineRecognizer? = synchronized(offlineAsrLock) {
        if (offlineRecognizer != null) return@synchronized offlineRecognizer
        if (!isOfflineAsrInstalled()) return@synchronized null
        try {
            val cfg = OfflineRecognizerConfig(
                featConfig = FeatureConfig(sampleRate = SAMPLE_RATE, featureDim = 80),
                modelConfig = OfflineModelConfig(
                    senseVoice = OfflineSenseVoiceModelConfig(
                        model = asrModelFile().absolutePath,
                        language = "zh",
                        useInverseTextNormalization = true,
                    ),
                    tokens = asrTokensFile().absolutePath,
                    numThreads = 2,
                    debug = false,
                    provider = "cpu",
                ),
            )
            OfflineRecognizer(assetManager = null, config = cfg).also {
                offlineRecognizer = it
            }
        } catch (e: Exception) {
            Log.e(TAG, "Init OfflineRecognizer failed", e)
            null
        }
    }

    private fun playChime() {
        try {
            val tg = ToneGenerator(AudioManager.STREAM_MUSIC, 65)
            tg.startTone(ToneGenerator.TONE_PROP_BEEP, 120)
            Thread.sleep(140)
            tg.release()
        } catch (_: Exception) {
        }
    }

    private fun acquireListeningAudioFocus() {
        val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
        try {
            val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE)
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_ASSISTANT)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build(),
                )
                .setAcceptsDelayedFocusGain(false)
                .setWillPauseWhenDucked(false)
                .setOnAudioFocusChangeListener(audioFocusListener)
                .build()
            audioFocusReq = req
            am.requestAudioFocus(req)
        } catch (e: Exception) {
            Log.w(TAG, "acquireListeningAudioFocus failed: ${e.message}")
        }
    }

    private fun releaseListeningAudioFocus() {
        val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
        try {
            audioFocusReq?.let { am.abandonAudioFocusRequest(it) }
            audioFocusReq = null
        } catch (e: Exception) {
            Log.w(TAG, "releaseListeningAudioFocus failed: ${e.message}")
        }
    }

    private fun isPauseOrStopMusicIntent(text: String): Boolean {
        val t = text.trim()
        if (t.isEmpty()) return false
        return Regex("(暂停|停止播放|别放了|别播了|不听了|关掉音乐|关音乐|停一下|把歌停|把音乐停|把音乐关)").containsMatchIn(t) ||
            Regex("(暂停|停止|关掉|关闭)(音乐|播放|歌曲|放歌|播歌)").containsMatchIn(t)
    }

    private fun isPlaySpecificSongOrOpenPlayerIntent(text: String): Boolean {
        val t = text.trim()
        if (t.isEmpty()) return false
        return Regex("(打开|启动|开启).*(播放器|音乐|metrolist|网易云|qq\\s*音乐|spotify|youtube|apple)", RegexOption.IGNORE_CASE).containsMatchIn(t) ||
            Regex("(点歌|点一首|点首|放一首|放首|来一首|来首|我想听|我要听|播放.+|帮我放.+|帮我播.+)").containsMatchIn(t)
    }

    private fun dispatchMediaPauseKey() {
        val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
        try {
            val now = SystemClock.uptimeMillis()
            am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PAUSE, 0))
            am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PAUSE, 0))
        } catch (_: Exception) {
        }
    }

    private fun dispatchMediaPlayKey() {
        val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
        try {
            val now = SystemClock.uptimeMillis()
            am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, 0))
            am.dispatchMediaKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, 0))
        } catch (_: Exception) {
        }
    }

    private fun createAudioRecordWithAec(minBuf: Int): AudioRecord? {
        // Model loading can outlast a one-time microphone permission.
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) !=
            PackageManager.PERMISSION_GRANTED
        ) return null
        // Prefer VOICE_RECOGNITION for full far-field ASR mic gain (VOICE_COMMUNICATION attenuates far-field on many Qualcomm/Flyme ROMs)
        val sources = intArrayOf(
            MediaRecorder.AudioSource.VOICE_RECOGNITION,
            MediaRecorder.AudioSource.MIC,
        )
        for (src in sources) {
            try {
                val rec = AudioRecord(
                    src,
                    SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    minBuf,
                )
                if (rec.state == AudioRecord.STATE_INITIALIZED) {
                    Log.i(TAG, "AudioRecord initialized with source=$src")
                    return rec
                }
                rec.release()
            } catch (e: SecurityException) {
                Log.w(TAG, "Microphone permission revoked", e)
                return null
            } catch (e: Exception) {
                Log.w(TAG, "AudioRecord init failed for source=$src: ${e.message}")
            }
        }
        return null
    }

    private fun isSessionActive(gen: Long): Boolean = running.get() && sessionGen.get() == gen

    private fun runLoop(gen: Long) {
        val kwsDir = prepareKwsFiles()
        var spotter: KeywordSpotter? = null
        var kwsStream = try {
            if (kwsDir != null) {
                val cfg = KeywordSpotterConfig(
                    featConfig = FeatureConfig(sampleRate = SAMPLE_RATE, featureDim = 80),
                    modelConfig = OnlineModelConfig(
                        transducer = OnlineTransducerModelConfig(
                            encoder = File(kwsDir, "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx").absolutePath,
                            decoder = File(kwsDir, "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx").absolutePath,
                            joiner = File(kwsDir, "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx").absolutePath,
                        ),
                        tokens = File(kwsDir, "tokens.txt").absolutePath,
                        numThreads = 2,
                        debug = false,
                        provider = "cpu",
                    ),
                    maxActivePaths = 4,
                    keywordsFile = File(kwsDir, "keywords.txt").absolutePath,
                    keywordsScore = 1.8f,
                    keywordsThreshold = 0.18f,
                )
                spotter = KeywordSpotter(assetManager = null, config = cfg)
                spotter.createStream()
            } else {
                null
            }
        } catch (e: Exception) {
            Log.e(TAG, "Init KeywordSpotter failed", e)
            null
        }

        val minBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        ).coerceAtLeast(CHUNK_SAMPLES * 4)

        val recorder = createAudioRecordWithAec(minBuf)
        if (recorder == null) {
            if (isSessionActive(gen)) onPhase("error", "无法使用麦克风，请检查录音权限和设备占用情况")
            try { kwsStream?.release() } catch (_: Exception) {}
            try { spotter?.release() } catch (_: Exception) {}
            if (sessionGen.get() == gen) running.set(false)
            return
        }

        val pcmBuf = ShortArray(CHUNK_SAMPLES)
        val floatBuf = FloatArray(CHUNK_SAMPLES)
        var noiseFloor = 0.01f

        try {
            recorder.startRecording()
            onPhase("idle", "")

            while (isSessionActive(gen)) {
                val read = recorder.read(pcmBuf, 0, pcmBuf.size)
                if (read < 0) {
                    if (isSessionActive(gen)) onPhase("error", "麦克风已断开，请检查录音权限和设备")
                    break
                }
                if (read == 0) continue

                var sumSq = 0.0
                for (i in 0 until read) {
                    val v = pcmBuf[i] / 32768.0f
                    floatBuf[i] = v
                    sumSq += (v * v)
                }
                val rms = sqrt(sumSq / read).toFloat()

                if (speakingMute.get()) continue

                if (rms < noiseFloor * 1.5f) {
                    noiseFloor = noiseFloor * 0.96f + rms * 0.04f
                }

                val isManual = manualTrigger.getAndSet(false)
                val isFollowup = !isManual && followupTrigger.getAndSet(false)
                var triggered = isManual || isFollowup
                if (!triggered && wakeEnabled && spotter != null && kwsStream != null) {
                    val slice = if (read == floatBuf.size) floatBuf else floatBuf.copyOf(read)
                    kwsStream.acceptWaveform(slice, SAMPLE_RATE)
                    while (spotter.isReady(kwsStream)) {
                        spotter.decode(kwsStream)
                        val kw = spotter.getResult(kwsStream).keyword
                        if (kw.isNotBlank()) {
                            Log.i(TAG, "KWS triggered: $kw")
                            triggered = true
                            spotter.reset(kwsStream)
                            break
                        }
                    }
                }

                if (triggered) {
                    var pausedByVoice = false
                    var pendingTranscript: String? = null
                    val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                    val hasMediaObserver = MediaObserverService.isNotificationAccessEnabled(context)
                    // When MediaObserverService is enabled, trust its exact PlaybackState so XiaoJu's own TTS / chimes
                    // (which briefly keep AudioManager.isMusicActive=true) never falsely resume already-paused background music.
                    val wasPlayingBeforeWake = if (hasMediaObserver) {
                        MediaObserverService.isCurrentlyPlaying()
                    } else {
                        !isFollowup && (am?.isMusicActive == true)
                    }
                    // Immediately pause music on wake via MediaSession / media key (no AudioFocus EXCLUSIVE to avoid Flyme AudioRecord interference)
                    if (wasPlayingBeforeWake) {
                        val pausedViaSession = MediaObserverService.sendControl("pause")
                        if (!pausedViaSession) {
                            dispatchMediaPauseKey()
                        }
                        pausedByVoice = true
                    }
                    try {
                        val drainBuf = ShortArray(CHUNK_SAMPLES)
                        if (wasPlayingBeforeWake) {
                            // Give music players 300ms to stop audio output completely
                            for (d in 0 until 3) {
                                if (!isSessionActive(gen)) break
                                recorder.read(drainBuf, 0, drainBuf.size)
                            }
                            if (MediaObserverService.isCurrentlyPlaying() || (am?.isMusicActive == true)) {
                                if (!MediaObserverService.sendControl("pause")) {
                                    dispatchMediaPauseKey()
                                }
                                for (d in 0 until 2) {
                                    if (!isSessionActive(gen)) break
                                    recorder.read(drainBuf, 0, drainBuf.size)
                                }
                            }
                        }

                        if (!isFollowup) {
                            playChime()
                            // Drain 300ms so chime beep echo never triggers VAD
                            for (d in 0 until 3) {
                                if (!isSessionActive(gen)) break
                                recorder.read(drainBuf, 0, drainBuf.size)
                            }
                            onPhase("listening", "我在听，请说…")
                        } else {
                            // Drain 300ms after TTS finishes to avoid speaker tail echo
                            for (d in 0 until 3) {
                                if (!isSessionActive(gen)) break
                                recorder.read(drainBuf, 0, drainBuf.size)
                            }
                            if (!isSessionActive(gen) || speakingMute.get()) continue
                            onPhase("listening", "继续说，我在听…")
                        }

                        val waitChunks = if (isFollowup) 65 else 55
                        val effectiveFloor = noiseFloor.coerceAtMost(0.012f)
                        val audioPcm = recordUtterance(recorder, effectiveFloor, waitChunks, isFollowup, gen)
                        if (audioPcm.size > SAMPLE_RATE / 3) {
                            onPhase("thinking", "正在识别…")
                            val txt = if (asrMode == "online") {
                                transcribeOnline(audioPcm)
                            } else {
                                transcribeOffline(audioPcm)
                            }
                            val cleanTxt = txt?.trim().orEmpty()
                            val meaningful = cleanTxt.replace(Regex("[\\p{P}\\p{Z}\\s]+"), "")
                            if (meaningful.length >= 2 || (meaningful.length == 1 && meaningful[0] in '\u4e00'..'\u9fff')) {
                                Log.i(TAG, "ASR[$asrMode] transcript: $cleanTxt")
                                pendingTranscript = cleanTxt
                            } else {
                                Log.i(TAG, "ASR[$asrMode] ignored noise: '$cleanTxt'")
                                onPhase("idle", "")
                            }
                        } else {
                            onPhase("idle", "")
                        }
                    } finally {
                        val isExplicitPause = pendingTranscript != null && isPauseOrStopMusicIntent(pendingTranscript)
                        val isNewSongOrOpen = pendingTranscript != null && isPlaySpecificSongOrOpenPlayerIntent(pendingTranscript)
                        val wantKeepPaused = isExplicitPause || isNewSongOrOpen
                        if (pausedByVoice && !wantKeepPaused) {
                            if (!MediaObserverService.sendControl("play")) {
                                if (am?.isMusicActive != true) {
                                    dispatchMediaPlayKey()
                                }
                            }
                        }
                    }
                    // Dispatch transcript after audio focus is released so pause/next/prev controls are never undone by focus gain
                    if (isSessionActive(gen)) {
                        pendingTranscript?.let { onTranscript(it) }
                    }
                    if (!wakeEnabled) break // One-shot listening must release the microphone.
                    if (spotter != null && kwsStream != null) {
                        spotter.reset(kwsStream)
                    }
                }
            }
        } catch (e: SecurityException) {
            if (isSessionActive(gen)) onPhase("error", "请允许使用麦克风")
        } catch (e: Exception) {
            Log.e(TAG, "Voice loop error", e)
        } finally {
            releaseListeningAudioFocus()
            try { recorder.stop() } catch (_: IllegalStateException) {}
            recorder.release()
            try {
                kwsStream?.release()
                spotter?.release()
            } catch (_: Exception) {
            }
            if (sessionGen.get() == gen) {
                running.set(false)
            }
        }
    }

    private fun transcribeOffline(pcm: ShortArray): String? {
        val samples = FloatArray(pcm.size) { pcm[it] / 32768.0f }
        return synchronized(offlineAsrLock) {
            val rec = ensureOfflineRecognizer()
            if (rec == null) {
                onPhase("error", "请先在设置 → 语音中下载离线语音包")
                return@synchronized null
            }
            try {
                val stream = rec.createStream()
                try {
                    stream.acceptWaveform(samples, SAMPLE_RATE)
                    rec.decode(stream)
                    rec.getResult(stream).text.trim().ifBlank { null }
                } finally {
                    stream.release()
                }
            } catch (e: Exception) {
                Log.e(TAG, "Offline ASR decode failed", e)
                null
            }
        }
    }

    private fun recordUtterance(
        recorder: AudioRecord,
        noiseFloor: Float,
        maxWaitStartChunks: Int = 55,
        isFollowup: Boolean = false,
        gen: Long,
    ): ShortArray {
        val maxSpeechChunks = 80
        var out = ShortArray(SAMPLE_RATE * 5)
        var outLen = 0
        fun appendSamples(src: ShortArray) {
            val need = outLen + src.size
            if (need > out.size) {
                out = out.copyOf(maxOf(need, out.size * 2))
            }
            System.arraycopy(src, 0, out, outLen, src.size)
            outLen = need
        }
        val preRoll = ArrayDeque<ShortArray>(4)
        val buf = ShortArray(CHUNK_SAMPLES)
        val speechThresh = (noiseFloor * 2.0f).coerceIn(0.006f, 0.030f)
        val silenceStopChunks = 13
        var waitChunks = 0
        var speechChunks = 0
        var speechStreak = 0
        var heardSpeech = false
        var silentChunks = 0
        var maxRms = 0f

        val vad = ensureSileroVad()
        val vadPending = FloatArray(512)
        var vadPendingLen = 0
        if (vad != null) {
            try {
                synchronized(vadLock) { vad.reset() }
            } catch (_: Exception) {
            }
        }

        fun feedVad(samples: ShortArray, len: Int): Boolean {
            val v = vad ?: return false
            var detected = false
            var idx = 0
            synchronized(vadLock) {
                while (idx < len) {
                    val need = 512 - vadPendingLen
                    val take = minOf(len - idx, need)
                    for (j in 0 until take) {
                        vadPending[vadPendingLen + j] = samples[idx + j] / 32768.0f
                    }
                    vadPendingLen += take
                    idx += take
                    if (vadPendingLen == 512) {
                        v.acceptWaveform(vadPending)
                        if (v.isSpeechDetected()) detected = true
                        if (!v.empty()) v.clear()
                        vadPendingLen = 0
                    }
                }
            }
            return detected
        }

        while (isSessionActive(gen)) {
            val read = recorder.read(buf, 0, buf.size)
            if (read <= 0) continue
            val chunk = if (read == buf.size) buf.copyOf() else buf.copyOf(read)
            var sumSq = 0.0
            for (i in 0 until read) {
                val v = chunk[i] / 32768.0
                sumSq += v * v
            }
            val rms = sqrt(sumSq / read).toFloat()
            if (rms > maxRms) maxRms = rms

            val isSpeech = if (vad != null) {
                try {
                    feedVad(chunk, read)
                } catch (_: Exception) {
                    if (!heardSpeech) rms >= speechThresh else rms >= speechThresh * 0.85f
                }
            } else {
                if (!heardSpeech) rms >= speechThresh else rms >= speechThresh * 0.85f
            }

            if (!heardSpeech) {
                if (preRoll.size >= 3) preRoll.removeFirst()
                preRoll.addLast(chunk)
                if (isSpeech) {
                    speechStreak++
                    val neededStreak = if (vad != null) 1 else 2
                    if (speechStreak >= neededStreak) {
                        heardSpeech = true
                        for (p in preRoll) {
                            appendSamples(p)
                        }
                        preRoll.clear()
                    }
                } else {
                    speechStreak = 0
                }
                waitChunks++
                if (!heardSpeech && waitChunks >= maxWaitStartChunks) {
                    Log.i(TAG, "recordUtterance(followup=$isFollowup, vad=${if (vad != null) "silero" else "rms"}): timeout maxRms=${"%.4f".format(maxRms)} thresh=${"%.4f".format(speechThresh)}")
                    return ShortArray(0)
                }
            } else {
                appendSamples(chunk)
                speechChunks++
                if (isSpeech) {
                    silentChunks = 0
                } else {
                    silentChunks++
                    if (silentChunks >= silenceStopChunks) break
                }
                if (speechChunks >= maxSpeechChunks) break
            }
        }
        Log.i(TAG, "recordUtterance(followup=$isFollowup, vad=${if (vad != null) "silero" else "rms"}): heard=$heardSpeech maxRms=${"%.4f".format(maxRms)} thresh=${"%.4f".format(speechThresh)} samples=$outLen")
        if (!heardSpeech || outLen == 0) return ShortArray(0)
        return out.copyOf(outLen)
    }

    private fun encodeWav(pcm: ShortArray): ByteArray {
        val dataSize = pcm.size * 2
        val baos = ByteArrayOutputStream(44 + dataSize)
        val hdr = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
        hdr.put("RIFF".toByteArray(Charsets.US_ASCII))
        hdr.putInt(36 + dataSize)
        hdr.put("WAVEfmt ".toByteArray(Charsets.US_ASCII))
        hdr.putInt(16)
        hdr.putShort(1)
        hdr.putShort(1)
        hdr.putInt(SAMPLE_RATE)
        hdr.putInt(SAMPLE_RATE * 2)
        hdr.putShort(2)
        hdr.putShort(16)
        hdr.put("data".toByteArray(Charsets.US_ASCII))
        hdr.putInt(dataSize)
        baos.write(hdr.array())

        val body = ByteBuffer.allocate(dataSize).order(ByteOrder.LITTLE_ENDIAN)
        for (s in pcm) body.putShort(s)
        baos.write(body.array())
        return baos.toByteArray()
    }

    private fun transcribeOnline(pcm: ShortArray): String? {
        val rawBase = asrBaseUrl.trim().trimEnd('/')
        val model = asrModel.trim()
        if (rawBase.isEmpty() || model.isEmpty()) {
            onPhase("error", "请先在设置 → 模型中配置语音转文字模型")
            return null
        }
        val endpoint = when {
            rawBase.endsWith("/audio/transcriptions") -> rawBase
            rawBase.endsWith("/v1") -> "$rawBase/audio/transcriptions"
            else -> "$rawBase/v1/audio/transcriptions"
        }
        val wav = encodeWav(pcm)
        val reqBody = MultipartBody.Builder()
            .setType(MultipartBody.FORM)
            .addFormDataPart(
                "file",
                "utterance.wav",
                wav.toRequestBody("audio/wav".toMediaType()),
            )
            .addFormDataPart("model", model)
            .build()

        val rb = Request.Builder().url(endpoint).post(reqBody)
        if (asrApiKey.isNotEmpty()) {
            rb.header("Authorization", "Bearer $asrApiKey")
        }
        return try {
            http.newCall(rb.build()).execute().use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    Log.w(TAG, "Online ASR HTTP ${resp.code}: $raw")
                    return null
                }
                val txt = try {
                    JSONObject(raw).optString("text", "").trim()
                } catch (_: Exception) {
                    raw.trim()
                }
                txt.ifBlank { null }
            }
        } catch (e: Exception) {
            Log.e(TAG, "Online ASR failed", e)
            null
        }
    }
}
