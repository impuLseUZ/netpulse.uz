//! Трассировка (PingPlotter) — порт `services/trace.ts`, `services/trace-route.ts`, `ipc/tracer.ts`.
//!
//! 1) Маршрут: raw (инкремент TTL) → fallback системный tracert/traceroute.
//! 2) Непрерывный пинг каждого отвечающего хопа по интервалу, накопление
//!    min/avg/max/loss/jitter; маршрут — событием `tracer:route`, точки графика — `tracer:sample`.
//!
//! Команда `start`, как и раньше, возвращается после построения маршрута и первой
//! отправки; мониторинг живёт фоновой задачей до `stop`.
//!
//! Проба для мониторинга согласована с методом маршрута: raw-маршрут → raw-пинги,
//! системный → системный ping. В исходнике это было задумано (см. закомментированную
//! строку), но включить не удалось: raw-движок там не работал вовсе. Здесь raw
//! выбирается только когда маршрут им реально построен, то есть права есть.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};

use super::ping::{now_ms, SessionArg};
use super::scanner::reverse_dns;
use super::settings::SettingsState;
use crate::adapters::platform::traceroute_args;
use crate::adapters::trace_parse::parse_trace_output;
use crate::error::{AppError, AppResult};
use crate::icmp::{trace_raw, PingMethod, PingProbe, RawHop};
use crate::net::system_resolver;
use crate::proc;
use crate::sessions::TaskRegistry;

