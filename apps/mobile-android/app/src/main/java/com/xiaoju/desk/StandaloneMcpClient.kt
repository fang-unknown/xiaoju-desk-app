package com.xiaoju.desk

import android.util.Log
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.TimeUnit

/**
 * Lightweight native HTTP / Streamable-HTTP MCP (JSON-RPC 2.0) client + Desktop config sync fetcher.
 * Runs via OkHttp to bypass WebView CORS restrictions on LAN services (e.g. Home Assistant /api/mcp).
 */
class StandaloneMcpClient {
    private val http = SharedHttp.client.newBuilder()
        .callTimeout(10, TimeUnit.SECONDS)
        .build()
    private val directHttp = SharedHttp.directClient.newBuilder()
        .connectTimeout(4, TimeUnit.SECONDS)
        .readTimeout(4, TimeUnit.SECONDS)
        .callTimeout(6, TimeUnit.SECONDS)
        .build()
    @Volatile private var cachedLocalCity: String = ""
    @Volatile private var cachedLocalCityAtMs: Long = 0L

    companion object {
        private const val TAG = "StandaloneMcp"
        private val JSON_MEDIA = "application/json; charset=utf-8".toMediaType()
    }

    fun fetchDesktopSyncConfig(baseUrl: String, lanToken: String = ""): String {
        val clean = baseUrl.trim().trimEnd('/')
        if (clean.isEmpty()) return """{"ok":false,"error":"未找到桌面端地址"}"""
        val url = if (clean.startsWith("http://") || clean.startsWith("https://")) {
            "$clean/api/mobile_sync_config"
        } else {
            "http://$clean/api/mobile_sync_config"
        }
        return try {
            val rb = Request.Builder().url(url).get()
            val tok = lanToken.trim()
            if (tok.isNotEmpty()) rb.header("X-XiaoJu-Token", tok)
            val req = rb.build()
            http.newCall(req).execute().use { resp ->
                val body = resp.body?.string().orEmpty()
                if (!resp.isSuccessful || body.isBlank()) {
                    JSONObject().put("ok", false).put("error", "桌面端返回 HTTP ${resp.code}").toString()
                } else {
                    body
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "fetchDesktopSyncConfig failed: $url", e)
            JSONObject().put("ok", false).put("error", e.message ?: "连接桌面端失败").toString()
        }
    }

    private fun parseJsonOrSse(raw: String): JSONObject? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        if (trimmed.startsWith("{")) {
            return try { JSONObject(trimmed) } catch (_: Exception) { null }
        }
        var lastObj: JSONObject? = null
        for (line in trimmed.lines()) {
            val l = line.trim()
            if (l.startsWith("data:")) {
                val payload = l.removePrefix("data:").trim()
                if (payload.startsWith("{")) {
                    try { lastObj = JSONObject(payload) } catch (_: Exception) {}
                }
            }
        }
        return lastObj
    }

