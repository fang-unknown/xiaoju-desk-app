"""Verify a release before signing. Python 3.9+, standard library only."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
import re
import shutil
import zipfile

ROOT = Path(__file__).resolve().parents[1]
PORTABLE = {
    "XiaoJu Desk.exe", "xiaoju-desk-hook.exe", "onnxruntime.dll",
    "onnxruntime_providers_shared.dll", "sherpa-onnx-c-api.dll",
}
APK_VARIANTS = {
    "arm64-v8a": ("arm64-v8a",),
    "universal": ("arm64-v8a", "x86_64"),
}
ANDROID_LIBS = {"libonnxruntime.so", "libsherpa-onnx-c-api.so", "libsherpa-onnx-jni.so"}


def groups(tag):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Expected vMAJOR.MINOR.PATCH")
    version = tag[1:]
    return {
        "packages-aarch64-apple-darwin": {f"XiaoJu.Desk_{version}_aarch64.dmg"},
        "packages-x86_64-apple-darwin": {f"XiaoJu.Desk_{version}_x64.dmg"},
        "packages-x86_64-pc-windows-msvc": {
            f"XiaoJu.Desk_{version}_x64-setup.exe",
            f"XiaoJu-Desk-{tag}-windows-x64-portable.zip",
        },
        "packages-android": {
            f"XiaoJu-Desk-{tag}-android.apk",
            f"XiaoJu-Desk-{tag}-android-x86_64.apk",
        },
    }


def check_versions(root, tag=None):
    desktop = root / "apps/desktop/src-tauri"
    ios = root / "apps/mobile-ios"
    version = json.loads((desktop / "tauri.conf.json").read_text(encoding="utf8"))["version"]
    if tag is None:
        tag = "v" + version
    groups(tag)
    if tag[1:] != version:
        raise ValueError("Tag does not match tauri.conf.json")

    # These files use one literal assignment each. Reject ambiguous overrides.
    def check(path, pattern, section=None):
        text = path.read_text(encoding="utf8")
        if section:
            parts = re.split(r"(?m)^\[package\][ \t]*$", text)
            if len(parts) != 2:
                raise ValueError(f"Missing or ambiguous [package] in {path.name}")
            text = re.split(r"(?m)^\[", parts[1])[0]
        if re.findall(pattern, text, re.MULTILINE) != [version]:
            raise ValueError(f"{path.name} must specify version {version} exactly once")

    check(desktop / "Cargo.toml", r'^\s*version\s*=\s*"([^"]+)"\s*(?:#.*)?$', True)
    check(root / "apps/mobile-android/app/build.gradle.kts",
          r'^\s*versionName\s*=\s*"([^"]+)"\s*(?://.*)?$')
    check(ios / "project.yml", r'^\s*MARKETING_VERSION:\s*"([^"]+)"\s*(?:#.*)?$')
    info = plistlib.loads((ios / "Info.plist").read_bytes())
    if info.get("CFBundleShortVersionString") != "$(MARKETING_VERSION)":
        raise ValueError("Info.plist must use MARKETING_VERSION")
    return tag


def check_entries(folder, expected, directories=False):
    if folder.is_symlink() or not folder.is_dir():
        raise ValueError(f"Not a release directory: {folder}")
    actual = {p.name for p in folder.iterdir()}
    if actual != expected:
        raise ValueError(f"Missing or unexpected entries: {sorted(actual ^ expected)}")
    for name in expected:
        p = folder / name
        valid = p.is_dir() if directories else p.is_file() and p.stat().st_size > 0
        if p.is_symlink() or not valid:
            raise ValueError(f"Empty, linked or invalid entry: {name}")


def collect(source, folder, tag):
    layout = groups(tag)
    check_entries(source, set(layout), directories=True)
    for name, files in layout.items():
        check_entries(source / name, files)
    folder.mkdir()
    for name, files in layout.items():
        for file in files:
            shutil.copyfile(source / name / file, folder / file)


def check_portable(path):
    with zipfile.ZipFile(path) as z:
        if sorted(z.namelist()) != sorted(PORTABLE) or z.testzip():
            raise ValueError("Invalid Windows portable archive")
        for name in PORTABLE:
            with z.open(name) as binary:
                header = binary.read(64)
                if len(header) != 64 or not header.startswith(b"MZ"):
                    raise ValueError(f"Invalid PE: {name}")
                binary.seek(int.from_bytes(header[60:64], "little"))
                if binary.read(6) != b"PE\0\0\x64\x86":
                    raise ValueError(f"Not Windows x64: {name}")


def check_apk(path, variant, key):
    with zipfile.ZipFile(path) as z:
        native = sorted(n for n in z.namelist() if n.startswith("lib/"))
        expected = sorted(f"lib/{abi}/{lib}" for abi in APK_VARIANTS[variant] for lib in ANDROID_LIBS)
        if native != expected or z.testzip():
            raise ValueError(f"Invalid native libraries in {path.name}")
        if z.read("assets/oled-display/release-key.pem") != key:
            raise ValueError("APK update key mismatch")
        for name in native:
            with z.open(name) as lib:
                header = lib.read(20)
                abi = name.split("/")[1]
                machine = {"arm64-v8a": 183, "x86_64": 62}[abi]
                if not header.startswith(b"\x7fELF\x02\x01") or int.from_bytes(header[18:20], "little") != machine:
                    raise ValueError(f"Wrong ELF architecture: {name}")


def digest(path):
    sha = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1024 * 1024), b""):
            sha.update(block)
    return sha.hexdigest()


def manifest(folder, tag, *, metadata=()):
    names = set().union(*groups(tag).values())
    check_entries(folder, names | set(metadata))
    return "".join(f"{digest(folder / name)}  {name}\n" for name in sorted(names))


def verify_draft(folder, tag, release):
    """Check GitHub asset metadata without depending on the order of files."""
    if release.get("tag_name") != tag or release.get("draft") is not True:
        raise ValueError("Not the expected draft")
    assets = release["assets"]
    expected = set().union(*groups(tag).values()) | {"SHA256SUMS", "SHA256SUMS.sig"}
    if sorted(a["name"] for a in assets) != sorted(expected):
        raise ValueError("Draft asset list mismatch")
    for asset in assets:
        path = folder / asset["name"]
        if (asset.get("state") != "uploaded" or asset.get("size") != path.stat().st_size
                or asset.get("digest") != "sha256:" + digest(path)):
            raise ValueError(f"Draft upload incomplete or altered: {path.name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", nargs="?", type=Path)
    parser.add_argument("tag", nargs="?")
    parser.add_argument("--preflight", nargs="?", const="")
    parser.add_argument("--draft", type=Path)
    parser.add_argument("--apk", choices=APK_VARIANTS)
    parser.add_argument("--collect", type=Path)
    parser.add_argument("--verify", choices=["unsigned", "signed"])
    args = parser.parse_args()
    if args.preflight is not None:
        print(check_versions(ROOT, args.preflight or None))
        return
    if args.apk and args.folder:
        check_apk(args.folder, args.apk, (ROOT / "scripts/release-key.pem").read_bytes())
        return
    if not args.folder or not args.tag:
        parser.error("Expected a folder and tag")
    folder, tag = args.folder, check_versions(ROOT, args.tag)
    if args.collect:
        collect(args.collect, folder, tag)
    metadata = {"SHA256SUMS"} if args.verify else set()
    if args.verify == "signed":
        metadata.add("SHA256SUMS.sig")
    contents = manifest(folder, tag, metadata=metadata).encode("ascii")
    sums = folder / "SHA256SUMS"
    if args.draft and args.verify != "signed":
        parser.error("--draft requires --verify signed")
    if args.verify:
        if contents != sums.read_bytes():
            raise ValueError("SHA256SUMS does not match the exact release contents")
        if args.draft:
            verify_draft(folder, tag, json.loads(args.draft.read_text(encoding="utf8")))
        return
    check_portable(folder / f"XiaoJu-Desk-{tag}-windows-x64-portable.zip")
    for variant, suffix in [("arm64-v8a", ""), ("universal", "-x86_64")]:
        check_apk(folder / f"XiaoJu-Desk-{tag}-android{suffix}.apk", variant,
                  (ROOT / "scripts/release-key.pem").read_bytes())
    sums.write_bytes(contents)


if __name__ == "__main__":
    main()
