//! Платформенные адаптеры — зеркало `src/main/adapters/*` исходной версии.
//! Платформенные различия описываются через `#[cfg(...)]`/`OsFamily` внутри модулей.

pub mod arp;
pub mod local_subnet;
pub mod oui;
mod oui_table;
pub mod ping_parse;
pub mod platform;
pub mod trace_parse;
