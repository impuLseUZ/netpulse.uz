//! Живые сетевые проверки сетевых модулей против публичных хостов.
//! Требуют интернет, поэтому `#[ignore]`: `cargo test -- --ignored`.

use crate::commands::{dns, httpinspect, netinfo, speedtest, ssl, subdomains, whois};

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn json<T: serde::Serialize>(v: &T) -> serde_json::Value {
    serde_json::to_value(v).unwrap()
}

#[test]
#[ignore]
fn dns_all_records_system_and_custom() {
    rt().block_on(async {
        let q: dns::DnsQuery =
            serde_json::from_str(r#"{"host":"google.com","type":"ALL"}"#).unwrap();
        let r = json(&dns::dns_lookup(q).await.unwrap());
        println!("system: {r}");
        let types: Vec<&str> = r["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["type"].as_str().unwrap())
            .collect();
        assert!(types.contains(&"A") && types.contains(&"MX") && types.contains(&"NS"));
        assert!(!types.contains(&"PTR"));

        let q: dns::DnsQuery =
            serde_json::from_str(r#"{"host":"8.8.8.8","type":"PTR","server":"1.1.1.1"}"#).unwrap();
        let r = json(&dns::dns_lookup(q).await.unwrap());
        println!("ptr via 1.1.1.1: {r}");
        assert_eq!(r["server"], "1.1.1.1");
        assert_eq!(r["records"][0]["value"], "dns.google");

        let q: dns::DnsQuery =
            serde_json::from_str(r#"{"host":"google.com","type":"A","server":"not-an-ip"}"#)
                .unwrap();
        assert_eq!(dns::dns_lookup(q).await.unwrap_err().code, "E_INVALID_IP");
    });
}

#[test]
#[ignore]
fn whois_domain_follows_referral_and_ip() {
    rt().block_on(async {
        let r = whois::dns_whois(serde_json::from_str(r#"{"query":"google.com"}"#).unwrap())
            .await
            .unwrap();
        println!(
            "whois google.com: {} bytes, {} ms",
            r.raw.len(),
            r.elapsed_ms
        );
        // После referral от Verisign ответ приходит от регистратора (MarkMonitor).
        assert!(
            r.raw.to_lowercase().contains("markmonitor"),
            "{}",
            &r.raw[..r.raw.len().min(500)]
        );

        let r = whois::dns_whois(serde_json::from_str(r#"{"query":"8.8.8.8"}"#).unwrap())
            .await
            .unwrap();
        assert!(
            r.raw.contains("Google"),
            "{}",
            &r.raw[..r.raw.len().min(500)]
        );
    });
}

#[test]
#[ignore]
fn ssl_trusted_expired_selfsigned_wronghost() {
    rt().block_on(async {
        let get = |host: &str| {
            let q: ssl::SslQuery =
                serde_json::from_value(serde_json::json!({ "host": host })).unwrap();
            ssl::dns_ssl(q)
        };
        let ok = json(&get("https://www.google.com/").await.unwrap());
        println!("google: {ok}");
        assert_eq!(ok["authorized"], true);
        assert!(ok["protocol"].as_str().unwrap().starts_with("TLSv1."));
        assert!(ok["fingerprint256"].as_str().unwrap().contains(':'));

        let exp = json(&get("expired.badssl.com").await.unwrap());
        println!("expired: {exp}");
        assert_eq!(
            (exp["authorized"].clone(), exp["expired"].clone()),
            (false.into(), true.into())
        );
        assert_eq!(exp["authorizationError"], "CERT_HAS_EXPIRED");

        let ss = json(&get("self-signed.badssl.com").await.unwrap());
        assert_eq!(ss["authorizationError"], "DEPTH_ZERO_SELF_SIGNED_CERT");

        let wh = json(&get("wrong.host.badssl.com").await.unwrap());
        assert_eq!(wh["authorizationError"], "ERR_TLS_CERT_ALTNAME_INVALID");

        let nf = get("no-such-host.invalid").await.unwrap_err();
        assert_eq!(nf.message, "Хост не найден");
    });
}

#[test]
#[ignore]
fn http_redirect_chain_and_security_headers() {
    rt().block_on(async {
        let q: httpinspect::HttpRequestQuery = serde_json::from_value(serde_json::json!({
            "url": "http://github.com", "method": "GET", "headers": [], "followRedirects": true
        }))
        .unwrap();
        let r = json(&httpinspect::execute(q).await.unwrap());
        println!(
            "status={} final={} chain={}",
            r["status"], r["finalUrl"], r["redirectChain"]
        );
        assert_eq!(r["redirectChain"][0]["status"], 301);
        assert_eq!(r["finalUrl"], "https://github.com/");
        let hsts = r["securityHeaders"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["name"] == "strict-transport-security")
            .unwrap();
        assert_eq!(hsts["present"], true);

        let q: httpinspect::HttpRequestQuery = serde_json::from_value(serde_json::json!({
            "url": "http://github.com", "method": "GET", "headers": [], "followRedirects": false
        }))
        .unwrap();
        let r = json(&httpinspect::execute(q).await.unwrap());
        assert_eq!(
            (
                r["status"].clone(),
                r["redirectChain"].as_array().unwrap().len()
            ),
            (301.into(), 0)
        );
    });
}

#[test]
#[ignore]
fn ip_sources_and_crt_sh() {
    rt().block_on(async {
        let a = json(&netinfo::netinfo_get_addresses().await);
        println!("netinfo: {a}");
        assert!(a.get("local").is_some());
        let n = json(&speedtest::speedtest_get_network_info().await.unwrap());
        println!("speedtest info: {n}");
        assert!(n["ip"].as_str().is_some());

        // crt.sh часто отвечает медленно/5xx — это штатный best-effort случай:
        // проверяем, что ошибка вернулась полем, а не паникой.
        let (names, err) = subdomains::query_crt_sh("github.com").await;
        println!("crt.sh: {} names, error={err:?}", names.len());
        assert!(
            err.is_some()
                || names
                    .iter()
                    .all(|n| n == "github.com" || n.ends_with(".github.com"))
        );

        let r = crate::net::system_resolver(std::time::Duration::from_millis(3000), 1).unwrap();
        let ips =
            subdomains::resolve_ips(&r, "www.github.com", std::time::Duration::from_millis(3000))
                .await;
        assert!(!ips.is_empty());
        let none = subdomains::resolve_ips(
            &r,
            "no-such-sub-xyz.github.com",
            std::time::Duration::from_millis(3000),
        )
        .await;
        assert!(none.is_empty());
    });
}

#[test]
#[ignore]
fn stage3_ping_trace_arp_localports() {
    use std::time::Duration;
    rt().block_on(async {
        let t = Duration::from_millis(1500);
        let probe = crate::icmp::PingProbe::new(t, true);
        let raw = probe.ping("8.8.8.8").await;
        let sys = crate::icmp::system_ping("8.8.8.8", t).await;
        let dead = probe.ping("192.0.2.1").await;
        println!(
            "probe method={:?} 8.8.8.8 raw={raw:?} system={sys:?} dead={dead:?}",
            probe.method()
        );
        assert!(raw.alive && sys.alive && !dead.alive);

        let once = crate::commands::ping::run_ping_once("8.8.8.8", 1500).await;
        println!(
            "ping once: alive={} time={:?} min={:?} loss={}",
            once.alive, once.time_ms, once.min, once.loss_percent
        );
        assert!(once.alive);

        let hops =
            crate::icmp::trace_raw("8.8.8.8".parse().unwrap(), 30, Duration::from_millis(1500))
                .await;
        match &hops {
            Some(h) => println!("raw trace: {} hops, last={:?}", h.len(), h.last()),
            None => println!("raw trace: unavailable → system fallback"),
        }
        let spec = crate::adapters::platform::traceroute_args("8.8.8.8", 30, 1000);
        let res = crate::proc::run(spec.cmd, &spec.args, Duration::from_secs(90)).await;
        let sys_hops = crate::adapters::trace_parse::parse_trace_output(&res.stdout);
        println!(
            "system trace: {} hops, last={:?}",
            sys_hops.len(),
            sys_hops.last()
        );
        assert_eq!(
            sys_hops.last().and_then(|h| h.ip.as_deref()),
            Some("8.8.8.8")
        );
        if let Some(h) = hops {
            assert_eq!(h.last().and_then(|x| x.ip.as_deref()), Some("8.8.8.8"));
        }

        let arp = crate::adapters::arp::read_arp_table().await;
        println!("arp entries: {} first={:?}", arp.len(), arp.first());
        assert!(!arp.is_empty());

        let ports = crate::commands::localports::localports_list().await;
        let named = ports.iter().filter(|p| p.process_name.is_some()).count();
        println!(
            "local ports: {} entries, {} with process name",
            ports.len(),
            named
        );
        assert!(!ports.is_empty() && named > 0);
    });
}

#[test]
#[ignore]
fn updater_real_github_api() {
    rt().block_on(async {
        let url = crate::commands::updater::github_api_url();
        let res = crate::net::http_client()
            .get(&url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .unwrap();
        let code = res.status().as_u16();
        let body: serde_json::Value = serde_json::from_slice(&res.bytes().await.unwrap()).unwrap();
        println!("GitHub {code}: tag_name={:?}", body.get("tag_name"));
        assert_eq!(code, 200);
        let s = crate::commands::updater::state_from_release(&body, "0.0.1");
        println!(
            "state for 0.0.1: {:?} / for 1.0.3: {:?}",
            s.status,
            crate::commands::updater::state_from_release(&body, "1.0.3").status
        );
        assert_eq!(s.status, crate::commands::updater::UpdateStatus::Available);
    });
}

#[test]
#[ignore]
fn http_insecure_mode_reads_self_signed() {
    rt().block_on(async {
        let mk = |insecure: bool| -> httpinspect::HttpRequestQuery {
            serde_json::from_value(serde_json::json!({
                "url": "https://self-signed.badssl.com/", "method": "GET", "headers": [],
                "followRedirects": true, "insecure": insecure, "timeoutMs": 15000
            }))
            .unwrap()
        };
        assert!(
            httpinspect::execute(mk(false)).await.is_err(),
            "strict mode must reject self-signed"
        );
        let r = json(&httpinspect::execute(mk(true)).await.unwrap());
        println!(
            "insecure: status={} version={} remote={}",
            r["status"], r["httpVersion"], r["remoteAddr"]
        );
        assert_eq!(r["status"], 200);
    });
}

#[test]
#[ignore]
fn iplocation_real_dbip_asn_and_rdap() {
    use crate::commands::iplocation::{self, Dataset, IpLocationState};
    use std::sync::Arc;
    rt().block_on(async {
        let dir = crate::ipc_tests::test_dir("live-geoip");
        let state = IpLocationState::new(dir);
        // ASN — самая маленькая база (~5 МБ).
        iplocation::download_dataset(
            &state,
            Dataset::Asn,
            Arc::new(tokio::sync::Notify::new()),
            |r, t| println!("asn: {r}/{t:?}"),
        )
        .await
        .unwrap();
        let info = iplocation::describe_ip(&state, "8.8.8.8".parse().unwrap());
        println!("8.8.8.8: {}", json(&info));
        assert_eq!(info.asn.unwrap().number, 15169);

        let r = iplocation::rdap(&state, "1.1.1.1".parse().unwrap())
            .await
            .unwrap();
        println!("rdap 1.1.1.1: {}", json(&r));
        assert_eq!(r.registry.as_deref(), Some("APNIC"));
        let r = iplocation::rdap(&state, "8.8.8.8".parse().unwrap())
            .await
            .unwrap();
        println!("rdap 8.8.8.8: {}", json(&r));
        assert_eq!(r.registry.as_deref(), Some("ARIN"));
        assert!(r.organization.unwrap_or_default().contains("Google"));
    });
}

/// Полная база городов (~57 МБ) — запускать отдельно: `cargo test iplocation_real_city -- --ignored`.
#[test]
#[ignore]
fn iplocation_real_city() {
    use crate::commands::iplocation::{self, Dataset, IpLocationState};
    use std::sync::Arc;
    rt().block_on(async {
        let state = IpLocationState::new(crate::ipc_tests::test_dir("live-geoip-city"));
        iplocation::download_dataset(
            &state,
            Dataset::City,
            Arc::new(tokio::sync::Notify::new()),
            |_, _| {},
        )
        .await
        .unwrap();
        for ip in ["8.8.8.8", "84.54.64.1", "2a00:1450:4001:80b::200e"] {
            let info = iplocation::describe_ip(&state, ip.parse().unwrap());
            println!("{ip}: {}", json(&info));
            let geo = info.geo.expect("geo");
            assert!(geo.country_code.is_some() && geo.latitude.is_some());
            assert_eq!(geo.precision, "city");
        }
    });
}
