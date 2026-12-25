use crate::config::Config;
#[cfg(not(target_os = "windows"))]
use crate::config::home_dir;
use crate::domain::GuardStatus;
use crate::platform::exec::run_bounded;
use crate::platform::process::ProcessSnapshot;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::Duration;

const SERVICE_CMD_TIMEOUT: Duration = Duration::from_secs(10);

fn run_service_cmd(cmd: &mut Command) -> std::io::Result<Output> {
    run_bounded(cmd, SERVICE_CMD_TIMEOUT)
        .ok_or_else(|| std::io::Error::other("service command timed out or failed to start"))
}

pub const LAUNCHD_LABEL: &str = "com.devreaper.guard";
#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub const SYSTEMD_UNIT_NAME: &str = "devreaper-guard.service";
#[cfg(target_os = "windows")]
pub const WINDOWS_TASK_NAME: &str = "DevReaperGuard";

pub fn service_manager_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "launchd"
    }
    #[cfg(target_os = "windows")]
    {
        "Task Scheduler"
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        "systemd --user"
    }
}

pub fn plist_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir()
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{LAUNCHD_LABEL}.plist"))
    }
    #[cfg(target_os = "windows")]
    {
        Config::data_dir().join("guard-task.cmd")
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        home_dir()
            .join(".config")
            .join("systemd")
            .join("user")
            .join(SYSTEMD_UNIT_NAME)
    }
}

pub fn guard_status() -> GuardStatus {
    guard_status_from(&ProcessSnapshot::capture())
}

pub(crate) fn guard_status_from(snap: &ProcessSnapshot) -> GuardStatus {
    let plist = plist_path();
    let installed = plist.exists();
    let binary_path = std::env::current_exe().ok();
    let found = snap.find_devreaper_guard();

    GuardStatus {
        installed,
        running: found.is_some(),
        pid: found.map(|(pid, _)| pid),
        rss_bytes: found.map(|(_, rss)| rss),
        plist_path: plist,
        binary_path,
    }
}

#[cfg(target_os = "macos")]
pub fn install_guard_service() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法获取当前可执行文件路径: {e}"))?;
    let plist = plist_path();
    if let Some(parent) = plist.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 LaunchAgents 目录: {e}"))?;
    }
    let data_dir = Config::data_dir();
    fs::create_dir_all(&data_dir).map_err(|e| format!("无法创建数据目录: {e}"))?;
    let log_path = Config::guard_log_path();

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>guard</string>
        <string>run</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>LowPriorityIO</key>
    <true/>
    <key>ProcessType</key>
    <string>Background</string>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
