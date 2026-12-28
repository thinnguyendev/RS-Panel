//! Smaller programs that pages of the panel need: the firewall, Fail2Ban, a
//! mail server, rclone and acme.sh. They come from the distribution in one
//! version, so installing them is all there is to it. Also installs several
//! things in one go, for a new server.

use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::model::config::State;
use crate::model::err::{AppError, Res};
use crate::model::jobs::{self, sq, Job};
use crate::model::software;

struct Tool {
    id: &'static str,
    name: &'static str,
    about: &'static str,
    /// One of these exists when it is installed.
    files: &'static [&'static str],
    packages: &'static str,
    /// The page that uses it.
    page: &'static str,
}
const TOOLS: &[Tool] = &[
    Tool { id: "fail2ban", name: "Fail2Ban", about: "Blocks addresses that keep guessing passwords for SSH, the panel and other services.", files: &["/usr/bin/fail2ban-client"], packages: "fail2ban python3-systemd", page: "/firewall?tab=shield" },
    Tool { id: "ufw", name: "UFW", about: "The firewall behind the Firewall page. Installing it does not turn it on.", files: &["/usr/sbin/ufw"], packages: "ufw", page: "/firewall" },
    Tool { id: "mail", name: "Postfix", about: "Sends mail from this server: alerts, sign-in codes and mail from websites. It takes no mail from outside.", files: &["/usr/sbin/sendmail"], packages: "postfix", page: "/mail" },
    Tool { id: "rclone", name: "rclone", about: "Copies backups to S3, R2, SFTP and many other places.", files: &["/usr/bin/rclone", "/usr/local/bin/rclone"], packages: "rclone", page: "/backups" },
    Tool { id: "acme", name: "acme.sh", about: "Gets and renews the Let's Encrypt certificates of websites and the panel.", files: &[], packages: "", page: "/ssl" },
];

fn have(state: &State, t: &Tool) -> bool {
    if t.id == "acme" {
        return Path::new(acme_bin(state)).exists();
    }
    t.files.iter().any(|f| Path::new(f).exists())
}
pub fn acme_bin(state: &State) -> &str {
    state.cfg.hosting.as_ref().map_or("/root/.acme.sh/acme.sh", |h| h.acme_bin.as_str())
}

pub fn list(state: &State) -> Value {
    TOOLS.iter().map(|t| json!({ "id": t.id, "name": t.name, "about": t.about, "installed": have(state, t), "page": t.page })).collect()
}

/// Shell for one tool, after software.sh.
fn script(state: &State, t: &Tool) -> String {
    match t.id {
        "acme" => format!("{}[ -x {b} ] || fail 'acme.sh was not installed'\n", software::install_acme(state), b = sq(acme_bin(state))),
        // Without a classic log file the stock SSH jail stops the whole service.
        "fail2ban" => format!("apt_get install -y {}\n[ -e /var/log/auth.log ] || printf '[sshd]\\nbackend = systemd\\n' > /etc/fail2ban/jail.d/rspanel-systemd.local\nsystemctl enable fail2ban >/dev/null 2>&1 || true\nsystemctl restart fail2ban\ncheck_unit fail2ban\n", t.packages),
        // Another mail server owns the sendmail command; replacing it would stop it.
        "mail" => format!(
            "o=$(port_owner 25); [ -z \"$o\" ] || fail \"port 25 is used by $o\"\n\
             h=$(hostname -f 2>/dev/null || hostname)\n\
             printf 'postfix postfix/main_mailer_type select Internet Site\\npostfix postfix/mailname string %s\\n' \"$h\" | debconf-set-selections\n\
             guard '^$' install -y {p}\napt_get install -y {p}\n\
             postconf -e 'inet_interfaces = loopback-only'\nsystemctl restart postfix\ncheck_unit postfix\n\
             echo 'Many providers block port 25. If messages do not arrive, use an SMTP account under Alerts, Channels.'\n", p = t.packages),
        _ => format!("apt_get install -y {}\n", t.packages),
    }
}

#[derive(Deserialize)]
pub struct Item {
    pub id: String,
    #[serde(default)]
    pub series: String,
}

/// Install one or several things in one job. If one fails, the others are
/// still installed, and the job says which one it was.
pub async fn setup(state: &State, user: &str, items: &[Item]) -> Res<Job> {
    if items.is_empty() || items.len() > 20 {
        return Err(AppError::bad("choose what to install"));
    }
    let mut parts: Vec<(String, String)> = vec![];
    let mut fresh = false;
    let one_db = items.iter().filter(|i| ["mysql", "mariadb"].contains(&i.id.as_str())).count();
    if one_db > 1 {
        return Err(AppError::bad("MariaDB and MySQL cannot run together; choose one"));
    }
    // Nginx goes last: connecting it restarts the panel. Apache before it
    // would take port 80, so the port is settled in its own script.
    let mut order: Vec<&Item> = items.iter().collect();
    order.sort_by_key(|i| (i.id == "apache", i.id == "nginx"));
    if order.iter().any(|i| i.id == "nginx") {
        // Apache after Nginx finds port 80 taken and moves to another one.
        order.sort_by_key(|i| match i.id.as_str() { "nginx" => 1, "apache" => 2, _ => 0 });
    }
    for i in order {
        if let Some(t) = TOOLS.iter().find(|t| t.id == i.id) {
            if !have(state, t) {
                fresh |= !t.packages.is_empty();
                parts.push((t.name.into(), script(state, t)));
            }
            continue;
        }
        let r = software::ChangeReq { action: "install".into(), series: i.series.clone(), version: String::new() };
        parts.push(software::plan(state, &i.id, &r).await?);
    }
    if parts.is_empty() {
        return Err(AppError::bad("everything you chose is already installed"));
    }
    let title = if let [(t, _)] = &parts[..] { if t.starts_with("Install") { t.clone() } else { format!("Install {t}") } } else { format!("Install {} programs", parts.len()) };
    let mut body = String::from(if fresh { "apt_get update\n" } else { "" });
    if let [(_, s)] = &parts[..] {
        body += s;
    } else {
        body += "failed=\nset +e\n";
        for (name, s) in &parts {
            body += &format!("echo; echo {}\n( set -eu\n{s}\n)\n[ $? = 0 ] || failed=\"$failed\"{}\n", sq(&format!("== {name}")), sq(&format!(" [{name}]")));
        }
        body += "set -e\n[ -z \"$failed\" ] || fail \"not installed:$failed\"\n";
    }
    jobs::start(state, "software", &title, user, &software::wrap(&body)).await
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_set_of_programs_reports_what_failed() {
        // The shape that `setup` writes, with one part that fails half way.
        let body = "failed=\nset +e\n( set -eu\nfalse\necho never\n)\n[ $? = 0 ] || failed=\"$failed\"' [A]'\n( set -eu\necho second\n)\n[ $? = 0 ] || failed=\"$failed\"' [B]'\nset -e\n[ -z \"$failed\" ] || { echo \"not installed:$failed\"; exit 1; }\n";
        let o = std::process::Command::new("/bin/sh").arg("-c").arg(body).output().unwrap();
        assert_eq!((String::from_utf8_lossy(&o.stdout).as_ref(), o.status.code()), ("second\nnot installed: [A]\n", Some(1)));
    }
}
