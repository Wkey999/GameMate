fn main() {
    tauri_build::build();
    // Tauri passes resource.lib only to binaries. The lib test harness also
    // imports TaskDialogIndirect and needs the Common Controls v6 manifest.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-search=native={}", std::env::var("OUT_DIR").unwrap());
    }
}
