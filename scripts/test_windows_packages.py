"""Launch each Windows distribution on a fresh, disposable Actions runner."""
import ctypes
import hashlib
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time
from urllib.request import urlopen
import uuid
import zipfile

from release_manifest import PORTABLE, check_portable


OLD_URL = ("https://github.com/fang-unknown/xiaoju-desk-app/releases/download/"
           "v0.1.2/XiaoJu.Desk_0.1.2_x64-setup.exe")
OLD_SHA256 = "2ab69d50070a2607d6af9936bb4563e164e2720c50d3beed7cb293a49a38ce18"


def listener_pids(table, expected_port=8089):
    # MIB_TCPTABLE_OWNER_PID: count followed by six DWORDs per IPv4 row.
    count, = struct.unpack_from("<I", table)
    rows = struct.iter_unpack("<6I", table[4:4 + count * 24])
    return {pid for _, addr, port, _, _, pid in rows
            if addr in (0, 0x0100007f) and socket.ntohs(port & 0xffff) == expected_port}


def check_listener(pid, port):
    get_table = ctypes.WinDLL("iphlpapi").GetExtendedTcpTable
    dword = ctypes.c_uint32
    get_table.argtypes = [ctypes.c_void_p, ctypes.POINTER(dword), ctypes.c_int,
                          dword, ctypes.c_int, dword]
    get_table.restype = dword
    size = dword(4096)
    for _ in range(5):
        table = ctypes.create_string_buffer(size.value)
        # TCP_TABLE_OWNER_PID_LISTENER = 3
        result = get_table(table, ctypes.byref(size), False, socket.AF_INET, 3, 0)
        if result == 122:  # ERROR_INSUFFICIENT_BUFFER; table can grow between calls.
            continue
        if result:
            raise ctypes.WinError(result)
        owners = listener_pids(table.raw, port)
        if owners != {pid}:
            raise RuntimeError(f"Port {port} owners {owners}, expected PID {pid}")
        return
    raise RuntimeError("Windows TCP listener table kept growing")


def check_start(exe, port=8089):
    if not exe.is_file() or exe.resolve() != exe.parent.resolve() / exe.name:
        raise FileNotFoundError(f"Expected packaged executable at {exe}")
    for name in PORTABLE - {"XiaoJu Desk.exe"}:
        if not (exe.parent / name).is_file():
            raise FileNotFoundError(name)
    with socket.socket() as probe:
        if probe.connect_ex(("127.0.0.1", port)) == 0:
            raise RuntimeError(f"Port {port} already in use before startup")
    # Do not resolve missing package DLLs via the CI checkout.
    root = Path(os.environ["SystemRoot"])
    env = dict(os.environ, DO_NOT_TRACK="1", PATH=os.pathsep.join(map(str, (root / "System32", root))))
    with subprocess.Popen([str(exe)], executable=str(exe), cwd=exe.parent, env=env) as process:
        try:
            for _ in range(60):
                if process.poll() is not None:
                    raise RuntimeError(f"{exe.name} exited with code {process.returncode}")
                try:
                    with urlopen(f"http://127.0.0.1:{port}/api/ping", timeout=2) as response:
                        if json.load(response).get("app") != "xiaoju-desk":
                            raise RuntimeError(f"Unexpected service on port {port}")
                except OSError:
                    time.sleep(1)
                    continue
                check_listener(process.pid, port)
                time.sleep(3)
                if process.poll() is not None:
                    raise RuntimeError(f"{exe} stopped after responding")
                check_listener(process.pid, port)
                print(f"{exe} (PID {process.pid}) owns port {port} and served /api/ping")
                return
            raise TimeoutError(f"{exe.name} never became ready")
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=15)


def require_version(exe, expected):
    # Read VS_FIXEDFILEINFO from the installed executable, not the setup filename.
    api = ctypes.WinDLL("version", use_last_error=True)
    size = api.GetFileVersionInfoSizeW(str(exe), None)
    if not size:
        raise ctypes.WinError(ctypes.get_last_error())
    buf = ctypes.create_string_buffer(size)
    if not api.GetFileVersionInfoW(str(exe), 0, size, buf):
        raise ctypes.WinError(ctypes.get_last_error())
    ptr, length = ctypes.c_void_p(), ctypes.c_uint32()
    if not api.VerQueryValueW(buf, "\\", ctypes.byref(ptr), ctypes.byref(length)) or length.value < 16:
        raise RuntimeError(f"Missing version resource: {exe}")
    signature, _, high, low = struct.unpack("<4I", ctypes.string_at(ptr, 16))
    actual = f"{high >> 16}.{high & 65535}.{low >> 16}"
    if signature != 0xFEEF04BD or actual != expected:
        raise RuntimeError(f"{exe}: expected {expected}, found {actual}")
    print(f"Verified installed version {actual}")


