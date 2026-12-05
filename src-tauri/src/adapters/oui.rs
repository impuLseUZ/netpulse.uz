//! Производитель по OUI (первые 3 байта MAC) — порт `adapters/oui.ts`.
//! Локальная встроенная база, без обращения в интернет.
//!
//! В исходнике был задел `loadOuiDatabase()` для расширенной базы IEEE, но нигде
//! не вызывался — поэтому здесь только встроенная таблица.

use super::oui_table::BUILTIN_OUI;

pub fn vendor_for_mac(mac: &str) -> Option<&'static str> {
    let hex: String = mac
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_lowercase();
    if hex.len() < 6 {
        return None;
    }
    let prefix = &hex[..6];
    BUILTIN_OUI
        .iter()
        .find(|(k, _)| *k == prefix)
        .map(|(_, v)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_and_unknown() {
        assert_eq!(vendor_for_mac("00:0C:29:12:34:56"), Some("VMware"));
        assert_eq!(vendor_for_mac("b8-27-eb-00-00-01"), Some("Raspberry Pi"));
        // Ключ в исходнике был с опечаткой-пробелом ('d4be d9') — нормализован.
        assert_eq!(vendor_for_mac("d4:be:d9:00:00:00"), Some("Dell"));
        assert_eq!(vendor_for_mac("12:34:56:78:9a:bc"), None);
        assert_eq!(vendor_for_mac("12:34"), None);
    }
}
