use crate::core::find_core_path;
use anyhow::{Context, Result, anyhow, bail};
use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

const RELEASE_API: &str = "https://api.github.com/repos/MetaCubeX/mihomo/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/MetaCubeX/mihomo/releases";
const DOWNLOAD_MIRRORS: [&str; 2] = ["https://gh-proxy.com/", "https://ghfast.top/"];
const MAX_ARCHIVE_BYTES: usize = 160 * 1024 * 1024;
const MAX_CORE_BYTES: usize = 256 * 1024 * 1024;
const MIN_CORE_BYTES: u64 = 1_000_000;

#[derive(Debug, Clone)]
pub struct CoreResolution {
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub source: String,
    pub warning: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CoreRelease {
    pub version: String,
    pub asset_name: String,
    pub download_url: String,
    pub digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

pub fn binary_name() -> &'static str {
    if cfg!(windows) {
        "mihomo.exe"
    } else {
        "mihomo"
    }
}

pub fn user_core_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("core")
}

pub fn ensure_user_core_dir(data_dir: &Path) -> Result<PathBuf> {
    let directory = user_core_dir(data_dir);
    std::fs::create_dir_all(&directory)?;
    crate::storage::restrict_dir(&directory)?;
    write_readme(&directory)?;
    Ok(directory)
}

pub fn resolve_core(data_dir: &Path, resource_dir: &Path) -> CoreResolution {
    let user_path = match ensure_user_core_dir(data_dir) {
        Ok(directory) => directory.join(binary_name()),
        Err(error) => {
            return CoreResolution {
                path: find_core_path(resource_dir),
                version: None,
                source: "bundled".into(),
                warning: Some(format!("无法准备用户内核目录：{error}")),
            };
        }
    };
    if user_path.is_file() {
        match inspect_core(&user_path) {
            Some(version) => {
                return CoreResolution {
                    path: Some(user_path),
                    version: Some(version),
                    source: "user".into(),
                    warning: None,
                };
            }
            None => {
                let bundled = find_core_path(resource_dir);
                return CoreResolution {
                    version: bundled.as_deref().and_then(inspect_core),
                    path: bundled,
                    source: "bundled".into(),
                    warning: Some(format!(
                        "用户内核 {} 无法运行，已回退到应用内置版本",
                        user_path.display()
                    )),
                };
            }
        }
    }
    let bundled = find_core_path(resource_dir);
    let version = bundled.as_deref().and_then(inspect_core);
    CoreResolution {
        path: bundled,
        version,
        source: "bundled".into(),
        warning: None,
    }
}

pub async fn resolve_core_async(data_dir: &Path, resource_dir: &Path) -> Result<CoreResolution> {
    let data_dir = data_dir.to_owned();
    let resource_dir = resource_dir.to_owned();
    tokio::task::spawn_blocking(move || resolve_core(&data_dir, &resource_dir))
        .await
        .context("内核检测任务失败")
}

pub fn inspect_core(path: &Path) -> Option<String> {
    let output = vela_runtime::probe::version_output(path).ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|line| {
            let name = line.to_ascii_lowercase();
            (name.contains("mihomo") || name.contains("clash meta"))
                && version_numbers(line).is_some()
        })
        .map(|line| line.chars().take(160).collect())
}

pub async fn fetch_latest_release() -> Result<CoreRelease> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(18))
        .user_agent("Vela/0.1")
        .build()?;
    let response = client
        .get(RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("连接 GitHub 检查内核更新失败")?;
    if !response.status().is_success() {
        bail!("检查内核更新失败：GitHub 返回 HTTP {}", response.status());
    }
    let release: GithubRelease =
        serde_json::from_slice(&crate::http::limited_body(response, 2 * 1024 * 1024).await?)
            .context("解析内核更新信息失败")?;
    let asset = select_asset(&release.assets).ok_or_else(|| {
        anyhow!(
            "最新版本 {} 没有适配当前平台 {} 的内核文件",
            release.tag_name,
            platform_label()
        )
    })?;
    Ok(CoreRelease {
        version: release.tag_name,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        digest: asset.digest.clone(),
    })
}

