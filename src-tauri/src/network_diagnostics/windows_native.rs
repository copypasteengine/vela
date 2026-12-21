//! Read local routing tables directly. Background monitoring must not launch
//! PowerShell or depend on the CIM/WMI providers used by Get-Net* cmdlets.
use super::{Adapter, Route, WindowsNetwork};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};
use windows_sys::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA},
    NetworkManagement::IpHelper::*,
    Networking::WinSock::*,
};

struct MibTable<T>(*mut T);
impl<T> Drop for MibTable<T> {
    fn drop(&mut self) {
        unsafe { FreeMibTable(self.0.cast()) }
    }
}

fn check(code: u32, operation: &str) -> Result<()> {
    if code != 0 {
        return Err(std::io::Error::from_raw_os_error(code as i32))
            .with_context(|| operation.to_owned());
    }
    Ok(())
}

fn name(value: &[u16]) -> String {
    String::from_utf16_lossy(&value[..value.iter().position(|&c| c == 0).unwrap_or(value.len())])
}

// The family discriminator and the corresponding union member are supplied by
// IP Helper. IPv4 S_addr is in network byte order in memory.
fn address(value: &SOCKADDR_INET) -> Result<IpAddr> {
    unsafe {
        match value.si_family {
            AF_INET => Ok(Ipv4Addr::from(value.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()).into()),
            AF_INET6 => Ok(Ipv6Addr::from(value.Ipv6.sin6_addr.u.Byte).into()),
            family => bail!("Windows 返回未知的地址族 {family}"),
        }
    }
}

pub(super) struct RoutingSnapshot {
    pub facts: WindowsNetwork,
    pub fingerprint: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct NativeInterfaceDetails {
    pub name: String,
    pub description: String,
    pub physical: bool,
    pub has_gateway: bool,
    pub is_default: bool,
}

pub(super) fn routing_snapshot() -> Result<RoutingSnapshot> {
    let mut facts = WindowsNetwork::default();
    let mut fingerprint = Vec::new();
    // Each variable-length table is allocated and sized by Windows, remains
    // alive while its rows are borrowed, and is freed even on an early error.
    // Skip interface statistics: takeover detection needs identity/state only,
    // and collecting counters can require additional NIC driver queries.
    unsafe {
        let mut ptr = std::ptr::null_mut();
        check(
            GetIfTable2Ex(MibIfTableNormalWithoutStatistics, &mut ptr),
            "GetIfTable2Ex：无法读取 Windows 网卡",
        )?;
        ensure!(!ptr.is_null(), "Windows 没有返回网卡表");
        let table = MibTable(ptr);
        for row in std::slice::from_raw_parts(
            std::ptr::addr_of!((*table.0).Table).cast::<MIB_IF_ROW2>(),
            (*table.0).NumEntries as usize,
        ) {
            if row.OperStatus != 1 {
                continue;
            } // IfOperStatusUp
            facts.adapters.push(Adapter {
                name: name(&row.Alias),
                description: name(&row.Description),
                physical: row.InterfaceAndOperStatusFlags._bitfield & 1 != 0, // HardwareInterface
                index: row.InterfaceIndex,
            });
            fingerprint.push(format!("adapter|{}", row.InterfaceIndex));
        }

        let mut ptr = std::ptr::null_mut();
        check(
            GetIpInterfaceTable(AF_UNSPEC, &mut ptr),
            "GetIpInterfaceTable：无法读取 Windows 接口优先级",
        )?;
        ensure!(!ptr.is_null(), "Windows 没有返回接口表");
        let table = MibTable(ptr);
        let metrics = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table.0).Table).cast::<MIB_IPINTERFACE_ROW>(),
            (*table.0).NumEntries as usize,
        )
        .iter()
        .map(|row| ((row.InterfaceIndex, row.Family), row.Metric))
        .collect::<HashMap<_, _>>();

        let mut ptr = std::ptr::null_mut();
        check(
            GetIpForwardTable2(AF_UNSPEC, &mut ptr),
            "GetIpForwardTable2：无法读取 Windows 路由",
        )?;
        ensure!(!ptr.is_null(), "Windows 没有返回路由表");
        let table = MibTable(ptr);
        for row in std::slice::from_raw_parts(
            std::ptr::addr_of!((*table.0).Table).cast::<MIB_IPFORWARD_ROW2>(),
            (*table.0).NumEntries as usize,
        ) {
            let family = row.DestinationPrefix.Prefix.si_family;
            let length = row.DestinationPrefix.PrefixLength;
            if !matches!((family, length), (AF_INET, 0..=2) | (AF_INET6, 0..=3)) {
                continue;
            }
            // Ignore an interface removed between table reads; retry on the
            // next network event instead of inventing an effective metric.
            let Some(metric) = metrics.get(&(row.InterfaceIndex, family)) else {
                continue;
            };
            let prefix = format!("{}/{length}", address(&row.DestinationPrefix.Prefix)?);
            let metric = u64::from(row.Metric) + u64::from(*metric);
            fingerprint.push(format!(
                "route|{prefix}|{}|{}|{metric}",
                address(&row.NextHop)?,
                row.InterfaceIndex
            ));
            facts.routes.push(Route {
                prefix,
                interface_index: row.InterfaceIndex,
                metric,
            });
        }
    }
    Ok(RoutingSnapshot { facts, fingerprint })
}

