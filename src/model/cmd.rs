//! Small async command runner with timeouts and stdin support.

use std::process::Stdio;
use std::time::Duration;

use axum::http::StatusCode;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::model::err::{AppError, Res};

/// Default timeout for short management commands.
pub const T: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct CmdOut {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOut {
    /// Best human-readable message for a failed command.
    pub fn error_text(&self) -> String {
        let err = self.stderr.trim();
        let out = self.stdout.trim();
        let text = if !err.is_empty() { err } else { out };
        let text = if text.len() > 4000 {
            // Slicing inside a multi-byte character would panic.
            let mut start = text.len() - 4000;
            while !text.is_char_boundary(start) {
                start += 1;
            }
            format!("…{}", &text[start..])
        } else {
            text.to_string()
        };
        if text.is_empty() {
            format!("command failed (exit {})", self.code.unwrap_or(-1))
        } else {
            text
        }
    }
}

pub async fn run(program: &str, args: &[&str], timeout: Duration) -> Res<CmdOut> {
    run_full(std::path::Path::new("."), program, args, &[], None, timeout).await
}

/// Run a command with a working directory.
pub async fn run_in(
    dir: &std::path::Path,
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Res<CmdOut> {
    run_full(dir, program, args, &[], None, timeout).await
}

pub async fn run_env(
    program: &str,
    args: &[&str],
    env: &[(&str, &str)],
    timeout: Duration,
) -> Res<CmdOut> {
    run_full(std::path::Path::new("."), program, args, env, None, timeout).await
}

pub async fn run_input(
    program: &str,
    args: &[&str],
    input: &str,
    timeout: Duration,
) -> Res<CmdOut> {
    run_full(std::path::Path::new("."), program, args, &[], Some(input), timeout).await
}

async fn run_full(
    dir: &std::path::Path,
    program: &str,
    args: &[&str],
    env: &[(&str, &str)],
    input: Option<&str>,
    timeout: Duration,
) -> Res<CmdOut> {
    let mut cmd = Command::new(program);
    cmd.current_dir(dir);
    cmd.args(args);
    cmd.envs(env.iter().copied());
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::bad(format!("cannot run {program}: {e}")))?;

    if let Some(input) = input {
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = stdin.write_all(input.as_bytes()).await {
                return Err(AppError::bad(format!("cannot write to {program}: {e}")));
            }
            let _ = stdin.shutdown().await;
        }
    }

    let out = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(res) => res.map_err(|e| AppError::bad(format!("{program} failed: {e}")))?,
        Err(_) => {
            return Err(AppError::new(
                StatusCode::GATEWAY_TIMEOUT,
                format!("{program} timed out after {}s", timeout.as_secs()),
            ));
        }
    };

    Ok(CmdOut {
        success: out.status.success(),
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    })
}

/// Ensure a command succeeded, otherwise return its output as a 502 error.
pub async fn run_ok(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Res<CmdOut> {
    let out = run(program, args, timeout).await?;
    if out.success {
        Ok(out)
    } else {
        Err(AppError::new(
            StatusCode::BAD_GATEWAY,
            format!("{program}: {}", out.error_text()),
        ))
    }
}
