use std::sync::Mutex;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::model::err::{AppError, Res};

pub struct Db {
    conn: Mutex<Connection>,
}

#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub totp_secret: Option<String>,
    pub totp_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Domain {
    pub id: i64,
    pub host: String,
    pub upstream: String,
    pub tls: bool,
    pub enabled: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DomainCheck {
    pub domain_id: i64,
    pub ts: String,
    pub dns_ok: bool,
    pub dns_ips: String,
    pub http_status: Option<i64>,
    pub http_ms: Option<i64>,
    pub tls_expires: Option<i64>,
    pub tls_days_left: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Metric {
    pub ts: i64,
    pub cpu: f64,
    pub mem: f64,
    pub load1: f64,
    pub rx: f64,
    pub tx: f64,
}

pub fn now() -> String {
    Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

impl Db {
    pub fn open(path: &std::path::Path) -> anyhow::Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> anyhow::Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username TEXT NOT NULL UNIQUE,
                password_hash TEXT NOT NULL,
                totp_secret TEXT,
                totp_enabled INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS domains (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                host TEXT NOT NULL UNIQUE,
                upstream TEXT NOT NULL,
                tls INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS domain_checks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                domain_id INTEGER NOT NULL REFERENCES domains(id) ON DELETE CASCADE,
                ts TEXT NOT NULL,
                dns_ok INTEGER NOT NULL DEFAULT 0,
                dns_ips TEXT NOT NULL DEFAULT '',
                http_status INTEGER,
                http_ms INTEGER,
                tls_expires INTEGER,
                tls_days_left INTEGER,
                error TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_dc_domain_ts ON domain_checks(domain_id, ts);
            CREATE TABLE IF NOT EXISTS metrics (
                ts INTEGER PRIMARY KEY,
                cpu REAL NOT NULL,
                mem REAL NOT NULL,
                load1 REAL NOT NULL,
                rx REAL NOT NULL,
                tx REAL NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts TEXT NOT NULL,
                user TEXT NOT NULL,
                action TEXT NOT NULL,
                detail TEXT
            );
            CREATE TABLE IF NOT EXISTS alerts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts TEXT NOT NULL,
                key TEXT NOT NULL,
                severity TEXT NOT NULL,
                title TEXT NOT NULL,
                detail TEXT,
                resolved_at TEXT,
                notified INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_alerts_key ON alerts(key, resolved_at);
            CREATE TABLE IF NOT EXISTS alert_reads (
                alert_id INTEGER NOT NULL REFERENCES alerts(id) ON DELETE CASCADE,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                PRIMARY KEY (alert_id, user_id)
            );
            "#,
        )?;
        Ok(())
    }

    // ---- users ----
    pub fn user_count(&self) -> Res<i64> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?)
    }

    pub fn create_user(&self, username: &str, hash: &str) -> Res<i64> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO users(username, password_hash, created_at) VALUES (?,?,?)",
            params![username, hash, now()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn find_user(&self, username: &str) -> Res<Option<(User, String)>> {
        let c = self.conn.lock().unwrap();
        let row = c
            .query_row(
                "SELECT id, username, password_hash, totp_secret, totp_enabled FROM users WHERE username=?",
                params![username],
                |r| {
                    Ok((
                        User {
                            id: r.get(0)?,
                            username: r.get(1)?,
                            totp_secret: r.get(3)?,
                            totp_enabled: r.get::<_, i64>(4)? != 0,
                        },
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_users(&self) -> Res<Vec<User>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id, username, totp_secret, totp_enabled FROM users ORDER BY id",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(User {
                    id: r.get(0)?,
                    username: r.get(1)?,
                    totp_secret: r.get(2)?,
                    totp_enabled: r.get::<_, i64>(3)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn find_user_by_id(&self, id: i64) -> Res<Option<(User, String)>> {
        let c = self.conn.lock().unwrap();
        let row = c
            .query_row(
                "SELECT id, username, password_hash, totp_secret, totp_enabled FROM users WHERE id=?",
                params![id],
                |r| {
                    Ok((
                        User {
                            id: r.get(0)?,
                            username: r.get(1)?,
                            totp_secret: r.get(3)?,
                            totp_enabled: r.get::<_, i64>(4)? != 0,
                        },
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Rename a user, refusing to collide with an existing username.
    pub fn rename_user(&self, user_id: i64, new_username: &str) -> Res<()> {
        let c = self.conn.lock().unwrap();
        let taken: Option<i64> = c
            .query_row(
                "SELECT id FROM users WHERE username=? AND id<>?",
                params![new_username, user_id],
                |r| r.get(0),
            )
            .optional()?;
        if taken.is_some() {
            return Err(AppError::bad("username already exists"));
        }
        c.execute(
            "UPDATE users SET username=? WHERE id=?",
            params![new_username, user_id],
        )?;
        Ok(())
    }

    /// Delete an account by id. The caller must refuse to remove the last
    /// remaining account, so the panel can never lock itself out.
    pub fn delete_user(&self, user_id: i64) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute("DELETE FROM users WHERE id=?", params![user_id])?;
        Ok(())
    }

    pub fn set_totp(&self, user_id: i64, secret: Option<&str>, enabled: bool) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "UPDATE users SET totp_secret=?, totp_enabled=? WHERE id=?",
            params![secret, enabled as i64, user_id],
        )?;
        Ok(())
    }

    pub fn update_password(&self, user_id: i64, hash: &str) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "UPDATE users SET password_hash=? WHERE id=?",
            params![hash, user_id],
        )?;
        Ok(())
    }

    // ---- domains ----
    pub fn list_domains(&self) -> Res<Vec<Domain>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id, host, upstream, tls, enabled, created_at FROM domains ORDER BY host",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(Domain {
                    id: r.get(0)?,
                    host: r.get(1)?,
                    upstream: r.get(2)?,
                    tls: r.get::<_, i64>(3)? != 0,
                    enabled: r.get::<_, i64>(4)? != 0,
                    created_at: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_domain(&self, id: i64) -> Res<Option<Domain>> {
        let c = self.conn.lock().unwrap();
        let d = c
            .query_row(
                "SELECT id, host, upstream, tls, enabled, created_at FROM domains WHERE id=?",
                params![id],
                |r| {
                    Ok(Domain {
                        id: r.get(0)?,
                        host: r.get(1)?,
                        upstream: r.get(2)?,
                        tls: r.get::<_, i64>(3)? != 0,
                        enabled: r.get::<_, i64>(4)? != 0,
                        created_at: r.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(d)
    }

    pub fn add_domain(&self, host: &str, upstream: &str, tls: bool) -> Res<Domain> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO domains(host, upstream, tls, enabled, created_at) VALUES (?,?,?,1,?)",
            params![host, upstream, tls as i64, now()],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(err, _) if err.code == rusqlite::ErrorCode::ConstraintViolation => {
                AppError::bad(format!("Domain {host} already exists"))
            }
            e => e.into(),
        })?;
        let id = c.last_insert_rowid();
        drop(c);
        Ok(self.get_domain(id)?.unwrap())
    }

    pub fn update_domain(&self, id: i64, upstream: &str, tls: bool, enabled: bool) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "UPDATE domains SET upstream=?, tls=?, enabled=? WHERE id=?",
            params![upstream, tls as i64, enabled as i64, id],
        )?;
        Ok(())
    }

    pub fn delete_domain(&self, id: i64) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute("DELETE FROM domains WHERE id=?", params![id])?;
        Ok(())
    }

    pub fn insert_check(&self, ck: &DomainCheck) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO domain_checks(domain_id, ts, dns_ok, dns_ips, http_status, http_ms, tls_expires, tls_days_left, error) VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                ck.domain_id,
                ck.ts,
                ck.dns_ok as i64,
                ck.dns_ips,
                ck.http_status,
                ck.http_ms,
                ck.tls_expires,
                ck.tls_days_left,
                ck.error
            ],
        )?;
        Ok(())
    }

    pub fn latest_checks(&self) -> Res<Vec<DomainCheck>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            r#"SELECT c.domain_id, c.ts, c.dns_ok, c.dns_ips, c.http_status, c.http_ms, c.tls_expires, c.tls_days_left, c.error
               FROM domain_checks c
               INNER JOIN (SELECT domain_id, MAX(id) AS max_id FROM domain_checks GROUP BY domain_id) m
               ON c.id = m.max_id"#,
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(DomainCheck {
                    domain_id: r.get(0)?,
                    ts: r.get(1)?,
                    dns_ok: r.get::<_, i64>(2)? != 0,
                    dns_ips: r.get(3)?,
                    http_status: r.get(4)?,
                    http_ms: r.get(5)?,
                    tls_expires: r.get(6)?,
                    tls_days_left: r.get(7)?,
                    error: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn domain_history(&self, domain_id: i64, limit: i64) -> Res<Vec<DomainCheck>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            r#"SELECT domain_id, ts, dns_ok, dns_ips, http_status, http_ms, tls_expires, tls_days_left, error
               FROM domain_checks WHERE domain_id=? ORDER BY id DESC LIMIT ?"#,
        )?;
        let rows = st
            .query_map(params![domain_id, limit], |r| {
                Ok(DomainCheck {
                    domain_id: r.get(0)?,
                    ts: r.get(1)?,
                    dns_ok: r.get::<_, i64>(2)? != 0,
                    dns_ips: r.get(3)?,
                    http_status: r.get(4)?,
                    http_ms: r.get(5)?,
                    tls_expires: r.get(6)?,
                    tls_days_left: r.get(7)?,
                    error: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn prune_checks(&self, domain_id: i64, keep: i64) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "DELETE FROM domain_checks WHERE domain_id=? AND id NOT IN (SELECT id FROM domain_checks WHERE domain_id=? ORDER BY id DESC LIMIT ?)",
            params![domain_id, domain_id, keep],
        )?;
        Ok(())
    }

    // ---- metrics ----
    pub fn insert_metric(&self, m: &Metric) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT OR REPLACE INTO metrics(ts, cpu, mem, load1, rx, tx) VALUES (?,?,?,?,?,?)",
            params![m.ts, m.cpu, m.mem, m.load1, m.rx, m.tx],
        )?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn latest_metric(&self) -> Res<Option<Metric>> {
        let c = self.conn.lock().unwrap();
        let m = c
            .query_row(
                "SELECT ts, cpu, mem, load1, rx, tx FROM metrics ORDER BY ts DESC LIMIT 1",
                [],
                |r| {
                    Ok(Metric {
                        ts: r.get(0)?,
                        cpu: r.get(1)?,
                        mem: r.get(2)?,
                        load1: r.get(3)?,
                        rx: r.get(4)?,
                        tx: r.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(m)
    }

    pub fn metric_history(&self, since_ts: i64) -> Res<Vec<Metric>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT ts, cpu, mem, load1, rx, tx FROM metrics WHERE ts >= ? ORDER BY ts",
        )?;
        let rows = st
            .query_map(params![since_ts], |r| {
                Ok(Metric {
                    ts: r.get(0)?,
                    cpu: r.get(1)?,
                    mem: r.get(2)?,
                    load1: r.get(3)?,
                    rx: r.get(4)?,
                    tx: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn prune_metrics(&self, keep: i64) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "DELETE FROM metrics WHERE ts NOT IN (SELECT ts FROM metrics ORDER BY ts DESC LIMIT ?)",
            params![keep],
        )?;
        Ok(())
    }

    // ---- settings ----
    #[allow(dead_code)]
    pub fn get_setting(&self, key: &str) -> Res<Option<String>> {
        let c = self.conn.lock().unwrap();
        let v = c
            .query_row("SELECT value FROM settings WHERE key=?", params![key], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(v)
    }

    #[allow(dead_code)]
    pub fn set_setting(&self, key: &str, value: &str) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO settings(key,value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn audit_tail(&self, limit: i64) -> Res<Vec<serde_json::Value>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id, ts, user, action, detail FROM audit ORDER BY id DESC LIMIT ?")?;
        let rows = st
            .query_map(params![limit], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, i64>(0)?,
                    "ts": r.get::<_, String>(1)?,
                    "user": r.get::<_, String>(2)?,
                    "action": r.get::<_, String>(3)?,
                    "detail": r.get::<_, Option<String>>(4)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ---- alerts ----
    /// Insert a new alert unless an unresolved one with the same key exists.
    /// Returns true when a new row was created (so notifications can be sent).
    pub fn open_alert(&self, key: &str, severity: &str, title: &str, detail: &str) -> Res<bool> {
        let c = self.conn.lock().unwrap();
        let existing: Option<i64> = c
            .query_row(
                "SELECT id FROM alerts WHERE key=? AND resolved_at IS NULL LIMIT 1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Ok(false);
        }
        c.execute(
            "INSERT INTO alerts(ts, key, severity, title, detail) VALUES (?,?,?,?,?)",
            params![now(), key, severity, title, detail],
        )?;
        Ok(true)
    }

    /// Mark unresolved alerts with this key as resolved. Returns how many.
    pub fn resolve_alert(&self, key: &str) -> Res<i64> {
        let c = self.conn.lock().unwrap();
        let n = c.execute(
            "UPDATE alerts SET resolved_at=? WHERE key=? AND resolved_at IS NULL",
            params![now(), key],
        )?;
        Ok(n as i64)
    }

    pub fn alerts_active(&self, user_id: i64, limit: i64) -> Res<Vec<serde_json::Value>> {
        self.alerts_where("resolved_at IS NULL", user_id, limit)
    }

    pub fn alerts_history(&self, user_id: i64, limit: i64) -> Res<Vec<serde_json::Value>> {
        self.alerts_where("1", user_id, limit)
    }

    fn alerts_where(&self, cond: &str, user_id: i64, limit: i64) -> Res<Vec<serde_json::Value>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT id, ts, key, severity, title, detail, resolved_at, notified, \
             EXISTS(SELECT 1 FROM alert_reads r WHERE r.alert_id=alerts.id AND r.user_id=?1) \
             FROM alerts WHERE {cond} ORDER BY id DESC LIMIT ?2"
        ))?;
        let rows = st
            .query_map(params![user_id, limit], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, i64>(0)?,
                    "ts": r.get::<_, String>(1)?,
                    "key": r.get::<_, String>(2)?,
                    "severity": r.get::<_, String>(3)?,
                    "title": r.get::<_, String>(4)?,
                    "detail": r.get::<_, Option<String>>(5)?,
                    "resolved_at": r.get::<_, Option<String>>(6)?,
                    "notified": r.get::<_, i64>(7)? != 0,
                    "read": r.get::<_, bool>(8)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Set or clear the read mark of one user; no ids means every alert.
    pub fn alerts_mark(&self, user_id: i64, ids: &[i64], read: bool) -> Res<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        if ids.is_empty() {
            if read {
                tx.execute("INSERT OR IGNORE INTO alert_reads(alert_id, user_id) SELECT id, ? FROM alerts", params![user_id])?;
            } else {
                tx.execute("DELETE FROM alert_reads WHERE user_id=?", params![user_id])?;
            }
        }
        for id in ids {
            if read {
                tx.execute("INSERT OR IGNORE INTO alert_reads(alert_id, user_id) SELECT id, ? FROM alerts WHERE id=?", params![user_id, id])?;
            } else {
                tx.execute("DELETE FROM alert_reads WHERE user_id=? AND alert_id=?", params![user_id, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_alert_notified(&self, id: i64) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute("UPDATE alerts SET notified=1 WHERE id=?", params![id])?;
        Ok(())
    }

    pub fn prune_alerts(&self, keep: i64) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "DELETE FROM alerts WHERE resolved_at IS NOT NULL AND id NOT IN (SELECT id FROM alerts ORDER BY id DESC LIMIT ?)",
            params![keep],
        )?;
        c.execute("DELETE FROM alert_reads WHERE alert_id NOT IN (SELECT id FROM alerts)", [])?;
        Ok(())
    }

    pub fn audit(&self, user: &str, action: &str, detail: &str) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO audit(ts, user, action, detail) VALUES (?,?,?,?)",
            params![now(), user, action, detail],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (Db, std::path::PathBuf) {
        let p = std::env::temp_dir().join(format!(
            "rspanel-cli-test-{}-{}.sqlite",
            std::process::id(),
            rand::random::<u32>()
        ));
        let db = Db::open(&p).unwrap();
        (db, p)
    }

    #[test]
    fn user_admin_operations() {
        let (db, path) = temp_db();
        let id = db.create_user("admin", "hash-a").unwrap();
        assert_eq!(db.user_count().unwrap(), 1);

        // Password update is reflected in find_user.
        db.update_password(id, "hash-b").unwrap();
        let (_, hash) = db.find_user("admin").unwrap().unwrap();
        assert_eq!(hash, "hash-b");

        // Rename, and refuse to collide with an existing name.
        db.create_user("other", "hash-c").unwrap();
        db.rename_user(id, "ops").unwrap();
        assert!(db.find_user("admin").unwrap().is_none());
        assert!(db.find_user("ops").unwrap().is_some());
        assert!(db.rename_user(id, "other").is_err());

        // List + TOTP reset used by `rspanel totp disable`.
        let users = db.list_users().unwrap();
        assert_eq!(users.len(), 2);
        db.set_totp(id, Some("SECRET"), true).unwrap();
        assert!(db.find_user("ops").unwrap().unwrap().0.totp_enabled);
        db.set_totp(id, None, false).unwrap();
        let (u, _) = db.find_user("ops").unwrap().unwrap();
        assert!(!u.totp_enabled);
        assert!(u.totp_secret.is_none());
        assert!(db.find_user_by_id(id).unwrap().is_some());

        // Deleting accounts.
        db.delete_user(id).unwrap();
        assert!(db.find_user("ops").unwrap().is_none());
        assert_eq!(db.user_count().unwrap(), 1);

        let _ = std::fs::remove_file(&path);
    }
}
