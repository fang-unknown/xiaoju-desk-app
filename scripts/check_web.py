"""Compile browser scripts without executing them. Requires Node.js 22."""
from html.parser import HTMLParser
from pathlib import Path
import subprocess
from urllib.parse import urlsplit


def check_script(path, source, module=False, line=1):
    print(f"Checking {path} at line {line}", flush=True)
    if module:
        cmd = ["node", "--check", "--input-type=module"]
    else:
        # node --check uses a CommonJS wrapper, which accepts top-level return.
        cmd = ["node", "-e", """
            new (require('node:vm').Script)(require('node:fs').readFileSync(0, 'utf8'),
                {filename: process.argv[1], lineOffset: Number(process.argv[2])});
        """, str(path), str(line - 1)]
    subprocess.run(cmd, input=source, encoding="utf-8", check=True)


class ScriptChecker(HTMLParser):
    def __init__(self, page, root, checked):
        super().__init__()
        self.page = page
        self.root = root
        self.checked = checked
        self.in_script = False
        self.inline = False

    def handle_startendtag(self, tag, attrs):
        if tag == "script":
            raise ValueError(f"Script requires a closing tag in {self.page}")

    def handle_starttag(self, tag, attrs):
        if tag != "script":
            return
        self.in_script = True
        options = dict(attrs)
        kind = (options.get("type") or "").strip().lower()
        if kind not in ("", "text/javascript", "application/javascript", "module"):
            return
        self.module = kind == "module"
        if "src" not in options:
            self.inline = True
            return
        url = urlsplit((options["src"] or "").strip())
        path = (self.page.parent / url.path).resolve()
        if url.scheme or url.netloc or not path.is_relative_to(self.root) or not path.is_file():
            raise ValueError(f"Expected a bundled script in {self.page}: {options['src']}")
        check_script(path, path.read_text(encoding="utf-8"), self.module)
        self.checked.add(path)

    def handle_data(self, data):
        if self.inline:
            check_script(self.page, data, self.module, self.getpos()[0])

    def handle_endtag(self, tag):
        if tag == "script":
            self.inline = self.in_script = False


def check_web(root):
    checked = set()
    page = root / "index.html"
    checker = ScriptChecker(page, root, checked)
    checker.feed(page.read_text(encoding="utf-8"))
    checker.close()
    if checker.in_script:
        raise ValueError(f"Unclosed script in {page}")
    # Include workers and scripts loaded dynamically, outside the HTML tags.
    for path in sorted(root.rglob("*.js")):
        if path not in checked:
            check_script(path, path.read_text(encoding="utf-8"))


if __name__ == "__main__":
    apps = Path(__file__).resolve().parents[1] / "apps"
    for root in (apps / "desktop/src-ui", apps / "oled-display"):
        check_web(root)
