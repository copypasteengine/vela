//! Native events are hints, coalesced before the existing bounded recovery path.
//! They never initiate connections after a user disconnects.
use crate::state::AppInner;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicU8, Ordering},
};
pub const ROUTE: u8 = 1;
pub const WAKE: u8 = 2;
#[derive(Default)]
pub struct Events {
    flags: AtomicU8,
    pub changed: tokio::sync::Notify,
    pub ui_changed: tokio::sync::Notify,
}
impl Events {
    pub fn signal(&self, flags: u8) {
        self.flags.fetch_or(flags, Ordering::SeqCst);
        self.changed.notify_one();
        self.ui_changed.notify_one();
    }
    pub fn take(&self) -> u8 {
        self.flags.swap(0, Ordering::SeqCst)
    }
}
pub fn start(inner: &Arc<AppInner>) {
    start_ui_emitter(Arc::downgrade(inner));
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    start_routes(Arc::downgrade(inner));
    #[cfg(target_os = "macos")]
    macos_wake(inner);
    #[cfg(target_os = "linux")]
    linux_wake(Arc::downgrade(inner));
    #[cfg(target_os = "windows")]
    windows::start(inner);
}
fn start_ui_emitter(inner: Weak<AppInner>) {
    tauri::async_runtime::spawn(async move {
        use tauri::Emitter;
        loop {
            let Some(app) = inner.upgrade() else {
                return;
            };
            if app.shutting_down.load(Ordering::SeqCst) {
                return;
            }
            let notify = Arc::clone(&app);
            drop(app);
            notify.network_events.ui_changed.notified().await;
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            let Some(app) = inner.upgrade() else {
                return;
            };
            if app.shutting_down.load(Ordering::SeqCst) {
                return;
            }
            app.invalidate_lan_ipv4_cache();
            if let Some(handle) = &app.app_handle {
                let _ = handle.emit("vela://network-changed", ());
            }
        }
    });
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn start_routes(inner: Weak<AppInner>) {
    std::thread::Builder::new()
        .name("vela-network-events".into())
        .spawn(move || {
            use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
            #[cfg(target_os = "macos")]
            let fd = unsafe { libc::socket(libc::AF_ROUTE, libc::SOCK_RAW, libc::AF_UNSPEC) };
            #[cfg(target_os = "linux")]
            let fd = unsafe {
                libc::socket(
                    libc::AF_NETLINK,
                    libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                    libc::NETLINK_ROUTE,
                )
            };
            if fd < 0 {
                return;
            }
            let socket = unsafe { OwnedFd::from_raw_fd(fd) };
            #[cfg(target_os = "macos")]
            unsafe {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            #[cfg(target_os = "linux")]
            {
                let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
                address.nl_family = libc::AF_NETLINK as u16;
                address.nl_groups = 1 | 0x10 | 0x100 | 0x40 | 0x400; // link, v4/v6 addresses and routes
                if unsafe {
                    libc::bind(
                        fd,
                        (&address as *const libc::sockaddr_nl).cast(),
                        std::mem::size_of_val(&address) as _,
                    )
                } != 0
                {
                    return;
                }
            }
            let mut buffer = [0u8; 16384];
            loop {
                let Some(app) = inner.upgrade() else {
                    return;
                };
                if app.shutting_down.load(Ordering::SeqCst) {
                    return;
                }
                drop(app);
                let mut poll = libc::pollfd {
                    fd: socket.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let count = unsafe { libc::poll(&mut poll, 1, 1000) };
                if count == 0 {
                    continue;
                }
                if count < 0 {
                    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    return;
                }
                if poll.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                    return;
                }
                let size = unsafe { libc::recv(fd, buffer.as_mut_ptr().cast(), buffer.len(), 0) };
                if size <= 0 {
                    continue;
                }
                #[cfg(target_os = "macos")]
                let relevant = size >= 4 && matches!(buffer[3], 1 | 2 | 3 | 12 | 13 | 14 | 17); // exclude our own RTM_GET queries
                #[cfg(target_os = "linux")]
                let relevant = size >= 16;
                if relevant {
                    if let Some(app) = inner.upgrade() {
                        app.network_events.signal(ROUTE);
                    }
                }
            }
        })
        .ok();
}
#[cfg(target_os = "macos")]
fn macos_wake(inner: &Arc<AppInner>) {
    let Some(app) = &inner.app_handle else {
        return;
    };
    let weak = Arc::downgrade(inner);
    let _ = app.run_on_main_thread(move || {
        use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
        let callback = block2::RcBlock::new(
            move |_: std::ptr::NonNull<objc2_foundation::NSNotification>| {
                if let Some(app) = weak.upgrade() {
                    app.network_events.signal(WAKE);
                }
            },
        );
        unsafe {
            let center = NSWorkspace::sharedWorkspace().notificationCenter();
            let observer = center.addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceDidWakeNotification),
                None,
                None,
                &callback,
            );
            // Exactly one observer per application process; the closure contains
            // only a Weak pointer. NSNotificationCenter retains the callback.
            std::mem::forget(observer);
        }
    });
}
#[cfg(target_os = "linux")]
fn linux_wake(inner: Weak<AppInner>) {
    tauri::async_runtime::spawn(async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        loop {
            if inner
                .upgrade()
                .is_none_or(|a| a.shutting_down.load(Ordering::SeqCst))
            {
                return;
            }
            let child = crate::process::command("dbus-monitor").args(["--system", "type='signal',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'"])
                .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true).spawn();
            let Ok(mut child) = child else {
                return;
            }; // gap-based fallback remains active without logind
            let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
            loop {
                tokio::select! {
                    result = lines.next_line() => match result {
                        Ok(Some(line)) if line.trim() == "boolean false" => { if let Some(app) = inner.upgrade() { app.network_events.signal(WAKE); } }
                        Ok(Some(_)) => {}, _ => break,
                    },
                    _ = tokio::time::sleep(std::time::Duration::from_secs(10)) => {
                        if inner.upgrade().is_none_or(|a| a.shutting_down.load(Ordering::SeqCst)) { return; }
                    }
                }
            }
            drop(child);
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        }
    });
}
#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use std::ffi::c_void;
    // Handles and callback contexts live on one worker. CancelMibChangeNotify2
    // waits for outstanding callbacks before the context is released.
    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn NotifyRouteChange2(
            family: u16,
            callback: unsafe extern "system" fn(*mut c_void, *const c_void, u32),
            context: *mut c_void,
            initial: u8,
            handle: *mut *mut c_void,
        ) -> u32;
        fn NotifyUnicastIpAddressChange(
            family: u16,
            callback: unsafe extern "system" fn(*mut c_void, *const c_void, u32),
            context: *mut c_void,
            initial: u8,
            handle: *mut *mut c_void,
        ) -> u32;
        fn NotifyIpInterfaceChange(
            family: u16,
            callback: unsafe extern "system" fn(*mut c_void, *const c_void, u32),
            context: *mut c_void,
            initial: u8,
            handle: *mut *mut c_void,
        ) -> u32;
        fn CancelMibChangeNotify2(handle: *mut c_void) -> u32;
    }
    #[repr(C)]
    struct PowerSubscription {
        callback: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> u32,
        context: *mut c_void,
    }
    #[link(name = "powrprof")]
    unsafe extern "system" {
        fn PowerRegisterSuspendResumeNotification(
            flags: u32,
            recipient: *const PowerSubscription,
            handle: *mut *mut c_void,
        ) -> u32;
        fn PowerUnregisterSuspendResumeNotification(handle: *mut c_void) -> u32;
    }
    unsafe extern "system" fn route(context: *mut c_void, _: *const c_void, _: u32) {
        if let Some(app) = unsafe { &*(context as *const Weak<AppInner>) }.upgrade() {
            app.network_events.signal(ROUTE);
        }
    }
    unsafe extern "system" fn power(context: *mut c_void, event: u32, _: *mut c_void) -> u32 {
        if matches!(event, 7 | 18) {
            if let Some(app) = unsafe { &*(context as *const Weak<AppInner>) }.upgrade() {
                app.network_events.signal(WAKE);
            }
        }
        0
    }
    pub fn start(inner: &Arc<AppInner>) {
        let weak = Arc::downgrade(inner);
        std::thread::Builder::new()
            .name("vela-network-events".into())
            .spawn(move || {
                let context = Box::into_raw(Box::new(weak));
                let mut routes = std::ptr::null_mut();
                let mut addresses = std::ptr::null_mut();
                let mut interfaces = std::ptr::null_mut();
                let mut wake = std::ptr::null_mut();
                let subscription = Box::into_raw(Box::new(PowerSubscription {
                    callback: power,
                    context: context.cast(),
                }));
                unsafe {
                    NotifyRouteChange2(0, route, context.cast(), 0, &mut routes);
                    NotifyUnicastIpAddressChange(0, route, context.cast(), 0, &mut addresses);
                    NotifyIpInterfaceChange(0, route, context.cast(), 0, &mut interfaces);
                    PowerRegisterSuspendResumeNotification(2, subscription, &mut wake);
                }
                loop {
                    if unsafe { &*context }
                        .upgrade()
                        .is_none_or(|a| a.shutting_down.load(Ordering::SeqCst))
                    {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                let mut safe = true;
                unsafe {
                    if !routes.is_null() {
                        safe &= CancelMibChangeNotify2(routes) == 0;
                    }
                    if !addresses.is_null() {
                        safe &= CancelMibChangeNotify2(addresses) == 0;
                    }
                    if !interfaces.is_null() {
                        safe &= CancelMibChangeNotify2(interfaces) == 0;
                    }
                    if !wake.is_null() {
                        safe &= PowerUnregisterSuspendResumeNotification(wake) == 0;
                    }
                    // The subscription lives on the heap because Windows may
                    // dispatch a power event after unregister failed. Only free
                    // it together with the context when every unregister worked.
                    if safe {
                        drop(Box::from_raw(subscription));
                        drop(Box::from_raw(context));
                    } // failed unregister must not leave dangling callback data
                }
            })
            .ok();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalesces_signals_without_losing_wake_to_route_churn() {
        let events = Events::default();
        for _ in 0..1000 {
            events.signal(ROUTE);
        }
        events.signal(WAKE);
        events.signal(ROUTE);
        assert_eq!(events.take(), ROUTE | WAKE);
        assert_eq!(events.take(), 0);
    }
}
