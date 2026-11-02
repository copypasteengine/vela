#[repr(C)]
struct DllVersionInfo {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
}

#[link(name = "comctl32")]
unsafe extern "system" {
    fn DllGetVersion(info: *mut DllVersionInfo) -> i32;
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
    let result = unsafe { DllGetVersion(&mut info) };
    assert!(result >= 0, "DllGetVersion failed: {result:#x}");
    assert_eq!(
        info.major, 6,
        "test executable must activate Common Controls v6"
    );
}
