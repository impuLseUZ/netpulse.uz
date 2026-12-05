//! SSL/TLS Inspector — порт `services/ssl.ts`.
//!
//! Как и в исходнике (`rejectUnauthorized: false` + `socket.authorized`), недоверие к
//! сертификату НЕ мешает его получить: верификатор ниже выполняет полную штатную
//! проверку (цепочка до корней Mozilla — тот же набор, что встроен в Node — плюс имя
//! хоста), запоминает результат и всё равно пропускает рукопожатие. Подписи самого
//! рукопожатия проверяются как обычно. Статус доверия отдаётся отдельно, с кодами
//! ошибок в стиле Node/OpenSSL (`CERT_HAS_EXPIRED`, `ERR_TLS_CERT_ALTNAME_INVALID`…).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::{ring, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};

use crate::error::{AppError, AppResult};
use crate::net::elapsed_ms;

const DEFAULT_PORT: u16 = 443;
const TIMEOUT: Duration = Duration::from_millis(8000);

#[derive(Debug, Deserialize)]
pub struct SslQuery {
    pub host: String,
    pub port: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SslResult {
    pub host: String,
    pub port: u16,
    #[serde(rename = "subjectCN", skip_serializing_if = "Option::is_none")]
    pub subject_cn: Option<String>,
    pub alt_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_remaining: Option<i64>,
    pub expired: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cipher: Option<String>,
    pub authorized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_error: Option<String>,
    pub elapsed_ms: u64,
}

/// Верификатор, который проверяет по-настоящему, но не обрывает соединение.
#[derive(Debug)]
struct RecordingVerifier {
    inner: Arc<WebPkiServerVerifier>,
    outcome: Mutex<Option<Result<(), rustls::Error>>>,
}

impl ServerCertVerifier for RecordingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let res = self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            .map(|_| ());
        if let Ok(mut slot) = self.outcome.lock() {
            *slot = Some(res);
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Убираем схему, путь и порт, если пользователь вставил URL (как в исходнике).
fn clean_host(raw: &str) -> String {
    let s = raw.trim();
    let s = if s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://") {
        &s[8..]
    } else if s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://") {
        &s[7..]
    } else {
        s
    };
    let s = s.split('/').next().unwrap_or("");
    s.split(':').next().unwrap_or("").to_string()
}

/// Код ошибки доверия в стиле `socket.authorizationError` Node.
fn authorization_code(err: &rustls::Error, self_signed_leaf: bool) -> String {
    match err {
        rustls::Error::InvalidCertificate(ce) => match ce {
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                "CERT_HAS_EXPIRED".into()
            }
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                "CERT_NOT_YET_VALID".into()
            }
            CertificateError::UnknownIssuer if self_signed_leaf => {
                "DEPTH_ZERO_SELF_SIGNED_CERT".into()
            }
            CertificateError::UnknownIssuer => "UNABLE_TO_VERIFY_LEAF_SIGNATURE".into(),
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                "ERR_TLS_CERT_ALTNAME_INVALID".into()
            }
            CertificateError::Revoked => "CERT_REVOKED".into(),
            CertificateError::BadSignature => "CERT_SIGNATURE_FAILURE".into(),
            other => format!("{other:?}"),
        },
        other => other.to_string(),
    }
}

/// Имена шифров в формате OpenSSL, как их отдаёт `socket.getCipher().name` в Node.
fn openssl_cipher_name(rustls_name: &str) -> String {
    match rustls_name {
        "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256" => "ECDHE-ECDSA-AES128-GCM-SHA256".into(),
        "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384" => "ECDHE-ECDSA-AES256-GCM-SHA384".into(),
        "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256" => "ECDHE-ECDSA-CHACHA20-POLY1305".into(),
        "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256" => "ECDHE-RSA-AES128-GCM-SHA256".into(),
        "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384" => "ECDHE-RSA-AES256-GCM-SHA384".into(),
        "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256" => "ECDHE-RSA-CHACHA20-POLY1305".into(),
        // TLS 1.3: rustls пишет TLS13_*, OpenSSL — TLS_*.
        other => other
            .strip_prefix("TLS13_")
            .map(|r| format!("TLS_{r}"))
            .unwrap_or_else(|| other.to_string()),
    }
}

