//! Panels that manage each other.
//!
//! An administrator of panel B makes a code; an administrator of panel A pastes
//! it. From then on A may ask B for its state and, depending on the level B
//! chose, control services, install updates or open B signed in.
//!
//! - The code works once and for ten minutes. B keeps only its hash.
//! - A makes an Ed25519 key for each link. B stores the public half, so nothing
//!   in B's database or logs lets anybody act as A.
//! - Every call is signed, with its time and a number that is accepted once.
//! - Calls reach the few functions in [`serve`], never the rest of the API.
//! - A checks B's certificate against the public authorities, or against the
//!   fingerprint in the code when B made its certificate itself.
//! - B can end a link at any moment; sessions that came through it end too.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, StatusCode};
use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD as B64};
use rand::RngCore;
use ring::digest::{digest, SHA256};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::access::{Actor, ACTOR};
use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::{hosting, notify, services, update};

const INVITE_FOR: Duration = Duration::from_secs(600);
const TICKET_FOR: Duration = Duration::from_secs(60);
/// Clocks may differ by this much (seconds).
const SKEW: i64 = 120;
const PREFIX: &str = "rspl1.";
const MAX_LINKS: usize = 100;
/// The state of a server with many websites stays far below this.
const MAX_ANSWER: usize = 1024 * 1024;
pub const LEVELS: &[&str] = &["view", "manage", "full"];

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::thread_rng().fill_bytes(&mut b);
    b
}
fn hash(data: &[u8]) -> String {
    hex::encode(digest(&SHA256, data))
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
/// Text from another panel: one line, without control characters, limited.
fn clip(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}
fn refuse(msg: &str) -> AppError {
    AppError::new(StatusCode::FORBIDDEN, msg)
}

/// One row of `links`. `up`: that panel manages this one and `key` is its
/// public key. `down`: this panel manages that one and `key` is the private key.
#[derive(Clone, Debug, Default)]
pub struct Link {
    pub id: String,
    pub up: bool,
    pub name: String,
    pub level: String,
    pub key: String,
    pub url: String,
    pub pin: String,
    /// The administrator who made the code. The link ends with the account.
    pub admin: Option<i64>,
    /// Only this address may use the link.
    pub only_ip: String,
    pub created: i64,
    pub seen: i64,
    pub seen_ip: String,
}

/// What a level may ask for.
fn allows(level: &str, call: &str) -> bool {
    match call {
        "status" | "bye" => LEVELS.contains(&level),
        "service" | "update" => matches!(level, "manage" | "full"),
        "ticket" => level == "full",
        _ => false,
    }
}

// ---------------- certificates ----------------

/// Accepts a certificate the public authorities vouch for, or exactly the one
/// with the pinned fingerprint.
#[derive(Debug)]
struct Trust {
    public: Arc<rustls::client::WebPkiServerVerifier>,
    pin: String,
    /// Only to look at a certificate: remembers (fingerprint, publicly trusted).
    look: Option<Mutex<Option<(String, bool)>>>,
}
impl Trust {
    fn new(pin: &str, look: bool) -> Res<Arc<Self>> {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let public = rustls::client::WebPkiServerVerifier::builder(Arc::new(roots)).build().map_err(|e| AppError::bad(e.to_string()))?;
        Ok(Arc::new(Self { public, pin: pin.into(), look: look.then(|| Mutex::new(None)) }))
    }
}
impl ServerCertVerifier for Trust {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, chain: &[CertificateDer<'_>], name: &ServerName<'_>, ocsp: &[u8], at: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let print = hash(cert);
        let public = self.public.verify_server_cert(cert, chain, name, ocsp, at);
        if let Some(l) = &self.look {
            *l.lock().unwrap() = Some((print, public.is_ok()));
            return Ok(ServerCertVerified::assertion());
        }
        if !self.pin.is_empty() && print == self.pin {
            return Ok(ServerCertVerified::assertion());
        }
        public
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.public.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.public.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.public.supported_verify_schemes()
    }
}
fn tls(trust: Arc<Trust>) -> rustls::ClientConfig {
    rustls::ClientConfig::builder().dangerous().with_custom_certificate_verifier(trust).with_no_client_auth()
}

/// Fingerprint of the certificate visitors of this panel get, when no public
/// authority vouches for it. Asked on this server itself, so that nobody in
/// between can put in another one.
async fn own_pin(url: &reqwest::Url) -> Option<String> {
    let trust = Trust::new("", true).ok()?;
    let name = ServerName::try_from(url.host_str()?.trim_matches(['[', ']']).to_string()).ok()?;
    let port = url.port_or_known_default()?;
    let shake = async {
        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        tokio_rustls::TlsConnector::from(Arc::new(tls(trust.clone()))).connect(name, tcp).await.ok()
    };
    tokio::time::timeout(Duration::from_secs(5), shake).await.ok()??;
    let seen = trust.look.as_ref()?.lock().unwrap().clone();
    seen.filter(|s| !s.1).map(|s| s.0)
}

// ---------------- codes ----------------

#[derive(Serialize, Deserialize)]
struct Code {
    u: String,
    s: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    f: String,
}

/// Address of a panel: HTTPS, nothing but host, port and folder.
fn check_url(url: &str) -> Res<reqwest::Url> {
    let u = reqwest::Url::parse(url.trim()).map_err(|_| AppError::bad("this is not the address of a panel"))?;
    if u.scheme() != "https" {
        return Err(AppError::bad("panels can only be linked over HTTPS; open the panel at its https:// address"));
    }
    let path_ok = u.path().ends_with('/') && u.path().chars().all(|c| c.is_ascii_alphanumeric() || "/-_.~".contains(c)) && !u.path().contains("//");
    if url.len() > 300 || u.host_str().is_none() || !u.username().is_empty() || u.password().is_some() || u.query().is_some() || u.fragment().is_some() || !path_ok {
        return Err(AppError::bad("this is not the address of a panel"));
    }
    Ok(u)
}

fn read_code(code: &str) -> Res<(Code, reqwest::Url)> {
    let bad = || AppError::bad("this is not a link code; copy all of it");
    let raw: String = code.chars().filter(|c| !c.is_whitespace()).take(2000).collect();
    let c: Code = serde_json::from_slice(&B64.decode(raw.strip_prefix(PREFIX).ok_or_else(bad)?).map_err(|_| bad())?).map_err(|_| bad())?;
    if c.s.len() != 64 || !(c.f.is_empty() || c.f.len() == 64) || !c.s.chars().chain(c.f.chars()).all(|x| matches!(x, '0'..='9' | 'a'..='f')) {
        return Err(bad());
    }
    let u = check_url(&c.u)?;
    Ok((c, u))
}

struct Invite {
    secret: String,
    admin: i64,
    level: String,
    only_ip: String,
    until: Instant,
}
struct Ticket {
    hash: String,
    link: String,
    until: Instant,
}
#[derive(Default)]
struct Memory {
    invites: Vec<Invite>,
    tickets: Vec<Ticket>,
    /// (link, number) that were used, until their time has run out.
    nonces: HashMap<(String, String), i64>,
    /// What the panels we manage said last.
    live: HashMap<String, Live>,
}
static MEMORY: Mutex<Option<Memory>> = Mutex::new(None);
fn memory<T>(f: impl FnOnce(&mut Memory) -> T) -> T {
    let mut m = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    let m = m.get_or_insert_with(Default::default);
    let t = Instant::now();
    m.invites.retain(|i| i.until > t);
    m.tickets.retain(|i| i.until > t);
    f(m)
}

/// A code for the panel that shall manage this one.
pub async fn invite(admin: i64, level: &str, only_ip: &str, url: &str) -> Res<Value> {
    if !LEVELS.contains(&level) {
        return Err(AppError::bad("choose what the other panel may do"));
    }
    let only_ip = only_ip.trim();
    let only_ip = if only_ip.is_empty() { String::new() } else { only_ip.parse::<IpAddr>().map_err(|_| AppError::bad("enter one IP address, or leave the field empty"))?.to_canonical().to_string() };
    let url = check_url(url)?;
    let pin = own_pin(&url).await.unwrap_or_default();
    let secret = hex::encode(random::<32>());
    memory(|m| {
        // The newest one counts: a forgotten code must not stay usable.
        m.invites.retain(|i| i.admin != admin);
        m.invites.push(Invite { secret: hash(secret.as_bytes()), admin, level: level.into(), only_ip, until: Instant::now() + INVITE_FOR });
    });
    let code = Code { u: url.to_string(), s: secret, f: pin.clone() };
    Ok(json!({ "code": format!("{PREFIX}{}", B64.encode(serde_json::to_vec(&code)?)), "minutes": INVITE_FOR.as_secs() / 60, "url": url.as_str(), "pinned": !pin.is_empty() }))
}
pub fn cancel_invites(admin: i64) {
    memory(|m| m.invites.retain(|i| i.admin != admin));
}

/// The password of an administrator changed: codes and sign-ins that are
/// still open may be in the hands of whoever knew the old one.
pub fn cancel_open(state: &State, admin: i64) {
    let theirs: Vec<String> = state.db.links().unwrap_or_default().into_iter().filter(|l| l.admin == Some(admin)).map(|l| l.id).collect();
    memory(|m| {
        m.invites.retain(|i| i.admin != admin);
        m.tickets.retain(|t| !theirs.contains(&t.link));
    });
}

// ---------------- the panel that is managed ----------------

#[derive(Deserialize)]
pub struct Pair {
    secret: String,
    key: String,
    name: String,
}

pub async fn pair(state: &State, r: Pair, ip: &str) -> Res<Value> {
    let key = hex::decode(&r.key).ok().filter(|k| k.len() == 32).ok_or_else(|| AppError::bad("invalid key"))?;
    let name = clip(&r.name, 60);
    if name.is_empty() {
        return Err(AppError::bad("the other panel sent no name"));
    }
    let wanted = hash(r.secret.as_bytes());
    // Taken out at once: of two that come with the same code, one gets in.
    let found = memory(|m| m.invites.iter().position(|i| i.secret == wanted && (i.only_ip.is_empty() || i.only_ip == ip)).map(|n| m.invites.remove(n)));
    let Some(i) = found else {
        state.db.audit("link", "link_refused", ip)?;
        return Err(refuse("this code is not valid here: it was used, has expired, or is meant for another address"));
    };
    let admin = state.db.account(i.admin)?.filter(|a| !a.sub).ok_or_else(|| refuse("the administrator who made this code is gone"))?;
    if state.db.links()?.len() >= MAX_LINKS {
        return Err(refuse("this panel has too many links"));
    }
    let link = Link { id: hex::encode(random::<16>()), up: true, name: name.clone(), level: i.level.clone(), key: hex::encode(key), admin: Some(i.admin), only_ip: i.only_ip, created: now(), seen: now(), seen_ip: ip.into(), ..Default::default() };
    state.db.put_link(&link)?;
    state.db.audit(&admin.username, "link_accepted", &format!("{name} from {ip} ({})", i.level))?;
    let (st, detail) = (state.clone(), format!("{name} ({ip}) can now reach this panel, with the code made by {}. If this was not you, end the link under Panels.", admin.username));
    tokio::spawn(async move { notify::alert(&st, &notify::Note { title: "Another panel was linked", detail: &detail, severity: "critical" }).await });
    Ok(json!({ "id": link.id, "name": host(), "level": link.level }))
}

fn host() -> String {
    clip(&sysinfo::System::host_name().unwrap_or_else(|| "server".into()), 60)
}

fn message(id: &str, time: &str, nonce: &str, body: &[u8]) -> String {
    format!("rspanel-link-1\n{id}\n{time}\n{nonce}\n{}", hash(body))
}

/// The link a signed call belongs to.
fn verify(state: &State, h: &HeaderMap, body: &[u8], ip: &str) -> Res<Link> {
    let unknown = || AppError::new(StatusCode::UNAUTHORIZED, "this link does not exist here");
    let get = |n: &str| h.get(n).and_then(|v| v.to_str().ok()).filter(|v| v.len() <= 200).unwrap_or_default();
    let (id, time, nonce) = (get("x-link-id"), get("x-link-time"), get("x-link-nonce"));
    let link = state.db.links()?.into_iter().find(|l| l.up && l.id == id).ok_or_else(unknown)?;
    let (key, sign) = (hex::decode(&link.key).map_err(|_| unknown())?, hex::decode(get("x-link-sign")).map_err(|_| unknown())?);
    UnparsedPublicKey::new(&ED25519, key).verify(message(id, time, nonce, body).as_bytes(), &sign).map_err(|_| unknown())?;
    // Only the holder of the key learns more from here on.
    let t: i64 = time.parse().map_err(|_| unknown())?;
    fresh(id, nonce, t, now(), started())?;
    if !link.only_ip.is_empty() && link.only_ip != ip {
        return Err(refuse(&format!("this link may only be used from another address than {ip}")));
    }
    if !link.admin.and_then(|a| state.db.account(a).ok().flatten()).is_some_and(|a| !a.sub && !a.profile.suspended) {
        return Err(unknown());
    }
    state.db.link_seen(id, now(), ip)?;
    Ok(link)
}

/// When this program started. Numbers used before are forgotten, so calls from
/// before are not taken.
fn started() -> i64 {
    static AT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *AT.get_or_init(now)
}

/// Refuse a call that is old, from the future, or was made before.
fn fresh(id: &str, nonce: &str, t: i64, now: i64, started: i64) -> Res<()> {
    if (now - t).abs() > SKEW {
        return Err(refuse(&format!("the clocks of the two servers differ by {} seconds; set them right", (now - t).abs())));
    }
    if t < started {
        return Err(refuse("the panel has just started; try again"));
    }
    if nonce.len() != 32 {
        return Err(refuse("invalid call"));
    }
    let new = memory(|m| {
        m.nonces.retain(|_, until| *until >= now);
        m.nonces.insert((id.into(), nonce.into()), t + SKEW).is_none()
    });
    if new { Ok(()) } else { Err(refuse("this call was made before")) }
}

#[derive(Deserialize)]
#[serde(tag = "call", rename_all = "lowercase")]
enum Call {
    Status,
    Service { name: String, action: String },
    Update { version: String },
    Ticket,
    Bye,
}
impl Call {
    fn name(&self) -> &'static str {
        match self {
            Call::Status => "status",
            Call::Service { .. } => "service",
            Call::Update { .. } => "update",
            Call::Ticket => "ticket",
            Call::Bye => "bye",
        }
    }
}

