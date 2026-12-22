use crate::model::config::State;

#[derive(Debug, Clone)]
pub struct DomainMonitor {
    cfg: crate::model::config::Config,
    http: reqwest::Client,
}

impl DomainMonitor {
    pub fn new(state: &State) -> Self {
        Self {
            cfg: state.cfg.clone(),
            http: state.http.clone(),
        }
    }

    pub async fn check(&self, domain_id: i64, host: &str, tls_enabled: bool) -> crate::model::db::DomainCheck {
        let mut ck = crate::model::db::DomainCheck {
            domain_id,
            ts: crate::model::db::now(),
            dns_ok: false,
            dns_ips: String::new(),
            http_status: None,
            http_ms: None,
            tls_expires: None,
            tls_days_left: None,
            error: None,
        };

        // DNS resolution
        match dns_lookup(host).await {
            Ok(ips) => {
                ck.dns_ok = !ips.is_empty();
                ck.dns_ips = ips.join(", ");
                if let Some(public_ip) = self.cfg.public_ip() {
                    ck.dns_ok = ips.iter().any(|ip| ip.parse::<std::net::IpAddr>().map(|p| p == public_ip).unwrap_or(false));
                    if !ck.dns_ok {
                        ck.error = Some(format!(
                            "DNS points to {}, expected {}",
                            ck.dns_ips, public_ip
                        ));
                    }
                }
            }
            Err(e) => ck.error = Some(format!("DNS: {e}")),
        }

        // HTTP(S) probe
        let probe_url = if tls_enabled {
            format!("https://{host}/")
        } else {
            format!("http://{host}/")
        };
        let started = std::time::Instant::now();
        match self.http.get(&probe_url).send().await {
            Ok(resp) => {
                ck.http_status = Some(resp.status().as_u16() as i64);
                ck.http_ms = Some(started.elapsed().as_millis() as i64);
            }
            Err(e) => {
                if ck.error.is_none() {
                    ck.error = Some(format!("HTTP: {e}"));
                }
                // For TLS-enabled domains, try plain HTTP as a diagnostic fallback.
                if tls_enabled {
                    let url = format!("http://{host}/");
                    let started = std::time::Instant::now();
                    if let Ok(resp) = self.http.get(&url).send().await {
                        ck.http_status = Some(resp.status().as_u16() as i64);
                        ck.http_ms = Some(started.elapsed().as_millis() as i64);
                    }
                }
            }
        }

        // TLS certificate expiry via direct TLS handshake
        if tls_enabled {
            match tls_expiry(host, 443).await {
                Ok(ts) => {
                    ck.tls_expires = Some(ts);
                    let now = chrono::Utc::now().timestamp();
                    ck.tls_days_left = Some((ts - now) / 86400);
                }
                Err(e) => {
                    if ck.error.is_none() {
                        ck.error = Some(format!("TLS: {e}"));
                    }
                }
            }
        }

        ck
    }
}

async fn dns_lookup(host: &str) -> anyhow::Result<Vec<String>> {
    use tokio::net::lookup_host;
    let addrs = lookup_host((host, 0)).await?;
    let mut out: Vec<String> = Vec::new();
    for a in addrs {
        let s = a.ip().to_string();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    Ok(out)
}

/// A verifier that accepts any cert: we only want the leaf certificate and its
/// expiry; we perform a normal validated probe separately.
#[derive(Debug)]
struct CaptureAny;

impl rustls::client::danger::ServerCertVerifier for CaptureAny {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    #[allow(deprecated)]
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[allow(deprecated)]
async fn tls_expiry(host: &str, port: u16) -> anyhow::Result<i64> {
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(provider))
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(CaptureAny))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config));
    let stream = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        tokio::net::TcpStream::connect((host, port)),
    )
    .await
    .map_err(|_| anyhow::anyhow!("connect timeout"))??;
    let name = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        connector.connect(host.to_string().try_into()?, stream),
    )
    .await
    .map_err(|_| anyhow::anyhow!("tls timeout"))??;
    let (_, conn) = name.get_ref();
    let certs = conn
        .peer_certificates()
        .ok_or_else(|| anyhow::anyhow!("no peer certificate"))?;
    let leaf = certs
        .first()
        .ok_or_else(|| anyhow::anyhow!("empty certificate chain"))?;
    let (_, parsed) = x509_parser::parse_x509_certificate(leaf)
        .map_err(|e| anyhow::anyhow!("x509: {e}"))?;
    Ok(parsed.validity().not_after.timestamp())
}

pub async fn run(state: State) {
    let monitor = DomainMonitor::new(&state);
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(
        state.cfg.domain_check_interval_secs.max(10),
    ));
    loop {
        interval.tick().await;
        let domains = match state.db.list_domains() {
            Ok(d) => d,
            Err(_) => continue,
        };
        for d in domains {
            if !d.enabled {
                continue;
            }
            let ck = monitor.check(d.id, &d.host, d.tls).await;
            let _ = state.db.insert_check(&ck);
            let _ = state.db.prune_checks(d.id, 2000);
        }
    }
}
