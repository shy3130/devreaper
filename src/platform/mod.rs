pub mod disk;
pub mod notify;
pub mod open_files;
pub(crate) mod picker;
pub(crate) mod ports;
pub mod process;
pub(crate) mod resources;
pub mod service;
pub mod trash;

use crate::i18n::tr;
use std::fs::FileType;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// 判断是否为 Unix 特殊文件类型（Socket / FIFO / 设备文件）；Windows 上恒为 false
pub fn is_special_file(ft: &FileType) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        ft.is_socket() || ft.is_fifo() || ft.is_block_device() || ft.is_char_device()
    }
    #[cfg(not(unix))]
    {
        let _ = ft;
        false
    }
}

/// 注册优雅退出信号（SIGINT / SIGTERM / Windows Ctrl+C），触发时将 `term` 置为 `true`
pub fn register_term_signal(term: Arc<AtomicBool>) {
    #[cfg(unix)]
    {
        let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(&term));
        let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, term);
    }
    #[cfg(windows)]
    {
        let _ = ctrlc::set_handler(move || {
            term.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    }
}

fn spawn_browser(url: &str) -> std::io::Result<std::process::Child> {
    validate_browser_url(url).map_err(std::io::Error::other)?;
    let launch = |program: &str| {
        let mut command = Command::new(program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command
                .args(["/D", "/C", "start", ""])
                .creation_flags(0x08000000);
        }
        command
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    #[cfg(target_os = "macos")]
    return match launch("open") {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => launch("/usr/bin/open"),
        result => result,
    };
    #[cfg(windows)]
    return launch("cmd.exe");
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    launch("xdg-open")
}

/// Start before returning, even when the short-lived CLI is reusing an existing console.
pub(crate) fn launch_console_browser(url: &str) -> std::io::Result<()> {
    let mut child = spawn_browser(url)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Unlike CLI startup, a port click needs the launcher's result for host fallback.
pub(crate) fn open_url_in_browser(url: &str) -> std::io::Result<()> {
    wait_for_browser(spawn_browser(url)?, std::time::Duration::from_secs(2))
}

fn wait_for_browser(
    mut child: std::process::Child,
    timeout: std::time::Duration,
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};

    // Some launchers exec the browser itself. Keep reaping it, but never kill
    // the user's browser or try a second launch when the outcome is unknown.
    let (tx, rx) = sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    let status = rx.recv_timeout(timeout).map_err(|err| match err {
        RecvTimeoutError::Timeout => Error::new(
            ErrorKind::TimedOut,
            tr(
                "浏览器启动超时，暂时无法确认是否已打开。",
                "Timed out waiting for the browser. The launch is unconfirmed.",
            ),
        ),
        RecvTimeoutError::Disconnected => Error::other("Browser launcher disconnected"),
    })??;
    if status.success() {
        Ok(())
    } else {
        Err(Error::other(format!(
            "{} ({status})",
            tr("浏览器启动失败", "Browser launcher failed")
        )))
    }
}

fn validate_browser_url(url: &str) -> Result<(), String> {
    let valid_scheme = url.starts_with("http://") || url.starts_with("https://");
    if !valid_scheme
        || url.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '&' | '|' | '^' | '<' | '>' | '"' | '\'' | '`' | '%' | '!')
        })
    {
        return Err(tr("不支持打开该地址。", "Unsupported URL.").to_owned());
    }
    Ok(())
}

/// 在系统文件管理器中定位并高亮目标路径（macOS: Finder `open -R`；Windows: `explorer /select,`；Linux: `xdg-open`）
pub fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("路径不存在: {}", path.display()));
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-R")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法打开 Finder: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let norm = normalize_for_match(path);
        Command::new("explorer.exe")
            .arg(format!("/select,{}", norm.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法打开文件资源管理器: {e}"))?;
        Ok(())
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        Command::new("xdg-open")
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法调用 xdg-open 打开文件管理器: {e}"))?;
        Ok(())
    }
}

/// 返回当前操作系统的系统级临时目录根（macOS: `/private/tmp`，Windows: `%TEMP%`，Linux: `/tmp`）
pub fn system_tmp_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("/private/tmp")
    }
    #[cfg(target_os = "windows")]
    {
        normalize_for_match(&std::env::temp_dir())
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        PathBuf::from("/tmp")
    }
}

/// 路径规范化：macOS 上对齐 `/tmp` -> `/private/tmp` 与 `/var` -> `/private/var`；Windows 上去除 `\\?\` 扩展前缀；Linux 保持原路径
pub fn normalize_for_match(path: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix("/tmp/") {
            return PathBuf::from(format!("/private/tmp/{rest}"));
        }
        if s == "/tmp" {
            return PathBuf::from("/private/tmp");
        }
        if let Some(rest) = s.strip_prefix("/var/") {
            return PathBuf::from(format!("/private/var/{rest}"));
        }
        if s == "/var" {
            return PathBuf::from("/private/var");
        }
    }
    #[cfg(target_os = "windows")]
    {
        let s = path.to_string_lossy();
        let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
        let cleaned = stripped.replace('/', "\\");
        PathBuf::from(cleaned)
    }
    #[cfg(not(target_os = "windows"))]
    {
        path.to_path_buf()
    }
}