/// Everything another panel can make this one do.
pub async fn serve(state: &State, h: &HeaderMap, body: &[u8], ip: &str) -> Res<Value> {
    let link = verify(state, h, body, ip)?;
    let call: Call = serde_json::from_slice(body).map_err(|_| AppError::bad("this panel does not know that request; update it"))?;
    if !allows(&link.level, call.name()) {
        return Err(refuse("the other panel does not allow this; link it again with more rights"));
    }
    // No account has a name with a space, so this is never mistaken for one.
    let who = format!("link: {}", link.name);
    // What belongs to private accounts stays hidden, as from every administrator.
    ACTOR
        .scope(Actor::Admin, async move {
            match call {
                Call::Status => Ok(json!(status(state, &link.level).await)),
                Call::Service { name, action } => {
                    if !matches!(action.as_str(), "start" | "stop" | "restart") || name == "rspanel" {
                        return Err(AppError::bad("this cannot be done from another panel"));
                    }
                    // The web server in front of this panel carries this very request.
                    let carries = state.cfg.tls.is_none() && matches!(name.as_str(), "nginx" | "caddy" | "apache2" | "httpd");
                    if carries && action == "stop" {
                        return Err(AppError::bad("this web server leads to the panel; stopping it from here would lock you out"));
                    }
                    state.db.audit(&who, "service_action", &format!("{action} {name}"))?;
                    if carries {
                        let st = state.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            if let Err(e) = services::action(&st, &name, &action).await {
                                eprintln!("link: {}", e.msg);
                            }
                        });
                        return Ok(json!({ "ok": true, "later": true }));
                    }
                    services::action(state, &name, &action).await
                }
                Call::Update { version } => {
                    let job = update::start(state, &version, &who).await?;
                    state.db.audit(&who, "panel_update", &format!("{} -> {version}", update::CURRENT))?;
                    Ok(json!({ "job": job.id }))
                }
                Call::Ticket => {
                    let ticket = hex::encode(random::<32>());
                    memory(|m| m.tickets.push(Ticket { hash: hash(ticket.as_bytes()), link: link.id.clone(), until: Instant::now() + TICKET_FOR }));
                    Ok(json!({ "ticket": ticket }))
                }
                Call::Bye => {
                    end(state, &link.id)?;
                    state.db.audit(&who, "link_ended", "by the other panel")?;
                    Ok(json!({ "ok": true }))
                }
            }
        })
        .await
}