/// Owns a verified temporary binary. Dropping a cancelled/obsolete update never
/// replaces the active core, and always removes its staging file.
pub struct PreparedCore {
    temporary: PathBuf,
    destination: PathBuf,
    version: String,
}

impl Drop for PreparedCore {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temporary);
    }
}

impl PreparedCore {
    pub fn install(self) -> Result<CoreResolution> {
        replace_file(&self.temporary, &self.destination)?;
        Ok(CoreResolution {
            path: Some(self.destination.clone()),
            version: Some(self.version.clone()),
            source: "user".into(),
            warning: None,
        })
    }
}

pub async fn prepare_release(data_dir: &Path, release: &CoreRelease) -> Result<PreparedCore> {
    let directory = ensure_user_core_dir(data_dir)?;
    let archive = download_archive(release).await?;
    let asset_name = release.asset_name.clone();
    tokio::task::spawn_blocking(move || {
        let binary = unpack_core(&asset_name, &archive)?;
        anyhow::ensure!(
            (MIN_CORE_BYTES as usize..=MAX_CORE_BYTES).contains(&binary.len()),
            "解压后的 Mihomo 内核大小异常"
        );
        // The worker owns cleanup even if its async caller is cancelled while
        // decompressing or checking the executable.
        let mut prepared = PreparedCore {
            temporary: directory.join(format!("{}.{}.tmp", binary_name(), uuid::Uuid::new_v4())),
            destination: directory.join(binary_name()),
            version: String::new(),
        };
        std::fs::write(&prepared.temporary, binary)?;
        set_executable(&prepared.temporary)?;
        prepared.version = inspect_core(&prepared.temporary)
            .context("下载的 Mihomo 内核无法执行，未替换当前版本")?;
        Ok(prepared)
    })
    .await
    .context("准备内核更新失败")?
}

async fn download_archive(release: &CoreRelease) -> Result<Vec<u8>> {
    let mut candidates = vec![(release.download_url.clone(), 25u64, false)];
    if release.digest.as_deref().is_some_and(valid_sha256_digest) {
        candidates.extend(
            DOWNLOAD_MIRRORS
                .iter()
                .map(|mirror| (format!("{mirror}{}", release.download_url), 90u64, true)),
        );
    }
    let mut errors = Vec::new();
    for (url, timeout_seconds, mirrored) in candidates {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(timeout_seconds))
            .user_agent("Vela/0.1")
            .build()?;
        let result = async {
            let response = client.get(&url).send().await?;
            if !response.status().is_success() {
                bail!("HTTP {}", response.status());
            }
            if response
                .content_length()
                .is_some_and(|size| size == 0 || size > MAX_ARCHIVE_BYTES as u64)
            {
                bail!("文件大小异常");
            }
            let archive = crate::http::limited_body(response, MAX_ARCHIVE_BYTES).await?;
            if archive.is_empty() || archive.len() > MAX_ARCHIVE_BYTES {
                bail!("文件大小异常");
            }
            if mirrored && release.digest.is_none() {
                bail!("镜像下载缺少 SHA-256 校验值");
            }
            verify_digest(&archive, release.digest.as_deref())?;
            Ok::<_, anyhow::Error>(archive)
        }
        .await;
        match result {
            Ok(archive) => return Ok(archive),
            Err(error) => errors.push(format!(
                "{}{}：{error}",
                if mirrored { "镜像 " } else { "官方源 " },
                host_label(&url)
            )),
        }
    }
    bail!("下载 Mihomo 内核失败（{}）", errors.join("；"))
}

fn host_label(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| "未知地址".into())
}

pub fn open_core_dir(data_dir: &Path) -> Result<()> {
    let directory = ensure_user_core_dir(data_dir)?;
    open_path(&directory)
}

