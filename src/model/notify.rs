//! Messages from the panel to people: the outgoing mail account and the
//! channels (Telegram, Discord, Slack, Lark and others) that alerts and
//! sign-ins are sent to. Secrets are stored in the panel's database, which
//! only root can read, and are never sent back to the browser.

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};

const MAILER: &str = "mailer";
const CHANNELS: &str = "notify_channels";
const T: Duration = Duration::from_secs(15);

// ---------------- outgoing mail ----------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mailer {
    /// "local" (the mail server of this machine) or "smtp".
    pub mode: String,
    pub host: String,
    pub port: u16,
    /// "tls" from the first byte, "starttls", or "none".
    pub security: String,
    pub user: String,
    pub password: String,
    pub from: String,
}

fn local_mta() -> bool {
    std::path::Path::new("/usr/sbin/sendmail").exists()
}

pub fn mailer(state: &State) -> Mailer {
    let mut m: Mailer = state.db.get_setting(MAILER).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if m.mode != "smtp" {
        m.mode = "local".into();
    }
    m
}
/// Whether mail can be tried at all.
pub fn mail_ready(state: &State) -> bool {
    mailer(state).mode == "smtp" || local_mta()
}

pub fn mailer_json(state: &State) -> Value {
    let m = mailer(state);
    json!({ "mode": m.mode, "host": m.host, "port": m.port, "security": m.security, "user": m.user, "from": m.from, "password_set": !m.password.is_empty(), "local": local_mta(), "ready": mail_ready(state) })
}

pub fn save_mailer(state: &State, mut m: Mailer) -> Res<()> {
    let old = mailer(state);
    for s in [&mut m.host, &mut m.user, &mut m.from] {
        *s = s.trim().to_string();
    }
    if m.mode == "smtp" {
        let name = |s: &str| !s.is_empty() && s.len() <= 253 && s.chars().all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c));
        if !name(&m.host) {
            return Err(AppError::bad("enter the name of the SMTP server"));
        }
        if m.port == 0 || !["tls", "starttls", "none"].contains(&m.security.as_str()) {
            return Err(AppError::bad("choose the port and the encryption of the SMTP server"));
        }
        if m.password.is_empty() {
            // The stored password belongs to the server and name it was entered for.
            if (&m.host, &m.user) == (&old.host, &old.user) {
                m.password = old.password;
            } else if !m.user.is_empty() {
                return Err(AppError::bad("enter the password of this mail account"));
            }
        }
        if m.security == "none" && !m.user.is_empty() && !["localhost", "127.0.0.1", "::1"].contains(&m.host.as_str()) {
            return Err(AppError::bad("without encryption the password could be read on the way; choose TLS or STARTTLS"));
        }
        if m.from.is_empty() && m.user.contains('@') {
            m.from = m.user.clone();
        }
        if !address(&m.from) {
            return Err(AppError::bad("enter the sender's address"));
        }
    } else {
        m = Mailer { mode: "local".into(), from: m.from, ..old };
        if !m.from.is_empty() && !address(&m.from) {
            return Err(AppError::bad("invalid sender address"));
        }
    }
    state.db.set_setting(MAILER, &serde_json::to_string(&m)?)
}

fn address(a: &str) -> bool {
    a.contains('@') && crate::model::alerts::valid_email(a)
}

