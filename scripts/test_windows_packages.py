"""Launch each Windows distribution on a fresh, disposable Actions runner."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.request import urlopen
import zipfile


def check_start(exe):
    with subprocess.Popen([str(exe)], cwd=exe.parent) as process:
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
                time.sleep(3)
                assert process.poll() is None, "Application did not stay open"
                print(f"{exe.name} started and served /api/ping")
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
    with tempfile.TemporaryDirectory() as tmp:
        portable = Path(tmp) / "portable test"
        with zipfile.ZipFile(next(packages.glob("*portable.zip"))) as archive:
            archive.extractall(portable)
        check_start(portable / "XiaoJu Desk.exe")
        installed = Path(tmp) / "installed"
        setup = next(packages.glob("*setup.exe"))
        subprocess.run([str(setup), "/S", f"/D={installed}"], check=True, timeout=180)
        check_start(installed / "xiaoju-desk-app.exe")


if __name__ == "__main__":
    main()
