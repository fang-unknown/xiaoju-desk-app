fn main() {
    println!("cargo:rerun-if-changed=../../oled-display");
    println!("cargo:rerun-if-changed=../../oled-display/index.html");
    println!("cargo:rerun-if-changed=../../oled-display/bridge.js");
    tauri_build::build()
}
