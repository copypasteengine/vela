use std::{fs, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SE_FILE_OBJECT,
            SetNamedSecurityInfoW,
        },
        DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    },
};

struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

/// Replace ownership and the DACL, including files from a previous installation.
/// Files get effective full-control ACEs, directories additionally propagate them.
/// No user-provided explicit grants or inherited write permissions are retained.
pub fn harden(path: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if metadata.file_attributes() & 0x400 != 0 {
        return Err(format!(
            "refusing to set helper permissions on a reparse point: {}",
            path.display()
        ));
    }
    let policy = if metadata.is_dir() {
        "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
    } else {
        "O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)"
    };
    let sddl: Vec<u16> = policy.encode_utf16().chain(Some(0)).collect();
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut raw = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut raw,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(format!(
                "无法创建助手权限描述：{}",
                std::io::Error::last_os_error()
            ));
        }
        let descriptor = Descriptor(raw);
        let mut owner = std::ptr::null_mut();
        let mut dacl = std::ptr::null_mut();
        let mut present = 0;
        let mut defaulted = 0;
        if GetSecurityDescriptorOwner(descriptor.0, &mut owner, &mut defaulted) == 0
            || GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted) == 0
            || present == 0
            || owner.is_null()
            || dacl.is_null()
        {
            return Err("助手权限描述无效".into());
        }
        let code = SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            owner,
            std::ptr::null_mut(),
            dacl,
            std::ptr::null(),
        );
        if code != 0 {
            return Err(format!(
                "无法设置助手目录或文件权限 {}：{}",
                path.display(),
                std::io::Error::from_raw_os_error(code as i32)
            ));
        }
    }
    // Lock the directory before enumerating children. Refuse junctions/symlinks
    // instead of following them with elevated permissions.
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
            harden(&entry.map_err(|error| error.to_string())?.path())?;
        }
    }
    Ok(())
}