/// 判断 `candidate` 是否位于 `dir` 内（含目录本身，按路径边界匹配避免 `/foo` 误匹配 `/foobar`）
pub fn path_is_inside(candidate: &Path, dir: &Path) -> bool {
    let c = normalize_for_match(candidate);
    let d = normalize_for_match(dir);
    #[cfg(target_os = "windows")]
    {
        let cs = c.to_string_lossy().to_ascii_lowercase();
        let ds = d.to_string_lossy().to_ascii_lowercase();
        let ds_trim = ds.trim_end_matches('\\');
        return cs == ds_trim
            || cs
                .strip_prefix(ds_trim)
                .is_some_and(|rest| rest.starts_with('\\'));
    }
    #[cfg(not(target_os = "windows"))]
    {
        c == d || c.starts_with(&d)
    }
}

/// 判断命令行字符串中是否包含指向 `dir` 的路径引用（macOS 兼容 `/tmp` 与 `/private/tmp` 双向别名）
pub fn text_references_path(text: &str, dir: &Path) -> bool {
    let norm = normalize_for_match(dir);
    let norm_str = norm.to_string_lossy();
    let raw_str = dir.to_string_lossy();
    if contains_path_boundary(text, &norm_str)
        || (raw_str != norm_str && contains_path_boundary(text, &raw_str))
    {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(rest) = norm_str.strip_prefix("/private/tmp/") {
            return contains_path_boundary(text, &format!("/tmp/{rest}"));
        }
        if let Some(rest) = norm_str.strip_prefix("/private/var/") {
            return contains_path_boundary(text, &format!("/var/{rest}"));
        }
    }
    false
}

fn contains_path_boundary(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    #[cfg(target_os = "windows")]
    let (h_owned, n_owned) = (haystack.to_ascii_lowercase(), needle.to_ascii_lowercase());
    #[cfg(target_os = "windows")]
    let (h, n) = (h_owned.as_str(), n_owned.as_str());
    #[cfg(not(target_os = "windows"))]
    let (h, n) = (haystack, needle);

    let mut start = 0;
    while let Some(pos) = h[start..].find(n) {
        let idx = start + pos;
        let end = idx + n.len();
        let left_ok = idx == 0
            || matches!(
                h.as_bytes()[idx - 1],
                b' ' | b'\t' | b'\n' | b'\r' | b'=' | b':' | b'"' | b'\'' | b'>' | b'<'
            );
        let right_ok = end == h.len()
            || matches!(
                h.as_bytes()[end],
                b'/' | b'\\' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b':' | b',' | b'<' | b';'
            );
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_matching_respects_boundaries() {
        let dir = Path::new("/tmp/longteng19.IB7ClSw1");
        assert!(path_is_inside(
            Path::new("/tmp/longteng19.IB7ClSw1/bars.parquet"),
            dir
        ));
        assert!(!path_is_inside(
            Path::new("/tmp/longteng19.IB7ClSw1_other/a"),
            dir
        ));
        assert!(text_references_path(
            "python3 /tmp/longteng19.IB7ClSw1/run.py",
            dir
        ));
        assert!(!text_references_path(
            "python3 /tmp/longteng19.IB7ClSw1_other/run.py",
            dir
        ));

        #[cfg(target_os = "macos")]
        {
            let mac_dir = Path::new("/private/tmp/longteng19.IB7ClSw1");
            assert!(path_is_inside(
                Path::new("/tmp/longteng19.IB7ClSw1/bars.parquet"),
                mac_dir
            ));
            assert!(!path_is_inside(
                Path::new("/private/tmp/longteng19.IB7ClSw1_other/a"),
                mac_dir
            ));
            assert!(text_references_path(
                "python3 /tmp/longteng19.IB7ClSw1/run.py",
                mac_dir
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn browser_launch_checks_status_and_bounds_the_wait() {
        use std::time::Duration;
        let run = |script, timeout| {
            let child = Command::new("/bin/sh")
                .args(["-c", script])
                .spawn()
                .unwrap();
            wait_for_browser(child, timeout)
        };
        run("exit 0", Duration::from_secs(2)).unwrap();
        assert!(run("exit 7", Duration::from_secs(2)).is_err());
        assert_eq!(
            run("exec /bin/sleep 0.3", Duration::from_millis(10))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn browser_url_validation_rejects_non_http_and_shell_metacharacters() {
        assert!(validate_browser_url("http://localhost:3011").is_ok());
        assert!(validate_browser_url("http://[::1]:8100").is_ok());
        assert!(validate_browser_url("http://127.0.0.1:4321/?token=0123abcd").is_ok());
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://localhost:3011&calc",
            "http://localhost:3011 | whoami",
            "http://localhost:3011\ncalc",
        ] {
            assert!(validate_browser_url(bad).is_err(), "expected reject: {bad}");
        }
    }
}