/// Use up a ticket: the link it came from, if that still allows signing in.
pub fn redeem(state: &State, ticket: &str) -> Res<Link> {
    let wanted = hash(ticket.as_bytes());
    let id = memory(|m| m.tickets.iter().position(|t| t.hash == wanted).map(|n| m.tickets.remove(n).link));
    id.and_then(|id| state.db.links().ok()?.into_iter().find(|l| l.up && l.id == id && allows(&l.level, "ticket")))
        .ok_or_else(|| AppError::new(StatusCode::UNAUTHORIZED, "This sign-in link was used or has expired. Open the panel again from the other one."))
}

/// Forget a link and everything that came through it.
pub fn end(state: &State, id: &str) -> Res<()> {
    state.db.delete_link(id)?;
    state.sessions.revoke_link(id);
    memory(|m| {
        m.tickets.retain(|t| t.link != id);
        m.live.remove(id);
    });
    Ok(())
}

// ---------------- state of a server ----------------

/// Read from another panel too, so every field is limited by [`Status::limit`].
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Status {
    pub version: String,
    pub update: Option<String>,
    pub level: String,
    pub hostname: String,
    pub os: String,
    pub uptime: u64,
    pub cpu: f64,
    pub cores: u32,
    pub load1: f64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    pub services: Vec<Service>,
    pub sites: Vec<SiteRow>,
    pub alerts: Vec<AlertRow>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Service {
    pub name: String,
    pub label: String,
    pub active: bool,
    pub enabled: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SiteRow {
    pub name: String,
    pub kind: String,
    pub state: String,
    pub ssl: bool,
    /// Days until the certificate runs out.
    pub days: Option<i64>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct AlertRow {
    pub title: String,
    pub detail: String,
    pub severity: String,
}
impl Status {
    fn limit(mut self) -> Self {
        let num = |x: f64| if x.is_finite() { x.clamp(0.0, 1e6) } else { 0.0 };
        (self.cpu, self.load1) = (num(self.cpu).min(100.0), num(self.load1));
        self.version = clip(&self.version, 20);
        self.update = self.update.map(|u| clip(&u, 20)).filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_digit() || c == '.'));
        self.level = clip(&self.level, 10);
        self.hostname = clip(&self.hostname, 60);
        self.os = clip(&self.os, 80);
        self.services.truncate(100);
        self.sites.truncate(1000);
        self.alerts.truncate(50);
        self.services.iter_mut().for_each(|s| (s.name, s.label) = (clip(&s.name, 60), clip(&s.label, 60)));
        self.sites.iter_mut().for_each(|s| (s.name, s.kind, s.state) = (clip(&s.name, 253), clip(&s.kind, 20), clip(&s.state, 20)));
        self.alerts.iter_mut().for_each(|a| (a.title, a.detail, a.severity) = (clip(&a.title, 200), clip(&a.detail, 400), clip(&a.severity, 10)));
        self
    }
}

async fn status(state: &State, level: &str) -> Status {
    let i = state.sampler.lock().unwrap().sample();
    let disk = i.disks.iter().find(|d| d.mount == "/").or(i.disks.first());
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let sites = if state.cfg.hosting.is_some() { hosting::list_sites(state).await.unwrap_or_default() } else { vec![] };
    Status {
        version: update::CURRENT.into(),
        update: update::offered(state),
        level: level.into(),
        hostname: host(),
        os: i.os.clone(),
        uptime: i.uptime,
        cpu: i.host_cpu_percent,
        cores: i.cpus as u32,
        load1: i.load1,
        mem_used: i.used_mem,
        mem_total: i.total_mem,
        disk_used: disk.map_or(0, |d| d.used),
        disk_total: disk.map_or(0, |d| d.total),
        services: services::list(state).await.unwrap_or_default().into_iter().map(|s| Service { name: s.name, label: s.label, active: s.active, enabled: s.enabled }).collect(),
        sites: sites.iter().map(|s| SiteRow { name: s.name.clone(), kind: s.kind.clone(), state: s.state.clone(), ssl: s.ssl, days: if s.ssl { hosting::site_status(state, s)["cert"]["days_left"].as_i64() } else { None } }).collect(),
        alerts: state.db.alerts_active(0, 50).unwrap_or_default().iter().map(|a| AlertRow { title: text(&a["title"]), detail: text(&a["detail"]), severity: text(&a["severity"]) }).collect(),
    }
    .limit()
}

// ---------------- the panel that manages ----------------

#[derive(Serialize, Clone, Default)]
pub struct Live {
    /// Last answer.
    pub at: i64,
    pub error: String,
    pub fails: u32,
    pub status: Option<Status>,
}

/// Send JSON to a panel. Redirects are not followed: the signature is meant for
/// one address.
async fn post(url: &str, pin: &str, path: &str, headers: Vec<(&str, String)>, body: Vec<u8>, wait: u64) -> Res<Value> {
    let bad = |m: String| AppError::new(StatusCode::BAD_GATEWAY, m);
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(tls(Trust::new(pin, false)?))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(wait))
        .build()
        .map_err(|e| bad(e.to_string()))?;
    let mut q = client.post(format!("{url}api/link/{path}")).header("content-type", "application/json").header("user-agent", "rspanel");
    for (k, v) in headers {
        q = q.header(k, v);
    }
    let mut res = q.body(body).send().await.map_err(|e| {
        let mut why = e.to_string();
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            why = s.to_string();
            src = s.source();
        }
        // The address holds the secret entrance; it must not get into alerts.
        if why.contains("certificate") {
            bad("its certificate has changed or is not trusted. If you changed it yourself, link the panel again".into())
        } else if e.is_timeout() {
            bad("it does not answer in time".into())
        } else if e.is_connect() {
            bad(format!("no connection: {}", clip(&why, 120)))
        } else {
            bad("the connection broke off".into())
        }
    })?;
    let code = res.status();
    let mut raw = Vec::new();
    while let Some(c) = res.chunk().await.map_err(|_| bad("the connection broke off".into()))? {
        if raw.len() + c.len() > MAX_ANSWER {
            return Err(bad("its answer is too long".into()));
        }
        raw.extend_from_slice(&c);
    }
    let v: Option<Value> = serde_json::from_slice(&raw).ok();
    match v {
        Some(v) if code.is_success() => Ok(v),
        Some(v) if v["error"].is_string() => Err(bad(format!("it answered: {}", clip(v["error"].as_str().unwrap_or(""), 300)))),
        _ if matches!(code.as_u16(), 502..=504) => Err(bad("the server answers, but its panel is not running".into())),
        _ => Err(bad(format!("there is no panel with this function at the address (answer {}). Its secret entrance may have changed, or it is older than version 0.12.0", code.as_u16()))),
    }
}