/// `new Date(ms).toISOString()` → `2026-03-03T12:00:00.000Z`.
fn iso(t: &x509_parser::time::ASN1Time) -> String {
    let d = t.to_datetime();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.000Z",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute(),
        d.second()
    )
}

fn colon_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Серийный номер как у OpenSSL `BN_bn2hex`: верхний регистр, без ведущих нулевых байт.
fn serial_hex(raw: &[u8]) -> Option<String> {
    let start = raw.iter().position(|b| *b != 0).unwrap_or(raw.len());
    let s: String = raw[start..].iter().map(|b| format!("{b:02X}")).collect();
    (!s.is_empty()).then_some(s)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Заполняет поля сертификата из DER листового сертификата.
fn fill_from_cert(der: &[u8], out: &mut SslResult) -> bool {
    out.fingerprint256 = Some(colon_hex(&Sha256::digest(der)));
    let Ok((_, cert)) = X509Certificate::from_der(der) else {
        return false;
    };
    out.subject_cn = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|a| a.as_str().ok())
        .map(str::to_string);
    // pickName(): предпочитаем O, затем CN.
    out.issuer = cert
        .issuer()
        .iter_organization()
        .next()
        .and_then(|a| a.as_str().ok())
        .or_else(|| {
            cert.issuer()
                .iter_common_name()
                .next()
                .and_then(|a| a.as_str().ok())
        })
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // subjectaltname Node: "DNS:a, IP Address:1.2.3.4" → parseAltNames снимает только "DNS:".
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for gn in &san.value.general_names {
            match gn {
                GeneralName::DNSName(n) => out.alt_names.push(n.to_string()),
                GeneralName::IPAddress(b) => {
                    let ip = match b.len() {
                        4 => Some(std::net::IpAddr::from(
                            <[u8; 4]>::try_from(*b).unwrap_or_default(),
                        )),
                        16 => Some(std::net::IpAddr::from(
                            <[u8; 16]>::try_from(*b).unwrap_or_default(),
                        )),
                        _ => None,
                    };
                    if let Some(ip) = ip {
                        out.alt_names.push(format!("IP Address:{ip}"));
                    }
                }
                GeneralName::RFC822Name(n) => out.alt_names.push(format!("email:{n}")),
                GeneralName::URI(n) => out.alt_names.push(format!("URI:{n}")),
                _ => {}
            }
        }
    }

    let validity = cert.validity();
    out.valid_from = Some(iso(&validity.not_before));
    out.valid_to = Some(iso(&validity.not_after));
    let to_ms = validity.not_after.timestamp() * 1000;
    let now = now_ms();
    out.days_remaining = Some((to_ms - now).div_euclid(86_400_000));
    out.expired = to_ms < now;
    out.serial_number = serial_hex(cert.raw_serial());
    true
}

fn is_self_signed(der: &[u8]) -> bool {
    X509Certificate::from_der(der)
        .map(|(_, c)| c.subject().as_raw() == c.issuer().as_raw())
        .unwrap_or(false)
}

fn connect_error(e: std::io::Error) -> AppError {
    use std::io::ErrorKind::*;
    let msg = match e.kind() {
        ConnectionRefused => "Соединение отклонено (порт закрыт?)".to_string(),
        TimedOut => "Таймаут подключения".to_string(),
        _ => e.to_string(),
    };
    AppError::new("E_SSL", msg)
}

