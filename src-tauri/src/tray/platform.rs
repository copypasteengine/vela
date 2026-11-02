use tauri::AppHandle;

/// Check the native event loop on its owning thread. While tracking a menu,
/// item properties can update, but structural replacements are deferred.
pub fn menu_tracking(app: &AppHandle) -> bool {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    if app
        .run_on_main_thread(move || {
            let _ = sender.send(tracking_on_main());
        })
        .is_err()
    {
        return true;
    }
    receiver
        .recv_timeout(std::time::Duration::from_millis(250))
        .unwrap_or(true)
}
#[cfg(target_os = "macos")]
fn tracking_on_main() -> bool {
    objc2_foundation::NSRunLoop::currentRunLoop()
        .currentMode()
        .is_some_and(|mode| mode.to_string().contains("EventTracking"))
}
#[cfg(target_os = "linux")]
fn tracking_on_main() -> bool {
    gtk::grab_get_current().is_some()
}
#[cfg(target_os = "windows")]
fn tracking_on_main() -> bool {
    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct GuiThreadInfo {
        size: u32,
        flags: u32,
        active: isize,
        focus: isize,
        capture: isize,
        menu_owner: isize,
        move_size: isize,
        caret: isize,
        rect: Rect,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetGUIThreadInfo(thread: u32, info: *mut GuiThreadInfo) -> i32;
    }
    let mut info: GuiThreadInfo = unsafe { std::mem::zeroed() };
    info.size = std::mem::size_of::<GuiThreadInfo>() as u32;
    unsafe { GetGUIThreadInfo(0, &mut info) != 0 && (info.flags & (4 | 8 | 16)) != 0 }
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn tracking_on_main() -> bool {
    false
}