async fn ask(link: &Link, call: Value, wait: u64) -> Res<Value> {
    let broken = || AppError::bad("the key of this link is damaged; link the panel again");
    let pair = Ed25519KeyPair::from_pkcs8(&B64.decode(&link.key).map_err(|_| broken())?).map_err(|_| broken())?;
    let (body, time, nonce) = (serde_json::to_vec(&call)?, now().to_string(), hex::encode(random::<16>()));
    let sign = hex::encode(pair.sign(message(&link.id, &time, &nonce, &body).as_bytes()));
    post(&link.url, &link.pin, "call", vec![("x-link-id", link.id.clone()), ("x-link-time", time), ("x-link-nonce", nonce), ("x-link-sign", sign)], body, wait).await
}

pub fn find(state: &State, id: &str, up: bool) -> Res<Link> {
    state.db.links()?.into_iter().find(|l| l.id == id && l.up == up).ok_or_else(|| AppError::new(StatusCode::NOT_FOUND, "this link does not exist any more"))
}

/// Use a code from another panel.
pub async fn add(state: &State, code: &str, name: &str) -> Res<Link> {
    let (c, url) = read_code(code)?;
    let links = state.db.links()?;
    if links.len() >= MAX_LINKS {
        return Err(AppError::bad("this panel has too many links"));
    }
    if memory(|m| m.invites.iter().any(|i| i.secret == hash(c.s.as_bytes()))) {
        return Err(AppError::bad("this code was made by this panel; paste it on the panel that shall manage it"));
    }
    if links.iter().any(|l| !l.up && l.url == url.as_str()) {
        return Err(AppError::bad("this panel is already linked; remove it first"));
    }
    let key = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).map_err(|_| AppError::bad("no key could be made"))?;
    let public = Ed25519KeyPair::from_pkcs8(key.as_ref()).map_err(|_| AppError::bad("no key could be made"))?;
    let body = json!({ "secret": c.s, "key": hex::encode(public.public_key().as_ref()), "name": host() });
    let r = post(url.as_str(), &c.f, "pair", vec![], serde_json::to_vec(&body)?, 20).await?;
    let id = r["id"].as_str().filter(|i| i.len() == 32 && i.chars().all(|c| c.is_ascii_hexdigit())).ok_or_else(|| AppError::bad("the other panel sent an answer that makes no sense"))?;
    if links.iter().any(|l| l.id == id) {
        return Err(AppError::bad("the other panel sent an answer that makes no sense"));
    }
    let level = r["level"].as_str().filter(|l| LEVELS.contains(l)).unwrap_or("view");
    let name = Some(clip(name, 60)).filter(|n| !n.is_empty()).or_else(|| Some(clip(r["name"].as_str()?, 60)).filter(|n| !n.is_empty())).unwrap_or_else(|| "server".into());
    let link = Link { id: id.into(), name, level: level.into(), key: B64.encode(key.as_ref()), url: url.to_string(), pin: c.f, created: now(), ..Default::default() };
    state.db.put_link(&link)?;
    poll(&link).await;
    Ok(link)
}

