fn main() {
    println!("cargo:rerun-if-changed=../../oled-display");
    println!("cargo:rerun-if-changed=../../oled-display/index.html");
    println!("cargo:rerun-if-changed=../../oled-display/bridge.js");
    println!("cargo:rerun-if-changed=../../oled-display/standalone.js");
    println!("cargo:rerun-if-changed=../../oled-display/manifest.json");
    println!("cargo:rerun-if-changed=../../oled-display/sw.js");
    println!("cargo:rerun-if-changed=native/macos/nowplaying_watch.swift");
    println!("cargo:rerun-if-changed=native/macos/sysbeat_watch.swift");
    println!("cargo:rerun-if-changed=native/sherpa/sherpa_bridge.c");
    println!("cargo:rerun-if-changed=native/sherpa/c-api.h");
    println!("cargo:rerun-if-changed=libs");
    println!("cargo:rustc-check-cfg=cfg(has_native_sherpa)");

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let libs_dir = std::path::PathBuf::from(&manifest_dir).join("libs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    if target_os == "macos" {
        // Tauri validates nested executables before signing the outer app.
        // Unlike arm64, ld does not ad-hoc sign Intel executables by default.
        if target_arch == "x86_64" {
            println!("cargo:rustc-link-arg-bins=-Wl,-adhoc_codesign");
        }
        let helpers_dir = std::path::PathBuf::from(&manifest_dir).join("helpers");
        let _ = std::fs::create_dir_all(&helpers_dir);
        let swift_target = match target_arch.as_str() {
            "x86_64" => "x86_64-apple-macos13.0",
            _ => "arm64-apple-macos13.0",
        };
        let expected_lipo_arch = match target_arch.as_str() {
            "x86_64" => "x86_64",
            _ => "arm64",
        };
        let swift_helpers = [
            ("native/macos/sysbeat_watch.swift", "xiaoju-sysbeat-watch"),
            ("native/macos/nowplaying_watch.swift", "xiaoju-nowplaying-watch"),
        ];
        if std::path::Path::new("/usr/bin/swiftc").is_file() {
            for (src_rel, bin_name) in swift_helpers {
                let src = std::path::PathBuf::from(&manifest_dir).join(src_rel);
                let out = helpers_dir.join(bin_name);
                let arch_matches = std::process::Command::new("/usr/bin/lipo")
                    .args(["-archs"])
                    .arg(&out)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| {
                        String::from_utf8_lossy(&o.stdout)
                            .split_whitespace()
                            .any(|a| a == expected_lipo_arch)
                    })
                    .unwrap_or(false);
                let need_build = !arch_matches
                    || match (
                        std::fs::metadata(&src).and_then(|m| m.modified()),
                        std::fs::metadata(&out).and_then(|m| m.modified()),
                    ) {
                        (Ok(s_t), Ok(o_t)) => s_t > o_t,
                        _ => true,
                    };
                if need_build {
                    let status = std::process::Command::new("/usr/bin/swiftc")
                        .args(["-O", "-target", swift_target, "-o"])
                        .arg(&out)
                        .arg(&src)
                        .status();
                    if let Ok(st) = status {
                        if !st.success() {
                            println!(
                                "cargo:warning=Failed to precompile macOS helper {} ({})",
                                bin_name, swift_target
                            );
                        }
                    }
                }
            }
        }
    }

    if target_os == "macos" && libs_dir.join("libsherpa-onnx-c-api.dylib").is_file() {
        println!("cargo:rustc-cfg=has_native_sherpa");
        cc::Build::new()
            .file("native/sherpa/sherpa_bridge.c")
            .include("native/sherpa")
            .warnings(false)
            .compile("sherpa_bridge");
        println!("cargo:rustc-link-search=native={}", libs_dir.display());
        println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
        // tauri-build emits the Frameworks rpath for the bundled macOS libraries.
        if std::env::var("PROFILE").as_deref() != Ok("release") {
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", libs_dir.display());
        }
    } else if target_os == "windows" && libs_dir.join("sherpa-onnx-c-api.lib").is_file() {
        println!("cargo:rustc-cfg=has_native_sherpa");
        cc::Build::new()
            .file("native/sherpa/sherpa_bridge.c")
            .include("native/sherpa")
            .warnings(false)
            .compile("sherpa_bridge");
        println!("cargo:rustc-link-search=native={}", libs_dir.display());
        println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
    }

    tauri_build::build()
}
