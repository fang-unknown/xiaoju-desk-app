"""Prepare the pinned, untracked native runtimes. Run from any directory."""
import argparse
import hashlib
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
RUNTIMES = {
    "macos": ("v1.12.35", "sherpa-onnx-v1.12.35-osx-universal2-shared-no-tts-lib.tar.bz2",
              "253d608ba8f691aa61a0f9f6423ba2c30793ac44486695dbaf9bfb10b0ff946a"),
    "windows": ("v1.12.35", "sherpa-onnx-v1.12.35-win-x64-shared-MD-Release-no-tts-lib.tar.bz2",
                "f2cfe16c35584d4ee122a48ffea260aa7143392259e919a30229db9a3b71c2ad"),
    "android": ("v2.0.4", "sherpa-onnx-2.0.4.aar",
                "1a0408dd0b315e20c2f7a340476c56e5581e923f44e0dc38e9f7750640905efc"),
}


def prepare(target, arch, archive):
    version, name, expected = RUNTIMES[target]
    with tempfile.TemporaryDirectory() as tmp:
        if not archive:
            archive = Path(tmp) / name
            url = f"https://github.com/k2-fsa/sherpa-onnx/releases/download/{version}/{name}"
            subprocess.run(["curl", "-fL", "--retry", "3", "-o", archive, url], check=True)
        if hashlib.sha256(archive.read_bytes()).hexdigest() != expected:
            raise SystemExit(f"{name}: SHA-256 mismatch")
        if target == "android":
            dest = ROOT / "apps/mobile-android/app/libs"
            dest.mkdir(exist_ok=True)
            shutil.copyfile(archive, dest / name)
            return
        dest = ROOT / "apps/desktop/src-tauri/libs"
        dest.mkdir(exist_ok=True)
        files = (["libsherpa-onnx-c-api.dylib", "libonnxruntime.dylib"] if target == "macos" else
                 ["sherpa-onnx-c-api.lib", "sherpa-onnx-c-api.dll", "onnxruntime.dll",
                  "onnxruntime_providers_shared.dll", "onnxruntime.lib"])
        with tarfile.open(archive) as tar:
            for lib in files:
                path = Path(tmp) / lib
                with tar.extractfile(name[:-8] + "/lib/" + lib) as src, path.open("wb") as out:
                    shutil.copyfileobj(src, out)
                if target == "macos":
                    out = Path(tmp) / ("thin-" + lib)
                    subprocess.run(["lipo", path, "-thin", arch, "-output", out], check=True)
                    if lib == "libsherpa-onnx-c-api.dylib":
                        args = ["-change", "@rpath/libonnxruntime.1.23.2.dylib", "@rpath/libonnxruntime.dylib"]
                    else:
                        args = ["-id", "@rpath/libonnxruntime.dylib"]
                    subprocess.run(["install_name_tool", *args, out], check=True)
                    subprocess.run(["codesign", "-fs", "-", out], check=True)
                    path = out
                shutil.copyfile(path, dest / lib)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=RUNTIMES)
    parser.add_argument("--arch", choices=["arm64", "x86_64"], default=platform.machine())
    parser.add_argument("--archive", type=Path, help="Use an already downloaded archive (still verified)")
    args = parser.parse_args()
    prepare(args.target, args.arch, args.archive)
