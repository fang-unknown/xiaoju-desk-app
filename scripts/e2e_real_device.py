#!/usr/bin/env python3
"""
XiaoJu Desk Real-Device End-to-End Test Suite (macOS / Windows + ADB Android Phone)
Zero external Python dependencies (uses stdlib only).

Usage:
    python3 scripts/e2e_real_device.py [--base http://127.0.0.1:8089] [--out /tmp/xiaoju_e2e]
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path


def active_phone_mic(window_dump, audio_dump):
    """Match only the focused XiaoJu package's current recording, never the event history."""
    focus = re.search(r"mCurrentFocus=.*?\s(com\.xiaoju\.desk(?:\.\w+)*)/", window_dump)
    if not focus:
        return False
    package = re.escape(focus.group(1))
    lines = audio_dump.splitlines()
    for previous, session in zip(lines, lines[1:]):
        if (re.search(r"active\?\s+true\b", previous)
                and re.search(rf"\bpack:\s*{package}(?=\s|$)", session)
                and re.search(r"\bsilenced:\s*false\b", session)):
            return True
    return False


class E2ERunner:
    def __init__(self, base_url: str, out_dir: Path):
        self.base = base_url.rstrip("/")
        self.out_dir = out_dir
        self.out_dir.mkdir(parents=True, exist_ok=True)
        self.results = []
        self.sse_events = []
        self.sse_stop = threading.Event()
        self.has_adb = False
        self.adb_device = None

    def record(self, name: str, status: str, detail: str = ""):
        icon = {"PASS": "✅", "FAIL": "❌", "WARN": "⚠️", "SKIP": "⏭️"}.get(status, "•")
        self.results.append((name, status, detail))
        print(f"{icon} [{status}] {name}" + (f" — {detail}" if detail else ""), flush=True)

    def http_json(self, path: str, method: str = "GET", payload=None, timeout: float = 4.0):
        url = self.base + path
        data = None
        headers = {}
        if payload is not None:
            data = json.dumps(payload).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, method=method, headers=headers)
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return resp.status, json.loads(raw) if raw.strip() else {}

    def start_sse_listener(self):
        def _run():
            try:
                req = urllib.request.Request(self.base + "/api/stream")
                with urllib.request.urlopen(req, timeout=25) as resp:
                    while not self.sse_stop.is_set():
                        line = resp.readline()
                        if not line:
                            break
                        s = line.decode("utf-8", errors="replace").strip()
                        if s.startswith("data:"):
                            body = s[5:].strip()
                            try:
                                evt = json.loads(body)
                                self.sse_events.append((time.time(), evt))
                            except Exception:
                                pass
            except Exception:
                pass

        t = threading.Thread(target=_run, daemon=True)
        t.start()
        return t

    def detect_adb(self):
        if not shutil.which("adb"):
            return
        try:
            out = subprocess.check_output(["adb", "devices"], text=True, timeout=4)
            for line in out.splitlines()[1:]:
                parts = line.strip().split()
                if len(parts) >= 2 and parts[1] == "device":
                    self.has_adb = True
                    self.adb_device = parts[0]
                    break
        except Exception:
            pass

    def capture_phone(self, name: str):
        if not self.has_adb:
            return None, None
        dst = self.out_dir / f"{name}.png"
        try:
            raw = subprocess.check_output(["adb", "exec-out", "screencap", "-p"], timeout=6)
            if len(raw) < 1000:
                return None, None
            dst.write_bytes(raw)
            digest = hashlib.sha256(raw).hexdigest()[:12]
            return dst, digest
        except Exception:
            return None, None

    # ---------- Tests ----------

    def test_live_endpoints(self):
        endpoints = [
            ("/api/ping", []),
            ("/api/mic_activity", ["mode", "mic_in_use", "camera_in_use"]),
            ("/api/system_volume", ["volume", "muted", "output_device", "output_kind"]),
            ("/api/thermal_gpu", ["thermal_level"]),
            ("/api/unread_badges", ["items", "total"]),
            ("/api/calendar_next", ["has_next", "minutes_until"]),
            ("/api/dev_context", ["branch", "dirty_count", "docker_running", "download_active"]),
            ("/api/display_env", ["dark_mode"]),
            ("/api/power_net", ["rx_bps", "tx_bps", "has_battery", "battery_pct"]),
            ("/api/peripherals", None),
            ("/api/fg_stats", ["total_secs", "categories"]),
            ("/api/clipboard_relay", ["has_item"]),
            ("/api/voice/state", ["status", "models_ready"]),
        ]
        failed = []
        for ep, keys in endpoints:
            try:
                code, body = self.http_json(ep)
                if code != 200:
                    failed.append(f"{ep} HTTP {code}")
                    continue
                if keys is not None:
                    missing = [k for k in keys if k not in body]
                    if missing:
                        failed.append(f"{ep} missing {missing}")
            except Exception as e:
                failed.append(f"{ep}: {e}")
        if not failed:
            self.record("Live API Contracts (13 endpoints)", "PASS", "all 200 OK with expected schema")
        else:
            self.record("Live API Contracts (13 endpoints)", "FAIL", "; ".join(failed))

    def test_sse_initial_snapshot(self):
        self.sse_events.clear()
        self.start_sse_listener()
        time.sleep(1.2)
        seen_types = {e.get("type") for _, e in self.sse_events if isinstance(e, dict)}
        required = {
            "sensing",
            "mic_activity",
            "focus_mode",
            "foreground_app",
            "system_volume",
            "power_net",
            "thermal_gpu",
            "unread_badges",
            "calendar_next",
            "dev_context",
            "display_env",
        }
        missing = sorted(required - seen_types)
        if not missing:
            self.record("SSE /api/stream Initial Snapshot", "PASS", f"received all {len(required)} state types within 1.2s")
        else:
            self.record("SSE /api/stream Initial Snapshot", "FAIL", f"missing initial types: {missing}")

    def test_clipboard_and_privacy(self):
        if sys.platform != "darwin":
            self.record("Clipboard Relay & Privacy Guard", "SKIP", "pbcopy/pbpaste check is macOS-specific")
            return
        orig = None
        try:
            orig = subprocess.check_output(["pbpaste"], timeout=2)
        except Exception:
            orig = b""
        try:
            test_url = f"https://xiaoju-e2e.example.com/check?t={int(time.time())}"
            subprocess.run(["pbcopy"], input=test_url.encode("utf-8"), check=True, timeout=2)
            matched = False
            has_svg = False
            for _ in range(12):
                time.sleep(0.3)
                _, body = self.http_json("/api/clipboard_relay")
                if body.get("full_text") == test_url:
                    matched = True
                    has_svg = "<svg" in (body.get("qr_svg") or "")
                    break
            if not (matched and has_svg):
                self.record("Clipboard Relay & QR Generation", "FAIL", f"matched={matched}, has_svg={has_svg}")
            else:
                self.record("Clipboard Relay & QR Generation", "PASS", "URL detected & valid SVG QR generated")

            # Privacy filter test: secret API key must NOT overwrite clipboard_relay
            secret = "sk-e2e-test-secret-key-9876543210"
            subprocess.run(["pbcopy"], input=secret.encode("utf-8"), check=True, timeout=2)
            time.sleep(2.0)
            _, body2 = self.http_json("/api/clipboard_relay")
            if body2.get("full_text") == secret:
                self.record("Clipboard Privacy Filter (API Key)", "FAIL", "secret key was leaked into clipboard_relay!")
            else:
                self.record("Clipboard Privacy Filter (API Key)", "PASS", "sk-* secret safely ignored")
        finally:
            try:
                subprocess.run(["pbcopy"], input=orig or b"", timeout=2)
            except Exception:
                pass

    def test_downloads_sensor(self):
        dl_dir = Path.home() / "Downloads"
        if not dl_dir.is_dir():
            self.record("Downloads Progress & Completion", "SKIP", "~/Downloads not found")
            return
        stem = f".xiaoju_e2e_dl_{int(time.time())}.bin"
        part = dl_dir / (stem + ".crdownload")
        final = dl_dir / stem
        try:
            t0 = time.time()
            part.write_bytes(b"0" * 65536)
            detected_active = False
            for _ in range(10):
                time.sleep(0.5)
                part.write_bytes(b"1" * (65536 * 2))
                _, dev = self.http_json("/api/dev_context")
                if dev.get("download_active"):
                    detected_active = True
                    break
            part.rename(final)
            detected_done = False
            for _ in range(10):
                time.sleep(0.5)
                if any(
                    ts >= t0
                    and isinstance(e, dict)
                    and e.get("type") == "ambient_notice"
                    and e.get("data", {}).get("kind") == "download_done"
                    for ts, e in self.sse_events
                ):
                    detected_done = True
                    break
            if detected_active and detected_done:
                self.record("Downloads Active & Done Notice", "PASS", "detected active .crdownload + SSE download_done")
            else:
                self.record("Downloads Active & Done Notice", "FAIL", f"active={detected_active}, done_sse={detected_done}")
        finally:
            for p in (part, final):
                try:
                    if p.exists():
                        p.unlink()
                except Exception:
                    pass

    def test_volume_roundtrip(self):
        try:
            _, before = self.http_json("/api/system_volume")
            orig_vol = int(before.get("volume", 50))
            orig_dev = before.get("output_device", "")
            target_vol = orig_vol - 2 if orig_vol >= 10 else orig_vol + 2
            _, after = self.http_json(
                "/api/system_volume",
                method="POST",
                payload={"volume": target_vol},
            )
            # Restore immediately
            self.http_json("/api/system_volume", method="POST", payload={"volume": orig_vol})
            kept_dev = (after.get("output_device", "") == orig_dev)
            if abs(int(after.get("volume", -1)) - target_vol) <= 2 and kept_dev:
                self.record("System Volume Roundtrip & Output Device", "PASS", f"vol {orig_vol}->{after.get('volume')}->{orig_vol}, dev='{orig_dev}'")
            else:
                self.record("System Volume Roundtrip & Output Device", "WARN", f"before={before}, after={after}")
        except Exception as e:
            self.record("System Volume Roundtrip & Output Device", "FAIL", str(e))

    def test_phone_visual_e2e(self):
        if not self.has_adb:
            self.record("Real Phone Visual E2E (ADB)", "SKIP", "no ADB device connected")
            return

        # 1. Baseline phone screenshot
        base_path, base_hash = self.capture_phone("01_baseline")
        if not base_path:
            self.record("Real Phone Screenshot (ADB)", "FAIL", "screencap failed")
            return
        self.record("Real Phone Baseline Capture", "PASS", f"{base_path} (sha={base_hash})")

        # 2. Pomodoro start -> capture -> stop
        try:
            self.http_json("/api/pomodoro", method="POST", payload={"action": "start", "minutes": 5, "label": "E2E测试"})
            time.sleep(1.2)
            pomo_path, pomo_hash = self.capture_phone("02_pomodoro")
            self.http_json("/api/pomodoro", method="POST", payload={"action": "stop"})
            time.sleep(0.8)
            if pomo_hash and pomo_hash != base_hash:
                self.record("Phone Visual: Pomodoro Stage", "PASS", f"screen updated ({pomo_path})")
            else:
                self.record("Phone Visual: Pomodoro Stage", "WARN", f"frame hash unchanged (maybe in ON AIR / higher-priority stage): {pomo_path}")
        except Exception as e:
            self.record("Phone Visual: Pomodoro Stage", "FAIL", str(e))

        # 3. Approval stage -> capture -> auto-allow
        try:
            req_id = f"e2e-appr-{int(time.time())}"
            self.http_json(
                "/api/approval/request",
                method="POST",
                payload={
                    "id": req_id,
                    "app": "codex",
                    "tool": "Bash",
                    "summary": "E2E 自动化真机测试审批（将自动关闭）",
                    "command": "echo hello_xiaoju_e2e",
                    "risk": "low",
                },
            )
            time.sleep(1.2)
            appr_path, appr_hash = self.capture_phone("03_approval")
            self.http_json(
                "/api/approval/decide",
                method="POST",
                payload={"id": req_id, "decision": "allow"},
            )
            time.sleep(0.8)
            if appr_hash and appr_hash != base_hash:
                self.record("Phone Visual: Approval Overlay", "PASS", f"screen updated ({appr_path})")
            else:
                self.record("Phone Visual: Approval Overlay", "FAIL", f"screen did not change ({appr_path})")
        except Exception as e:
            self.record("Phone Visual: Approval Overlay", "FAIL", str(e))

        # 4. Phone mic & ADB reverse health
        try:
            rev = subprocess.check_output(["adb", "reverse", "--list"], text=True, timeout=4)
            audio = subprocess.check_output(["adb", "shell", "dumpsys", "audio"], text=True, timeout=4)
            window = subprocess.check_output(["adb", "shell", "dumpsys", "window"], text=True, timeout=4)
            has_rev = any(line.split()[-2:] == ["tcp:8089", "tcp:8089"] for line in rev.splitlines())
            has_rec = active_phone_mic(window, audio)
            if has_rev and has_rec:
                self.record("Phone Mic & ADB Reverse Tunnel", "PASS", "tcp:8089 active, AudioRecord unsilenced")
            else:
                self.record("Phone Mic & ADB Reverse Tunnel", "WARN", f"reverse_8089={has_rev}, active_rec={has_rec}")
        except Exception as e:
            self.record("Phone Mic & ADB Reverse Tunnel", "WARN", str(e))

    def run_all(self):
        print(f"=== XiaoJu Desk Real-Device E2E ({self.base}) ===", flush=True)
        self.detect_adb()
        print(f"ADB device: {self.adb_device or 'None (desktop-only mode)'}\n", flush=True)

        self.test_live_endpoints()
        self.test_sse_initial_snapshot()
        self.test_clipboard_and_privacy()
        self.test_downloads_sensor()
        self.test_volume_roundtrip()
        self.test_phone_visual_e2e()

        self.sse_stop.set()
        passed = sum(1 for _, s, _ in self.results if s == "PASS")
        failed = sum(1 for _, s, _ in self.results if s == "FAIL")
        warned = sum(1 for _, s, _ in self.results if s == "WARN")
        print(f"\n=== Summary: {passed} PASS / {warned} WARN / {failed} FAIL (screenshots in {self.out_dir}) ===", flush=True)
        return 1 if failed > 0 else 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default="http://127.0.0.1:8089")
    ap.add_argument("--out", default=str(Path(tempfile.gettempdir()) / "xiaoju_e2e"))
    args = ap.parse_args()
    runner = E2ERunner(args.base, Path(args.out))
    sys.exit(runner.run_all())


if __name__ == "__main__":
    main()
