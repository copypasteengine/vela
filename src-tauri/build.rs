fn main() {
    println!("cargo:rerun-if-changed=windows-manifest.rc");
    println!("cargo:rerun-if-changed=windows-app.manifest");

    // Tauri's default resource is linked only into application binaries. Unit
    // tests also reach Wry's Common Controls v6 imports, so they need the same
    // activation manifest before the Windows loader can start the test harness.
    // Keep Tauri's icon/version resources, but embed the manifest exactly once
    // into every linkable target, including the library's unit test executable.
    let attributes = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
    tauri_build::try_build(attributes).expect("failed to build Tauri resources");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile_for_everything("windows-manifest.rc", embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed Windows activation manifest");
    }
}