pub async fn poll(link: &Link) {
    let r = ask(link, json!({ "call": "status" }), 25).await.and_then(|v| Ok(serde_json::from_value::<Status>(v)?.limit()));
    memory(|m| {
        let l = m.live.entry(link.id.clone()).or_default();
        match r {
            Ok(s) => *l = Live { at: now(), error: String::new(), fails: 0, status: Some(s) },
            Err(e) => (l.error, l.fails) = (e.msg, l.fails.saturating_add(1)),
        }
    });
}

pub async fn poll_all(state: &State) -> Res<()> {
    use futures_util::StreamExt;
    let links: Vec<Link> = state.db.links()?.into_iter().filter(|l| !l.up).collect();
    futures_util::stream::iter(&links).for_each_concurrent(8, poll).await;
    // One that was removed in the meantime does not come back.
    let left: Vec<String> = state.db.links()?.into_iter().map(|l| l.id).collect();
    memory(|m| m.live.retain(|id, _| left.contains(id)));
    Ok(())
}

pub async fn run(state: State) {
    started();
    tokio::time::sleep(Duration::from_secs(5)).await;
    loop {
        if let Err(e) = poll_all(&state).await {
            eprintln!("link: {}", e.msg);
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// For the page. Keys and addresses with the secret entrance stay here; the
/// host is enough to tell panels apart.
pub fn view(state: &State) -> Res<Value> {
    let live = memory(|m| m.live.clone());
    let names: HashMap<i64, String> = state.db.accounts()?.into_iter().map(|a| (a.id, a.username)).collect();
    let (up, down): (Vec<Link>, Vec<Link>) = state.db.links()?.into_iter().partition(|l| l.up);
    let place = |u: &str| reqwest::Url::parse(u).ok().and_then(|u| Some(match u.port() { Some(p) => format!("{}:{p}", u.host_str()?), None => u.host_str()?.to_string() })).unwrap_or_default();
    Ok(json!({
        "panels": down.iter().map(|l| {
            let s = live.get(&l.id);
            let level = s.and_then(|s| s.status.as_ref()).map(|s| s.level.as_str()).filter(|x| LEVELS.contains(x)).unwrap_or(&l.level);
            json!({ "id": l.id, "name": l.name, "host": place(&l.url), "level": level, "pinned": !l.pin.is_empty(), "created": l.created, "live": s })
        }).collect::<Vec<_>>(),
        "managers": up.iter().map(|l| json!({ "id": l.id, "name": l.name, "level": l.level, "only_ip": l.only_ip, "created": l.created, "seen": l.seen, "seen_ip": l.seen_ip, "admin": l.admin.and_then(|a| names.get(&a)) })).collect::<Vec<_>>(),
    }))
}

pub fn rename(state: &State, l: &Link, name: &str) -> Res<String> {
    let name = clip(name, 60);
    if name.is_empty() {
        return Err(AppError::bad("enter a name"));
    }
    state.db.put_link(&Link { name: name.clone(), ..l.clone() })?;
    Ok(name)
}

pub async fn service(state: &State, id: &str, name: &str, action: &str) -> Res<()> {
    let l = find(state, id, false)?;
    let r = ask(&l, json!({ "call": "service", "name": name, "action": action }), 100).await?;
    if r["later"] == true {
        // It ends this connection, so the result shows a little later.
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            poll(&l).await;
        });
    } else {
        poll(&l).await;
    }
    Ok(())
}
pub async fn update(state: &State, id: &str, version: &str) -> Res<()> {
    ask(&find(state, id, false)?, json!({ "call": "update", "version": version }), 30).await.map(|_| ())
}
/// Address that opens the panel signed in. The ticket is behind the `#`, which
/// browsers do not send: it gets into no log.
pub async fn open(state: &State, id: &str) -> Res<String> {
    let l = find(state, id, false)?;
    let r = ask(&l, json!({ "call": "ticket" }), 20).await?;
    let t = r["ticket"].as_str().filter(|t| t.len() == 64 && t.chars().all(|c| c.is_ascii_hexdigit())).ok_or_else(|| AppError::bad("the other panel sent an answer that makes no sense"))?;
    Ok(format!("{}#/linked/{t}", l.url))
}
pub async fn remove(state: &State, id: &str) -> Res<bool> {
    let l = find(state, id, false)?;
    let told = ask(&l, json!({ "call": "bye" }), 10).await.is_ok();
    end(state, id)?;
    Ok(told)
}

/// For the alerts: panels that did not answer three times in a row.
pub fn alerts(state: &State) -> Vec<(String, String, String)> {
    let live = memory(|m| m.live.clone());
    state.db.links().unwrap_or_default().into_iter().filter(|l| !l.up).filter_map(|l| {
        let s = live.get(&l.id).filter(|s| s.fails >= 3)?;
        Some((format!("panel:{}", l.id), format!("{} cannot be reached", l.name), s.error.clone()))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_open_only_what_they_say() {
        let may = |l: &str| ["status", "service", "update", "ticket", "bye", "files", ""].into_iter().filter(|c| allows(l, c)).collect::<Vec<_>>();
        assert_eq!(may("view"), ["status", "bye"]);
        assert_eq!(may("manage"), ["status", "service", "update", "bye"]);
        assert_eq!(may("full"), ["status", "service", "update", "ticket", "bye"]);
        assert!(may("").is_empty() && may("admin").is_empty());
    }

    #[test]
    fn addresses_of_panels() {
        for ok in ["https://a.example.com/", "https://203.0.113.4:8443/secret-door/", "https://[2001:db8::1]:8443/x/"] {
            assert!(check_url(ok).is_ok(), "{ok}");
        }
        for bad in ["http://a.example.com/", "https://a.example.com/door", "https://u:p@a.example.com/", "https://a.example.com/?x=1/", "https://a.example.com/#/", "file:///etc/", "https://a.example.com//x/", "nonsense"] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn codes_are_checked() {
        let make = |c: &Code| format!("{PREFIX}{}", B64.encode(serde_json::to_vec(c).unwrap()));
        let good = make(&Code { u: "https://a.example.com/x/".into(), s: "ab".repeat(32), f: String::new() });
        assert!(read_code(&good).is_ok());
        assert!(read_code(&format!(" {}\n{} ", &good[..30], &good[30..])).is_ok(), "line breaks from a chat do not matter");
        assert!(read_code(&good[..good.len() - 4]).is_err() && read_code("").is_err() && read_code("rspl1.").is_err());
        assert!(read_code(&make(&Code { u: "http://a.example.com/".into(), s: "ab".repeat(32), f: String::new() })).is_err());
        assert!(read_code(&make(&Code { u: "https://a.example.com/".into(), s: "ab".into(), f: String::new() })).is_err());
        assert!(read_code(&make(&Code { u: "https://a.example.com/".into(), s: "ab".repeat(32), f: "zz".repeat(32) })).is_err());
    }

    #[test]
    fn a_signature_covers_everything_that_matters() {
        let pair = Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap().as_ref()).unwrap();
        let sign = pair.sign(message("id", "100", "n", b"{}").as_bytes());
        let ok = |m: String| UnparsedPublicKey::new(&ED25519, pair.public_key().as_ref()).verify(m.as_bytes(), sign.as_ref()).is_ok();
        assert!(ok(message("id", "100", "n", b"{}")));
        assert!(!ok(message("ix", "100", "n", b"{}")) && !ok(message("id", "101", "n", b"{}")) && !ok(message("id", "100", "m", b"{}")) && !ok(message("id", "100", "n", b"{ }")));
    }

    #[test]
    fn calls_are_taken_once_and_in_time() {
        let n = |c: char| c.to_string().repeat(32);
        assert!(fresh("t", &n('a'), 1000, 1010, 900).is_ok());
        assert!(fresh("t", &n('a'), 1000, 1010, 900).is_err(), "a copy of the call");
        assert!(fresh("u", &n('a'), 1000, 1010, 900).is_ok(), "numbers are kept per link");
        assert!(fresh("t", &n('b'), 1000, 1000 + SKEW + 1, 900).is_err() && fresh("t", &n('c'), 1000, 1000 - SKEW - 1, 900).is_err());
        assert!(fresh("t", &n('d'), 1000, 1010, 1005).is_err(), "from before the start");
        assert!(fresh("t", "short", 1000, 1010, 900).is_err());
        // At the last moment a call is valid its number is still known.
        assert!(fresh("t", &n('e'), 1000 + SKEW, 1000, 900).is_ok());
        assert!(fresh("t", &n('e'), 1000 + SKEW, 1000 + 2 * SKEW, 900).is_err());
    }

    #[test]
    fn answers_of_other_panels_are_limited() {
        let s = Status { version: "9".repeat(99), update: Some("1.2;rm".into()), cpu: f64::NAN, hostname: "a\u{1b}[31m\nb".into(), sites: vec![SiteRow::default(); 5000], ..Default::default() }.limit();
        assert_eq!((s.version.len(), s.update, s.cpu, s.hostname.as_str(), s.sites.len()), (20, None, 0.0, "a[31mb", 1000));
    }

    #[tokio::test]
    async fn only_the_pinned_certificate_is_taken() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (chain, key) = crate::model::certs::self_signed(&["panel.test".into()]).await.unwrap();
        let certs: Vec<CertificateDer> = rustls_pemfile::certs(&mut chain.as_bytes()).collect::<Result<_, _>>().unwrap();
        let _ = key;
        let name = ServerName::try_from("other.test").unwrap();
        let check = |pin: &str| Trust::new(pin, false).unwrap().verify_server_cert(&certs[0], &[], &name, &[], UnixTime::now()).is_ok();
        assert!(check(&hash(&certs[0])));
        assert!(!check("") && !check(&"0".repeat(64)));
    }
}
