use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use tokio::sync::mpsc;

/// WebSocket that streams live system metrics from the broadcast bus.
pub async fn ws_dashboard(mut socket: WebSocket) {
    let mut rx = crate::model::realtime::subscribe();
    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Ok(text) => {
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        if socket.send(Message::Pong(p)).await.is_err() { break; }
                    }
                    Some(Ok(Message::Text(t))) => {
                        if t.as_str() == "ping" {
                            if socket.send(Message::Text("pong".into())).await.is_err() { break; }
                        }
                    }
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}

enum TermIn {
    Data(Vec<u8>),
    Resize(u16, u16),
}

/// One word for a shell, whatever the folder is called.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// PTY-backed shell over WebSocket, started in `dir` when one is given.
pub async fn ws_terminal(mut socket: WebSocket, terminal_user: Option<String>, full_root: bool, dir: Option<String>) {
    let pty_system = native_pty_system();
    let pair = match pty_system.openpty(PtySize {
        rows: 24,
        cols: 100,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(p) => p,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("failed to open pty: {e}").into()))
                .await;
            return;
        }
    };
    let mut cmd = if full_root {
        // A transient unit is not bound by the panel's own sandbox.
        let mut c = CommandBuilder::new("systemd-run");
        c.args(["--quiet", "--collect", "--wait", "--pty", "--setenv=TERM=xterm-256color", "--setenv=HOME=/root"]);
        c.arg(format!("--working-directory={}", dir.as_deref().unwrap_or("/root")));
        c.args(["/bin/bash", "-l"]);
        c
    } else if let Some(user) = terminal_user.as_deref() {
        if valid_unix_user(user) && unsafe { libc::geteuid() } == 0 {
            // Running as root: drop to the configured user for the shell.
            let mut c = CommandBuilder::new("runuser");
            c.arg("-l");
            c.arg(user);
            if let Some(d) = &dir {
                // Without access the shell says so and stays in the home folder.
                c.arg("--session-command");
                c.arg(format!("cd {}; exec \"$SHELL\" -l", quoted(d)));
            }
            c
        } else {
            CommandBuilder::new_default_prog()
        }
    } else {
        CommandBuilder::new_default_prog()
    };
    cmd.env("TERM", "xterm-256color");
    if let (false, Some(d)) = (full_root, &dir) {
        cmd.cwd(d);
    }
    let mut child = match pair.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("failed to spawn shell: {e}").into()))
                .await;
            return;
        }
    };
    drop(pair.slave);

    let mut reader = match pair.master.try_clone_reader() {
        Ok(r) => r,
        Err(_) => return,
    };
    let mut writer = match pair.master.take_writer() {
        Ok(w) => w,
        Err(_) => return,
    };
    let master = pair.master;

    // Reader thread -> channel
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(128);
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if out_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    // Writer thread <- channel
    let (in_tx, mut in_rx) = mpsc::channel::<TermIn>(128);
    std::thread::spawn(move || {
        while let Some(msg) = in_rx.blocking_recv() {
            match msg {
                TermIn::Data(bytes) => {
                    if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
                        break;
                    }
                }
                TermIn::Resize(cols, rows) => {
                    let _ = master.resize(PtySize {
                        rows,
                        cols,
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                }
            }
        }
    });

    // Child exit watcher.
    let (exit_tx, mut exit_rx) = mpsc::channel::<String>(1);
    std::thread::spawn(move || {
        let status = child.wait();
        let msg = match status {
            Ok(s) => format!("\r\n[process exited: {s}]\r\n"),
            Err(e) => format!("\r\n[wait error: {e}]\r\n"),
        };
        let _ = exit_tx.blocking_send(msg);
    });

    let (mut socket_tx, mut socket_rx) = socket.split();

    loop {
        tokio::select! {
            data = out_rx.recv() => {
                match data {
                    Some(bytes) => {
                        if socket_tx.send(Message::Binary(bytes.into())).await.is_err() { break; }
                    }
                    None => break,
                }
            }
            msg = socket_rx.next() => {
                match msg {
                    Some(Ok(Message::Binary(bytes))) => {
                        // Try JSON resize first; otherwise raw bytes.
                        if bytes.first() == Some(&b'{') {
                            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                                if v["type"] == "resize" {
                                    let cols = v["cols"].as_u64().unwrap_or(100) as u16;
                                    let rows = v["rows"].as_u64().unwrap_or(24) as u16;
                                    let _ = in_tx.send(TermIn::Resize(cols, rows)).await;
                                    continue;
                                }
                            }
                        }
                        if in_tx.send(TermIn::Data(bytes.to_vec())).await.is_err() { break; }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if text.as_str() == "ping" {
                            if socket_tx.send(Message::Text("pong".into())).await.is_err() { break; }
                            continue;
                        }
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                            if v["type"] == "resize" {
                                let cols = v["cols"].as_u64().unwrap_or(100) as u16;
                                let rows = v["rows"].as_u64().unwrap_or(24) as u16;
                                let _ = in_tx.send(TermIn::Resize(cols, rows)).await;
                                continue;
                            }
                        }
                        if in_tx.send(TermIn::Data(text.as_bytes().to_vec())).await.is_err() { break; }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        if socket_tx.send(Message::Pong(p)).await.is_err() { break; }
                    }
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
            status = exit_rx.recv() => {
                if let Some(s) = status {
                    let _ = socket_tx.send(Message::Text(s.into())).await;
                }
                break;
            }
        }
    }
}

fn valid_unix_user(u: &str) -> bool {
    !u.is_empty()
        && u.len() <= 32
        && !u.starts_with('-')
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

#[cfg(test)]
mod tests {
    #[test]
    fn folder_names_are_one_word() {
        for name in ["plain", "it's; $(id) `id` \"x\" $HOME", "-n", "a\nb"] {
            let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {}", super::quoted(&format!("/{name}")))).output().unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("/{name}"));
        }
    }
}