pub(crate) fn current_core_dir(path: Option<&Path>) -> Result<PathBuf> {
    let path = path.context("未检测到可用内核，请先重新检测或下载内核")?;
    anyhow::ensure!(path.is_file(), "当前内核文件已不存在，请先重新检测");
    Ok(path
        .parent()
        .context("无法确定当前内核所在目录")?
        .to_owned())
}

pub fn open_releases_page() -> Result<()> {
    open_url(RELEASES_PAGE)
}

pub fn archive_name_for_platform(version: &str) -> String {
    let platform = if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    };
    let extension = if cfg!(windows) { "zip" } else { "gz" };
    format!("mihomo-{platform}-{arch}-{version}.{extension}")
}

fn select_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    let extension = if cfg!(windows) { ".zip" } else { ".gz" };
    let prefix = {
        let platform = if cfg!(target_os = "macos") {
            "mihomo-darwin-"
        } else if cfg!(windows) {
            "mihomo-windows-"
        } else {
            "mihomo-linux-"
        };
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64-"
        } else {
            "amd64-"
        };
        format!("{platform}{arch}")
    };
    assets
        .iter()
        .find(|asset| {
            asset
                .name
                .strip_prefix(&prefix)
                .is_some_and(|rest| rest.starts_with('v'))
                && asset.name.ends_with(extension)
                && !asset.name.contains("compatible")
        })
        .or_else(|| {
            assets.iter().find(|asset| {
                asset.name.starts_with(&prefix)
                    && asset.name.ends_with(extension)
                    && !asset.name.contains("compatible")
            })
        })
}

fn unpack_core(asset_name: &str, archive: &[u8]) -> Result<Vec<u8>> {
    if asset_name.ends_with(".gz") {
        let decoder = GzDecoder::new(Cursor::new(archive));
        let mut limited = decoder.take(MAX_CORE_BYTES as u64 + 1);
        let mut binary = Vec::new();
        limited.read_to_end(&mut binary)?;
        if binary.len() > MAX_CORE_BYTES {
            bail!("Mihomo 内核解压后过大");
        }
        return Ok(binary);
    }
    if asset_name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(Cursor::new(archive))?;
        for index in 0..zip.len() {
            let entry = zip.by_index(index)?;
            if !entry.is_file() {
                continue;
            }
            let name = entry.name().rsplit('/').next().unwrap_or(entry.name());
            if !name.to_ascii_lowercase().starts_with("mihomo") {
                continue;
            }
            if entry.size() > MAX_CORE_BYTES as u64 {
                bail!("Mihomo 内核解压后过大");
            }
            let mut binary = Vec::with_capacity(entry.size() as usize);
            entry
                .take(MAX_CORE_BYTES as u64 + 1)
                .read_to_end(&mut binary)?;
            anyhow::ensure!(binary.len() <= MAX_CORE_BYTES, "Mihomo 内核解压后过大");
            return Ok(binary);
        }
        bail!("ZIP 中没有找到 Mihomo 内核文件");
    }
    bail!("不支持的内核压缩格式：{asset_name}");
}

fn verify_digest(archive: &[u8], digest: Option<&str>) -> Result<()> {
    let Some(digest) = digest else {
        return Ok(());
    };
    anyhow::ensure!(
        valid_sha256_digest(digest),
        "Mihomo 下载文件的校验值格式不受支持"
    );
    let expected = digest.strip_prefix("sha256:").unwrap();
    let actual = Sha256::digest(archive)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if !actual.eq_ignore_ascii_case(expected.trim()) {
        bail!("Mihomo 下载文件 SHA-256 校验失败");
    }
    Ok(())
}