pub const ROUTE_EVENT: &str = "tracer:route";
pub const SAMPLE_EVENT: &str = "tracer:sample";
const MAX_TIMES: usize = 200; // ограничиваем историю на хоп

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceStartQuery {
    pub session_id: String,
    pub target: String,
    pub max_hops: Option<u32>,
    pub interval_ms: Option<u64>,
    pub timeout_ms: Option<u64>,
    pub resolve_names: Option<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TraceHop {
    pub hop: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jitter: Option<f64>,
    /// Стандартное отклонение задержки (как StDev в mtr), мс.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdev: Option<f64>,
    pub loss_percent: u32,
    pub sent: u32,
    pub received: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceRouteEvent {
    pub session_id: String,
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_ip: Option<String>,
    pub hops: Vec<TraceHop>,
    pub method: PingMethod,
    pub monitoring: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSample {
    pub session_id: String,
    pub timestamp: u64,
    pub hop: u32,
    /// `null` — потеря.
    pub ms: Option<f64>,
}

#[derive(Debug, Clone, Default)]
struct HopState {
    hop: u32,
    ip: Option<String>,
    hostname: Option<String>,
    times: Vec<f64>,
    sent: u32,
    received: u32,
    last_ms: Option<f64>,
    prev_ms: Option<f64>,
    jitter_acc: f64,
    jitter_count: u32,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl HopState {
    fn to_hop(&self) -> TraceHop {
        let t = &self.times;
        let min = t.iter().copied().reduce(f64::min);
        let max = t.iter().copied().reduce(f64::max);
        let avg = (!t.is_empty()).then(|| round1(t.iter().sum::<f64>() / t.len() as f64));
        let jitter =
            (self.jitter_count > 0).then(|| round1(self.jitter_acc / f64::from(self.jitter_count)));
        // Выборочное СКО по сохранённой истории (как в mtr: нужно хотя бы 2 ответа).
        let stdev = (t.len() >= 2).then(|| {
            let mean = t.iter().sum::<f64>() / t.len() as f64;
            let var = t.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (t.len() - 1) as f64;
            round1(var.sqrt())
        });
        let loss = if self.sent > 0 {
            ((f64::from(self.sent - self.received) / f64::from(self.sent)) * 100.0).round() as u32
        } else {
            0
        };
        TraceHop {
            hop: self.hop,
            ip: self.ip.clone(),
            hostname: self.hostname.clone(),
            last_ms: self.last_ms,
            min,
            avg,
            max,
            jitter,
            stdev,
            loss_percent: loss,
            sent: self.sent,
            received: self.received,
        }
    }

    /// Учёт одной пробы: время, история (не больше MAX_TIMES), джиттер.
    fn record(&mut self, ms: Option<f64>) {
        self.sent += 1;
        if let Some(ms) = ms {
            self.received += 1;
            self.last_ms = Some(ms);
            self.times.push(ms);
            if self.times.len() > MAX_TIMES {
                self.times.remove(0);
            }
            if let Some(prev) = self.prev_ms {
                self.jitter_acc += (ms - prev).abs();
                self.jitter_count += 1;
            }
            self.prev_ms = Some(ms);
        }
    }
}

struct Route {
    hops: Vec<(u32, Option<String>)>,
    method: PingMethod,
}

impl Route {
    fn from_raw(hops: Vec<RawHop>, method: PingMethod) -> Self {
        Self {
            hops: hops.into_iter().map(|h| (h.hop, h.ip)).collect(),
            method,
        }
    }

    fn answered(&self) -> usize {
        self.hops.iter().filter(|(_, ip)| ip.is_some()).count()
    }
}

/// Ответил ли хоть один промежуточный узел. Если ответила только цель, а маршрут
/// длиннее одного хопа, Time Exceeded почти наверняка отбросил брандмауэр (Windows по
/// умолчанию не пропускает ICMPv4 Time Exceeded к raw-сокетам), а не маршрутизаторы.
fn has_transit_replies(hops: &[(u32, Option<String>)]) -> bool {
    hops.len() <= 1 || hops[..hops.len() - 1].iter().any(|(_, ip)| ip.is_some())
}

/// Маршрут без внешних процессов: на Windows — ICMP API (как `tracert`), иначе или при
/// неудаче — raw-сокеты. `None` — нет прав/поддержки, цель не резолвится в IPv4 или
/// не пришло ни одного ответа.
async fn build_native(target: &str, max_hops: u32, timeout: Duration) -> Option<Route> {
    let ip: IpAddr = match target.parse::<IpAddr>() {
        Ok(ip) => ip,
        Err(_) => tokio::net::lookup_host((target, 0))
            .await
            .ok()?
            .map(|a| a.ip())
            .find(IpAddr::is_ipv4)?,
    };
    let IpAddr::V4(v4) = ip else {
        return None;
    };
    // Защитный предел, как guard в исходнике.
    let guard =
        Duration::from_millis(u64::from(max_hops) * (timeout.as_millis() as u64 + 200) + 2000);

    #[cfg(windows)]
    if let Ok(Some(hops)) =
        tokio::time::timeout(guard, crate::icmp::trace_icmp_api(v4, max_hops, timeout)).await
    {
        return Some(Route::from_raw(hops, PingMethod::Api));
    }
    #[cfg(not(windows))]
    let _ = v4;

    let hops = tokio::time::timeout(guard, trace_raw(ip, max_hops, timeout))
        .await
        .ok()??;
    Some(Route::from_raw(hops, PingMethod::Raw))
}

async fn build_system(target: &str, max_hops: u32, timeout: Duration) -> Route {
    let ms = timeout.as_millis() as u64;
    let spec = traceroute_args(target, max_hops, ms);
    let limit = Duration::from_millis(u64::from(max_hops) * (ms + 500) + 5000);
    let res = proc::run(spec.cmd, &spec.args, limit).await;
    let hops = parse_trace_output(&res.stdout)
        .into_iter()
        .map(|h| (h.hop, h.ip))
        .collect();
    Route {
        hops,
        method: PingMethod::System,
    }
}

/// Домен, которого нет в DNS, иначе дал бы пустой маршрут без объяснений.
async fn ensure_resolvable(target: &str) -> AppResult<()> {
    if target.parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    let found = tokio::time::timeout(Duration::from_secs(8), tokio::net::lookup_host((target, 0)))
        .await
        .ok()
        .and_then(Result::ok)
        .is_some_and(|mut addrs| addrs.next().is_some());
    if found {
        Ok(())
    } else {
        Err(AppError::new(
            "E_DNS",
            format!("Не удалось найти IP-адрес для «{target}». Проверьте написание домена."),
        ))
    }
}

async fn build_route(target: &str, max_hops: u32, timeout: Duration) -> Route {
    // ICMP API видит то же, что tracert, — ему верим. Raw-маршрут без промежуточных
    // ответов сверяем с системной утилитой и берём тот, где ответило больше узлов.
    match build_native(target, max_hops, timeout).await {
        Some(r)
            if !r.hops.is_empty()
                && (r.method == PingMethod::Api || has_transit_replies(&r.hops)) =>
        {
            r
        }
        native => {
            let system = build_system(target, max_hops, timeout).await;
            match native {
                Some(r) if !r.hops.is_empty() && r.answered() >= system.answered() => r,
                _ => system,
            }
        }
    }
}

struct Monitor<R: Runtime> {
    app: AppHandle<R>,
    session_id: String,
    target: String,
    resolved_ip: Option<String>,
    method: PingMethod,
    hops: Mutex<Vec<HopState>>,
}

impl<R: Runtime> Monitor<R> {
    fn emit_route(&self, monitoring: bool) {
        let hops = self
            .hops
            .lock()
            .map(|h| h.iter().map(HopState::to_hop).collect())
            .unwrap_or_default();
        let _ = self.app.emit(
            ROUTE_EVENT,
            TraceRouteEvent {
                session_id: self.session_id.clone(),
                target: self.target.clone(),
                resolved_ip: self.resolved_ip.clone(),
                hops,
                method: self.method,
                monitoring,
            },
        );
    }

    /// Один проход: пингуем все отвечающие хопы параллельно.
    async fn tick(&self, probe: &PingProbe, cancelled: &AtomicBool) {
        let targets: Vec<(usize, u32, String)> = self
            .hops
            .lock()
            .map(|h| {
                h.iter()
                    .enumerate()
                    .filter_map(|(i, s)| s.ip.clone().map(|ip| (i, s.hop, ip)))
                    .collect()
            })
            .unwrap_or_default();
        join_all(targets.into_iter().map(|(i, hop, ip)| async move {
            let r = probe.ping(&ip).await;
            let ms = if r.alive { r.time_ms } else { None };
            if let Ok(mut h) = self.hops.lock() {
                if let Some(s) = h.get_mut(i) {
                    s.record(ms);
                }
            }
            let _ = self.app.emit(
                SAMPLE_EVENT,
                TraceSample {
                    session_id: self.session_id.clone(),
                    timestamp: now_ms(),
                    hop,
                    ms,
                },
            );
        }))
        .await;
        if !cancelled.load(Ordering::Relaxed) {
            self.emit_route(true);
        }
    }
}

#[tauri::command]
pub async fn tracer_start<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, SettingsState>,
    registry: State<'_, TaskRegistry>,
    query: TraceStartQuery,
) -> AppResult<()> {
    let cfg = settings.get();
    let max_hops = query.max_hops.unwrap_or(30).clamp(1, 255);
    let interval = Duration::from_millis(query.interval_ms.unwrap_or(2500).max(1));
    let timeout = Duration::from_millis(query.timeout_ms.unwrap_or(cfg.default_timeout_ms as u64));
    let resolve_names = query.resolve_names.unwrap_or(true);
    // Пользователь может вставить URL (`https://site/path`) — трассируем хост.
    let target = crate::net::require_host(&query.target)?;
    ensure_resolvable(&target).await?;
    let flag = registry.begin(&query.session_id);

    // 1) Маршрут.
    let route = build_route(&target, max_hops, timeout).await;
    if flag.load(Ordering::Relaxed) {
        registry.finish(&query.session_id, &flag);
        return Ok(());
    }

    let monitor = Arc::new(Monitor {
        app: app.clone(),
        session_id: query.session_id.clone(),
        target,
        resolved_ip: route.hops.last().and_then(|(_, ip)| ip.clone()),
        method: route.method,
        hops: Mutex::new(
            route
                .hops
                .iter()
                .map(|(hop, ip)| HopState {
                    hop: *hop,
                    ip: ip.clone(),
                    ..Default::default()
                })
                .collect(),
        ),
    });
    monitor.emit_route(true);

    // Имена хопов резолвим параллельно, не блокируя мониторинг.
    if resolve_names {
        let (m, f) = (monitor.clone(), flag.clone());
        tauri::async_runtime::spawn(async move {
            let Ok(resolver) = system_resolver(Duration::from_millis(2000), 1) else {
                return;
            };
            let ips: Vec<(usize, String)> = m
                .hops
                .lock()
                .map(|h| {
                    h.iter()
                        .enumerate()
                        .filter_map(|(i, s)| s.ip.clone().map(|ip| (i, ip)))
                        .collect()
                })
                .unwrap_or_default();
            let names = join_all(ips.iter().map(|(_, ip)| reverse_dns(&resolver, ip))).await;
            if let Ok(mut h) = m.hops.lock() {
                for ((i, _), name) in ips.iter().zip(names) {
                    if let Some(s) = h.get_mut(*i) {
                        s.hostname = name;
                    }
                }
            }
            if !f.load(Ordering::Relaxed) {
                m.emit_route(true);
            }
        });
    }

    // 2) Непрерывный мониторинг (первый проход сразу, далее по интервалу).
    // Пинги хопов — эхо-запросы, их ответы брандмауэр пропускает и к raw-сокетам.
    let probe = PingProbe::new(timeout, route.method != PingMethod::System);
    let (m, f) = (monitor, flag.clone());
    let handle = tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if f.load(Ordering::Relaxed) {
                break;
            }
            m.tick(&probe, &f).await;
        }
    });
    registry.attach(&query.session_id, &flag, handle);
    Ok(())
}