    private fun postRpc(
        url: String,
        headers: JSONObject?,
        sessionId: String?,
        bodyObj: JSONObject,
    ): Pair<JSONObject?, String?> {
        val rb = Request.Builder()
            .url(url)
            .post(bodyObj.toString().toRequestBody(JSON_MEDIA))
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
        if (!sessionId.isNullOrBlank()) {
            rb.header("Mcp-Session-Id", sessionId)
        }
        if (headers != null) {
            val keys = headers.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                val v = headers.optString(k, "")
                if (k.isNotBlank() && v.isNotBlank()) rb.header(k, v)
            }
        }
        http.newCall(rb.build()).execute().use { resp ->
            val newSid = resp.header("Mcp-Session-Id") ?: resp.header("mcp-session-id") ?: sessionId
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                throw RuntimeException("MCP HTTP ${resp.code}")
            }
            val reply = parseJsonOrSse(raw)
            if (raw.isNotBlank() && reply == null) error("MCP 响应格式无效")
            if (reply?.has("error") == true) {
                error(reply.optJSONObject("error")?.optString("message") ?: "MCP 请求失败")
            }
            if (bodyObj.has("id")) {
                check(reply != null && reply.optJSONObject("result") != null) { "MCP 未返回有效结果" }
                check(reply.optInt("id", -1) == bodyObj.getInt("id")) { "MCP 响应编号不匹配" }
            }
            return reply to newSid
        }
    }

    private fun initSession(url: String, headers: JSONObject?): String? {
        val initReq = JSONObject()
            .put("jsonrpc", "2.0")
            .put("id", 1)
            .put("method", "initialize")
            .put(
                "params",
                JSONObject()
                    .put("protocolVersion", "2024-11-05")
                    .put("capabilities", JSONObject())
                    .put("clientInfo", JSONObject().put("name", "XiaoJuMobile").put("version", BuildConfig.VERSION_NAME)),
            )
        val (_, sid) = postRpc(url, headers, null, initReq)
        val notif = JSONObject()
            .put("jsonrpc", "2.0")
            .put("method", "notifications/initialized")
        // An empty 202 is valid. A transport or JSON-RPC error stops the session.
        return postRpc(url, headers, sid, notif).second
    }

    fun fetchToolsForServers(serversJson: String): String {
        val out = JSONArray()
        val servers = try { JSONArray(serversJson) } catch (_: Exception) { JSONArray() }
        for (i in 0 until servers.length()) {
            val srv = servers.optJSONObject(i) ?: continue
            if (!srv.optBoolean("enabled", true)) continue
            val name = srv.optString("name", "mcp_$i").trim()
            val url = srv.optString("url", "").trim()
            if (url.isEmpty()) continue
            val headers = srv.optJSONObject("headers")
            try {
                val sid = initSession(url, headers)
                val listReq = JSONObject()
                    .put("jsonrpc", "2.0")
                    .put("id", 2)
                    .put("method", "tools/list")
                    .put("params", JSONObject())
                val (resp, _) = postRpc(url, headers, sid, listReq)
                val tools = resp?.optJSONObject("result")?.optJSONArray("tools") ?: continue
                for (j in 0 until tools.length()) {
                    val t = tools.optJSONObject(j) ?: continue
                    val tName = t.optString("name", "").trim()
                    if (tName.isEmpty()) continue
                    val desc = t.optString("description", "")
                    val schema = t.optJSONObject("inputSchema")
                        ?: JSONObject().put("type", "object").put("properties", JSONObject())
                    out.put(
                        JSONObject()
                            .put("serverName", name)
                            .put("url", url)
                            .put("headers", headers ?: JSONObject())
                            .put("toolName", tName)
                            .put("description", desc)
                            .put("parameters", schema),
                    )
                }
            } catch (e: Exception) {
                Log.w(TAG, "MCP tools/list failed: ${e.javaClass.simpleName}")
            }
        }
        return out.toString()
    }

    fun callTool(serverJson: String, toolName: String, argsJson: String): String {
        return try {
            val srv = JSONObject(serverJson)
            check(srv.optBoolean("enabled", true)) { "MCP 服务已停用" }
            val url = srv.optString("url", "").trim()
            val headers = srv.optJSONObject("headers")
            val args = try {
                if (argsJson.isBlank()) JSONObject() else JSONObject(argsJson)
            } catch (_: Exception) {
                JSONObject()
            }
            val sid = initSession(url, headers)
            val callReq = JSONObject()
                .put("jsonrpc", "2.0")
                .put("id", 3)
                .put("method", "tools/call")
                .put(
                    "params",
                    JSONObject()
                        .put("name", toolName)
                        .put("arguments", args),
                )
            val (resp, _) = postRpc(url, headers, sid, callReq)
            val result = checkNotNull(resp).getJSONObject("result")
            val content = result.optJSONArray("content")
            val sb = StringBuilder()
            if (content != null) {
                for (i in 0 until content.length()) {
                    val c = content.optJSONObject(i) ?: continue
                    val txt = c.optString("text", "")
                    if (txt.isNotBlank()) {
                        if (sb.isNotEmpty()) sb.append("\n")
                        sb.append(txt)
                    }
                }
            }
            val text = sb.toString().ifBlank { result.toString() }
            val ok = !result.optBoolean("isError", false)
            JSONObject().put("ok", ok).put(if (ok) "text" else "error", text).toString()
        } catch (e: Exception) {
            Log.w(TAG, "MCP tools/call failed: ${e.javaClass.simpleName}")
            JSONObject().put("ok", false).put("error", e.message ?: "工具调用失败").toString()
        }
    }

    private fun extractXmlTag(block: String, tag: String): String {
        val open = "<$tag>"
        val close = "</$tag>"
        val s = block.indexOf(open)
        if (s < 0) return ""
        val e = block.indexOf(close, s + open.length)
        if (e < 0) return ""
        return block.substring(s + open.length, e)
            .replace("<![CDATA[", "").replace("]]>", "")
            .replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
            .replace("&quot;", "\"").replace("&#39;", "'")
            .replace(Regex("<[^>]+>"), "")
            .trim()
    }

    private fun fetchBaiduHotNews(): JSONArray {
        val out = JSONArray()
        try {
            val req = Request.Builder()
                .url("https://top.baidu.com/api/board?platform=wise&tab=realtime")
                .header("User-Agent", "Mozilla/5.0")
                .get()
                .build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return out
                val raw = resp.body?.string().orEmpty()
                val root = JSONObject(raw)
                val cards = root.optJSONObject("data")?.optJSONArray("cards") ?: return out
                val items = cards.optJSONObject(0)
                    ?.optJSONArray("content")
                    ?.optJSONObject(0)
                    ?.optJSONArray("content") ?: return out
                for (i in 0 until items.length().coerceAtMost(6)) {
                    val it = items.optJSONObject(i) ?: continue
                    val title = it.optString("word", "").trim()
                    val desc = it.optString("desc", "").trim()
                    if (title.isNotEmpty()) {
                        out.put(JSONObject().put("title", title).put("snippet", desc.take(140)))
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "fetchBaiduHotNews failed: ${e.message}")
        }
        return out
    }

    private fun fetchToutiaoHotNews(): JSONArray {
        val out = JSONArray()
        try {
            val req = Request.Builder()
                .url("https://www.toutiao.com/hot-event/hot-board/?origin=toutiao_pc")
                .header("User-Agent", "Mozilla/5.0")
                .get()
                .build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return out
                val raw = resp.body?.string().orEmpty()
                val arr = JSONObject(raw).optJSONArray("data") ?: return out
                for (i in 0 until arr.length().coerceAtMost(6)) {
                    val it = arr.optJSONObject(i) ?: continue
                    val title = it.optString("Title", "").trim()
                    if (title.isNotEmpty()) {
                        out.put(JSONObject().put("title", title).put("snippet", ""))
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "fetchToutiaoHotNews failed: ${e.message}")
        }
        return out
    }

    private fun searchWikipediaZh(query: String): JSONArray {
        val out = JSONArray()
        try {
            val encoded = java.net.URLEncoder.encode(query, "UTF-8")
            val url = "https://zh.wikipedia.org/w/api.php?action=query&list=search&srlimit=4&format=json&utf8=1&srsearch=$encoded"
            val req = Request.Builder()
                .url(url)
                .header("User-Agent", "XiaoJuDesk/1.0")
                .get()
                .build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return out
                val arr = JSONObject(resp.body?.string().orEmpty())
                    .optJSONObject("query")
                    ?.optJSONArray("search") ?: return out
                for (i in 0 until arr.length()) {
                    val it = arr.optJSONObject(i) ?: continue
                    val title = it.optString("title", "").trim()
                    val snippet = it.optString("snippet", "")
                        .replace(Regex("<[^>]+>"), "")
                        .replace("&quot;", "\"").replace("&amp;", "&")
                        .trim()
                    if (title.isNotEmpty()) {
                        out.put(JSONObject().put("title", title).put("snippet", snippet.take(160)))
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "searchWikipediaZh failed: ${e.message}")
        }
        return out
    }

    private fun fetchThePaperNews(query: String): JSONArray {
        val out = JSONArray()
        try {
            val payload = JSONObject()
                .put("word", query)
                .put("pageNum", 1)
                .put("pageSize", 5)
                .put("orderType", 3)
                .toString()
            val req = Request.Builder()
                .url("https://api.thepaper.cn/search/web/news")
                .header("User-Agent", "Mozilla/5.0")
                .post(payload.toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return out
                val list = JSONObject(resp.body?.string().orEmpty())
                    .optJSONObject("data")
                    ?.optJSONArray("list") ?: return out
                for (i in 0 until list.length().coerceAtMost(5)) {
                    val it = list.optJSONObject(i) ?: continue
                    val title = it.optString("name", "").replace(Regex("<[^>]+>"), "").trim()
                    val summary = it.optString("summary", "").replace(Regex("<[^>]+>"), "").trim()
                    val pubTime = it.optString("pubTime", "").trim()
                    if (title.isNotEmpty()) {
                        val snip = if (pubTime.isNotEmpty() && summary.isNotEmpty()) "[$pubTime] $summary" else summary
                        out.put(JSONObject().put("title", title).put("snippet", snip.take(220)))
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "fetchThePaperNews failed: ${e.message}")
        }
        return out
    }

    private fun extractSpecificTopic(query: String): String {
        var s = query.trim()
        val fillers = listOf(
            "帮我查一下", "帮我查", "查一下", "搜索一下", "查一查", "了解一下", "告诉我",
            "具体内容", "详细内容", "怎么回事", "什么情况", "最新消息", "今日新闻", "今天新闻",
            "最新新闻", "实时新闻", "热点新闻", "头条新闻", "新闻内容", "新闻详情",
            "今天", "今日", "最新", "实时", "热点", "热搜", "头条", "新闻", "资讯", "大事", "时事",
            "有什么", "有哪些", "展开讲讲", "说说", "讲讲", "具体", "详情", "内容", "一下", "的"
        )
        for (f in fillers) s = s.replace(f, " ")
        return s.replace(Regex("\\s+"), " ").trim()
    }

    fun webSearch(query: String): String {
        val q = query.trim()
        if (q.isEmpty()) return """{"ok":false,"error":"搜索关键词为空"}"""
        val isNews = Regex("新闻|头条|热点|热搜|资讯|大事|时事|今日|今天|最新").containsMatchIn(q)
        val topic = extractSpecificTopic(q)
        if (isNews && topic.length < 2) {
            var res = fetchBaiduHotNews()
            if (res.length() == 0) res = fetchToutiaoHotNews()
            if (res.length() > 0) {
                return JSONObject().put("ok", true).put("query", q).put("source", "实时热榜").put("results", res).toString()
            }
        }
        val searchQ = topic.ifEmpty { q }
        val paperRes = fetchThePaperNews(searchQ)
        if (paperRes.length() > 0) {
            return JSONObject().put("ok", true).put("query", q).put("source", "实时新闻搜索").put("results", paperRes).toString()
        }
        val wikiRes = searchWikipediaZh(searchQ)
        if (wikiRes.length() > 0) {
            return JSONObject().put("ok", true).put("query", q).put("source", "维基百科").put("results", wikiRes).toString()
        }
        if (isNews) {
            val hotFallback = fetchBaiduHotNews()
            if (hotFallback.length() > 0) {
                return JSONObject().put("ok", true).put("query", q).put("source", "实时热榜").put("results", hotFallback).toString()
            }
        }
        return JSONObject().put("ok", false).put("error", "暂未查到相关实时结果").toString()
    }

    /**
     * Detect the real local city via CN-direct domestic IP endpoints so rule-based proxies/VPNs
     * never mislocate weather to an overseas proxy exit node (e.g. California).
     */
    private fun detectRealLocalCity(): String {
        val now = System.currentTimeMillis()
        if (cachedLocalCity.isNotEmpty() && now - cachedLocalCityAtMs < 30 * 60 * 1000L) {
            return cachedLocalCity
        }
        // 1. Primary: myip.ipip.net/json (domestic CN-direct)
        try {
            val req = Request.Builder()
                .url("https://myip.ipip.net/json")
                .header("User-Agent", "curl/8.0")
                .get()
                .build()
            directHttp.newCall(req).execute().use { resp ->
                if (resp.isSuccessful) {
                    val raw = resp.body?.string().orEmpty().trim()
                    if (raw.startsWith("{")) {
                        val locs = JSONObject(raw).optJSONObject("data")?.optJSONArray("location")
                        val city = locs?.optString(2, "")?.trim().orEmpty()
                            .ifBlank { locs?.optString(1, "")?.trim().orEmpty() }
                        if (city.isNotEmpty()) {
                            cachedLocalCity = city
                            cachedLocalCityAtMs = now
                            return city
                        }
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "detectRealLocalCity ipip failed: ${e.message}")
        }
        // 2. Fallback: whois.pconline.com.cn (domestic CN-direct)
        try {
            val req = Request.Builder()
                .url("https://whois.pconline.com.cn/ipJson.jsp?json=true")
                .header("User-Agent", "Mozilla/5.0")
                .get()
                .build()
            directHttp.newCall(req).execute().use { resp ->
                if (resp.isSuccessful) {
                    val raw = resp.body?.string().orEmpty().trim()
                    val start = raw.indexOf('{')
                    val end = raw.lastIndexOf('}')
                    if (start >= 0 && end > start) {
                        val j = JSONObject(raw.substring(start, end + 1))
                        val city = j.optString("city", "").trim()
                            .ifBlank { j.optString("pro", "").trim() }
                            .removeSuffix("市")
                            .removeSuffix("省")
                        if (city.isNotEmpty()) {
                            cachedLocalCity = city
                            cachedLocalCityAtMs = now
                            return city
                        }
                    }
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "detectRealLocalCity pconline failed: ${e.message}")
        }
        return cachedLocalCity
    }

    fun getWeather(city: String): String {
        val rawCity = city.trim()
        val isLocalPlaceholder = rawCity.isEmpty() || rawCity.lowercase() in setOf(
            "本地", "当地", "当前", "当前城市", "这里", "我这里", "我这", "local", "current", "here"
        )
        val c = if (isLocalPlaceholder) detectRealLocalCity() else rawCity
        return try {
            val path = if (c.isEmpty()) "" else java.net.URLEncoder.encode(c, "UTF-8").replace("+", "%20")
            val url = "https://wttr.in/$path?format=j1&lang=zh"
            val req = Request.Builder()
                .url(url)
                .header("User-Agent", "curl/8.0")
                .get()
                .build()
            http.newCall(req).execute().use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful || !raw.trim().startsWith("{")) {
                    return webSearch("${c.ifEmpty { "本地" }} 今天天气")
                }
                val j = JSONObject(raw)
                val cur = j.optJSONArray("current_condition")?.optJSONObject(0)
                val area = j.optJSONArray("nearest_area")?.optJSONObject(0)
                    ?.optJSONArray("areaName")?.optJSONObject(0)?.optString("value", c) ?: c
                val temp = cur?.optString("temp_C", "") ?: ""
                val feels = cur?.optString("FeelsLikeC", "") ?: ""
                val hum = cur?.optString("humidity", "") ?: ""
                val desc = cur?.optJSONArray("lang_zh")?.optJSONObject(0)?.optString("value", "")
                    ?.ifBlank { cur.optJSONArray("weatherDesc")?.optJSONObject(0)?.optString("value", "") }
                    .orEmpty()
                JSONObject()
                    .put("ok", true)
                    .put("city", if (c.isNotEmpty()) c else area)
                    .put("temp_c", temp)
                    .put("feels_like_c", feels)
                    .put("humidity", hum)
                    .put("condition", desc)
                    .toString()
            }
        } catch (e: Exception) {
            Log.w(TAG, "getWeather failed: ${e.message}")
            webSearch("${c.ifEmpty { "本地" }} 今天天气")
        }
    }
}
