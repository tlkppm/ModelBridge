//! Terminates the Cursor desktop process before an explicit takeover.

use tokio::process::Command;

use crate::{Error, Result};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub async fn terminate_cursor() -> Result<()> {
    terminate_platform_cursor().await
}

#[cfg(target_os = "macos")]
async fn terminate_platform_cursor() -> Result<()> {
    let cursor_result = terminate_unix_process("Cursor").await;
    let daemon_result = terminate_unix_agent_host_daemon().await;
    cursor_result?;
    daemon_result
}

#[cfg(target_os = "linux")]
async fn terminate_platform_cursor() -> Result<()> {
    let lower_result = terminate_unix_process("cursor").await;
    let upper_result = terminate_unix_process("Cursor").await;
    let daemon_result = terminate_unix_agent_host_daemon().await;
    lower_result?;
    upper_result?;
    daemon_result
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn terminate_unix_agent_host_daemon() -> Result<()> {
    let terminated = Command::new("pkill")
        .args(["-f", "cursor-agent-host.*daemon\\.cjs"])
        .status()
        .await?;
    if terminated.success() || terminated.code() == Some(1) {
        Ok(())
    } else {
        Err(Error::Config(
            "failed to terminate the Cursor agent-host-daemon process".into(),
        ))
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn terminate_unix_process(name: &str) -> Result<()> {
    let running = Command::new("pgrep").args(["-x", name]).status().await?;
    if !running.success() {
        return match running.code() {
            Some(1) => Ok(()),
            _ => Err(Error::Config(format!(
                "failed to inspect the {name} process"
            ))),
        };
    }
    let terminated = Command::new("pkill").args(["-x", name]).status().await?;
    if terminated.success() || terminated.code() == Some(1) {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "failed to terminate the {name} process"
        )))
    }
}

#[cfg(target_os = "windows")]
async fn terminate_platform_cursor() -> Result<()> {
    let cursor_result = terminate_windows_cursor_exe().await;
    let daemon_result = terminate_windows_agent_host_daemon().await;
    cursor_result?;
    daemon_result
}

#[cfg(target_os = "windows")]
async fn terminate_windows_cursor_exe() -> Result<()> {
    if !cursor_exe_running().await? {
        return Ok(());
    }
    let mut kill = Command::new("taskkill");
    hide_console(&mut kill);
    let terminated = kill
        .args(["/F", "/T", "/IM", "Cursor.exe"])
        .status()
        .await?;
    if terminated.success() {
        return Ok(());
    }
    for _ in 0..10 {
        if !cursor_exe_running().await? {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err(Error::Config(
        "failed to terminate the Cursor.exe process".into(),
    ))
}

#[cfg(target_os = "windows")]
async fn cursor_exe_running() -> Result<bool> {
    let mut list = Command::new("tasklist");
    hide_console(&mut list);
    let processes = list
        .args(["/FI", "IMAGENAME eq Cursor.exe", "/NH", "/FO", "CSV"])
        .output()
        .await?;
    if !processes.status.success() {
        return Err(Error::Config(
            "failed to inspect the Cursor.exe process".into(),
        ));
    }
    Ok(String::from_utf8_lossy(&processes.stdout)
        .to_ascii_lowercase()
        .contains("cursor.exe"))
}

#[cfg(target_os = "windows")]
async fn terminate_windows_agent_host_daemon() -> Result<()> {
    let mut command = Command::new("powershell");
    hide_console(&mut command);
    let status = command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_Process | Where-Object { $_.Name -eq 'node.exe' -and $_.CommandLine -like '*cursor-agent-host*daemon.cjs*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }",
        ])
        .status()
        .await?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Config(
            "failed to terminate the Cursor agent-host-daemon process".into(),
        ))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn terminate_platform_cursor() -> Result<()> {
    Err(Error::Config(format!(
        "terminating Cursor is unsupported on {}",
        std::env::consts::OS
    )))
}