async fn inspect(host: String, port: u16) -> AppResult<SslResult> {
    let start = Instant::now();
    // ring помечен deprecated в 0.23.48 только из-за отсутствия постквантовых
    // алгоритмов. Осознанно остаёмся на нём (как и reqwest): aws-lc-rs усложняет
    // сборку под три ОС, а для инспектора сертификатов PQ-обмен ключами не нужен.
    #[allow(deprecated)]
    let provider: Arc<CryptoProvider> = Arc::new(ring::default_provider());

    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|e| AppError::internal(e.to_string()))?;
    let verifier = Arc::new(RecordingVerifier {
        inner,
        outcome: Mutex::new(None),
    });

    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| AppError::internal(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();

    // ENOTFOUND → «Хост не найден»: резолвим отдельно, чтобы отличить от прочих ошибок.
    let addrs: Vec<_> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| AppError::new("E_SSL", "Хост не найден"))?
        .collect();
    if addrs.is_empty() {
        return Err(AppError::new("E_SSL", "Хост не найден"));
    }
    let tcp = TcpStream::connect(&addrs[..])
        .await
        .map_err(connect_error)?;

    // SNI — обязательно для виртуального хостинга (для IP rustls его не шлёт, как и Node).
    let server_name = ServerName::try_from(host.clone())
        .map_err(|_| AppError::new("E_SSL", "Некорректное имя хоста"))?;
    let tls = TlsConnector::from(Arc::new(config))
        .connect(server_name, tcp)
        .await
        .map_err(|e| AppError::new("E_SSL", e.to_string()))?;

    let (_, conn) = tls.get_ref();
    let leaf = conn
        .peer_certificates()
        .and_then(|c| c.first())
        .ok_or_else(|| {
            AppError::new(
                "E_SSL",
                "Сертификат не получен (возможно, сервер не использует TLS)",
            )
        })?;

    let mut out = SslResult {
        host,
        port,
        ..Default::default()
    };
    fill_from_cert(leaf.as_ref(), &mut out);

    out.protocol = conn.protocol_version().map(|v| match v {
        rustls::ProtocolVersion::TLSv1_3 => "TLSv1.3".to_string(),
        rustls::ProtocolVersion::TLSv1_2 => "TLSv1.2".to_string(),
        other => format!("{other:?}"),
    });
    out.cipher = conn
        .negotiated_cipher_suite()
        .map(|s| openssl_cipher_name(&format!("{:?}", s.suite())));

    let outcome = verifier.outcome.lock().ok().and_then(|mut o| o.take());
    match outcome {
        Some(Ok(())) => out.authorized = true,
        Some(Err(e)) => {
            out.authorized = false;
            out.authorization_error = Some(authorization_code(&e, is_self_signed(leaf.as_ref())));
        }
        None => out.authorized = false,
    }
    out.elapsed_ms = elapsed_ms(start);
    Ok(out)
}

#[tauri::command]
pub async fn dns_ssl(query: SslQuery) -> AppResult<SslResult> {
    if query.host.trim().is_empty() {
        return Err(AppError::new("E_INVALID_INPUT", "Пустой хост"));
    }
    let host = clean_host(&query.host);
    let port = match query.port {
        Some(p) if p > 0 && p <= u16::MAX as i64 => p as u16,
        _ => DEFAULT_PORT,
    };
    tokio::time::timeout(TIMEOUT, inspect(host, port))
        .await
        .map_err(|_| AppError::new("E_TIMEOUT", "Таймаут TLS-подключения"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_url_input() {
        assert_eq!(clean_host("https://Example.com/path?q=1"), "Example.com");
        assert_eq!(clean_host("example.com:8443"), "example.com");
        assert_eq!(clean_host("  HTTP://a.b  "), "a.b");
    }

    #[test]
    fn cipher_names_match_openssl() {
        assert_eq!(
            openssl_cipher_name("TLS13_AES_256_GCM_SHA384"),
            "TLS_AES_256_GCM_SHA384"
        );
        assert_eq!(
            openssl_cipher_name("TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256"),
            "ECDHE-RSA-AES128-GCM-SHA256"
        );
    }

    #[test]
    fn serial_and_fingerprint_format() {
        assert_eq!(serial_hex(&[0x00, 0x0a, 0xff]).as_deref(), Some("0AFF"));
        assert_eq!(serial_hex(&[0x00]), None);
        assert_eq!(colon_hex(&[0xab, 0x01]), "AB:01");
    }

    #[test]
    fn trust_error_codes() {
        let e = rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer);
        assert_eq!(authorization_code(&e, true), "DEPTH_ZERO_SELF_SIGNED_CERT");
        assert_eq!(
            authorization_code(&e, false),
            "UNABLE_TO_VERIFY_LEAF_SIGNATURE"
        );
        let e = rustls::Error::InvalidCertificate(CertificateError::Expired);
        assert_eq!(authorization_code(&e, false), "CERT_HAS_EXPIRED");
    }
}