fn dns_fingerprint() -> Result<Vec<String>> {
    // A u64 allocation provides the alignment required by ADAPTER_ADDRESSES.
    // The table may grow while interfaces change, so retry a bounded number of
    // times using the required byte size returned by GetAdaptersAddresses.
    let mut size = 15 * 1024u32;
    for _ in 0..3 {
        ensure!(size <= 8 * 1024 * 1024, "Windows DNS 网卡表过大");
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let head = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let code = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                std::ptr::null(),
                head,
                &mut size,
            )
        };
        if code == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if code == ERROR_NO_DATA {
            return Ok(Vec::new());
        }
        check(code, "GetAdaptersAddresses：无法读取 Windows DNS")?;
        let mut result = Vec::new();
        // Linked records and SOCKET_ADDRESS pointers are owned by buffer.
        unsafe {
            let mut adapter = head;
            while !adapter.is_null() {
                let row = &*adapter;
                let index = row.Anonymous1.Anonymous.IfIndex;
                let mut dns = row.FirstDnsServerAddress;
                while !dns.is_null() {
                    let socket = &(*dns).Address;
                    if !socket.lpSockaddr.is_null() {
                        let family = (*socket.lpSockaddr).sa_family;
                        // SOCKET_ADDRESS is only as large as its address
                        // family, so copy the matching struct, not the union.
                        let mut value = SOCKADDR_INET::default();
                        let sock_len = usize::try_from(socket.iSockaddrLength).unwrap_or(0);
                        match family {
                            AF_INET if sock_len >= std::mem::size_of::<SOCKADDR_IN>() => {
                                value.Ipv4 = std::ptr::read_unaligned(socket.lpSockaddr.cast())
                            }
                            AF_INET6 if sock_len >= std::mem::size_of::<SOCKADDR_IN6>() => {
                                value.Ipv6 = std::ptr::read_unaligned(socket.lpSockaddr.cast())
                            }
                            _ => bail!("Windows 返回无效的 DNS 地址"),
                        }
                        result.push(format!(
                            "dns|{index}|{}|{}",
                            row.Ipv6IfIndex,
                            address(&value)?
                        ));
                    }
                    dns = (*dns).Next;
                }
                adapter = row.Next;
            }
        }
        return Ok(result);
    }
    bail!("读取 Windows DNS 时网卡持续变化，请稍后重试")
}

pub(super) fn fingerprint() -> Result<Vec<String>> {
    let mut result = routing_snapshot()?.fingerprint;
    result.extend(dns_fingerprint()?);
    result.sort_unstable();
    result.dedup();
    Ok(result)
}

pub(crate) fn native_interfaces(own_tun_interfaces: &[String]) -> Result<Vec<NativeInterfaceDetails>> {
    let snapshot = routing_snapshot()?.facts;
    let default_index = super::select_outbound_interface(&snapshot, own_tun_interfaces)
        .and_then(|name| {
            snapshot
                .adapters
                .iter()
                .find(|adapter| adapter.name == name)
                .map(|adapter| adapter.index)
        });
    Ok(snapshot
        .adapters
        .into_iter()
        .map(|adapter| {
            let has_gateway = snapshot.routes.iter().any(|route| {
                route.interface_index == adapter.index
                    && matches!(route.prefix.as_str(), "0.0.0.0/0" | "::/0")
            });
            NativeInterfaceDetails {
                name: adapter.name,
                description: adapter.description,
                physical: adapter.physical,
                has_gateway,
                is_default: default_index == Some(adapter.index),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_addresses_preserve_network_byte_order() {
        let mut v4 = SOCKADDR_INET::default();
        v4.Ipv4.sin_family = AF_INET;
        v4.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes([192, 0, 2, 1]);
        assert_eq!(address(&v4).unwrap().to_string(), "192.0.2.1");
        let mut v6 = SOCKADDR_INET::default();
        v6.Ipv6.sin6_family = AF_INET6;
        v6.Ipv6.sin6_addr.u.Byte = "2001:db8::1".parse::<Ipv6Addr>().unwrap().octets();
        assert_eq!(address(&v6).unwrap().to_string(), "2001:db8::1");
    }

    #[test]
    fn native_routing_tables_have_valid_prefixes_and_stable_fingerprints() {
        let snapshot = routing_snapshot().unwrap();
        for route in snapshot.facts.routes {
            assert!(route.prefix.parse::<ipnet::IpNet>().is_ok());
        }
        let fingerprint = fingerprint().unwrap();
        assert!(fingerprint.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