/// Send a plain message the way the administrator chose.
pub async fn mail(state: &State, to: &str, subject: &str, body: &str) -> Res<()> {
    let m = mailer(state);
    if m.mode != "smtp" {
        if !local_mta() {
            return Err(AppError::bad("this server has no mail server; enter an SMTP account under Alerts, Channels"));
        }
        return crate::model::alerts::send_mail_from(&m.from, to, subject, body).await;
    }
    use lettre::message::{header, Mailbox};
    use lettre::transport::smtp::{authentication::Credentials, client::{Tls, TlsParameters}};
    use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
    if !address(to) {
        return Err(AppError::bad("invalid email address"));
    }
    let parse = |a: &str| a.parse().map_err(|_| AppError::bad(format!("invalid address: {a}")));
    let msg = Message::builder()
        .from(Mailbox::new(Some("RS Panel".into()), parse(&m.from)?))
        .to(Mailbox::new(None, parse(to)?))
        .subject(subject.replace(['\r', '\n'], " "))
        .header(header::ContentType::TEXT_PLAIN)
        .body(body.to_string())
        .map_err(|e| AppError::bad(format!("the message could not be written: {e}")))?;
    let tls = || TlsParameters::new(m.host.clone()).map_err(|e| AppError::bad(e.to_string()));
    let mut t = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&m.host).port(m.port).timeout(Some(T)).tls(match m.security.as_str() {
        "tls" => Tls::Wrapper(tls()?),
        "starttls" => Tls::Required(tls()?),
        _ => Tls::None,
    });
    if !m.user.is_empty() {
        t = t.credentials(Credentials::new(m.user.clone(), m.password.clone()));
    }
    let sent = tokio::time::timeout(T * 3, t.build().send(msg)).await.map_err(|_| AppError::bad(format!("{} does not answer on port {}", m.host, m.port)))?;
    sent.map(|_| ()).map_err(|e| {
        use std::error::Error;
        AppError::new(axum::http::StatusCode::BAD_GATEWAY, format!("the mail server refused: {}{}", e, e.source().map(|s| format!(" ({s})")).unwrap_or_default()))
    })
}

// ---------------- channels ----------------

pub struct Field {
    pub key: &'static str,
    pub secret: bool,
    pub optional: bool,
}
const fn f(key: &'static str, secret: bool, optional: bool) -> Field {
    Field { key, secret, optional }
}
/// What each kind needs. Webhook addresses hold a key themselves, so they are secret.
const KINDS: &[(&str, &[Field])] = &[
    ("email", &[f("to", false, false)]),
    ("telegram", &[f("token", true, false), f("chat", false, false), f("topic", false, true)]),
    ("discord", &[f("url", true, false)]),
    ("slack", &[f("url", true, false)]),
    ("lark", &[f("url", true, false), f("secret", true, true)]),
    ("teams", &[f("url", true, false)]),
    ("googlechat", &[f("url", true, false)]),
    ("mattermost", &[f("url", true, false)]),
    ("ntfy", &[f("url", false, false), f("token", true, true)]),
    ("gotify", &[f("url", false, false), f("token", true, false)]),
    ("pushover", &[f("token", true, false), f("user", true, false)]),
    ("webhook", &[f("url", true, false), f("token", true, true)]),
];
fn fields(kind: &str) -> Res<&'static [Field]> {
    KINDS.iter().find(|k| k.0 == kind).map(|k| k.1).ok_or_else(|| AppError::bad("unknown kind of channel"))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub on: bool,
    /// Only alerts that are critical.
    pub critical: bool,
    /// Also when somebody signs in.
    pub signins: bool,
    pub config: BTreeMap<String, String>,
}

pub fn channels(state: &State) -> Vec<Channel> {
    if let Some(s) = state.db.get_setting(CHANNELS).ok().flatten() {
        return serde_json::from_str(&s).unwrap_or_default();
    }
    // Before 0.10 there was one webhook and one address.
    let old = crate::model::alerts::load_settings(state);
    [("webhook", "url", old.webhook_url), ("email", "to", old.email)].into_iter().filter(|x| !x.2.is_empty())
        .map(|(kind, key, v)| Channel { id: kind.into(), kind: kind.into(), name: if kind == "email" { v.clone() } else { "Webhook".into() }, on: true, config: BTreeMap::from([(key.into(), v)]), ..Default::default() }).collect()
}
fn store(state: &State, all: &[Channel]) -> Res<()> {
    state.db.set_setting(CHANNELS, &serde_json::to_string(all)?)
}
/// For the page: which secrets are set, not what they are.
pub fn channels_json(state: &State) -> Value {
    channels(state).iter().map(|c| {
        let fs = fields(&c.kind).unwrap_or(&[]);
        let secret = |k: &str| fs.iter().any(|f| f.key == k && f.secret);
        json!({ "id": c.id, "kind": c.kind, "name": c.name, "on": c.on, "critical": c.critical, "signins": c.signins,
            "config": c.config.iter().filter(|(k, _)| !secret(k)).collect::<BTreeMap<_, _>>(),
            "set": c.config.iter().filter(|(k, v)| secret(k) && !v.is_empty()).map(|(k, _)| k).collect::<Vec<_>>() })
    }).collect()
}

