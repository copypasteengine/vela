#[repr(C)]
struct DllVersionInfo {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(
        module: *mut std::ffi::c_void,
        name: *const std::ffi::c_char,
    ) -> *mut std::ffi::c_void;
}

#[test]
fn test_process_activates_common_controls_v6() {
    let mut info = DllVersionInfo {
        size: std::mem::size_of::<DllVersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
    };
    // This queries the actual DLL selected by the process activation context.
    // No window or dialog is opened on the CI desktop.
    // DllGetVersion is exported by the DLL but deliberately absent from the
    // Windows SDK's comctl32.lib; resolve it from the module already loaded.
    let name = "comctl32.dll\0".encode_utf16().collect::<Vec<_>>();
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    assert!(!module.is_null(), "Common Controls must already be loaded");
    let entry = unsafe { GetProcAddress(module, c"DllGetVersion".as_ptr()) };
    assert!(!entry.is_null(), "Common Controls must expose its version");
    let get_version: unsafe extern "system" fn(*mut DllVersionInfo) -> i32 =
        unsafe { std::mem::transmute(entry) };
    let result = unsafe { get_version(&mut info) };
    assert!(result >= 0, "DllGetVersion failed: {result:#x}");
    assert_eq!(
        info.major, 6,
        "test executable must activate Common Controls v6"
    );
    assert!(
        !unsafe { GetProcAddress(module, c"TaskDialogIndirect".as_ptr()) }.is_null(),
        "Tauri's dialog entry point must be available"
    );
}
