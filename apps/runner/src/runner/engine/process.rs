use anyhow::{Context, Result};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;

/// Prevent child processes from opening a separate console window on Windows.
pub(crate) fn configure_hidden_console(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use crate::runner::engine::helpers::excerpt_utf8;
use crate::runner::engine::logging::TaskLogger;

const MAX_OUTPUT_BYTES: usize = 10 * 1024 * 1024; // 10MB memory cap per stream

#[derive(Debug)]
pub struct ProcessContext<'a> {
    pub logger: &'a TaskLogger,
    pub command_str: String,
    pub timeout_seconds: u64,
    pub cmd: tokio::process::Command,
}

pub async fn run_process(mut ctx: ProcessContext<'_>) -> Result<()> {
    ctx.logger
        .log("--------------------------------------------------")
        .await;
    ctx.logger
        .log(&format!(">>> EXECUTING ACTION: {}", ctx.command_str))
        .await;
    ctx.logger
        .log("--------------------------------------------------")
        .await;

    ctx.cmd.stdout(Stdio::piped());
    ctx.cmd.stderr(Stdio::piped());
    ctx.cmd.kill_on_drop(true);
    configure_hidden_console(ctx.cmd.as_std_mut());
    #[cfg(unix)]
    ctx.cmd.as_std_mut().process_group(0);

    let mut child = ctx
        .cmd
        .spawn()
        .with_context(|| format!("Failed to spawn process for command: {}", ctx.command_str))?;

    let child_pid = child.id();
    let mut process_tree_guard = ProcessTreeGuard::new(child_pid);

    let timeout_duration = if ctx.timeout_seconds > 0 {
        Some(Duration::from_secs(ctx.timeout_seconds))
    } else {
        None
    };

    let mut stdout_stream = child.stdout.take();
    let mut stderr_stream = child.stderr.take();

    let mut stdout_bytes = Vec::new();
    let mut stderr_bytes = Vec::new();

    let read_stdout = read_bounded(stdout_stream.as_mut(), &mut stdout_bytes);
    let read_stderr = read_bounded(stderr_stream.as_mut(), &mut stderr_bytes);

    let status = if let Some(duration) = timeout_duration {
        let wait_child = async {
            let (status_res, _, _) = tokio::join!(child.wait(), read_stdout, read_stderr);
            status_res
        };

        match tokio::time::timeout(duration, wait_child).await {
            Ok(res) => res.context("Failed waiting for process completion")?,
            Err(_) => {
                ctx.logger
                    .log(&format!(
                        "TIMEOUT: Action exceeded timeout of {}s. Terminating process tree...",
                        ctx.timeout_seconds
                    ))
                    .await;

                terminate_process_tree(child_pid, &mut child).await;
                process_tree_guard.disarm();

                return Err(anyhow::anyhow!(
                    "Command timed out after {}s: {}",
                    ctx.timeout_seconds,
                    ctx.command_str
                ));
            }
        }
    } else {
        let (status_res, _, _) = tokio::join!(child.wait(), read_stdout, read_stderr);
        status_res.context("Failed waiting for process completion")?
    };

    process_tree_guard.disarm();
    ctx.logger.log_bytes("STDOUT", &stdout_bytes).await;
    ctx.logger.log_bytes("STDERR", &stderr_bytes).await;

    if !status.success() {
        let stdout_excerpt = excerpt_utf8(&stdout_bytes);
        let stderr_excerpt = excerpt_utf8(&stderr_bytes);
        return Err(anyhow::anyhow!(
            "Command failed with exit code {:?}

STDOUT EXCERPT:
{}

STDERR EXCERPT:
{}",
            status.code(),
            stdout_excerpt,
            stderr_excerpt
        ));
    }

    Ok(())
}

async fn read_bounded<R: AsyncReadExt + Unpin>(stream: Option<&mut R>, out: &mut Vec<u8>) {
    if let Some(s) = stream {
        let mut buf = [0u8; 8192];
        loop {
            if out.len() < MAX_OUTPUT_BYTES {
                let to_read = (MAX_OUTPUT_BYTES - out.len()).min(buf.len());
                match s.read(&mut buf[..to_read]).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => out.extend_from_slice(&buf[..n]),
                }
            } else {
                // Buffer cap reached: continue draining pipe without storing extra bytes to prevent deadlock
                match s.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        }
    }
}

