"""Launch each Windows distribution on a fresh, disposable Actions runner."""
import ctypes
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time
from urllib.request import urlopen
import zipfile

from release_manifest import PORTABLE, check_portable


def listener_pids(table):
    # MIB_TCPTABLE_OWNER_PID: count followed by six DWORDs per IPv4 row.
    count, = struct.unpack_from("<I", table)
    rows = struct.iter_unpack("<6I", table[4:4 + count * 24])
    return {pid for _, addr, port, _, _, pid in rows
            if addr in (0, 0x0100007f) and socket.ntohs(port & 0xffff) == 8089}


def check_listener(pid):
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
        owners = listener_pids(table.raw)
        if owners != {pid}:
            raise RuntimeError(f"Port 8089 owners {owners}, expected PID {pid}")
        return
    raise RuntimeError("Windows TCP listener table kept growing")


def check_start(exe):
    if not exe.is_file() or exe.resolve() != exe.parent.resolve() / exe.name:
        raise FileNotFoundError(f"Expected packaged executable at {exe}")
    for name in PORTABLE - {"XiaoJu Desk.exe"}:
        if not (exe.parent / name).is_file():
            raise FileNotFoundError(name)
    with socket.socket() as probe:
        if probe.connect_ex(("127.0.0.1", 8089)) == 0:
            raise RuntimeError("Port 8089 already in use before startup")
    # Do not resolve missing package DLLs via the CI checkout.
    root = Path(os.environ["SystemRoot"])
    env = dict(os.environ, PATH=os.pathsep.join(map(str, (root / "System32", root))))
    with subprocess.Popen([str(exe)], executable=str(exe), cwd=exe.parent, env=env) as process:
        try:
            for _ in range(60):
                if process.poll() is not None:
                    raise RuntimeError(f"{exe.name} exited with code {process.returncode}")
                try:
                    with urlopen("http://127.0.0.1:8089/api/ping", timeout=2) as response:
                        assert json.load(response)["app"] == "xiaoju-desk"
                except OSError:
                    time.sleep(1)
                    continue
                check_listener(process.pid)
                time.sleep(3)
                if process.poll() is not None:
                    raise RuntimeError(f"{exe} stopped after responding")
                check_listener(process.pid)
                print(f"{exe} (PID {process.pid}) owns port 8089 and served /api/ping")
                return
            raise TimeoutError(f"{exe.name} never became ready")
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=15)


def main():
    if os.name != "nt" or os.environ.get("XIAOJU_TEST_RUNNER") != "github-hosted":
        raise SystemExit("Requires a disposable GitHub-hosted Windows runner")
    packages = Path("packages").resolve()
    # WebView2 can briefly retain file handles after the host exits.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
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
