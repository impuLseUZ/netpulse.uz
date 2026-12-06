//! Wake-on-LAN — новое для Tauri-версии.
//!
//! «Магический пакет» (6 × 0xFF + 16 × MAC) уходит UDP-бродкастом на порт 9 (или 7).
//! Если адрес не задан или это 255.255.255.255, пакет дополнительно отправляется на
//! направленный бродкаст каждой локальной IPv4-сети: в Windows с несколькими адаптерами
//! общий бродкаст уходит только через один из них.
//!
//! Сохранённые устройства — `wol-devices.json`.

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddrV4};

use serde::{Deserialize, Serialize};
use tauri::State;

use super::ping::now_ms;
use crate::error::{AppError, AppResult};
use crate::store::JsonStore;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolDevice {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub mac: String,
    /// Пусто — все локальные сети.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broadcast: Option<String>,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sent_at: Option<u64>,
}

fn default_port() -> u16 {
    9
}

/// `AA:BB:CC:DD:EE:FF`, `aa-bb-…`, `aabb.ccdd.eeff`, `aabbccddeeff` → 6 байт.
pub fn parse_mac(raw: &str) -> Option<[u8; 6]> {
    let hex: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let seps_ok = raw
        .chars()
        .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '-' | '.' | ' '));
    if hex.len() != 12 || !seps_ok {
        return None;
    }
    let mut mac = [0u8; 6];
    for (i, b) in mac.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(mac)
}

pub fn format_mac(mac: &[u8; 6]) -> String {
    mac.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

pub fn magic_packet(mac: &[u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for i in 0..16 {
        p[6 + i * 6..12 + i * 6].copy_from_slice(mac);
    }
    p
}

/// Направленные бродкасты локальных IPv4-сетей (без loopback и link-local).
fn interface_broadcasts() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for i in ifaces {
            if let if_addrs::IfAddr::V4(v4) = i.addr {
                if v4.ip.is_loopback() || v4.ip.is_link_local() {
                    continue;
                }
                let b = v4
                    .broadcast
                    .unwrap_or_else(|| Ipv4Addr::from(u32::from(v4.ip) | !u32::from(v4.netmask)));
                out.push(b);
            }
        }
    }
    out
}

fn targets(broadcast: Option<&str>) -> AppResult<Vec<Ipv4Addr>> {
    let explicit = broadcast.map(str::trim).filter(|b| !b.is_empty());
    let mut set = BTreeSet::new();
    match explicit {
        Some(b) => {
            let ip: Ipv4Addr = b.parse().map_err(|_| {
                AppError::new(
                    "E_INVALID_INPUT",
                    "Адрес рассылки — IPv4, например 192.168.1.255",
                )
            })?;
            set.insert(ip);
            if ip == Ipv4Addr::BROADCAST {
                set.extend(interface_broadcasts());
            }
        }
        None => {
            set.insert(Ipv4Addr::BROADCAST);
            set.extend(interface_broadcasts());
        }
    }
    Ok(set.into_iter().collect())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WolResult {
    pub mac: String,
    /// Куда ушли пакеты (`адрес:порт`).
    pub sent_to: Vec<String>,
}

/// Отправить магический пакет (3 раза на каждый адрес — UDP без гарантий доставки).
pub async fn wake(mac_raw: &str, broadcast: Option<&str>, port: u16) -> AppResult<WolResult> {
    let mac = parse_mac(mac_raw).ok_or_else(|| {
        AppError::new(
            "E_INVALID_INPUT",
            "Некорректный MAC-адрес — нужен формат AA:BB:CC:DD:EE:FF",
        )
    })?;
    let port = if port == 0 { 9 } else { port };
    let packet = magic_packet(&mac);
    let sock = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    sock.set_broadcast(true)?;
    let mut sent_to = Vec::new();
    let mut last_err = None;
    for ip in targets(broadcast)? {
        let addr = SocketAddrV4::new(ip, port);
        let mut ok = false;
        for _ in 0..3 {
            match sock.send_to(&packet, addr).await {
                Ok(_) => ok = true,
                Err(e) => last_err = Some(e),
            }
        }
        if ok {
            sent_to.push(addr.to_string());
        }
    }
    if sent_to.is_empty() {
        return Err(AppError::new(
            "E_NETWORK",
            format!(
                "Не удалось отправить пакет: {}",
                last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "нет сетевых интерфейсов".into())
            ),
        ));
    }
    Ok(WolResult {
        mac: format_mac(&mac),
        sent_to,
    })
}

// ── Состояние и команды ─────────────────────────────────────────────────────

pub struct WolState {
    store: JsonStore<Vec<WolDevice>>,
}