fn valid_sha256_digest(value: &str) -> bool {
    value
        .strip_prefix("sha256:")
        .is_some_and(|value| value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn replace_file(temporary: &Path, destination: &Path) -> Result<()> {
    let backup = destination.with_file_name(format!("{}.backup", binary_name()));
    if backup.exists() {
        let _ = std::fs::remove_file(&backup);
    }
    let had_previous = destination.exists();
    if had_previous {
        std::fs::rename(destination, &backup)
            .with_context(|| format!("无法备份旧内核：{}", destination.display()))?;
    }
    match std::fs::rename(temporary, destination) {
        Ok(()) => Ok(()),
        Err(error) => {
            if had_previous && backup.exists() {
                let _ = std::fs::rename(&backup, destination);
            }
            let _ = std::fs::remove_file(temporary);
            Err(error).context("替换 Mihomo 内核失败")
        }
    }
}

fn write_readme(directory: &Path) -> Result<()> {
    let path = directory.join("README.txt");
    let content = format!(
        "Vela 自定义 Mihomo 内核\n\
         ============================\n\n\
         应用会优先使用本目录中的内核；文件无效或不存在时才回退到应用内置内核。\n\n\
         首次使用时本目录只有 README.txt，没有内核文件是正常的。\n\
         内置内核保存在应用安装目录，可在设置中点击“打开当前内核位置”查看。\n\
         应用内下载更新或手动安装后，自定义内核才会保存在本目录。\n\n\
         文件名必须严格为：{binary}\n\
         完整路径示例：{example}\n\n\
         手动安装：\n\
         1. 在浏览器打开内核下载页 {releases}\n\
         2. 下载适配 {platform} 的 {archive_hint}\n\
         3. macOS / Linux 解压得到 mihomo 可执行文件；Windows 解压得到 mihomo.exe\n\
         4. 删除文件名后的版本号，只保留 {binary}\n\
         5. 把它放进本目录，回到 Vela 设置页点“重新检测”\n\n\
         注意：这里只放内核可执行文件，不要放 Clash/Mihomo YAML 配置。\n\
         应用会校验内核能否运行；替换失败时保留 .backup 文件。\n",
        binary = binary_name(),
        example = directory.join(binary_name()).display(),
        releases = RELEASES_PAGE,
        platform = platform_label(),
        archive_hint = archive_name_for_platform("<版本号>"),
    );
    if std::fs::read_to_string(&path).ok().as_deref() != Some(content.as_str()) {
        std::fs::write(&path, content)?;
        crate::storage::restrict_file(&path)?;
    }
    Ok(())
}

fn platform_label() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn set_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

pub(crate) fn open_path(path: &Path) -> Result<()> {
    let path = std::path::absolute(path).context("无法确定目录路径")?;
    let metadata = std::fs::metadata(&path).context("无法读取要打开的目录")?;
    anyhow::ensure!(metadata.is_dir(), "要打开的路径不是目录");
    #[cfg(windows)]
    {
        return windows_shell::open_directory(path);
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = vela_runtime::background_command("open");
            command.arg(path);
            command
        };
        #[cfg(all(not(target_os = "macos"), not(windows)))]
        let mut command = {
            let mut command = vela_runtime::background_command("xdg-open");
            command.arg(path);
            command
        };
        let status = command.status().context("无法打开目录")?;
        if status.success() {
            Ok(())
        } else {
            bail!("系统未能打开目录")
        }
    }
}

#[cfg(windows)]
mod windows_shell {
    use super::*;
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};

    #[repr(C)]
    struct ShellExecuteInfo {
        size: u32,
        mask: u32,
        window: *mut c_void,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
        instance: *mut c_void,
        id_list: *mut c_void,
        class: *const u16,
        class_key: *mut c_void,
        hot_key: u32,
        icon_or_monitor: *mut c_void,
        process: *mut c_void,
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    pub(super) fn open_directory(path: PathBuf) -> Result<()> {
        // Use a dedicated STA so shell handlers work regardless of the IPC
        // caller's COM apartment. No process exit code is an Explorer success
        // signal: it can hand the request to another process and exit nonzero.
        std::thread::Builder::new()
            .name("open-directory".into())
            .spawn(move || {
                let initialized = unsafe { CoInitializeEx(ptr::null_mut(), 0x2 | 0x4) };
                anyhow::ensure!(
                    initialized >= 0,
                    "无法初始化 Windows 目录打开服务（HRESULT {initialized:#x}）"
                );
                let _apartment = Apartment;
                let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                let verb: Vec<u16> = "open\0".encode_utf16().collect();
                let mut info: ShellExecuteInfo = unsafe { std::mem::zeroed() };
                info.size = std::mem::size_of::<ShellExecuteInfo>() as u32;
                // Wait for dispatch before leaving COM, and report errors in the
                // app instead of a second shell error dialog. No process handle.
                info.mask = 0x100 | 0x400; // SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI
                info.verb = verb.as_ptr();
                info.file = file.as_ptr();
                info.show = 1; // SW_SHOWNORMAL
                if unsafe { ShellExecuteExW(&mut info) } == 0 {
                    return Err(std::io::Error::last_os_error()).context("Windows 未能打开目录");
                }
                Ok(())
            })
            .context("无法启动目录打开任务")?
            .join()
            .map_err(|_| anyhow!("目录打开任务异常退出"))?
    }
}

pub(crate) fn open_url(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = vela_runtime::background_command("open");
        command.arg(url);
        command
    };
    #[cfg(windows)]
    let mut command = {
        let mut command = vela_runtime::background_command("cmd");
        command.args(["/C", "start", "", url]);
        command
    };
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    let mut command = {
        let mut command = vela_runtime::background_command("xdg-open");
        command.arg(url);
        command
    };
    let status = command.status().context("无法打开下载页")?;
    if status.success() {
        Ok(())
    } else {
        bail!("系统未能打开内核下载页")
    }
}

