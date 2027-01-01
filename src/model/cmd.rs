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

pub async fn run_env_input(program: &str, args: &[&str], env: &[(&str, &str)], input: &str, timeout: Duration) -> Res<CmdOut> {
    run_full(std::path::Path::new("."), program, args, env, Some(input), timeout).await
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

/// Run a program that reads from and writes to files that are already open.
pub async fn run_files<A: AsRef<std::ffi::OsStr>>(dir: &std::path::Path, program: &str, args: &[A], input: Option<std::fs::File>, output: Option<std::fs::File>, timeout: Duration) -> Res<CmdOut> {
    let child = Command::new(program)
        .current_dir(dir)
        .args(args)
        .stdin(input.map_or_else(Stdio::null, Stdio::from))
        .stdout(output.map_or_else(Stdio::piped, Stdio::from))
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| AppError::bad(format!("cannot run {program}: {e}")))?;
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| AppError::new(StatusCode::GATEWAY_TIMEOUT, format!("{program} timed out after {}s", timeout.as_secs())))?
        .map_err(|e| AppError::bad(format!("{program} failed: {e}")))?;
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

/// Run a program outside the panel's read-only sandbox, as a transient unit.
/// Arguments are passed as-is, never through a shell.
pub async fn outside(argv: &[&str], input: Option<&str>, timeout: Duration) -> Res<CmdOut> {
    let mut args = vec!["--wait", "--collect", "--pipe", "--quiet", "--setenv=LC_ALL=C.UTF-8"];
    args.extend_from_slice(argv);
    run_full(std::path::Path::new("."), "systemd-run", &args, &[], Some(input.unwrap_or("")), timeout).await
}

/// Write a system file the sandbox cannot reach. An existing file keeps its
/// owner and mode; `None` removes it.
pub async fn write_system_file(path: &str, content: Option<&str>) -> Res<()> {
    let script = match content {
        Some(_) => "umask 022; mkdir -p -- \"$(dirname -- \"$1\")\" && cat > \"$1\"",
        None => "rm -f -- \"$1\"",
    };
    let out = outside(&["/bin/sh", "-c", script, "sh", path], content, Duration::from_secs(30)).await?;
    if out.success {
        return Ok(());
    }
    Err(AppError::new(StatusCode::BAD_GATEWAY, format!("cannot write {path}: {}", out.error_text())))
}
