#!/usr/bin/env python3
"""XiaoJu Desk real-time offline voice daemon (macOS).

Captures 16kHz mono PCM from the default macOS microphone via ffmpeg avfoundation,
converts arbitrary Chinese wake words to WenetSpeech tone-marked pinyin offline
using macOS CoreFoundation (CFStringTransform), runs sherpa-onnx KeywordSpotter,
records speech with adaptive energy VAD, transcribes offline with SenseVoice,
and dispatches to the local XiaoJu Desk HTTP server with a follow-up window.
"""

from __future__ import annotations

import argparse
import ctypes
import glob
import http.client
import json
import math
import os
import shutil
import signal
import struct
import subprocess
import sys
import threading

SAMPLE_RATE = 16000
CHUNK_SAMPLES = 1600  # 100ms
CHUNK_BYTES = CHUNK_SAMPLES * 2

INITIALS = (
    "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l",
    "g", "k", "h", "j", "q", "x", "r", "z", "c", "s", "y", "w",
)

STOP_REQUESTED = False


def _on_signal(_signum, _frame):
    global STOP_REQUESTED
    STOP_REQUESTED = True


signal.signal(signal.SIGTERM, _on_signal)
signal.signal(signal.SIGINT, _on_signal)


def log(msg: str):
    sys.stderr.write(f"[voice_daemon] {msg}\n")
    sys.stderr.flush()


def find_file(root: str, patterns: list[str]) -> str:
    if not os.path.isdir(root):
        return ""
    for pat in patterns:
        hits = sorted(glob.glob(os.path.join(root, pat)))
        if hits:
            return hits[0]
        hits = sorted(glob.glob(os.path.join(root, "*", pat)))
        if hits:
            return hits[0]
    return ""


def load_tokens(tokens_path: str) -> set[str]:
    tokens: set[str] = set()
    with open(tokens_path, "r", encoding="utf-8") as f:
        for line in f:
            parts = line.strip().split()
            if parts:
                tokens.add(parts[0])
    return tokens


def mandarin_to_pinyin_tones(text: str) -> list[str]:
    cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
    cf.CFStringCreateWithCString.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_uint32]
    cf.CFStringCreateWithCString.restype = ctypes.c_void_p
    cf.CFStringCreateMutableCopy.argtypes = [ctypes.c_void_p, ctypes.c_long, ctypes.c_void_p]
    cf.CFStringCreateMutableCopy.restype = ctypes.c_void_p
    cf.CFStringTransform.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_bool]
    cf.CFStringTransform.restype = ctypes.c_bool
    cf.CFStringGetCString.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_long, ctypes.c_uint32]
    cf.CFStringGetCString.restype = ctypes.c_bool
    cf.CFRelease.argtypes = [ctypes.c_void_p]

    k_utf8 = 0x08000100
    k_mandarin_latin = ctypes.c_void_p.in_dll(cf, "kCFStringTransformMandarinLatin")

    s = cf.CFStringCreateWithCString(None, text.encode("utf-8"), k_utf8)
    m = cf.CFStringCreateMutableCopy(None, 0, s)
    cf.CFStringTransform(m, None, k_mandarin_latin, False)
    buf = ctypes.create_string_buffer(4096)
    cf.CFStringGetCString(m, buf, 4096, k_utf8)
    cf.CFRelease(m)
    cf.CFRelease(s)
    return buf.value.decode("utf-8").strip().lower().split()


def split_syllable(syl: str, tokens: set[str]) -> list[str]:
    cleaned = "".join(ch for ch in syl if ch.isalpha())
    if not cleaned:
        return []
    if cleaned in tokens:
        return [cleaned]
    for ini in INITIALS:
        if cleaned.startswith(ini) and len(cleaned) > len(ini):
            fin = cleaned[len(ini):]
            if ini in tokens and fin in tokens:
                return [ini, fin]
    return [cleaned]