pub fn is_newer_version(current: Option<&str>, latest: &str) -> bool {
    let Some(latest) = version_numbers(latest) else {
        return current.map(str::trim) != Some(latest.trim());
    };
    let Some(current) = current.and_then(version_numbers) else {
        return true;
    };
    latest > current
}

fn version_numbers(value: &str) -> Option<Vec<u64>> {
    // Only accept a dotted version token. Starting at the first digit would
    // pick up architecture/build digits such as x86_64 or arm64.
    static VERSION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\bv?(\d+(?:\.\d+){1,2})").expect("valid version pattern")
    });
    let version = VERSION.captures(value)?.get(1)?.as_str();
    version
        .split('.')
        .map(str::parse::<u64>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()
        .filter(|numbers| !numbers.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{is_newer_version, verify_digest, version_numbers};
    use sha2::{Digest, Sha256};

    #[cfg(unix)]
    #[tokio::test]
    async fn prepared_update_only_replaces_on_commit_and_dropped_staging_is_removed() {
        let archive = crate::test_support::core_update_archive();
        let digest = format!("sha256:{:x}", Sha256::digest(&archive));
        let server = crate::test_support::HttpFixture::new(move |_| {
            crate::test_support::http_response("200 OK", "", &archive)
        })
        .await;
        let dir = crate::test_support::TestDir::new();
        let destination = super::ensure_user_core_dir(dir.path())
            .unwrap()
            .join(super::binary_name());
        std::fs::write(&destination, b"original core").unwrap();
        let release = super::CoreRelease {
            version: "v999.0.0".into(),
            asset_name: "mihomo.gz".into(),
            download_url: server.url(),
            digest: Some(digest),
        };
        let prepared = super::prepare_release(dir.path(), &release).await.unwrap();
        let staging = prepared.temporary.clone();
        assert!(staging.exists());
        assert_eq!(std::fs::read(&destination).unwrap(), b"original core");
        drop(prepared);
        assert!(!staging.exists());
        assert_eq!(std::fs::read(&destination).unwrap(), b"original core");
        let prepared = super::prepare_release(dir.path(), &release).await.unwrap();
        let staging = prepared.temporary.clone();
        let resolution = prepared.install().unwrap();
        assert!(!staging.exists());
        assert_eq!(resolution.path.as_deref(), Some(destination.as_path()));
        assert!(resolution.version.unwrap().contains("v999.0.0"));
        assert_eq!(
            std::fs::read(destination.with_file_name(format!("{}.backup", super::binary_name())))
                .unwrap(),
            b"original core"
        );
    }

    #[test]
    fn current_core_location_tracks_the_selected_binary_separately_from_user_installation() {
        let dir = crate::test_support::TestDir::new();
        let bundled_dir = dir.path().join("应用 安装目录");
        std::fs::create_dir_all(&bundled_dir).unwrap();
        let bundled = bundled_dir.join(super::binary_name());
        std::fs::write(&bundled, b"location fixture, never executed").unwrap();
        let custom = super::ensure_user_core_dir(&dir.path().join("用户 data")).unwrap();
        assert!(custom.join("README.txt").is_file());
        assert!(!custom.join(super::binary_name()).exists());
        assert_eq!(
            super::current_core_dir(Some(&bundled)).unwrap(),
            bundled_dir
        );
        let installed = custom.join(super::binary_name());
        std::fs::copy(&bundled, &installed).unwrap();
        assert_eq!(super::current_core_dir(Some(&installed)).unwrap(), custom);
        std::fs::remove_file(&installed).unwrap();
        assert!(super::current_core_dir(Some(&installed)).is_err());
        assert!(super::current_core_dir(Some(&custom)).is_err());
        assert!(super::current_core_dir(None).is_err());
    }

    #[test]
    fn opening_a_missing_directory_or_a_file_reports_an_error_without_launching_it() {
        let dir = crate::test_support::TestDir::new();
        assert!(super::open_path(&dir.path().join("missing")).is_err());
        let file = dir.path().join("not-a-directory.txt");
        std::fs::write(&file, b"must not open").unwrap();
        assert!(super::open_path(&file).is_err());
    }

    #[test]
    fn unsupported_or_malformed_digests_never_count_as_verified_downloads() {
        assert!(verify_digest(b"payload", None).is_ok());
        assert!(verify_digest(b"payload", Some("sha512:unverified")).is_err());
        assert!(verify_digest(b"payload", Some("sha256:short")).is_err());
        let digest = format!("sha256:{:x}", Sha256::digest(b"payload"));
        assert!(verify_digest(b"payload", Some(&digest)).is_ok());
        assert!(verify_digest(b"tampered", Some(&digest)).is_err());
    }

    #[test]
    fn compares_release_versions_numerically() {
        assert!(is_newer_version(Some("v1.19.9"), "v1.19.10"));
        assert!(!is_newer_version(Some("v1.19.33"), "v1.19.33"));
        assert!(!is_newer_version(
            Some("v1.19.33"),
            "Mihomo Meta v1.19.33 darwin arm64 with go1.26.10"
        ));
        assert!(is_newer_version(None, "v1.19.33"));
        assert_eq!(
            version_numbers("Mihomo Meta v1.19.33").unwrap()[..3],
            [1, 19, 33]
        );
    }

    #[test]
    #[cfg(unix)]
    fn unrelated_executable_is_not_accepted_as_a_mihomo_core() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("vela-invalid-core-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, "#!/bin/sh\necho 'unrelated-tool version 7.0'\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let result = super::inspect_core(&path);
        std::fs::remove_file(path).unwrap();
        assert!(result.is_none());
    }
}

#[cfg(all(test, unix))]
mod audit_additional {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn audit_core_version_probe_should_have_a_deadline() {
        let dir = crate::test_support::TestDir::new();
        let path = dir.path().join("slow-core");
        // Finite fixture: proves blocking without leaving a hung process behind.
        std::fs::write(&path, "#!/bin/sh\nexec sleep 6\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let started = std::time::Instant::now();
        let _ = inspect_core(&path);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "version probe blocked for {:?}; startup / config lock stayed blocked",
            started.elapsed()
        );
    }
}
