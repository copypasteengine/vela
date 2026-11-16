//! QEMU prototype configuration. Production launch remains gated on platform acceptance.
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};
#[derive(Clone, Copy)]
pub enum Host {
    MacArm,
    WindowsX64,
    LinuxX64,
}
pub struct VmSpec {
    pub host: Host,
    pub disk: PathBuf,
    pub firmware: Option<PathBuf>,
    pub proxy_port: u16,
    pub relay: PathBuf,
    pub display: u16,
}
impl VmSpec {
    pub fn arguments(&self) -> Result<Vec<String>> {
        ensure!(
            self.disk.is_absolute() && self.relay.is_absolute(),
            "虚拟机资源必须使用绝对路径"
        );
        ensure!(self.proxy_port > 0 && self.display > 0, "虚拟机端口无效");
        // No NAT/bridge network fallback. The relay forwards a stream only to this environment's gateway.
        let (machine, accel) = match self.host {
            Host::MacArm => ("virt", "hvf"),
            Host::WindowsX64 => ("q35", "whpx"),
            Host::LinuxX64 => ("q35", "kvm"),
        };
        let mut args = vec![
            "-machine".into(),
            machine.into(),
            "-accel".into(),
            accel.into(),
            "-m".into(),
            "4096".into(),
            "-smp".into(),
            "2".into(),
            "-no-reboot".into(),
            "-drive".into(),
            format!("file={},format=qcow2,if=virtio", escape(&self.disk)),
            "-nic".into(),
            format!(
                "user,model=virtio-net-pci,restrict=on,ipv6=off,guestfwd=tcp:10.0.2.100:1080-cmd:{} {}",
                escape(&self.relay),
                self.proxy_port
            ),
            "-display".into(),
            "none".into(),
            "-vnc".into(),
            format!("127.0.0.1:{},password=on", self.display),
            "-monitor".into(),
            "none".into(),
        ];
        if matches!(self.host, Host::MacArm) {
            args.extend(["-cpu".into(), "host".into()]);
            let fw = self
                .firmware
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("ARM 虚拟机缺少 UEFI 固件"))?;
            args.extend(["-bios".into(), fw.to_string_lossy().into_owned()]);
        }
        Ok(args)
    }
}
fn escape(path: &Path) -> String {
    path.to_string_lossy().replace(',', ",,")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_platforms_require_acceleration_and_restricted_network() {
        for host in [Host::MacArm, Host::WindowsX64, Host::LinuxX64] {
            let spec = VmSpec {
                host,
                disk: std::env::current_dir().unwrap().join("disk.qcow2"),
                firmware: Some(PathBuf::from("firmware")),
                proxy_port: 8080,
                relay: std::env::current_dir().unwrap().join("relay"),
                display: 1,
            };
            let args = spec.arguments().unwrap().join(" ");
            assert!(args.contains("restrict=on,ipv6=off"));
            assert!(!args.contains("tcg"));
            assert!(!args.contains("bridge"));
            assert!(!args.contains("0.0.0.0"));
        }
    }
}
