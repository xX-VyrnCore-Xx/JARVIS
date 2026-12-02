fn main() {
    // Only these commands exist; the capability file grants exactly them.
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(
            tauri_build::AppManifest::new().commands(&[
                "core_call",
                "core_stream_open",
                "core_stream_next",
                "core_stream_close",
            ]),
        ),
    )
    .expect("tauri build configuration");
}