fn check(c: &mut Channel) -> Res<()> {
    let fs = fields(&c.kind)?;
    c.name = c.name.trim().chars().filter(|x| !x.is_control()).take(60).collect();
    c.config.retain(|k, _| fs.iter().any(|f| f.key == k));
    c.config.values_mut().for_each(|v| *v = v.trim().to_string());
    for f in fs {
        let v = c.config.get(f.key).map_or("", String::as_str);
        if v.len() > 2000 || v.chars().any(|x| x.is_control()) {
            return Err(AppError::bad("one of the values is not valid"));
        }
        if v.is_empty() && !f.optional {
            return Err(AppError::bad(format!("fill in every field ({})", f.key)));
        }
    }
    let get = |k: &str| c.config.get(k).map_or("", String::as_str);
    if c.kind == "email" && !get("to").split(',').all(|a| crate::model::alerts::valid_email(a.trim())) {
        return Err(AppError::bad("invalid email address"));
    }
    if c.kind == "telegram" {
        let ok = get("token").split_once(':').is_some_and(|(a, b)| !a.is_empty() && a.chars().all(|x| x.is_ascii_digit()) && b.len() >= 30 && b.chars().all(|x| x.is_ascii_alphanumeric() || "-_".contains(x)));
        if !ok {
            return Err(AppError::bad("this is not a bot token; @BotFather gives you one like 123456:ABC…"));
        }
        if !get("topic").is_empty() && get("topic").parse::<i64>().is_err() {
            return Err(AppError::bad("the topic is a number"));
        }
    }
    if let Some(u) = c.config.get("url") {
        let url = reqwest::Url::parse(u).map_err(|_| AppError::bad("enter a full address that starts with https://"))?;
        // Your own services may live in the internal network without HTTPS.
        let own = ["webhook", "ntfy", "gotify", "mattermost"].contains(&c.kind.as_str());
        if url.host_str().is_none() || !(url.scheme() == "https" || own && url.scheme() == "http") {
            return Err(AppError::bad("enter a full address that starts with https://"));
        }
        let host = url.host_str().unwrap_or("");
        let at = |l: &[&str]| l.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")));
        let right = match c.kind.as_str() {
            "discord" => at(&["discord.com", "discordapp.com"]) && url.path().starts_with("/api/webhooks/"),
            "slack" => at(&["hooks.slack.com", "hooks.slack-gov.com"]),
            "lark" => at(&["larksuite.com", "feishu.cn"]) && url.path().contains("/bot/"),
            "googlechat" => at(&["chat.googleapis.com"]),
            "ntfy" => url.path().trim_matches('/').split('/').count() == 1 && url.path() != "/",
            _ => true,
        };
        if !right {
            return Err(AppError::bad(if c.kind == "ntfy" { "the address ends with the name of your topic, like https://ntfy.sh/my-topic" } else { "this is not a webhook address of this service" }));
        }
    }
    if c.name.is_empty() {
        c.name = if c.kind == "email" { get("to").into() } else { c.kind.clone() };
    }
    Ok(())
}

/// Secrets that were left empty stay as they are, unless the address they
/// are sent to changes: they must not go to a new server unasked.
fn keep_secrets(new: &mut Channel, old: &Channel) {
    if new.kind != old.kind {
        return;
    }
    let same = |k: &str| new.config.get(k).is_none_or(|v| v.trim().is_empty()) || new.config.get(k).map(|v| v.trim()) == old.config.get(k).map(String::as_str);
    let moved = !same("url");
    for f in fields(&new.kind).unwrap_or(&[]).iter().filter(|f| f.secret) {
        if new.config.get(f.key).is_none_or(|v| v.trim().is_empty()) && !moved {
            if let Some(v) = old.config.get(f.key) {
                new.config.insert(f.key.into(), v.clone());
            }
        }
    }
}