def check_upgrade(packages, tmp):
    if (os.environ.get("GITHUB_EVENT_NAME") != "workflow_dispatch"
            or not os.environ.get("GITHUB_REF", "").startswith("refs/heads/qa/")):
        raise RuntimeError("Upgrades require a manual QA branch run")
    config = Path.home() / ".xiaoju-desk" / "config.json"
    if config.exists():
        raise RuntimeError("Expected a fresh runner without existing settings")
    tag = os.environ["TAG"]
    candidate = packages / f"XiaoJu.Desk_{tag[1:]}_x64-setup.exe"
    archive = packages / f"XiaoJu-Desk-{tag}-windows-x64-portable.zip"
    check_portable(archive)
    if not candidate.is_file() or tuple(map(int, tag[1:].split("."))) <= (0, 1, 2):
        raise RuntimeError("Expected an NSIS candidate newer than v0.1.2")
    with urlopen(OLD_URL, timeout=60) as response:
        data = response.read(7546302 + 1)
    if hashlib.sha256(data).hexdigest() != OLD_SHA256:
        raise RuntimeError("Official v0.1.2 installer checksum mismatch")
    old = tmp / "baseline.exe"
    old.write_bytes(data)
    installed = tmp / "baseline"
    exe = installed / "xiaoju-desk-app.exe"
    subprocess.run([str(old), "/S", f"/D={installed}"], check=True, timeout=180)
    require_version(exe, "0.1.2")
    check_start(exe)

    # Seed only the old app's own settings. A non-default port proves the
    # candidate actually consumed them even if the JSON file was left intact.
    prefs = json.loads(config.read_text(encoding="utf-8"))
    if not prefs["lan_pair_token"]:
        raise RuntimeError("Baseline did not generate pairing credentials")
    prefs.update(server_port=18089, theme_color="#7341bd")
    prefs["telemetry"].update(enabled=False, install_id=str(uuid.uuid4()))
    config.write_text(json.dumps(prefs), encoding="utf-8")
    check_start(exe, prefs["server_port"])
    check_settings(config, prefs)

    # No /D override: NSIS must recover the prior install location itself.
    subprocess.run([str(candidate), "/S"], check=True, timeout=180)
    require_version(exe, tag[1:])
    with zipfile.ZipFile(archive) as z:
        for name in PORTABLE - {"XiaoJu Desk.exe"}:
            if (installed / name).read_bytes() != z.read(name):
                raise RuntimeError(f"Installed file differs from candidate: {name}")
    check_start(exe, prefs["server_port"])
    check_settings(config, prefs)
    print(f"NSIS v0.1.2 -> {tag} preserved location, settings and pairing credentials")


def check_settings(config, prefs):
    after = json.loads(config.read_text(encoding="utf-8"))
    for key in ("server_port", "theme_color", "lan_pair_token", "lan_auth_enabled"):
        if after[key] != prefs[key]:
            raise RuntimeError(f"Upgrade lost setting: {key}")
    telemetry = after["telemetry"]
    if (telemetry["enabled"] is not False or telemetry.get("statistics") not in (None, False)
            or telemetry["install_id"] != prefs["telemetry"]["install_id"]):
        raise RuntimeError("Upgrade lost the installation ID or opt-out")


def main():
    if (os.name != "nt" or os.environ.get("XIAOJU_TEST_RUNNER") != "github-hosted"
            or os.environ.get("GITHUB_ACTIONS") != "true"
            or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"):
        raise SystemExit("Requires a disposable GitHub-hosted Windows runner")
    packages = Path("packages").resolve()
    # WebView2 can briefly retain file handles after the host exits.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        if sys.argv[1:] == ["--upgrade"]:
            return check_upgrade(packages, Path(tmp))
        if sys.argv[1:]:
            raise SystemExit("Expected no arguments or --upgrade")
        portable = Path(tmp) / "portable test"
        archive_path = next(packages.glob("*portable.zip"))
        check_portable(archive_path)
        with zipfile.ZipFile(archive_path) as archive:
            archive.extractall(portable)
        check_start(portable / "XiaoJu Desk.exe")
        installed = Path(tmp) / "installed"
        setup = next(packages.glob("*setup.exe"))
        subprocess.run([str(setup), "/S", f"/D={installed}"], check=True, timeout=180)
        check_start(installed / "xiaoju-desk-app.exe")


if __name__ == "__main__":
    main()
