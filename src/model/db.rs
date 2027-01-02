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
            -- Resources that belong to a sub account. No row: the administrators'.
            CREATE TABLE IF NOT EXISTS owners (
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                PRIMARY KEY (kind, name)
            );
            CREATE TABLE IF NOT EXISTS second_step (
                user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                email TEXT NOT NULL,
                email_on INTEGER NOT NULL,
                codes TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS passkeys (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                cred_id BLOB NOT NULL UNIQUE,
                public_key BLOB NOT NULL,
                alg INTEGER NOT NULL,
                counter INTEGER NOT NULL DEFAULT 0,
                rp_id TEXT NOT NULL,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL,
                last_used TEXT
            );
            -- Linked panels: side 'up' manages this one, 'down' is managed from here.
            CREATE TABLE IF NOT EXISTS links (
                id TEXT PRIMARY KEY,
                side TEXT NOT NULL,
                name TEXT NOT NULL,
                level TEXT NOT NULL,
                key TEXT NOT NULL,
                url TEXT NOT NULL,
                pin TEXT NOT NULL,
                admin INTEGER REFERENCES users(id) ON DELETE CASCADE,
                only_ip TEXT NOT NULL,
                created INTEGER NOT NULL,
                seen INTEGER NOT NULL,
                seen_ip TEXT NOT NULL
            );
            "#,
        )?;
        let have: Vec<String> = c
            .prepare("PRAGMA table_info(users)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        for (col, ddl) in [
            ("sub", "ALTER TABLE users ADD COLUMN sub INTEGER NOT NULL DEFAULT 0"),
            ("private", "ALTER TABLE users ADD COLUMN private INTEGER NOT NULL DEFAULT 0"),
            ("profile", "ALTER TABLE users ADD COLUMN profile TEXT NOT NULL DEFAULT '{}'"),
        ] {
            if !have.iter().any(|h| h == col) {
                c.execute_batch(ddl)?;
            }
        }
        // Both are chosen when the account is created and never change.
        c.execute_batch(
            "CREATE TRIGGER IF NOT EXISTS users_kind_is_final BEFORE UPDATE OF sub, private ON users
             WHEN OLD.sub <> NEW.sub OR OLD.private <> NEW.private
             BEGIN SELECT RAISE(ABORT, 'the type and privacy of an account cannot be changed'); END;",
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
        // The activity log goes by name: it follows the account, so that the
        // next one with the old name does not see it.
        c.execute("UPDATE audit SET user=?1 WHERE user=(SELECT username FROM users WHERE id=?2)", params![new_username, user_id])?;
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
        c.execute("UPDATE audit SET user=user || ' (deleted)' WHERE user=(SELECT username FROM users WHERE id=?)", params![user_id])?;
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

    pub fn second(&self, user_id: i64) -> Res<Second> {
        let c = self.conn.lock().unwrap();
        let r = c.query_row("SELECT email, email_on, codes FROM second_step WHERE user_id=?", [user_id], |r| {
            Ok(Second { email: r.get(0)?, email_on: r.get(1)?, codes: r.get::<_, String>(2)?.split_whitespace().map(str::to_string).collect() })
        }).optional()?;
        Ok(r.unwrap_or_default())
    }
    pub fn set_second(&self, user_id: i64, s: &Second) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute("INSERT OR REPLACE INTO second_step(user_id, email, email_on, codes) VALUES (?,?,?,?)", params![user_id, s.email, s.email_on, s.codes.join(" ")])?;
        Ok(())
    }
    /// Cross out a recovery code. One lock over both steps, so two sign-ins
    /// at the same moment cannot use the same code.
    pub fn use_recovery(&self, user_id: i64, hash: &str) -> Res<bool> {
        let c = self.conn.lock().unwrap();
        let old: Option<String> = c.query_row("SELECT codes FROM second_step WHERE user_id=?", [user_id], |r| r.get(0)).optional()?;
        let old = old.unwrap_or_default();
        let left: Vec<&str> = old.split_whitespace().filter(|h| *h != hash).collect();
        if left.len() == old.split_whitespace().count() {
            return Ok(false);
        }
        c.execute("UPDATE second_step SET codes=? WHERE user_id=?", params![left.join(" "), user_id])?;
        Ok(true)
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
        db.audit("admin", "login", "").unwrap();
        db.rename_user(id, "ops").unwrap();
        assert_eq!(db.audit_tail(5).unwrap()[0]["user"], "ops", "the log follows the new name");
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

/// Second steps of a sign-in besides the authenticator app. The recovery
/// codes are stored as hashes.
#[derive(Debug, Clone, Default)]
pub struct Second {
    pub email: String,
    pub email_on: bool,
    pub codes: Vec<String>,
}

/// What an administrator allows a sub account, stored as JSON.
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Profile {
    pub perms: Vec<String>,
    /// Highest number per kind; a missing kind has no limit.
    pub limits: std::collections::BTreeMap<String, u32>,
    pub port: Option<u16>,
    pub domain: String,
    pub suspended: bool,
    /// The password came from somebody else and must be replaced first.
    pub must_change: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Account {
    pub id: i64,
    pub username: String,
    pub sub: bool,
    pub private: bool,
    pub totp_enabled: bool,
    pub created_at: String,
    #[serde(flatten)]
    pub profile: Profile,
}

impl Account {
    pub fn can(&self, perm: &str) -> bool {
        !self.sub || self.profile.perms.iter().any(|p| p == perm)
    }
}

#[derive(Debug, Clone)]
pub struct Passkey {
    pub id: i64,
    pub user_id: i64,
    pub public_key: Vec<u8>,
    pub alg: i64,
    pub counter: i64,
    pub rp_id: String,
}

fn account_row(r: &rusqlite::Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: r.get(0)?,
        username: r.get(1)?,
        sub: r.get::<_, i64>(2)? != 0,
        private: r.get::<_, i64>(3)? != 0,
        profile: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        totp_enabled: r.get::<_, i64>(5)? != 0,
        created_at: r.get(6)?,
    })
}
const ACCOUNT: &str = "SELECT id, username, sub, private, profile, totp_enabled, created_at FROM users";

