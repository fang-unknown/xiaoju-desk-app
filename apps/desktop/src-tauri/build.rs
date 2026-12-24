fn main() {
    println!("cargo:rerun-if-changed=../../oled-display");
    println!("cargo:rerun-if-changed=../../oled-display/index.html");
    println!("cargo:rerun-if-changed=../../oled-display/bridge.js");
    println!("cargo:rerun-if-changed=native/sherpa/sherpa_bridge.c");
    println!("cargo:rerun-if-changed=native/sherpa/c-api.h");
    println!("cargo:rustc-check-cfg=cfg(has_native_sherpa)");

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let libs_dir = std::path::PathBuf::from(&manifest_dir).join("libs");

    #[cfg(target_os = "macos")]
    {
        if libs_dir.join("libsherpa-onnx-c-api.dylib").is_file() {
            println!("cargo:rustc-cfg=has_native_sherpa");
            cc::Build::new()
                .file("native/sherpa/sherpa_bridge.c")
                .include("native/sherpa")
                .warnings(false)
                .compile("sherpa_bridge");
            println!("cargo:rustc-link-search=native={}", libs_dir.display());
            println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
            println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", libs_dir.display());
        }
    }

    #[cfg(target_os = "windows")]
    {
        if libs_dir.join("sherpa-onnx-c-api.lib").is_file() {
            println!("cargo:rustc-cfg=has_native_sherpa");
            cc::Build::new()
                .file("native/sherpa/sherpa_bridge.c")
                .include("native/sherpa")
                .warnings(false)
                .compile("sherpa_bridge");
            println!("cargo:rustc-link-search=native={}", libs_dir.display());
            println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
        }
    }

    tauri_build::build()
}
