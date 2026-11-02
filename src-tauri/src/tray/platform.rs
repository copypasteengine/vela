// Installed on the UI thread. Native popup loops keep processing platform
// timers even when the framework's outer event queue waits for dismissal.
// Callbacks do no network work and stop when they return false.
#[cfg(target_os = "macos")]
pub fn start_menu_updates(update: impl FnMut() -> bool + 'static) -> anyhow::Result<()> {
    use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};
    let update = std::cell::RefCell::new(update);
    let block = block2::RcBlock::new(move |timer: std::ptr::NonNull<NSTimer>| {
        if let Ok(mut update) = update.try_borrow_mut() {
            if !update() {
                unsafe { timer.as_ref() }.invalidate();
            }
        }
    });
    // The timer and captured native menu stay on the main run loop throughout
    // their lifetime; CommonModes includes AppKit's menu tracking mode.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_repeats_block(0.2, true, &block);
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn start_menu_updates(mut update: impl FnMut() -> bool + 'static) -> anyhow::Result<()> {
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        if update() {
            gtk::glib::ControlFlow::Continue
        } else {
            gtk::glib::ControlFlow::Break
        }
    });
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn start_menu_updates(update: impl FnMut() -> bool + 'static) -> anyhow::Result<()> {
    windows_timer::start(Box::new(update))
}

#[cfg(target_os = "windows")]
mod windows_timer {
    use std::{cell::RefCell, collections::HashMap};
    thread_local! {
        static CALLBACKS: RefCell<HashMap<usize, Box<dyn FnMut() -> bool>>> = RefCell::new(HashMap::new());
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetTimer(
            window: *mut std::ffi::c_void,
            id: usize,
            millis: u32,
            callback: Option<unsafe extern "system" fn(*mut std::ffi::c_void, u32, usize, u32)>,
        ) -> usize;
        fn KillTimer(window: *mut std::ffi::c_void, id: usize) -> i32;
    }
    unsafe extern "system" fn tick(_: *mut std::ffi::c_void, _: u32, id: usize, _: u32) {
        // Do not borrow the map across native calls, which can pump messages.
        if let Some(mut update) = CALLBACKS.with(|items| items.borrow_mut().remove(&id)) {
            if update() {
                CALLBACKS.with(|items| items.borrow_mut().insert(id, update));
            } else {
                unsafe {
                    KillTimer(std::ptr::null_mut(), id);
                }
            }
        }
    }
    pub fn start(update: Box<dyn FnMut() -> bool>) -> anyhow::Result<()> {
        // Created on the UI thread; TrackPopupMenu dispatches WM_TIMER there.
        let id = unsafe { SetTimer(std::ptr::null_mut(), 0, 200, Some(tick)) };
        anyhow::ensure!(id != 0, "无法初始化托盘状态更新");
        CALLBACKS.with(|items| items.borrow_mut().insert(id, update));
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub fn tracking_on_main() -> bool {
    objc2_foundation::NSRunLoop::currentRunLoop()
        .currentMode()
        .is_some_and(|mode| mode.to_string().contains("EventTracking"))
}
#[cfg(target_os = "linux")]
pub fn tracking_on_main() -> bool {
    gtk::grab_get_current().is_some()
}
#[cfg(target_os = "windows")]
pub fn tracking_on_main() -> bool {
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
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    let mut info: GuiThreadInfo = unsafe { std::mem::zeroed() };
    info.size = std::mem::size_of::<GuiThreadInfo>() as u32;
    // A zero thread ID queries the global foreground thread, which can differ
    // from the menu's UI thread during focus changes. Inspect our own popup.
    unsafe {
        GetGUIThreadInfo(GetCurrentThreadId(), &mut info) != 0 && (info.flags & (4 | 8 | 16)) != 0
    }
}
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn tracking_on_main() -> bool {
    false
}