def build_keywords_lines(wake_word_raw: str, tokens_path: str) -> list[str]:
    tokens = load_tokens(tokens_path)
    raw_items = []
    for sep in ("，", ",", "/", "|", "\n"):
        wake_word_raw = wake_word_raw.replace(sep, ",")
    for item in wake_word_raw.split(","):
        w = item.strip()
        if w and w not in raw_items:
            raw_items.append(w)
    if not raw_items:
        raw_items = ["小橘"]

    lines: list[str] = []
    for word in raw_items:
        pys = mandarin_to_pinyin_tones(word)
        toks: list[str] = []
        for p in pys:
            toks.extend(split_syllable(p, tokens))
        valid_toks = [t for t in toks if t in tokens]
        if valid_toks:
            lines.append(f"{' '.join(valid_toks)} @{word}")
    if not lines:
        lines.append("x iǎo j ú @小橘")
    return lines


def post_local_json(host: str, port: int, path: str, payload: dict, timeout: float = 30.0) -> dict:
    body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    conn = None
    try:
        conn = http.client.HTTPConnection(host, port, timeout=timeout)
        conn.request("POST", path, body=body, headers={"Content-Type": "application/json"})
        resp = conn.getresponse()
        raw = resp.read().decode("utf-8", errors="ignore").strip()
        if not raw:
            return {}
        try:
            return json.loads(raw)
        except Exception:
            return {"raw": raw, "status": resp.status}
    except Exception as e:
        log(f"POST http://{host}:{port}{path} failed: {e}")
        return {}
    finally:
        if conn is not None:
            try:
                conn.close()
            except Exception:
                pass


def set_phase(host: str, port: int, status: str, text: str = "", last_reply: str | None = None):
    payload: dict = {"status": status, "text": text}
    if last_reply is not None:
        payload["last_reply"] = last_reply
    post_local_json(host, port, "/api/voice/phase", payload, timeout=3.0)


