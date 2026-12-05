//! Автоопределение локальной подсети по активному IPv4-интерфейсу —
//! порт `adapters/local-subnet.ts`. Используется netinfo (шапка) и сканером сети.
//!
//! Как `os.networkInterfaces()` в Node (libuv): берутся только поднятые интерфейсы,
//! loopback (`internal`) пропускается, возвращается первый подходящий IPv4.
//! На Windows имя — FriendlyName («Ethernet», «Wi-Fi»), как и в Node.

use std::net::Ipv4Addr;

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalSubnet {
    /// CIDR активного интерфейса, например "192.168.1.0/24".
    pub cidr: String,
    pub address: String,
    pub iface_name: String,
}

/// netmask "255.255.255.0" → 24 (считаем ведущие единицы, как в исходнике).
fn netmask_to_prefix(mask: Ipv4Addr) -> u32 {
    u32::from(mask).leading_ones()
}

fn subnet_of(name: &str, ip: Ipv4Addr, mask: Ipv4Addr) -> LocalSubnet {
    let prefix = netmask_to_prefix(mask);
    let m = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    let network = Ipv4Addr::from(u32::from(ip) & m);
    LocalSubnet {
        cidr: format!("{network}/{prefix}"),
        address: ip.to_string(),
        iface_name: name.to_string(),
    }
}

pub fn detect_local_subnet() -> Option<LocalSubnet> {
    let ifaces = if_addrs::get_if_addrs().ok()?;
    ifaces.iter().find_map(|i| match &i.addr {
        if_addrs::IfAddr::V4(v4) if !v4.ip.is_loopback() && i.is_oper_up() => {
            Some(subnet_of(&i.name, v4.ip, v4.netmask))
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_cidr() {
        let s = subnet_of(
            "eth0",
            "192.168.1.37".parse().unwrap(),
            "255.255.255.0".parse().unwrap(),
        );
        assert_eq!(s.cidr, "192.168.1.0/24");
        let s = subnet_of(
            "x",
            "10.1.2.3".parse().unwrap(),
            "255.255.240.0".parse().unwrap(),
        );
        assert_eq!(s.cidr, "10.1.0.0/20");
        let s = subnet_of("x", "10.1.2.3".parse().unwrap(), "0.0.0.0".parse().unwrap());
        assert_eq!(s.cidr, "0.0.0.0/0");
    }
}