pub fn save_channel(state: &State, mut c: Channel) -> Res<String> {
    let mut all = channels(state);
    let at = all.iter().position(|x| x.id == c.id && !c.id.is_empty());
    if let Some(i) = at {
        keep_secrets(&mut c, &all[i]);
    } else {
        if all.len() >= 30 {
            return Err(AppError::bad("there are too many channels"));
        }
        c.id = crate::model::config::random_entrance().trim_start_matches('/').into();
    }
    check(&mut c)?;
    let id = c.id.clone();
    match at {
        Some(i) => all[i] = c,
        None => all.push(c),
    }
    store(state, &all)?;
    Ok(id)
}
pub fn delete_channel(state: &State, id: &str) -> Res<()> {
    let mut all = channels(state);
    all.retain(|c| c.id != id);
    store(state, &all)
}

pub struct Note<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    /// critical, warning or info
    pub severity: &'a str,
}

fn lark_sign(secret: &str, time: i64) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, format!("{time}\n{secret}").as_bytes());
    base64::engine::general_purpose::STANDARD.encode(ring::hmac::sign(&key, b""))
}

/// Address, body and extra header of a message, for everything but mail.
fn request(c: &Channel, n: &Note, host: &str, now: i64) -> (String, Value, Option<(&'static str, String)>) {
    let get = |k: &str| c.config.get(k).cloned().unwrap_or_default();
    let mark = match n.severity { "critical" => "🔴", "warning" => "🟠", _ => "🟢" };
    let head = format!("{mark} {}", n.title);
    let text = format!("{head}\n{}\n{host}", n.detail).replace("\n\n", "\n");
    let bearer = |t: String| (!t.is_empty()).then(|| ("Authorization", format!("Bearer {t}")));
    let color = match n.severity { "critical" => 0xd93025, "warning" => 0xf29900, _ => 0x1e8e3e };
    match c.kind.as_str() {
        "telegram" => {
            let mut b = json!({ "chat_id": get("chat"), "text": text, "link_preview_options": { "is_disabled": true } });
            if let Ok(t) = get("topic").parse::<i64>() { b["message_thread_id"] = json!(t); }
            (format!("https://api.telegram.org/bot{}/sendMessage", get("token")), b, None)
        }
        "discord" => (get("url"), json!({ "embeds": [{ "title": n.title, "description": n.detail, "color": color, "footer": { "text": host } }], "allowed_mentions": { "parse": [] } }), None),
        // These read <…> as links and mentions.
        "slack" | "mattermost" | "googlechat" => (get("url"), json!({ "text": text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }), None),
        "lark" => {
            let mut b = json!({ "msg_type": "text", "content": { "text": text.replace('<', "‹") } });
            if !get("secret").is_empty() {
                b["timestamp"] = json!(now.to_string());
                b["sign"] = json!(lark_sign(&get("secret"), now));
            }
            (get("url"), b, None)
        }
        "teams" => (get("url"), json!({ "type": "message", "attachments": [{ "contentType": "application/vnd.microsoft.card.adaptive", "content": { "$schema": "http://adaptivecards.io/schemas/adaptive-card.json", "type": "AdaptiveCard", "version": "1.4", "body": [
            { "type": "TextBlock", "text": head, "weight": "Bolder", "wrap": true }, { "type": "TextBlock", "text": n.detail, "wrap": true }, { "type": "TextBlock", "text": host, "isSubtle": true, "wrap": true } ] } }] }), None),
        "ntfy" => {
            let url = get("url");
            let (base, topic) = url.trim_end_matches('/').rsplit_once('/').unwrap_or((&url, ""));
            (base.into(), json!({ "topic": topic, "title": n.title, "message": format!("{}\n{host}", n.detail), "priority": match n.severity { "critical" => 5, "warning" => 4, _ => 3 } }), bearer(get("token")))
        }
        "gotify" => (format!("{}/message", get("url").trim_end_matches('/')), json!({ "title": n.title, "message": format!("{}\n{host}", n.detail), "priority": if n.severity == "critical" { 8 } else { 5 } }), Some(("X-Gotify-Key", get("token")))),
        "pushover" => ("https://api.pushover.net/1/messages.json".into(), json!({ "token": get("token"), "user": get("user"), "title": n.title, "message": format!("{}\n{host}", n.detail), "priority": if n.severity == "critical" { 1 } else { 0 } }), None),
        _ => (get("url"), json!({ "source": "rspanel", "host": host, "severity": n.severity, "title": n.title, "detail": n.detail, "ts": chrono::Utc::now().to_rfc3339() }), bearer(get("token"))),
    }
}

async fn deliver(state: &State, c: &Channel, n: &Note<'_>) -> Res<()> {
    let host = sysinfo::System::host_name().unwrap_or_default();
    if c.kind == "email" {
        let body = format!("{}\n\nServer: {host}\nTime: {}\n", n.detail, chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z"));
        for to in c.config.get("to").map_or("", String::as_str).split(',') {
            mail(state, to.trim(), &format!("[{host}] {}", n.title), &body).await?;
        }
        return Ok(());
    }
    let (url, body, header) = request(c, n, &host, chrono::Utc::now().timestamp());
    let mut r = state.http.post(&url).json(&body).timeout(T);
    if let Some((k, v)) = header {
        r = r.header(k, v);
    }
    // The address holds the key, so it must not end up in a message or log.
    let bad = |m: String| AppError::new(axum::http::StatusCode::BAD_GATEWAY, m);
    let res = r.send().await.map_err(|e| bad(format!("no connection: {}", e.without_url())))?;
    let status = res.status();
    let text: String = res.text().await.unwrap_or_default().chars().take(300).collect();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    // Lark answers 200 to everything and says in the body what went wrong.
    let refused = c.kind == "lark" && v["code"].as_i64().or(v["StatusCode"].as_i64()).is_some_and(|x| x != 0);
    if status.is_success() && !refused {
        return Ok(());
    }
    let why = ["description", "message", "msg", "error"].iter().find_map(|k| v[*k].as_str().map(str::to_string)).unwrap_or(text);
    Err(bad(format!("{}: {why}", status.as_u16())))
}

/// (channels that wanted it, how many got it)
async fn send(state: &State, list: Vec<Channel>, n: &Note<'_>) -> (usize, usize) {
    let all = futures_util::future::join_all(list.iter().map(|c| async move {
        let r = deliver(state, c, n).await;
        if let Err(e) = &r { eprintln!("notify: {} ({}): {}", c.name, c.kind, e.msg); }
        r.is_ok()
    })).await;
    (all.len(), all.iter().filter(|x| **x).count())
}
pub async fn alert(state: &State, n: &Note<'_>) -> (usize, usize) {
    let list = channels(state).into_iter().filter(|c| c.on && (!c.critical || n.severity == "critical")).collect();
    send(state, list, n).await
}
/// Somebody signed in. Does not hold up the sign-in.
pub fn signed_in(state: &State, user: &str, ip: &str, how: &str) {
    let list: Vec<Channel> = channels(state).into_iter().filter(|c| c.on && c.signins).collect();
    if list.is_empty() {
        return;
    }
    let (state, detail) = (state.clone(), format!("{user} signed in from {ip} with {how}. If this was not you, change the password and end the other sessions."));
    tokio::spawn(async move { send(&state, list, &Note { title: "Sign-in to the panel", detail: &detail, severity: "info" }).await });
}

pub async fn test(state: &State, id: &str) -> Res<()> {
    let c = channels(state).into_iter().find(|c| c.id == id).ok_or_else(|| AppError::bad("save the channel first"))?;
    deliver(state, &c, &Note { title: "Test message", detail: "Messages from RS Panel arrive here.", severity: "info" }).await
}

/// Chats that wrote to a Telegram bot recently, to find the chat's number.
pub async fn telegram_chats(state: &State, id: &str, token: &str) -> Res<Vec<Value>> {
    let stored = channels(state).into_iter().find(|c| c.id == id && c.kind == "telegram").and_then(|c| c.config.get("token").cloned());
    let token = if token.trim().is_empty() { stored.unwrap_or_default() } else { token.trim().to_string() };
    check(&mut Channel { kind: "telegram".into(), config: BTreeMap::from([("token".into(), token.clone()), ("chat".into(), "0".into())]), ..Default::default() })?;
    let r = state.http.get(format!("https://api.telegram.org/bot{token}/getUpdates")).timeout(T).send().await.map_err(|e| AppError::bad(format!("no connection to Telegram: {}", e.without_url())))?;
    let v: Value = r.json().await.map_err(|e| AppError::bad(e.without_url().to_string()))?;
    if v["ok"] != true {
        return Err(AppError::bad(format!("Telegram: {}", v["description"].as_str().unwrap_or("refused"))));
    }
    let mut out: Vec<Value> = vec![];
    for u in v["result"].as_array().into_iter().flatten().rev() {
        for m in ["message", "channel_post", "my_chat_member", "edited_message"] {
            let c = &u[m]["chat"];
            let Some(id) = c["id"].as_i64() else { continue };
            let name = c["title"].as_str().or(c["username"].as_str()).or(c["first_name"].as_str()).unwrap_or("");
            let topic = if u[m]["is_topic_message"] == true { u[m]["message_thread_id"].as_i64() } else { None };
            let x = json!({ "id": id.to_string(), "name": name, "topic": topic });
            if !out.contains(&x) { out.push(x) }
        }
    }
    out.truncate(20);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(kind: &str, c: &[(&str, &str)]) -> Channel {
        Channel { kind: kind.into(), config: c.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() }
    }

    #[test]
    fn values_are_checked() {
        let ok = |k: &str, c: &[(&str, &str)]| check(&mut ch(k, c)).is_ok();
        let token = "123456:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        assert!(ok("telegram", &[("token", token), ("chat", "-100123")]) && !ok("telegram", &[("token", "123:x/../y"), ("chat", "1")]) && !ok("telegram", &[("token", token)]));
        assert!(ok("discord", &[("url", "https://discord.com/api/webhooks/1/x")]) && !ok("discord", &[("url", "https://discord.com.evil.example/api/webhooks/1/x")]));
        assert!(ok("lark", &[("url", "https://open.larksuite.com/open-apis/bot/v2/hook/x")]) && !ok("lark", &[("url", "http://open.larksuite.com/open-apis/bot/v2/hook/x")]));
        assert!(ok("ntfy", &[("url", "https://ntfy.sh/my-topic")]) && !ok("ntfy", &[("url", "https://ntfy.sh/")]));
        assert!(ok("email", &[("to", "a@example.com, b@example.com")]) && !ok("email", &[("to", "a@example.com\nBcc: x@y.z")]) && !ok("fax", &[]));
    }

    #[test]
    fn a_secret_does_not_follow_a_new_address() {
        let old = ch("gotify", &[("url", "https://a.example"), ("token", "t")]);
        let mut same = ch("gotify", &[("url", "https://a.example"), ("token", "")]);
        keep_secrets(&mut same, &old);
        assert_eq!(same.config["token"], "t");
        let mut moved = ch("gotify", &[("url", "https://b.example")]);
        keep_secrets(&mut moved, &old);
        assert!(check(&mut moved).is_err());
    }

    #[test]
    fn messages() {
        let n = Note { title: "Disk <full>", detail: "95 %", severity: "critical" };
        let (u, b, _) = request(&ch("telegram", &[("token", "1:x"), ("chat", "5"), ("topic", "7")]), &n, "srv", 0);
        assert!(u == "https://api.telegram.org/bot1:x/sendMessage" && b["message_thread_id"] == 7 && b["text"].as_str().unwrap().contains("95 %\nsrv"));
        let (_, b, _) = request(&ch("slack", &[("url", "x")]), &n, "srv", 0);
        assert!(b["text"].as_str().unwrap().contains("&lt;full&gt;"));
        let (u, b, h) = request(&ch("ntfy", &[("url", "https://ntfy.sh/abc"), ("token", "k")]), &n, "srv", 0);
        assert_eq!((u.as_str(), &b["topic"], h.unwrap().1.as_str()), ("https://ntfy.sh", &json!("abc"), "Bearer k"));
        // From the description of Lark's signature: HMAC-SHA256 of nothing, keyed with time and secret.
        assert_eq!(lark_sign("secret", 1599360473).len(), 44);
    }
}
