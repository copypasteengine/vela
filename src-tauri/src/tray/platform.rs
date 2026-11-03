// Installed on the UI thread. Native popup loops keep processing platform
// messages even when the framework's outer event queue waits for dismissal.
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
    windows_updates::start(Box::new(update))
}

#[cfg(target_os = "windows")]
mod windows_updates {
    use std::{
        cell::RefCell,
        collections::HashMap,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        time::Duration,
    };
    type Hwnd = *mut std::ffi::c_void;
    type SubclassProc = unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;
    const UPDATE: u32 = 0x8001; // WM_APP + 1, private to our message window.
    struct Callback {
        update: Box<dyn FnMut() -> bool>,
        pending: Arc<AtomicBool>,
        // Dropping the sender stops the wake-up worker before window teardown.
        _stop: mpsc::Sender<()>,
    }
    thread_local! {
        static CALLBACKS: RefCell<HashMap<usize, Callback>> = RefCell::new(HashMap::new());
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExW(
            extended_style: u32,
            class: *const u16,
            name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: Hwnd,
            instance: Hwnd,
            parameter: Hwnd,
        ) -> Hwnd;
        fn DestroyWindow(window: Hwnd) -> i32;
        fn PostMessageW(window: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
    }
    #[link(name = "comctl32")]
    unsafe extern "system" {
        fn SetWindowSubclass(window: Hwnd, callback: SubclassProc, id: usize, data: usize) -> i32;
        fn RemoveWindowSubclass(window: Hwnd, callback: SubclassProc, id: usize) -> i32;
        fn DefSubclassProc(window: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    }
    unsafe extern "system" fn dispatch(
        window: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        _: usize,
        _: usize,
    ) -> isize {
        if message == UPDATE {
            tick(window);
            return 0;
        }
        if message == 0x0082 {
            // WM_NCDESTROY
            CALLBACKS.with(|items| items.borrow_mut().remove(&(window as usize)));
            unsafe { RemoveWindowSubclass(window, dispatch, 1) };
        }
        unsafe { DefSubclassProc(window, message, wparam, lparam) }
    }
    fn tick(window: Hwnd) {
        // Do not borrow the map across native calls, which can pump messages.
        if let Some(mut callback) =
            CALLBACKS.with(|items| items.borrow_mut().remove(&(window as usize)))
        {
            if (callback.update)() {
                let pending = callback.pending.clone();
                CALLBACKS.with(|items| items.borrow_mut().insert(window as usize, callback));
                pending.store(false, Ordering::Release);
            } else {
                // Keep pending=true so the worker cannot enqueue another
                // callback while its stop channel closes and HWND is destroyed.
                drop(callback);
                unsafe { DestroyWindow(window) };
            }
        }
    }
    pub fn start(update: Box<dyn FnMut() -> bool>) -> anyhow::Result<()> {
        // Generated WM_TIMER messages have lowest priority and can starve in
        // WebView2/native popup loops. A coalesced WM_APP message has normal
        // posted-message priority and dispatches on the owning UI thread.
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                -3isize as Hwnd, // HWND_MESSAGE
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        anyhow::ensure!(!window.is_null(), "无法初始化托盘状态更新窗口");
        if unsafe { SetWindowSubclass(window, dispatch, 1, 0) } == 0 {
            unsafe { DestroyWindow(window) };
            anyhow::bail!("无法初始化托盘状态更新回调");
        }
        let pending = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = mpsc::channel();
        let wake_pending = pending.clone();
        let hwnd = window as usize;
        let worker = std::thread::Builder::new()
            .name("native-menu-wake".into())
            .spawn(move || {
                while matches!(
                    stopped.recv_timeout(Duration::from_millis(200)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    if wake_pending.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    // At most one message is queued per updater. The callback
                    // clears pending only after completing its UI work.
                    if unsafe { PostMessageW(hwnd as Hwnd, UPDATE, 0, 0) } == 0 {
                        break;
                    }
                }
            });
        if let Err(error) = worker {
            unsafe { DestroyWindow(window) };
            return Err(error.into());
        }
        CALLBACKS.with(|items| {
            items.borrow_mut().insert(
                hwnd,
                Callback {
                    update,
                    pending,
                    _stop: stop,
                },
            )
        });
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{cell::Cell, rc::Rc, time::Instant};

        #[repr(C)]
        struct Message {
            hwnd: Hwnd,
            message: u32,
            wparam: usize,
            lparam: isize,
            time: u32,
            x: i32,
            y: i32,
            private: u32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn PeekMessageW(
                message: *mut Message,
                hwnd: Hwnd,
                first: u32,
                last: u32,
                remove: u32,
            ) -> i32;
            fn DispatchMessageW(message: *const Message) -> isize;
        }

        #[test]
        fn native_updates_survive_a_busy_message_queue_and_stop_cleanly() {
            // Own a real Win32 queue on an isolated thread. Keep a normal
            // posted message pending on every turn: generated WM_TIMER work
            // cannot run in this situation, but our updates must still run.
            std::thread::spawn(|| {
                let calls = Rc::new(Cell::new(0));
                let observed = calls.clone();
                start(Box::new(move || {
                    observed.set(observed.get() + 1);
                    observed.get() < 3
                }))
                .unwrap();
                let hwnd = CALLBACKS.with(|items| *items.borrow().keys().next().unwrap()) as Hwnd;
                let deadline = Instant::now() + Duration::from_secs(5);
                while calls.get() < 3 && Instant::now() < deadline {
                    unsafe {
                        assert_ne!(PostMessageW(hwnd, 0, 0, 0), 0); // WM_NULL
                        let mut message: Message = std::mem::zeroed();
                        if PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, 1) != 0 {
                            DispatchMessageW(&message);
                        }
                    }
                    std::thread::yield_now();
                }
                assert_eq!(
                    calls.get(),
                    3,
                    "native updates starved behind queued messages"
                );
                assert!(CALLBACKS.with(|items| items.borrow().is_empty()));
            })
            .join()
            .unwrap();
        }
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
