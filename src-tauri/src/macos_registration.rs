//! Refresh discovery after an installation, including reinstalling the same version.
//! Directory metadata is refreshed; the signed bundle contents are never rewritten.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const c_void,
        bytes: *const u8,
        len: isize,
        is_directory: u8,
    ) -> *const c_void;
    fn CFRelease(value: *const c_void);
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSRegisterURL(url: *const c_void, update: u8) -> i32;
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
struct Installation {
    path: PathBuf,
    device: u64,
    inode: u64,
    changed: i64,
    changed_ns: i64,
}

impl Installation {
    fn read(app: &Path, executable: &Path) -> Result<Self> {
        let metadata = fs::metadata(executable)?;
        Ok(Self {
            path: app.to_owned(),
            device: metadata.dev(),
            inode: metadata.ino(),
            changed: metadata.ctime(),
            changed_ns: metadata.ctime_nsec(),
        })
    }
}

fn installed_bundle(executable: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    if macos.file_name()? != "MacOS"
        || contents.file_name()? != "Contents"
        || app.extension()? != "app"
    {
        return None;
    }
    roots.iter().find_map(|root| {
        let relative = app.strip_prefix(root).ok()?;
        let parent = relative.parent()?;
        // Never register an embedded helper app as a separate installed application.
        if parent.components().any(|part| {
            Path::new(part.as_os_str())
                .extension()
                .is_some_and(|e| e == "app")
        }) {
            return None;
        }
        Some(app.to_owned())
    })
}

fn register(app: &Path) -> Result<()> {
    let path = app.as_os_str().as_bytes();
    unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(
            std::ptr::null(),
            path.as_ptr(),
            path.len() as isize,
            1,
        );
        ensure!(!url.is_null(), "无法创建应用目录 URL");
        let status = LSRegisterURL(url, 1);
        CFRelease(url);
        ensure!(status == 0, "macOS 应用登记失败（{status}）");
    }
    Ok(())
}

pub fn refresh(force: bool) -> Result<serde_json::Value> {
    use sha2::{Digest, Sha256};
    let home = PathBuf::from(std::env::var_os("HOME").context("无法确定用户目录")?);
    let executable = std::env::current_exe()?.canonicalize()?;
    let roots: Vec<_> = [PathBuf::from("/Applications"), home.join("Applications")]
        .into_iter()
        .filter_map(|root| root.canonicalize().ok())
        .collect();
    let Some(app) = installed_bundle(&executable, &roots) else {
        return Ok(serde_json::json!({"status": "not_installed"}));
    };
    let installation = Installation::read(&app, &executable)?;
    let cache_dir = home.join("Library/Caches/app.pinroute.client/installations");
    let key = format!("{:x}", Sha256::digest(app.as_os_str().as_bytes()));
    let cache = cache_dir.join(format!("{key}.json"));
    let previous: Option<Installation> = fs::read(&cache)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if !force && previous.as_ref() == Some(&installation) {
        return Ok(serde_json::json!({"status": "already_registered", "bundle": app}));
    }
    register(&app)?;
    // Finder/ZIP copies can preserve old timestamps. A new directory event makes
    // Launchpad rescan this installation even when the release version is unchanged.
    // PKG installs owned by root do this in postinstall after invoking this command.
    let scan_requested =
        match fs::File::open(&app).and_then(|dir| dir.set_modified(SystemTime::now())) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => false,
            Err(error) => return Err(error).context("刷新应用目录失败"),
        };
    let save = || -> Result<()> {
        fs::create_dir_all(&cache_dir)?;
        let staging = cache_dir.join(format!(".{key}-{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&staging, serde_json::to_vec(&installation)?)?;
        if let Err(error) = fs::rename(&staging, &cache) {
            let _ = fs::remove_file(&staging);
            return Err(error.into());
        }
        Ok(())
    };
    if let Err(error) = save() {
        eprintln!("macOS installation registration cache: {error}");
    }
    Ok(serde_json::json!({"status": "registered", "bundle": app, "scanRequested": scan_requested}))
}

pub fn start() {
    std::thread::spawn(|| {
        if let Err(error) = refresh(false) {
            eprintln!("macOS installation registration: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_is_limited_to_installed_apps() {
        let roots = vec![
            PathBuf::from("/Applications"),
            PathBuf::from("/Users/test/Applications"),
        ];
        for app in [
            "/Applications/PinRoute.app",
            "/Users/test/Applications/工具/PinRoute.app",
        ] {
            assert_eq!(
                installed_bundle(&Path::new(app).join("Contents/MacOS/pinroute"), &roots),
                Some(app.into())
            );
        }
        for exe in [
            "/Volumes/PinRoute/PinRoute.app/Contents/MacOS/pinroute",
            "/tmp/PinRoute.app/Contents/MacOS/pinroute",
            "/Applications/Outer.app/Contents/Helper.app/Contents/MacOS/pinroute",
            "/Applications/pinroute",
        ] {
            assert_eq!(installed_bundle(Path::new(exe), &roots), None);
        }
    }

    #[test]
    fn replacing_same_version_executable_invalidates_saved_installation() {
        let dir = crate::test_support::TestDir::new();
        let app = dir.path().join("PinRoute.app");
        let exe = app.join("Contents/MacOS/pinroute");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "same version").unwrap();
        let before = Installation::read(&app, &exe).unwrap();
        assert_eq!(before, Installation::read(&app, &exe).unwrap());
        let replacement = exe.with_extension("new");
        fs::write(&replacement, "same version").unwrap();
        fs::rename(replacement, &exe).unwrap();
        assert_ne!(before, Installation::read(&app, &exe).unwrap());
    }
}