</dict>
</plist>
"#,
        label = LAUNCHD_LABEL,
        exe = xml_escape(&exe.to_string_lossy()),
        log = xml_escape(&log_path.to_string_lossy()),
    );

    fs::write(&plist, xml).map_err(|e| format!("写入 plist 失败: {e}"))?;

    let uid = unsafe { libc::geteuid() };
    let domain = format!("gui/{uid}");
    let _ = run_service_cmd(Command::new("launchctl").args([
        "bootout",
        &domain,
        &plist.to_string_lossy(),
    ]));

    let out = run_service_cmd(Command::new("launchctl").args([
        "bootstrap",
        &domain,
        &plist.to_string_lossy(),
    ]))
    .map_err(|e| format!("调用 launchctl 失败: {e}"))?;

    if !out.status.success() {
        // 兼容旧版 macOS 回退到 load
        let fallback = run_service_cmd(Command::new("launchctl").args([
            "load",
            "-w",
            &plist.to_string_lossy(),
        ]))
        .map_err(|e| format!("调用 launchctl load 失败: {e}"))?;
        if !fallback.status.success() {
            return Err(format!(
                "启动后台守护失败: {}",
                String::from_utf8_lossy(&fallback.stderr).trim()
            ));
        }
    }

    Ok(plist)
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn install_guard_service() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法获取当前可执行文件路径: {e}"))?;
    let unit_path = plist_path();
    if let Some(parent) = unit_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("无法创建 systemd 用户单元目录: {e}"))?;
    }
    let data_dir = Config::data_dir();
    fs::create_dir_all(&data_dir).map_err(|e| format!("无法创建数据目录: {e}"))?;
    let log_path = Config::guard_log_path();

    let unit = format!(
        r#"[Unit]
Description=devreaper Lightweight Temp Disk & Environment Guard
After=default.target

[Service]
Type=simple
ExecStart="{exe}" guard run
Restart=on-failure
RestartSec=10
Nice=10
IOSchedulingClass=idle
StandardOutput=append:{log}
StandardError=append:{log}

[Install]
WantedBy=default.target
"#,
        exe = exe.display(),
        log = log_path.display(),
    );
    fs::write(&unit_path, unit).map_err(|e| format!("写入 systemd unit 失败: {e}"))?;

    let _ = run_service_cmd(Command::new("systemctl").args(["--user", "daemon-reload"]));
    let out = run_service_cmd(Command::new("systemctl").args([
        "--user",
        "enable",
        "--now",
        SYSTEMD_UNIT_NAME,
    ]))
    .map_err(|e| format!("调用 systemctl --user 失败: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "启动 systemd --user 守护失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(unit_path)
}

#[cfg(target_os = "windows")]
pub fn install_guard_service() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法获取当前可执行文件路径: {e}"))?;
    let data_dir = Config::data_dir();
    fs::create_dir_all(&data_dir).map_err(|e| format!("无法创建数据目录: {e}"))?;
    let launcher = plist_path();
    let log_path = Config::guard_log_path();
    let script = format!(
        "@echo off\r\n\"{}\" guard run >> \"{}\" 2>&1\r\n",
        exe.display(),
        log_path.display()
    );
    fs::write(&launcher, script).map_err(|e| format!("写入守护启动脚本失败: {e}"))?;

    let tr_cmd = format!("\"{}\" guard run", exe.display());
    let out = run_service_cmd(Command::new("schtasks").args([
        "/Create",
        "/TN",
        WINDOWS_TASK_NAME,
        "/TR",
        &tr_cmd,
        "/SC",
        "ONLOGON",
        "/RL",
        "LIMITED",
        "/F",
    ]))
    .map_err(|e| format!("调用 schtasks 失败: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "创建 Windows 计划任务失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let _ = run_service_cmd(Command::new("schtasks").args(["/Run", "/TN", WINDOWS_TASK_NAME]));
    Ok(launcher)
}

#[cfg(target_os = "macos")]
pub fn uninstall_guard_service() -> Result<(), String> {
    let plist = plist_path();
    let uid = unsafe { libc::geteuid() };
    let domain = format!("gui/{uid}");

    if plist.exists() {
        let _ = run_service_cmd(Command::new("launchctl").args([
            "bootout",
            &domain,
            &plist.to_string_lossy(),
        ]));
        let _ = run_service_cmd(Command::new("launchctl").args([
            "unload",
            "-w",
            &plist.to_string_lossy(),
        ]));
        fs::remove_file(&plist).map_err(|e| format!("移除 plist 失败: {e}"))?;
    }
    Ok(())
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn uninstall_guard_service() -> Result<(), String> {
    let unit_path = plist_path();
    let _ = run_service_cmd(Command::new("systemctl").args([
        "--user",
        "disable",
        "--now",
        SYSTEMD_UNIT_NAME,
    ]));
    if unit_path.exists() {
        fs::remove_file(&unit_path).map_err(|e| format!("移除 systemd unit 失败: {e}"))?;
    }
    let _ = run_service_cmd(Command::new("systemctl").args(["--user", "daemon-reload"]));
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn uninstall_guard_service() -> Result<(), String> {
    let _ = run_service_cmd(Command::new("schtasks").args(["/End", "/TN", WINDOWS_TASK_NAME]));
    let _ =
        run_service_cmd(Command::new("schtasks").args(["/Delete", "/TN", WINDOWS_TASK_NAME, "/F"]));
    let launcher = plist_path();
    if launcher.exists() {
        let _ = fs::remove_file(&launcher);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
