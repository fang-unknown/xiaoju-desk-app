"""Exercise the desktop pairing UI in a disposable, headless Chrome profile."""
import os
import re
import shutil
import subprocess
import tempfile
import threading
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


def main():
    chrome = (os.environ.get("CHROME_BIN") or shutil.which("google-chrome")
              or shutil.which("chromium") or "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
    if not Path(chrome).is_file():
        raise SystemExit("Set CHROME_BIN to the Chrome or Chromium executable")
    desktop = Path(__file__).resolve().parents[1] / "apps/desktop"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "web"
        shutil.copytree(desktop / "src-ui", root / "src-ui")
        (root / "tests").mkdir()
        shutil.copyfile(desktop / "tests/pairing.html", root / "tests/pairing.html")
        handler = partial(SimpleHTTPRequestHandler, directory=str(root))
        with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                page = subprocess.run([
                    chrome, "--headless", "--disable-background-networking", "--no-first-run",
                    "--no-default-browser-check", f"--user-data-dir={tmp}/profile",
                    "--virtual-time-budget=10000", "--dump-dom",
                    f"http://127.0.0.1:{server.server_port}/tests/pairing.html",
                ], capture_output=True, encoding="utf-8", timeout=45, check=True)
            finally:
                server.shutdown()
        result = re.search(r'<pre id="result">(.*?)</pre>', page.stdout, re.S)
        if not result:
            raise SystemExit("Pairing test page did not load")
        print(result[1])
        if not result[1].endswith("\n全部通过"):
            raise SystemExit(1)


if __name__ == "__main__":
    main()
