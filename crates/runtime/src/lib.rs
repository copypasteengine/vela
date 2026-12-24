pub mod logs;
pub mod probe;

#[cfg(windows)]
pub fn process_exists(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut code = 0;
        let ok = GetExitCodeProcess(process, &mut code) != 0 && code == 259;
        CloseHandle(process);
        ok
    }
}

/// Flush the operating-system DNS resolver cache.
///
/// Windows TUN hands out Fake-IP addresses through the Windows DNS Client and
/// relies on sing-tun's graceful shutdown to call `DnsFlushResolverCache`.
/// Vela's privileged helper has to terminate the core (there is no console
/// close message), so that graceful path is skipped and Windows would keep
/// serving 198.18.x.x answers after disconnect. Call this after stopping the
/// core, on app startup, and from the stale-state cleanup command.
#[cfg(windows)]
pub fn flush_dns_cache() -> bool {
    #[link(name = "dnsapi")]
    unsafe extern "system" {
        fn DnsFlushResolverCache() -> i32;
    }
    // BOOL is non-zero on success. The API is the documented equivalent of
    // `ipconfig /flushdns`; keep the command as a fallback for restricted
    // sessions where the direct resolver call is denied.
    if unsafe { DnsFlushResolverCache() } != 0 {
        return true;
    }
    background_command("ipconfig")
        .arg("/flushdns")
        .status()
        .is_ok_and(|status| status.success())
}

/// Non-Windows platforms do not need an explicit flush here: the core handles
/// Unix signals and closes its TUN device gracefully.
#[cfg(not(windows))]
pub fn flush_dns_cache() -> bool {
    true
}

/// Background commands must not flash a console window on Windows.
pub fn background_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    let _ = &mut command;
    command
}
