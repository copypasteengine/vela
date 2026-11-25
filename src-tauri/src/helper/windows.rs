#[cfg(target_os = "windows")]
use anyhow::{Context, Result, bail};
#[cfg(target_os = "windows")]
use std::{ffi::OsString, path::Path};

// ShellExecute receives one command line. Quote every argument using the
// Windows CRT rules, including backslashes immediately before a closing quote.
fn quoted_argument(value: &str) -> String {
    let mut result = String::from("\"");
    let mut slashes = 0;
    for ch in value.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        result.extend(std::iter::repeat_n(
            '\\',
            if ch == '"' { slashes * 2 + 1 } else { slashes },
        ));
        result.push(ch);
        slashes = 0;
    }
    result.extend(std::iter::repeat_n('\\', slashes * 2));
    result.push('"');
    result
}

#[cfg(target_os = "windows")]
pub(super) async fn run_authorized(
    helper: &Path,
    arguments: &[OsString],
    hold_alive: Option<Box<dyn std::any::Any + Send>>,
) -> Result<()> {
    let helper = helper.to_owned();
    let parameters = arguments
        .iter()
        .map(|arg| {
            arg.to_str()
                .map(quoted_argument)
                .context("助手参数包含无效的 Unicode 字符")
        })
        .collect::<Result<Vec<_>>>()?
        .join(" ");
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("vela-win-elevate".into())
        .spawn(move || {
            let _keep_alive = hold_alive;
            let outcome = run_authorized_blocking(&helper, &parameters);
            let _ = tx.send(outcome);
        })
        .context("无法创建管理员授权线程")?;
    rx.await.context("管理员授权线程意外中止")?
}

#[cfg(target_os = "windows")]
fn run_authorized_blocking(helper: &Path, parameters: &str) -> Result<()> {
    const AUTHORIZE_TIMEOUT_MS: u32 = 180_000;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            Com::{
                COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
            },
            Threading::{GetExitCodeProcess, WaitForSingleObject},
        },
        UI::{
            Shell::{
                SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
                ShellExecuteExW,
            },
            WindowsAndMessaging::SW_HIDE,
        },
    };
    // Shell elevation can invoke COM shell extensions. Initialize COM on
    // this dedicated OS thread and release it before exit.
    struct ComApartment;
    impl Drop for ComApartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let hr = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    anyhow::ensure!(hr >= 0, "无法初始化管理员授权组件（HRESULT {hr:#x}）");
    let _apartment = ComApartment;
    let wide = |value: &std::ffi::OsStr| value.encode_wide().chain(Some(0)).collect::<Vec<_>>();
    let file = wide(helper.as_os_str());
    let directory = wide(helper.parent().context("助手路径缺少安装目录")?.as_os_str());
    let parameters = wide(std::ffi::OsStr::new(parameters));
    let verb = wide(std::ffi::OsStr::new("runas"));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        lpDirectory: directory.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    // All strings remain alive through ShellExecuteExW. The returned process
    // handle is closed on every path after a successful launch.
    unsafe {
        if ShellExecuteExW(&mut info) == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(1223) {
                bail!("已取消管理员授权");
            }
            return Err(error).context("无法启动 TUN 助手管理员授权");
        }
        anyhow::ensure!(!info.hProcess.is_null(), "管理员授权未返回助手进程");
        let wait = WaitForSingleObject(info.hProcess, AUTHORIZE_TIMEOUT_MS);
        let mut code = 0;
        let result = if wait == WAIT_TIMEOUT {
            Err(anyhow::anyhow!("等待 TUN 助手授权完成超时"))
        } else if wait != WAIT_OBJECT_0 {
            Err(std::io::Error::last_os_error()).context("等待 TUN 助手操作失败")
        } else if GetExitCodeProcess(info.hProcess, &mut code) == 0 {
            Err(std::io::Error::last_os_error()).context("无法读取 TUN 助手退出状态")
        } else if code != 0 {
            Err(anyhow::anyhow!(
                "TUN 助手安装或卸载失败（退出码 {code}）。请以管理员身份查看 %ProgramData%\\Vela\\helper.log 中的安装错误"
            ))
        } else {
            Ok(())
        };
        CloseHandle(info.hProcess);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::quoted_argument;

    #[test]
    fn quotes_paths_with_spaces_unicode_quotes_and_trailing_slashes() {
        assert_eq!(
            quoted_argument(r"C:\用户\O'Brien 目录\token.tmp"),
            "\"C:\\用户\\O'Brien 目录\\token.tmp\""
        );
        assert_eq!(quoted_argument(""), "\"\"");
        assert_eq!(quoted_argument("a\"b"), "\"a\\\"b\"");
        assert_eq!(
            quoted_argument("C:\\dir with spaces\\"),
            "\"C:\\dir with spaces\\\\\""
        );
    }
}