#[tauri::command]
pub fn tracer_stop(registry: State<'_, TaskRegistry>, query: SessionArg) {
    registry.stop(&query.session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transit_replies_detect_firewalled_raw_route() {
        let ip = |s: &str| Some(s.to_string());
        // Как на скриншоте: 11 «нет ответа» и только цель — подозрительно.
        let mut only_target: Vec<_> = (1..12).map(|h| (h, None)).collect();
        only_target.push((12, ip("109.207.255.226")));
        assert!(!has_transit_replies(&only_target));
        // Хоть один промежуточный ответ — маршрут правдоподобен.
        only_target[0].1 = ip("192.168.30.1");
        assert!(has_transit_replies(&only_target));
        // Цель в соседнем хопе (LAN) — промежуточных узлов нет вовсе.
        assert!(has_transit_replies(&[(1, ip("192.168.30.1"))]));
    }

    /// Реальный маршрут через ICMP API Windows: промежуточные узлы должны отвечать,
    /// как у tracert. Нужен интернет: `cargo test -- --ignored icmp_api`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn icmp_api_route_has_transit_hops() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let hops = rt
            .block_on(crate::icmp::trace_icmp_api(
                "1.1.1.1".parse().unwrap(),
                20,
                Duration::from_millis(1000),
            ))
            .expect("ICMP API trace");
        for h in &hops {
            println!("{:>2}  {}", h.hop, h.ip.as_deref().unwrap_or("*"));
        }
        assert_eq!(hops.last().unwrap().ip.as_deref(), Some("1.1.1.1"));
        let route: Vec<_> = hops.into_iter().map(|h| (h.hop, h.ip)).collect();
        assert!(has_transit_replies(&route));
    }

    #[test]
    fn hop_statistics_match_original_formulas() {
        let mut s = HopState {
            hop: 3,
            ip: Some("10.0.0.1".into()),
            ..Default::default()
        };
        for ms in [Some(10.0), Some(14.0), None, Some(12.0)] {
            s.record(ms);
        }
        let h = s.to_hop();
        assert_eq!((h.sent, h.received, h.loss_percent), (4, 3, 25));
        assert_eq!(
            (h.min, h.max, h.avg, h.last_ms),
            (Some(10.0), Some(14.0), Some(12.0), Some(12.0))
        );
        // |14-10| + |12-14| = 6 → 6/2 = 3
        assert_eq!(h.jitter, Some(3.0));
        // 10, 14, 12: среднее 12, (4+4+0)/2 = 4 → √4 = 2
        assert_eq!(h.stdev, Some(2.0));
    }

    #[test]
    fn dead_hop_has_no_stats() {
        let h = HopState {
            hop: 2,
            ..Default::default()
        }
        .to_hop();
        assert_eq!(
            (h.loss_percent, h.min, h.avg, h.jitter),
            (0, None, None, None)
        );
        let v = serde_json::to_value(h).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "hop": 2, "lossPercent": 0, "sent": 0, "received": 0 })
        );
    }

    #[test]
    fn history_is_capped() {
        let mut s = HopState::default();
        for i in 0..(MAX_TIMES + 10) {
            s.record(Some(i as f64));
        }
        assert_eq!(s.times.len(), MAX_TIMES);
        assert_eq!(s.times[0], 10.0);
    }
}