impl WolState {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            store: JsonStore::new(path),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeQuery {
    /// Сохранённое устройство…
    #[serde(default)]
    pub id: Option<String>,
    /// …или разовая отправка по MAC.
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub broadcast: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
}

#[derive(Debug, Deserialize)]
pub struct IdQuery {
    pub id: String,
}

#[tauri::command]
pub fn wol_list(state: State<'_, WolState>) -> Vec<WolDevice> {
    state.store.read()
}

#[tauri::command]
pub fn wol_save(state: State<'_, WolState>, query: WolDevice) -> AppResult<WolDevice> {
    let mut d = query;
    d.name = d.name.trim().to_string();
    if d.name.is_empty() || d.name.chars().count() > 80 {
        return Err(AppError::new(
            "E_INVALID_INPUT",
            "Укажите название устройства",
        ));
    }
    let mac = parse_mac(&d.mac).ok_or_else(|| {
        AppError::new(
            "E_INVALID_INPUT",
            "Некорректный MAC-адрес — нужен формат AA:BB:CC:DD:EE:FF",
        )
    })?;
    d.mac = format_mac(&mac);
    d.broadcast = d
        .broadcast
        .map(|b| b.trim().to_string())
        .filter(|b| !b.is_empty());
    if let Some(b) = &d.broadcast {
        b.parse::<Ipv4Addr>().map_err(|_| {
            AppError::new(
                "E_INVALID_INPUT",
                "Адрес рассылки — IPv4, например 192.168.1.255",
            )
        })?;
    }
    if d.port == 0 {
        d.port = 9;
    }
    state.store.update(|list| {
        if d.id.is_empty() {
            // Тот же MAC уже сохранён — обновляем запись, а не плодим дубли.
            if let Some(existing) = list.iter_mut().find(|x| x.mac == d.mac) {
                d.id = existing.id.clone();
                d.last_sent_at = existing.last_sent_at;
                *existing = d.clone();
                return Ok(d.clone());
            }
            d.id = format!("wol-{:x}", now_ms());
            list.push(d.clone());
        } else {
            let slot = list
                .iter_mut()
                .find(|x| x.id == d.id)
                .ok_or_else(|| AppError::new("E_NOT_FOUND", "Устройство не найдено"))?;
            d.last_sent_at = slot.last_sent_at;
            *slot = d.clone();
        }
        Ok(d.clone())
    })
}

#[tauri::command]
pub fn wol_delete(state: State<'_, WolState>, query: IdQuery) -> AppResult<()> {
    state.store.update(|list| {
        list.retain(|d| d.id != query.id);
        Ok(())
    })
}

#[tauri::command]
pub async fn wol_wake(state: State<'_, WolState>, query: WakeQuery) -> AppResult<WolResult> {
    match query.id {
        Some(id) => {
            let d = state
                .store
                .read()
                .into_iter()
                .find(|d| d.id == id)
                .ok_or_else(|| AppError::new("E_NOT_FOUND", "Устройство не найдено"))?;
            let r = wake(&d.mac, d.broadcast.as_deref(), d.port).await?;
            let _ = state.store.update(|list| {
                if let Some(x) = list.iter_mut().find(|x| x.id == id) {
                    x.last_sent_at = Some(now_ms());
                }
                Ok(())
            });
            Ok(r)
        }
        None => {
            let mac = query
                .mac
                .ok_or_else(|| AppError::new("E_INVALID_INPUT", "Укажите MAC-адрес"))?;
            wake(&mac, query.broadcast.as_deref(), query.port.unwrap_or(9)).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_formats() {
        let m = [0xAA, 0xBB, 0xCC, 0x01, 0x02, 0x03];
        for s in [
            "aa:bb:cc:01:02:03",
            "AA-BB-CC-01-02-03",
            "aabb.cc01.0203",
            "AABBCC010203",
            " aa bb cc 01 02 03 ",
        ] {
            assert_eq!(parse_mac(s), Some(m), "{s}");
        }
        assert_eq!(format_mac(&m), "AA:BB:CC:01:02:03");
        assert_eq!(parse_mac("aa:bb:cc:01:02"), None);
        assert_eq!(parse_mac("zz:bb:cc:01:02:03"), None);
        assert_eq!(parse_mac("aa:bb:cc:01:02:03:04"), None);
        assert_eq!(parse_mac("aa/bb/cc/01/02/03"), None);
    }

    #[test]
    fn packet_layout() {
        let m = [1, 2, 3, 4, 5, 6];
        let p = magic_packet(&m);
        assert_eq!(&p[..6], &[0xFF; 6]);
        assert!(p[6..].chunks(6).all(|c| c == m));
        assert_eq!(p[6..].chunks(6).count(), 16);
    }

    #[test]
    fn explicit_broadcast_is_used_and_validated() {
        assert_eq!(
            targets(Some("192.168.7.255")).unwrap(),
            vec![Ipv4Addr::new(192, 168, 7, 255)]
        );
        assert!(targets(Some("not-an-ip")).is_err());
        assert!(targets(None).unwrap().contains(&Ipv4Addr::BROADCAST));
    }

    #[tokio::test]
    async fn packet_reaches_a_unicast_listener() {
        // Направленная отправка на 127.0.0.1 — проверка, что уходит ровно магический пакет.
        let rx = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = rx.local_addr().unwrap().port();
        let r = wake("01-02-03-04-05-06", Some("127.0.0.1"), port)
            .await
            .unwrap();
        assert_eq!(r.mac, "01:02:03:04:05:06");
        assert_eq!(r.sent_to, vec![format!("127.0.0.1:{port}")]);
        let mut buf = [0u8; 200];
        let n = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], &magic_packet(&[1, 2, 3, 4, 5, 6])[..]);
        assert!(wake("nope", None, 9).await.is_err());
    }
}