struct ProcessTreeGuard {
    child_pid: Option<u32>,
    armed: bool,
}

impl ProcessTreeGuard {
    fn new(child_pid: Option<u32>) -> Self {
        Self {
            child_pid,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ProcessTreeGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(pid) = self.child_pid {
            #[cfg(windows)]
            {
                let mut command = std::process::Command::new("taskkill");
                command
                    .args(["/F", "/T", "/PID", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                configure_hidden_console(&mut command);
                let _ = command.status();
            }
            #[cfg(unix)]
            {
                let _ = std::process::Command::new("kill")
                    .args(["-KILL", "--", &format!("-{pid}")])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
}

async fn terminate_process_tree(child_pid: Option<u32>, child: &mut tokio::process::Child) {
    if let Some(pid) = child_pid {
        #[cfg(target_os = "windows")]
        {
            let mut command = tokio::process::Command::new("taskkill");
            command
                .args(["/F", "/T", "/PID", &pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            configure_hidden_console(command.as_std_mut());
            let _ = command.status().await;
        }

        #[cfg(unix)]
        {
            let _ = tokio::process::Command::new("kill")
                .args(["-KILL", "--", &format!("-{pid}")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
    }

    let _ = child.kill().await;
    let _ = child.wait().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_bounded_process_output_cap_above_10mb() {
        let mut stdout_bytes = Vec::new();

        let stream_size = 12 * 1024 * 1024;
        let large_stream = vec![b'A'; stream_size];
        let mut cursor = std::io::Cursor::new(large_stream);

        read_bounded(Some(&mut cursor), &mut stdout_bytes).await;

        assert_eq!(
            stdout_bytes.len(),
            MAX_OUTPUT_BYTES,
            "Captured output must be capped strictly at 10 MiB"
        );
    }

    #[tokio::test]
    async fn test_process_timeout_and_tree_termination() {
        let logger = TaskLogger::new("timeout_test", "timeout_test");

        let cmd = if cfg!(windows) {
            let mut c = tokio::process::Command::new("cmd");
            c.args(["/C", "ping -n 10 127.0.0.1 > nul"]);
            c
        } else {
            let mut c = tokio::process::Command::new("sleep");
            c.arg("10");
            c
        };

        let ctx = ProcessContext {
            logger: &logger,
            command_str: "long_running_process".to_string(),
            timeout_seconds: 1,
            cmd,
        };

        let res = run_process(ctx).await;
        assert!(res.is_err(), "Process should return timeout error");
        let err_msg = res.unwrap_err().to_string();
        assert!(
            err_msg.contains("timed out"),
            "Error message should mention timeout"
        );
    }
}
#[tokio::test]
async fn test_real_bounded_process_output_cap_above_10mb() {
    let logger = TaskLogger::new("bounded_test", "bounded_test");
    let cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("powershell");
        c.args([
            "-NoProfile",
            "-Command",
            "$bytes = New-Object byte[] 12582912; [Console]::OpenStandardOutput().Write($bytes, 0, $bytes.Length)",
        ]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", "yes AAAA | head -c 12582912"]);
        c
    };
    let ctx = ProcessContext {
        logger: &logger,
        command_str: "bounded_output_process".to_string(),
        timeout_seconds: 30,
        cmd,
    };
    let res = run_process(ctx).await;
    assert!(
        res.is_ok(),
        "Bounded process should succeed without timeout"
    );
}

#[tokio::test]
async fn test_real_process_tree_timeout_and_termination() {
    let logger = TaskLogger::new("timeout_test", "timeout_test");
    let cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", "start /wait ping -n 10 127.0.0.1 > nul"]);
        c
    } else {
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", "sleep 10"]);
        c
    };
    let ctx = ProcessContext {
        logger: &logger,
        command_str: "long_running_process".to_string(),
        timeout_seconds: 1,
        cmd,
    };
    let res = run_process(ctx).await;
    assert!(res.is_err(), "Process should return timeout error");
    let err_msg = res.unwrap_err().to_string();
    assert!(
        err_msg.contains("timed out"),
        "Error message should mention timeout"
    );
}
