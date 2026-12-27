package com.xiaoju.desk

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.os.Build
import android.speech.tts.TextToSpeech
import android.util.Log
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Locale
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Standalone mobile TTS speaker supporting:
 * 1. Free Microsoft Edge-TTS neural voices (exact Sec-MS-GEC v2 algorithm matching desktop edge_tts.rs)
 * 2. Custom OpenAI-compatible `/v1/audio/speech` endpoints (cloud LLM TTS or local voice-cloning)
 * 3. Android built-in offline TextToSpeech fallback
 */
class StandaloneVoiceSpeaker(
    private val context: Context,
    private val onSpeakingChanged: ((Boolean) -> Unit)? = null,
) {
    private val http = SharedHttp.client.newBuilder()
        .connectTimeout(12, TimeUnit.SECONDS)
        .readTimeout(25, TimeUnit.SECONDS)
        .build()

    private val executor = Executors.newSingleThreadExecutor()
    private var mediaPlayer: MediaPlayer? = null
    private var sysTts: TextToSpeech? = null
    private var duckFocusReq: AudioFocusRequest? = null
    private val duckFocusListener = AudioManager.OnAudioFocusChangeListener { }
    @Volatile private var sysTtsReady = false
    @Volatile private var lastSpokenText = ""
    @Volatile private var lastSpokenAtMs = 0L

    private fun acquireDuckFocus() {
        val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
                    .setAudioAttributes(
                        AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_ASSISTANT)
                            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                            .build(),
                    )
                    .setOnAudioFocusChangeListener(duckFocusListener)
                    .build()
                duckFocusReq = req
                am.requestAudioFocus(req)
            } else {
                @Suppress("DEPRECATION")
                am.requestAudioFocus(
                    duckFocusListener,
                    AudioManager.STREAM_MUSIC,
                    AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK,
                )
            }
        } catch (_: Exception) {
        }
    }

    private fun releaseDuckFocus() {
        val am = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                duckFocusReq?.let { am.abandonAudioFocusRequest(it) }
                duckFocusReq = null
            } else {
                @Suppress("DEPRECATION")
                am.abandonAudioFocus(duckFocusListener)
            }
        } catch (_: Exception) {
        }
    }

    companion object {
        private const val TAG = "StandaloneSpeaker"
        private const val TRUSTED_CLIENT_TOKEN = "6A5AA1D4EAFF4E9FB37E23D68491D6F4"
        private const val SEC_MS_GEC_VERSION = "2-143.0.3650.75"
        private const val CHROMIUM_MAJOR = "143"
        private const val WIN_EPOCH = 11644473600.0

        private val SHA256_INITIAL = intArrayOf(
            0x6A09E667, 0xBB67AE85.toInt(), 0x3C6EF372, 0xA54FF53A.toInt(),
            0x510E527F, 0x9B05688C.toInt(), 0x1F83D9AB, 0x5BE0CD19,
        )
        private val SHA256_STATE = intArrayOf(
            0xFD9FBEA2.toInt(), 0x91243CE7.toInt(), 0xBE499094.toInt(), 0xCD2E1E0A.toInt(),
            0x6C006F49, 0x04BD35AB, 0xFEB0A7E4.toInt(), 0x03EFFBD2,
        )
        private val SHA256_SCHEDULE = intArrayOf(
            0xEB24BF9E.toInt(), 0x1558691F, 0xA0C09EE2.toInt(), 0x0CFA32BA,
            0xA622EE8C.toInt(), 0xD1DD9491.toInt(), 0xC0DD25A0.toInt(), 0xF9E70AB6.toInt(),
            0xF0C31573.toInt(), 0x7058CE4E, 0x7188E606, 0x00E5AB33,
            0xD258B060.toInt(), 0x72766564,
        )
        private val SHA256_K = intArrayOf(
            0x428A2F98, 0x71374491, 0xB5C0FBCF.toInt(), 0xE9B5DBA5.toInt(),
            0x3956C25B, 0x59F111F1, 0x923F82A4.toInt(), 0xAB1C5ED5.toInt(),
            0xD807AA98.toInt(), 0x12835B01, 0x243185BE, 0x550C7DC3,
            0x72BE5D74, 0x80DEB1FE.toInt(), 0x9BDC06A7.toInt(), 0xC19BF174.toInt(),
            0xE49B69C1.toInt(), 0xEFBE4786.toInt(), 0x0FC19DC6, 0x240CA1CC,
            0x2DE92C6F, 0x4A7484AA, 0x5CB0A9DC, 0x76F988DA,
            0x983E5152.toInt(), 0xA831C66D.toInt(), 0xB00327C8.toInt(), 0xBF597FC7.toInt(),
            0xC6E00BF3.toInt(), 0xD5A79147.toInt(), 0x06CA6351, 0x14292967,
            0x27B70A85, 0x2E1B2138, 0x4D2C6DFC, 0x53380D13,
            0x650A7354, 0x766A0ABB, 0x81C2C92E.toInt(), 0x92722C85.toInt(),
            0xA2BFE8A1.toInt(), 0xA81A664B.toInt(), 0xC24B8B70.toInt(), 0xC76C51A3.toInt(),
            0xD192E819.toInt(), 0xD6990624.toInt(), 0xF40E3585.toInt(), 0x106AA070,
            0x19A4C116, 0x1E376C08, 0x2748774C, 0x34B0BCB5,
            0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
            0x748F82EE, 0x78A5636F, 0x84C87814.toInt(), 0x8CC70208.toInt(),
            0x90BEFFFA.toInt(), 0xA4506CEB.toInt(), 0xBEF9A3F7.toInt(), 0xC67178F2.toInt(),
        )
        private const val SHA256_ADJ = 0xC9DC06A7.toInt()
        private const val SHA256_S0_ADJ = 0x059C0B80
        private const val SHA256_S1_ADJ = 0x000B92C0
        private val CS64_COEFF = intArrayOf(
            0xE82E91B1.toInt(), 0xB32700D0.toInt(),
            0x44DE24C6, 0x88DFF51D.toInt(),
            0x3BEB65BC, 0x29514038,
            0xC89C5933.toInt(), 0xB328CBDF.toInt(),
            0x8D1EC211.toInt(), 0xD405B4D5.toInt(),
            0x314EF5D5, 0x26E55F3C,
            0xE92491B1.toInt(), 0x607801C6,
            0xF0A5B9D5.toInt(), 0x82B2C1FB.toInt(),
            0x06064CF3, 0xFA51A3DA.toInt(),
            0xDA79FA60.toInt(), 0x207CC464,
            0xBED20560.toInt(), 0x3C3C74F3,
            0x89F9C9F8.toInt(), 0xD2D14B61.toInt(),
            0x35FA38C6, 0xBB04A2C1.toInt(),
            0xCB49E3C6.toInt(), 0xC5626167.toInt(),
        )
        private const val CS64_FACTOR = 0x82893933.toInt()
        private const val CS64_ADJ0 = 0xF2F90B1A.toInt()
        private const val CS64_ADJ1 = 0x0B1A0000

        private fun ror(v: Int, n: Int): Int = (v ushr n) or (v shl (32 - n))
        private fun rol16(v: Int): Int = (v shl 16) or (v ushr 16)
        private fun s0(v: Int): Int = ror(v, 7) xor ror(v, 18) xor (v ushr 3)
        private fun s1(v: Int): Int = ror(v, 17) xor ror(v, 19) xor (v ushr 10)

        private fun expandSchedule(w: IntArray, start: Int) {
            for (i in start until 64) {
                w[i] = s1(w[i - 2]) + w[i - 7] + s0(w[i - 15]) + w[i - 16]
            }
        }

        private fun sha256Rounds(st: IntArray, w: IntArray, firstRound: Int): IntArray {
            var a = st[0]; var b = st[1]; var c = st[2]; var d = st[3]
            var e = st[4]; var f = st[5]; var g = st[6]; var h = st[7]
            for (i in firstRound until 64) {
                val k = if (firstRound == 14 && i == 14) SHA256_ADJ else SHA256_K[i]
                val ss1 = ror(e, 6) xor ror(e, 11) xor ror(e, 25)
                val ch = g xor (e and (f xor g))
                val t1 = h + ss1 + ch + k + w[i]
                val ss0 = ror(a, 2) xor ror(a, 13) xor ror(a, 22)
                val maj = (a and b) or (c and (a or b))
                val t2 = ss0 + maj
                h = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2
            }
            return intArrayOf(a, b, c, d, e, f, g, h)
        }

        private fun sha256Init(d7: ByteArray): IntArray {
            val w = IntArray(64)
            w[14] = ((d7[0].toInt() and 0xFF) shl 16) or ((d7[1].toInt() and 0xFF) shl 8) or (d7[2].toInt() and 0xFF)
            w[15] = ((d7[3].toInt() and 0xFF) shl 24) or ((d7[4].toInt() and 0xFF) shl 16) or
                ((d7[5].toInt() and 0xFF) shl 8) or (d7[6].toInt() and 0xFF)
            for (i in 16 until 30) {
                var v = SHA256_SCHEDULE[i - 16]
                if (i - 2 >= 14) {
                    var x = s1(w[i - 2])
                    if (i == 16) x = x xor SHA256_S1_ADJ
                    v += x
                }
                if (i - 7 >= 14) v += w[i - 7]
                if (i - 15 >= 14) {
                    var x = s0(w[i - 15])
                    if (i == 29) x = x xor SHA256_S0_ADJ
                    v += x
                }
                w[i] = v
            }
            w[30] = s1(w[28]) + w[23] + s0(w[15]) + w[14] + SHA256_ADJ - SHA256_K[14]
            expandSchedule(w, 31)
            val work = sha256Rounds(SHA256_STATE, w, 14)
            return IntArray(8) { SHA256_INITIAL[it] + work[it] }
        }

        private fun sha256Custom(data: ByteArray): ByteArray {
            val totalLen = 57 + data.size
            val padZeros = ((55 - totalLen) % 64 + 64) % 64
            val rem = data.size - 7
            val padded = ByteArray(rem + 1 + padZeros + 8)
            System.arraycopy(data, 7, padded, 0, rem)
            padded[rem] = 0x80.toByte()
            val bitLen = totalLen.toLong() * 8L
            for (b in 0 until 8) {
                padded[padded.size - 8 + b] = ((bitLen ushr (56 - b * 8)) and 0xFFL).toByte()
            }
            var state = sha256Init(data)
            var off = 0
            while (off + 64 <= padded.size) {
                val w = IntArray(64)
                for (i in 0 until 16) {
                    val p = off + i * 4
                    w[i] = ((padded[p].toInt() and 0xFF) shl 24) or
                        ((padded[p + 1].toInt() and 0xFF) shl 16) or
                        ((padded[p + 2].toInt() and 0xFF) shl 8) or
                        (padded[p + 3].toInt() and 0xFF)
                }
                expandSchedule(w, 16)
                val work = sha256Rounds(state, w, 0)
                for (i in 0 until 8) state[i] += work[i]
                off += 64
            }
            val out = ByteArray(32)
            for (i in 0 until 8) {
                out[i * 4] = ((state[i] ushr 24) and 0xFF).toByte()
                out[i * 4 + 1] = ((state[i] ushr 16) and 0xFF).toByte()
                out[i * 4 + 2] = ((state[i] ushr 8) and 0xFF).toByte()
                out[i * 4 + 3] = (state[i] and 0xFF).toByte()
            }
            return out
        }

        private fun le32(b: ByteArray, off: Int): Int =
            (b[off].toInt() and 0xFF) or
                ((b[off + 1].toInt() and 0xFF) shl 8) or
                ((b[off + 2].toInt() and 0xFF) shl 16) or
                ((b[off + 3].toInt() and 0xFF) shl 24)

        private fun cs64Digest(data: ByteArray, digest: ByteArray): Pair<Int, Int> {
            val keyA = le32(digest, 0) or 1
            val keyB = le32(digest, 4) or 1
            val f0 = keyA * CS64_FACTOR
            val f1 = keyB * CS64_FACTOR

            val terms = ArrayList<Int>(36)
            val offsets = ArrayList<Int>(36)
            for (i in 0 until 14) {
                terms.add(CS64_COEFF[i * 2] * if (i % 2 == 0) f0 else f1)
                offsets.add(CS64_COEFF[i * 2 + 1])
            }
            val prefixed = ByteArray(data.size + 1)
            System.arraycopy(data, 0, prefixed, 1, data.size)
            val pad = (4 - (prefixed.size % 4)) % 4
            val padded = ByteArray(prefixed.size + pad)
            System.arraycopy(prefixed, 0, padded, 0, prefixed.size)
            val words = ArrayList<Int>((padded.size / 4) + 1)
            var idx = 0
            while (idx < padded.size) {
                words.add(le32(padded, idx))
                idx += 4
            }
            if (words.size % 2 == 1) words.add(0)

            for (i in words.indices) {
                val word = words[i]
                var term = word * if (i % 2 == 0) keyA else keyB
                var off = rol16(word) * if (i % 2 == 0) 0xEF0569FB.toInt() else 0xC31713DB.toInt()
                if (i == 0) {
                    term += CS64_ADJ0 * f0
                    off += CS64_ADJ1
                }
                terms.add(term)
                offsets.add(off)
            }

            var swapAcc = 0; var swapLast = 0; var st = 0; var acc = 0
            var i = 0
            while (i < terms.size) {
                val x = terms[i]; val y = terms[i + 1]
                var t = rol16(offsets[i] + x)
                var q = t * 0x76F50F34
                swapAcc += rol16(q) * 0xC3EFEA97.toInt() + q

                t = rol16(offsets[i + 1] + y)
                q = t * 0x1881CE3C
                swapLast = rol16(q) * 0x35BD1EC9 + q
                swapAcc += swapLast

                st = st * keyA + x
                st = rol16(st) * 0xCF98B111.toInt()
                st = rol16(st) * 0x87085B9F.toInt()
                st = rol16(st) * 0x12CEB96D
                st = rol16(st) * 0x257E1D83
                acc += st

                t = st * keyB + y
                t = rol16(t) * 0xA27416F5.toInt()
                t = rol16(t) * 0xD38396FF.toInt()
                st = rol16(rol16(t) * 0x7C932B89) * 0xBFA49F69.toInt()
                acc += st
                i += 2
            }
            return Pair(swapLast xor st, swapAcc xor acc)
        }

        private fun toHexUpper(bytes: ByteArray): String =
            bytes.joinToString("") { "%02X".format(it) }

        fun generateSecMsGecV2(): String {
            val unixSec = System.currentTimeMillis() / 1000.0
            var ticks = unixSec + WIN_EPOCH
            ticks -= (ticks % 300.0)
            ticks *= 1e9 / 100.0
            val payload = String.format(Locale.US, "%.0f%s", ticks, TRUSTED_CLIENT_TOKEN)
            val data = payload.toByteArray(Charsets.UTF_8)
            val digest = sha256Custom(data)
            val (c0, c1) = cs64Digest(data, digest)
            val csBytes = byteArrayOf(
                (c0 and 0xFF).toByte(),
                ((c0 ushr 8) and 0xFF).toByte(),
                ((c0 ushr 16) and 0xFF).toByte(),
                ((c0 ushr 24) and 0xFF).toByte(),
                (c1 and 0xFF).toByte(),
                ((c1 ushr 8) and 0xFF).toByte(),
                ((c1 ushr 16) and 0xFF).toByte(),
                ((c1 ushr 24) and 0xFF).toByte(),
            )
            return "${toHexUpper(csBytes)}-${toHexUpper(digest)}"
        }
    }

    fun speak(
        text: String,
        engine: String = "edge_tts",
        voice: String = "zh-CN-XiaoxiaoNeural",
        baseUrl: String = "",
        apiKey: String = "",
        model: String = "",
        onError: ((String) -> Unit)? = null,
    ) {
        val clean = text.trim()
        if (clean.isEmpty()) return
        val now = System.currentTimeMillis()
        if (clean == lastSpokenText && now - lastSpokenAtMs < 3500L) {
            return
        }
        lastSpokenText = clean
        lastSpokenAtMs = now
        executor.execute {
            onSpeakingChanged?.invoke(true)
            acquireDuckFocus()
            try {
                when (engine.trim()) {
                    "custom_api" -> {
                        val mp3 = synthesizeCustomTts(clean, baseUrl, apiKey, model, voice)
                        playAudioBytesBlocking(mp3)
                    }
                    "system" -> {
                        speakSystemBlocking(clean)
                    }
                    else -> {
                        val v = if (voice.contains('-')) voice else "zh-CN-XiaoxiaoNeural"
                        val mp3 = synthesizeEdgeTts(clean, v)
                        playAudioBytesBlocking(mp3)
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "TTS ($engine/$voice) failed: ${e.message}")
                onError?.invoke(e.message ?: "播报失败")
                if (engine.trim() != "system") {
                    try {
                        speakSystemBlocking(clean)
                    } catch (_: Exception) {
                    }
                }
            } finally {
                releaseDuckFocus()
                onSpeakingChanged?.invoke(false)
            }
        }
    }

    fun stop() {
        try {
            mediaPlayer?.stop()
            mediaPlayer?.release()
        } catch (_: Exception) {
        }
        mediaPlayer = null
        try {
            sysTts?.stop()
        } catch (_: Exception) {
        }
    }

    fun shutdown() {
        stop()
        try {
            sysTts?.shutdown()
        } catch (_: Exception) {
        }
        sysTts = null
        executor.shutdownNow()
    }

    private fun escapeXml(s: String): String = s
        .replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace("\"", "&quot;")
        .replace("'", "&apos;")

    private fun synthesizeEdgeTts(text: String, voice: String): ByteArray {
        val connId = UUID.randomUUID().toString().replace("-", "").uppercase(Locale.US)
        val secGec = generateSecMsGecV2()
        val url = "wss://speech.platform.bing.com/consumer/speech/synthesize/readaloud/edge/v1" +
            "?TrustedClientToken=$TRUSTED_CLIENT_TOKEN" +
            "&Sec-MS-GEC=$secGec" +
            "&Sec-MS-GEC-Version=$SEC_MS_GEC_VERSION" +
            "&ConnectionId=$connId"

        val req = Request.Builder()
            .url(url)
            .header("Pragma", "no-cache")
            .header("Cache-Control", "no-cache")
            .header("Origin", "chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold")
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/$CHROMIUM_MAJOR.0.0.0 Safari/537.36 Edg/$CHROMIUM_MAJOR.0.0.0",
            )
            .build()

        val mp3Out = ByteArrayOutputStream()
        val latch = CountDownLatch(1)
        var errMsg: String? = null

        val ws = http.newWebSocket(req, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                val cfgMsg = "X-Timestamp:Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)\r\n" +
                    "Content-Type:application/json; charset=utf-8\r\n" +
                    "Path:speech.config\r\n\r\n" +
                    """{"context":{"synthesis":{"audio":{"metadataoptions":{"sentenceBoundaryEnabled":"false","wordBoundaryEnabled":"false"},"outputFormat":"audio-24khz-48kbitrate-mono-mp3"}}}}"""
                webSocket.send(cfgMsg)

                val reqId = UUID.randomUUID().toString().replace("-", "").uppercase(Locale.US)
                val ssml = "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='en-US'>" +
                    "<voice name='${escapeXml(voice)}'><prosody pitch='+0Hz' rate='+0%' volume='+0%'>${escapeXml(text)}</prosody></voice></speak>"
                val ssmlMsg = "X-RequestId:$reqId\r\n" +
                    "Content-Type:application/ssml+xml\r\n" +
                    "X-Timestamp:Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)Z\r\n" +
                    "Path:ssml\r\n\r\n$ssml"
                webSocket.send(ssmlMsg)
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                if (text.contains("Path:turn.end")) {
                    webSocket.close(1000, "done")
                    latch.countDown()
                }
            }

            override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                val arr = bytes.toByteArray()
                if (arr.size < 2) return
                val hdrLen = ((arr[0].toInt() and 0xFF) shl 8) or (arr[1].toInt() and 0xFF)
                val bodyStart = 2 + hdrLen
                if (bodyStart < arr.size) {
                    val hdr = String(arr, 2, hdrLen.coerceAtMost(arr.size - 2), Charsets.UTF_8)
                    if (hdr.contains("Path:audio")) {
                        mp3Out.write(arr, bodyStart, arr.size - bodyStart)
                    }
                }
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                errMsg = "${t.message} (HTTP ${response?.code ?: 0})"
                latch.countDown()
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                latch.countDown()
            }
        })

        val ok = latch.await(18, TimeUnit.SECONDS)
        if (!ok) {
            ws.cancel()
            throw RuntimeException("Edge-TTS 超时")
        }
        if (errMsg != null && mp3Out.size() == 0) {
            throw RuntimeException(errMsg)
        }
        val bytes = mp3Out.toByteArray()
        if (bytes.size < 128) throw RuntimeException("Edge-TTS 未返回音频")
        return bytes
    }

    private fun synthesizeCustomTts(
        text: String,
        baseUrl: String,
        apiKey: String,
        model: String,
        voice: String,
    ): ByteArray {
        val raw = baseUrl.trim().trimEnd('/')
        if (raw.isEmpty()) throw RuntimeException("未填写自定义语音接口地址")
        val endpoint = when {
            raw.endsWith("/audio/speech") -> raw
            raw.endsWith("/v1") -> "$raw/audio/speech"
            else -> "$raw/v1/audio/speech"
        }
        val bodyJson = JSONObject().apply {
            put("model", model.trim().ifEmpty { "tts-1" })
            put("input", text)
            put("voice", voice.trim().ifEmpty { "alloy" })
            put("response_format", "mp3")
        }.toString()

        val rb = Request.Builder()
            .url(endpoint)
            .post(bodyJson.toRequestBody("application/json; charset=utf-8".toMediaType()))
        if (apiKey.trim().isNotEmpty()) {
            rb.header("Authorization", "Bearer ${apiKey.trim()}")
        }
        http.newCall(rb.build()).execute().use { resp ->
            if (!resp.isSuccessful) {
                throw RuntimeException("自定义语音接口返回 HTTP ${resp.code}")
            }
            val bytes = resp.body?.bytes() ?: ByteArray(0)
            if (bytes.size < 128) throw RuntimeException("自定义语音接口未返回有效音频")
            return bytes
        }
    }

    private fun playAudioBytesBlocking(audioBytes: ByteArray) {
        val tmp = File(context.cacheDir, "xj_tts_${System.currentTimeMillis()}.mp3")
        tmp.writeBytes(audioBytes)
        val latch = CountDownLatch(1)
        try {
            stop()
            val mp = MediaPlayer().apply {
                setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build(),
                )
                setDataSource(tmp.absolutePath)
                setOnCompletionListener { latch.countDown() }
                setOnErrorListener { _, _, _ -> latch.countDown(); true }
                prepare()
                start()
            }
            mediaPlayer = mp
            latch.await(45, TimeUnit.SECONDS)
        } finally {
            try {
                mediaPlayer?.release()
            } catch (_: Exception) {
            }
            mediaPlayer = null
            tmp.delete()
        }
    }

    private fun ensureSysTts() {
        if (sysTts != null) return
        val latch = CountDownLatch(1)
        sysTts = TextToSpeech(context.applicationContext) { status ->
            if (status == TextToSpeech.SUCCESS) {
                sysTts?.language = Locale.SIMPLIFIED_CHINESE
                sysTtsReady = true
            }
            latch.countDown()
        }
        latch.await(3, TimeUnit.SECONDS)
    }

    private fun speakSystemBlocking(text: String) {
        ensureSysTts()
        if (!sysTtsReady) return
        val tts = sysTts ?: return
        val uttId = "xj_sys_${System.currentTimeMillis()}"
        val latch = CountDownLatch(1)
        tts.setOnUtteranceProgressListener(object : android.speech.tts.UtteranceProgressListener() {
            override fun onStart(utteranceId: String?) {}
            override fun onDone(utteranceId: String?) {
                if (utteranceId == uttId) latch.countDown()
            }
            @Deprecated("Deprecated in Java")
            override fun onError(utteranceId: String?) {
                if (utteranceId == uttId) latch.countDown()
            }
            override fun onError(utteranceId: String?, errorCode: Int) {
                if (utteranceId == uttId) latch.countDown()
            }
            override fun onStop(utteranceId: String?, interrupted: Boolean) {
                if (utteranceId == uttId) latch.countDown()
            }
        })
        tts.speak(text, TextToSpeech.QUEUE_FLUSH, null, uttId)
        val timeoutMs = (text.length.toLong() * 450L).coerceIn(10_000L, 45_000L)
        latch.await(timeoutMs, TimeUnit.MILLISECONDS)
    }
}