def play_chime(sound_name: str = "Tink"):
    path = f"/System/Library/Sounds/{sound_name}.aiff"
    if os.path.isfile(path) and shutil.which("afplay"):
        try:
            subprocess.Popen(
                ["afplay", "-v", "0.75", path],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        except Exception:
            pass


def find_ffmpeg() -> str:
    for cand in ("/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", shutil.which("ffmpeg") or ""):
        if cand and os.path.isfile(cand):
            return cand
    return ""


def chunk_rms(samples: list[float]) -> float:
    if not samples:
        return 0.0
    s = 0.0
    for v in samples:
        s += v * v
    return math.sqrt(s / len(samples))


def read_chunk(proc: subprocess.Popen) -> list[float] | None:
    if proc.stdout is None:
        return None
    buf = bytearray()
    while len(buf) < CHUNK_BYTES:
        if STOP_REQUESTED:
            return None
        part = proc.stdout.read(CHUNK_BYTES - len(buf))
        if not part:
            return None
        buf.extend(part)
    ints = struct.unpack(f"<{CHUNK_SAMPLES}h", buf)
    return [v / 32768.0 for v in ints]


def flush_mic(proc: subprocess.Popen, duration_sec: float) -> float:
    chunks = max(1, int(duration_sec / 0.1))
    rms_vals: list[float] = []
    for _ in range(chunks):
        samples = read_chunk(proc)
        if samples is None:
            break
        rms_vals.append(chunk_rms(samples))
    if not rms_vals:
        return 0.0
    rms_vals.sort()
    return rms_vals[len(rms_vals) // 2]


def record_utterance(
    proc: subprocess.Popen,
    noise_floor: float,
    max_wait_sec: float = 4.5,
    max_record_sec: float = 8.0,
    silence_end_sec: float = 1.05,
) -> list[float]:
    """Wait for speech onset, then record until silence_end_sec of quiet."""
    threshold = max(0.014, min(0.08, noise_floor * 2.6 + 0.008))
    pre_roll: list[list[float]] = []
    captured: list[float] = []
    started = False
    waited = 0.0
    recorded = 0.0
    silent_dur = 0.0

    while not STOP_REQUESTED:
        samples = read_chunk(proc)
        if samples is None:
            return []
        rms = chunk_rms(samples)
        if not started:
            pre_roll.append(samples)
            if len(pre_roll) > 3:
                pre_roll.pop(0)
            if rms >= threshold:
                started = True
                for pr in pre_roll:
                    captured.extend(pr)
                recorded = len(pre_roll) * 0.1
                silent_dur = 0.0
            else:
                waited += 0.1
                if waited >= max_wait_sec:
                    return []
        else:
            captured.extend(samples)
            recorded += 0.1
            if rms < threshold * 0.72:
                silent_dur += 0.1
            else:
                silent_dur = 0.0
            if silent_dur >= silence_end_sec or recorded >= max_record_sec:
                break
    return captured


def clean_transcript(text: str, wake_words: list[str]) -> str:
    t = text.strip()
    for w in wake_words:
        if t.startswith(w):
            t = t[len(w):].lstrip(" ，,。！!？?、….")
    t = t.strip(" \t\r\n，,。！!？?、….~～-—")
    # Reject punctuation-only or noise-only ASR hallucinations (e.g. "。")
    has_content = any(
        ch.isalnum() or ("\u4e00" <= ch <= "\u9fff")
        for ch in t
    )
    if not has_content:
        return ""
    return t


def run_daemon(args):
    import sherpa_onnx

    models_dir = os.path.expanduser(args.models_dir)
    kws_dir = os.path.join(models_dir, "kws-wenetspeech-3.3m")
    asr_dir = os.path.join(models_dir, "asr-sense-voice-int8")

    kws_tokens = find_file(kws_dir, ["tokens.txt"])
    kws_encoder = find_file(kws_dir, ["encoder*.int8.onnx", "encoder*.onnx"])
    kws_decoder = find_file(kws_dir, ["decoder*.int8.onnx", "decoder*.onnx"])
    kws_joiner = find_file(kws_dir, ["joiner*.int8.onnx", "joiner*.onnx"])

    asr_tokens = find_file(asr_dir, ["tokens.txt"])
    asr_model = find_file(asr_dir, ["model.int8.onnx", "model.onnx"])

    host = args.host
    port = args.port
    if not all([kws_tokens, kws_encoder, kws_decoder, kws_joiner]):
        log(f"KWS model files incomplete in {kws_dir}")
        if not args.check_wake:
            set_phase(host, port, "error", "唤醒词模型文件不完整")
        sys.exit(2)

    kw_lines = build_keywords_lines(args.wake_word, kws_tokens)
    runtime_dir = os.path.expanduser("~/.xiaoju-desk/runtime")
    os.makedirs(runtime_dir, exist_ok=True)
    kw_file = os.path.join(runtime_dir, "keywords.txt")
    with open(kw_file, "w", encoding="utf-8") as f:
        for ln in kw_lines:
            f.write(ln + "\n")

    kws = sherpa_onnx.KeywordSpotter(
        tokens=kws_tokens,
        encoder=kws_encoder,
        decoder=kws_decoder,
        joiner=kws_joiner,
        num_threads=2,
        keywords_file=kw_file,
        keywords_score=1.8,
        keywords_threshold=0.18,
    )

    if args.check_wake:
        print("OK")
        for ln in kw_lines:
            print(ln)
        return

    if not all([asr_tokens, asr_model]):
        log(f"ASR model files incomplete in {asr_dir}")
        set_phase(host, port, "error", "SenseVoice 转写模型不完整")
        sys.exit(3)

    asr = sherpa_onnx.OfflineRecognizer.from_sense_voice(
        model=asr_model,
        tokens=asr_tokens,
        language="auto",
        use_itn=True,
        num_threads=2,
    )

    ffmpeg_bin = find_ffmpeg()
    if not ffmpeg_bin:
        log("ffmpeg not found")
        set_phase(host, port, "error", "未找到 ffmpeg，无法采集麦克风")
        sys.exit(4)

    wake_words = [w.strip() for w in args.wake_word.replace("，", ",").split(",") if w.strip()]
    log(f"Loaded KWS ({kw_lines}) + SenseVoice ASR, starting mic via {ffmpeg_bin} -> http://{host}:{port}")

    cmd = [
        ffmpeg_bin,
        "-nostdin",
        "-loglevel", "error",
        "-f", "avfoundation",
        "-i", ":default",
        "-ac", "1",
        "-ar", str(SAMPLE_RATE),
        "-f", "s16le",
        "pipe:1",
    ]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    kws_stream = kws.create_stream()
    noise_floor = 0.008
    set_phase(host, port, "listening_kws", "")
    diag_chunks = 0
    diag_peak = 0.0

    def handle_captured_audio(audio: list[float]) -> bool:
        if len(audio) < int(SAMPLE_RATE * 0.35):
            return False
        set_phase(host, port, "thinking", "正在识别…")
        s = asr.create_stream()
        s.accept_waveform(SAMPLE_RATE, audio)
        asr.decode_stream(s)
        raw_text = (s.result.text or "").strip()
        transcript = clean_transcript(raw_text, wake_words)
        log(f"ASR raw={raw_text!r} cleaned={transcript!r}")
        if not transcript:
            return False
        set_phase(host, port, "thinking", transcript)
        done_flag = {"done": False}

        def _call():
            post_local_json(
                host,
                port,
                "/api/voice/utterance",
                {"text": transcript, "speak": True, "sync_speak": True},
                timeout=45.0,
            )
            done_flag["done"] = True

        t = threading.Thread(target=_call, daemon=True)
        t.start()
        while not done_flag["done"] and not STOP_REQUESTED:
            if read_chunk(proc) is None:
                break
        post_rms = flush_mic(proc, 0.45)
        if post_rms > 0.0:
            nonlocal noise_floor
            noise_floor = max(noise_floor, min(0.06, post_rms))
        return True

    try:
        while not STOP_REQUESTED:
            samples = read_chunk(proc)
            if samples is None:
                err_txt = ""
                if proc.stderr:
                    err_txt = proc.stderr.read().decode("utf-8", errors="ignore").strip()
                log(f"ffmpeg mic stream ended: {err_txt}")
                set_phase(
                    host,
                    port,
                    "error",
                    "",
                    last_reply="麦克风采集失败（请在系统设置-隐私与安全性中允许麦克风权限）",
                )
                break

            rms = chunk_rms(samples)
            if diag_chunks < 20:
                diag_chunks += 1
                if rms > diag_peak:
                    diag_peak = rms
                if diag_chunks == 20:
                    log(f"Mic 2s check: peak_rms={diag_peak:.6f} (noise_floor={noise_floor:.6f})")
            if rms < 0.04:
                noise_floor = noise_floor * 0.96 + rms * 0.04

            kws_stream.accept_waveform(SAMPLE_RATE, samples)
            while kws.is_ready(kws_stream):
                kws.decode_stream(kws_stream)
            keyword = kws.get_result(kws_stream)
            if not keyword:
                continue

            log(f"Wake word triggered: {keyword}")
            kws.reset_stream(kws_stream)
            play_chime("Tink")
            set_phase(host, port, "listening", "我在听，请说…")
            flush_mic(proc, 0.25)

            audio = record_utterance(proc, noise_floor, max_wait_sec=4.8, max_record_sec=8.5)
            if audio and handle_captured_audio(audio):
                followup_sec = max(3, min(15, args.followup_sec))
                while not STOP_REQUESTED:
                    set_phase(host, port, "followup_window", "继续说，我在听…")
                    fu_audio = record_utterance(
                        proc,
                        noise_floor,
                        max_wait_sec=float(followup_sec),
                        max_record_sec=8.5,
                    )
                    if not fu_audio:
                        break
                    if not handle_captured_audio(fu_audio):
                        break

            kws.reset_stream(kws_stream)
            set_phase(host, port, "listening_kws", "")
    finally:
        try:
            proc.terminate()
            proc.wait(timeout=1.5)
        except Exception:
            try:
                proc.kill()
            except Exception:
                pass


def main():
    parser = argparse.ArgumentParser(description="XiaoJu Desk offline voice daemon")
    parser.add_argument("--host", type=str, default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8089)
    parser.add_argument("--wake-word", type=str, default="小橘")
    parser.add_argument("--models-dir", type=str, default="~/.xiaoju-desk/models")
    parser.add_argument("--followup-sec", type=int, default=6)
    parser.add_argument("--check-wake", action="store_true")
    args = parser.parse_args()
    run_daemon(args)


if __name__ == "__main__":
    main()