impl Db {
    pub fn account(&self, id: i64) -> Res<Option<Account>> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row(&format!("{ACCOUNT} WHERE id = ?1"), [id], account_row).optional()?)
    }

    pub fn accounts(&self) -> Res<Vec<Account>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(&format!("{ACCOUNT} ORDER BY sub, username"))?;
        let rows = st.query_map([], account_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn create_sub(&self, username: &str, hash: &str, private: bool, p: &Profile) -> Res<i64> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO users(username, password_hash, created_at, sub, private, profile) VALUES (?1,?2,?3,1,?4,?5)",
            params![username, hash, now(), private as i64, serde_json::to_string(p)?],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Change a profile in one step, so concurrent edits are not lost.
    pub fn edit_profile(&self, id: i64, f: impl FnOnce(&mut Profile)) -> Res<()> {
        let c = self.conn.lock().unwrap();
        let raw: String = c.query_row("SELECT profile FROM users WHERE id = ?1", [id], |r| r.get(0))?;
        let mut p: Profile = serde_json::from_str(&raw).unwrap_or_default();
        f(&mut p);
        c.execute("UPDATE users SET profile = ?1 WHERE id = ?2", params![serde_json::to_string(&p)?, id])?;
        Ok(())
    }

    pub fn admin_count(&self) -> Res<i64> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row("SELECT COUNT(*) FROM users WHERE sub = 0", [], |r| r.get(0))?)
    }

    // ---------- owners ----------

    /// Every owned resource of a kind: name -> (account, private).
    pub fn owners(&self, kind: &str) -> Res<std::collections::HashMap<String, (i64, bool)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT o.name, o.user_id, u.private FROM owners o JOIN users u ON u.id = o.user_id WHERE o.kind = ?1")?;
        let rows = st
            .query_map([kind], |r| Ok((r.get(0)?, (r.get(1)?, r.get::<_, i64>(2)? != 0))))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Names of the resources of one account, by kind.
    pub fn owned(&self, user_id: i64) -> Res<Vec<(String, String)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT kind, name FROM owners WHERE user_id = ?1 ORDER BY kind, name")?;
        let rows = st.query_map([user_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn set_owner(&self, kind: &str, name: &str, user_id: Option<i64>) -> Res<()> {
        let c = self.conn.lock().unwrap();
        match user_id {
            Some(id) => c.execute("INSERT INTO owners(kind, name, user_id) VALUES (?1,?2,?3) ON CONFLICT(kind, name) DO UPDATE SET user_id = ?3", params![kind, name, id])?,
            None => c.execute("DELETE FROM owners WHERE kind = ?1 AND name = ?2", params![kind, name])?,
        };
        Ok(())
    }

    // ---------- passkeys ----------

    pub fn links(&self) -> Res<Vec<crate::model::link::Link>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id, side, name, level, key, url, pin, admin, only_ip, created, seen, seen_ip FROM links ORDER BY name COLLATE NOCASE, created")?;
        let rows = st
            .query_map([], |r| {
                Ok(crate::model::link::Link {
                    id: r.get(0)?, up: r.get::<_, String>(1)? == "up", name: r.get(2)?, level: r.get(3)?, key: r.get(4)?, url: r.get(5)?,
                    pin: r.get(6)?, admin: r.get(7)?, only_ip: r.get(8)?, created: r.get(9)?, seen: r.get(10)?, seen_ip: r.get(11)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
    /// Add a link, or give it a new name.
    pub fn put_link(&self, l: &crate::model::link::Link) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO links(id, side, name, level, key, url, pin, admin, only_ip, created, seen, seen_ip) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name",
            params![l.id, if l.up { "up" } else { "down" }, l.name, l.level, l.key, l.url, l.pin, l.admin, l.only_ip, l.created, l.seen, l.seen_ip],
        )?;
        Ok(())
    }
    pub fn link_seen(&self, id: &str, at: i64, ip: &str) -> Res<()> {
        self.conn.lock().unwrap().execute("UPDATE links SET seen=?2, seen_ip=?3 WHERE id=?1", params![id, at, ip])?;
        Ok(())
    }
    pub fn delete_link(&self, id: &str) -> Res<()> {
        self.conn.lock().unwrap().execute("DELETE FROM links WHERE id=?", [id])?;
        Ok(())
    }

    pub fn passkeys(&self, user_id: i64) -> Res<Vec<serde_json::Value>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id, name, rp_id, created_at, last_used FROM passkeys WHERE user_id = ?1 ORDER BY id")?;
        let rows = st
            .query_map([user_id], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "rp_id": r.get::<_, String>(2)?,
                    "created_at": r.get::<_, String>(3)?, "last_used": r.get::<_, Option<String>>(4)?,
                }))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn passkey_ids(&self, user_id: i64) -> Res<Vec<Vec<u8>>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT cred_id FROM passkeys WHERE user_id = ?1")?;
        let rows = st.query_map([user_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn has_passkeys(&self, rp_id: &str) -> Res<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM passkeys WHERE rp_id = ?1)", [rp_id], |r| r.get::<_, i64>(0))? != 0)
    }

    pub fn add_passkey(&self, k: &Passkey, cred_id: &[u8], name: &str) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO passkeys(user_id, cred_id, public_key, alg, counter, rp_id, name, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![k.user_id, cred_id, k.public_key, k.alg, k.counter, k.rp_id, name, now()],
        )?;
        Ok(())
    }

    pub fn find_passkey(&self, cred_id: &[u8]) -> Res<Option<Passkey>> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row("SELECT id, user_id, public_key, alg, counter, rp_id FROM passkeys WHERE cred_id = ?1", [cred_id], |r| {
            Ok(Passkey { id: r.get(0)?, user_id: r.get(1)?, public_key: r.get(2)?, alg: r.get(3)?, counter: r.get(4)?, rp_id: r.get(5)? })
        })
        .optional()?)
    }

    pub fn touch_passkey(&self, id: i64, counter: i64) -> Res<()> {
        let c = self.conn.lock().unwrap();
        c.execute("UPDATE passkeys SET counter = ?1, last_used = ?2 WHERE id = ?3", params![counter, now(), id])?;
        Ok(())
    }

    pub fn delete_passkey(&self, user_id: i64, id: i64) -> Res<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.execute("DELETE FROM passkeys WHERE id = ?1 AND user_id = ?2", params![id, user_id])? > 0)
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;

    #[test]
    fn privacy_and_type_cannot_be_changed() {
        let dir = std::env::temp_dir().join(format!("rspanel-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("t.sqlite")).unwrap();
        let id = db.create_sub("shop", "x", true, &Profile::default()).unwrap();
        for sql in ["UPDATE users SET private = 0", "UPDATE users SET sub = 0"] {
            assert!(db.conn.lock().unwrap().execute(sql, []).is_err(), "{sql}");
        }
        db.edit_profile(id, |p| p.suspended = true).unwrap();
        let a = db.account(id).unwrap().unwrap();
        assert!(a.private && a.sub && a.profile.suspended && !a.can("sites.view"));
        db.set_owner("site", "a.com", Some(id)).unwrap();
        assert_eq!(db.owners("site").unwrap()["a.com"], (id, true));
        db.delete_user(id).unwrap();
        assert!(db.owners("site").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
