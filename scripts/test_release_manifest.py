import hashlib
import shutil
import tempfile
import zipfile
import unittest
from pathlib import Path

from release_manifest import (
    ANDROID_LIBS, PORTABLE, ROOT, check_apk, check_portable, check_versions,
    collect, digest, groups, manifest, verify_draft,
)


class DraftChecks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.names = [
            "XiaoJu.Desk_1.2.3_aarch64.dmg",
            "XiaoJu.Desk_1.2.3_x64.dmg",
            "XiaoJu.Desk_1.2.3_x64-setup.exe",
            "XiaoJu-Desk-v1.2.3-windows-x64-portable.zip",
            "XiaoJu-Desk-v1.2.3-android.apk",
            "XiaoJu-Desk-v1.2.3-android-x86_64.apk",
        ]
        for name in self.names:
            (self.folder / name).write_bytes(name.encode())

    def test_hashes_every_artifact(self):
        lines = manifest(self.folder, "v1.2.3").splitlines()
        self.assertEqual(lines, [
            hashlib.sha256(name.encode()).hexdigest() + "  " + name
            for name in sorted(self.names)
        ])

    def test_missing_intel_or_empty_package_blocks_draft(self):
        intel = self.folder / self.names[1]
        intel.write_bytes(b"")
        with self.assertRaises(ValueError):
            manifest(self.folder, "v1.2.3")
        intel.unlink()
        with self.assertRaises(ValueError):
            manifest(self.folder, "v1.2.3")

    def test_wrong_tag_or_extra_files_block_draft(self):
        for tag in ["v1.2.4", "v1.2.3-rc", "main"]:
            with self.assertRaises(ValueError):
                manifest(self.folder, tag)
        (self.folder / "other.exe").write_bytes(b"unexpected")
        with self.assertRaises(ValueError):
            manifest(self.folder, "v1.2.3")


    def test_unexpected_empty_file_and_directory(self):
        for name in [".DS_Store", "other.apk", "SHA256SUMS.sig"]:
            extra = self.folder / name
            extra.touch()
            with self.assertRaises(ValueError):
                manifest(self.folder, "v1.2.3")
            extra.unlink()
        (self.folder / "extra").mkdir()
        with self.assertRaises(ValueError):
            manifest(self.folder, "v1.2.3")

    def test_links_rejected_even_if_the_target_is_valid(self):
        link = self.folder / self.names[0]
        link.unlink()
        try:
            link.symlink_to(self.folder / self.names[1])
        except OSError:
            self.skipTest("This account cannot create symbolic links")
        with self.assertRaises(ValueError):
            manifest(self.folder, "v1.2.3")

    def test_archive_cannot_shadow_another_build(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            source = base / "incoming"
            for group, names in groups("v1.2.3").items():
                (source / group).mkdir(parents=True)
                for name in names:
                    shutil.copyfile(self.folder / name, source / group / name)
            collect(source, base / "packages", "v1.2.3")
            self.assertEqual(manifest(base / "packages", "v1.2.3"), manifest(self.folder, "v1.2.3"))
            (source / "packages-android" / self.names[0]).write_bytes(b"duplicate")
            with self.assertRaises(ValueError):
                collect(source, base / "duplicate", "v1.2.3")

    def test_current_release_versions_and_ios_drift(self):
        tag = check_versions(ROOT)
        with self.assertRaises(ValueError):
            check_versions(ROOT, tag + "0")
        for rel in ["desktop/src-tauri/tauri.conf.json", "desktop/src-tauri/Cargo.toml",
                    "mobile-ios/project.yml", "mobile-ios/Info.plist", "mobile-android/app/build.gradle.kts"]:
            dest = self.folder / "apps" / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / "apps" / rel, dest)
        self.assertEqual(check_versions(self.folder, tag), tag)
        for path in (self.folder / "apps").rglob("*"):
            if not path.is_file():
                continue
            original = path.read_text(encoding="utf8")
            target = "$(MARKETING_VERSION)" if path.name == "Info.plist" else tag[1:]
            path.write_text(original.replace(target, "999.0.1"), encoding="utf8")
            with self.subTest(file=path.name), self.assertRaises(ValueError):
                check_versions(self.folder, tag)
            path.write_text(original, encoding="utf8")

    def test_portable_checks_members_and_pe_machine(self):
        path = self.folder / self.names[3]
        def write(machine):
            with zipfile.ZipFile(path, "w") as z:
                for name in PORTABLE:
                    z.writestr(name, b"MZ" + bytes(58) + (64).to_bytes(4, "little") + b"PE\0\0" + machine)
        write(b"\x64\x86")
        check_portable(path)
        with zipfile.ZipFile(path, "a") as z:
            z.writestr("extra.dll", b"")
        with self.assertRaises(ValueError):
            check_portable(path)
        write(b"\x4c\x01")
        with self.assertRaises(ValueError):
            check_portable(path)

    def test_android_abi_and_key(self):
        path = self.folder / self.names[4]
        for machine in [183, 62]:
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("assets/oled-display/release-key.pem", b"expected")
                for name in ANDROID_LIBS:
                    z.writestr("lib/arm64-v8a/" + name, b"\x7fELF\x02\x01" + bytes(12) + machine.to_bytes(2, "little"))
            if machine == 183:
                check_apk(path, "arm64-v8a", b"expected")
                with self.assertRaises(ValueError):
                    check_apk(path, "arm64-v8a", b"wrong")
            else:
                with self.assertRaises(ValueError):
                    check_apk(path, "arm64-v8a", b"expected")

    def test_both_apks_must_support_legacy_arm64_clients(self):
        path = self.folder / self.names[5]
        for abis in [("x86_64",), ("arm64-v8a",), ("arm64-v8a", "x86_64"),
                     ("arm64-v8a", "x86_64", "x86")]:
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("assets/oled-display/release-key.pem", b"expected")
                for abi in abis:
                    machine = 183 if abi == "arm64-v8a" else 62
                    for lib in ANDROID_LIBS:
                        z.writestr(f"lib/{abi}/{lib}", b"\x7fELF\x02\x01" + bytes(12)
                                   + machine.to_bytes(2, "little"))
            if len(abis) == 2:
                check_apk(path, "universal", b"expected")
            else:
                with self.assertRaises(ValueError):
                    check_apk(path, "universal", b"expected")

    def test_draft_checks_uploaded_assets(self):
        tag = "v1.2.3"
        (self.folder / "SHA256SUMS").write_text(manifest(self.folder, tag))
        (self.folder / "SHA256SUMS.sig").write_bytes(b"test")
        assets = [{"name": p.name, "state": "uploaded", "size": p.stat().st_size,
                   "digest": "sha256:" + digest(p)} for p in self.folder.iterdir()]
        assets.sort(key=lambda a: a["name"] != self.names[4])
        release = {"draft": True, "tag_name": tag, "assets": assets}
        verify_draft(self.folder, tag, release)
        verify_draft(self.folder, tag, dict(release, assets=list(reversed(assets))))
        for bad in [assets[:-1], assets + assets[:1],
                    [dict(assets[0], state="starter")] + assets[1:],
                    [dict(assets[0], digest="sha256:bad")] + assets[1:]]:
            with self.assertRaises(ValueError):
                verify_draft(self.folder, tag, dict(release, assets=bad))


if __name__ == "__main__":
    unittest.main()
