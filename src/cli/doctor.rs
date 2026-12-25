use crate::cleaner::QuarantineStore;
use crate::config::{Config, home_dir, shorten_home};
use crate::i18n::tr;
use crate::platform::service::guard_status;
use clap::Args;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Output machine-readable JSON report
    #[arg(long)]
    pub json: bool,
    /// Apply safe local repairs (backup & regenerate broken config, reconcile orphaned records)
    #[arg(long)]
    pub fix: bool,
}

#[derive(Debug, Serialize)]
pub struct DoctorCheck {
    pub name: &'static str,
    pub status: &'static str,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    pub fixed: bool,
}

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub checks: Vec<DoctorCheck>,
}

fn ok(name: &'static str, detail: impl Into<String>) -> DoctorCheck {
    DoctorCheck {
        name,
        status: "ok",
        detail: detail.into(),
        hint: None,
        fixed: false,
    }
}

fn warn(name: &'static str, detail: impl Into<String>, hint: Option<String>) -> DoctorCheck {
    DoctorCheck {
        name,
        status: "warn",
        detail: detail.into(),
        hint,
        fixed: false,
    }
}

fn err(name: &'static str, detail: impl Into<String>, hint: Option<String>) -> DoctorCheck {
    DoctorCheck {
        name,
        status: "error",
        detail: detail.into(),
        hint,
        fixed: false,
    }
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_lsof() -> Option<PathBuf> {
    let direct = PathBuf::from("/usr/sbin/lsof");
    if is_executable(&direct) {
        return Some(direct);
    }
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|dir| dir.join(if cfg!(windows) { "lsof.exe" } else { "lsof" }))
        .find(|p| is_executable(p))
}

fn check_config(fix: bool) -> DoctorCheck {
    let path = Config::config_path();
    match Config::read_checked() {
        Ok(_) => ok(
            "config",
            format!("{} {}", tr("配置文件正常", "Config OK"), shorten_home(&path)),
        ),
        Err(e) => {
            if fix {
                let ts = chrono::Utc::now().format("%Y%m%d%H%M%S");
                let backup = path.with_file_name(format!("config.toml.corrupt-{ts}"));
                let backed_up = if path.exists() {
                    fs::copy(&path, &backup).is_ok()
                } else {
                    true
                };
                if backed_up && Config::default().save().is_ok() {
                    let mut item = ok(
                        "config",
                        format!(
                            "{} {}",
                            tr("已备份损坏配置并重新生成默认配置", "Backed up corrupt config and regenerated defaults"),
                            shorten_home(&backup)
                        ),
                    );
                    item.fixed = true;
                    return item;
                }
            }
            err(
                "config",
                format!("{} {}: {e}", tr("配置文件损坏或不可读", "Config unreadable or invalid"), shorten_home(&path)),
                Some(tr("运行 `devreaper doctor --fix` 备份并重建默认配置", "Run `devreaper doctor --fix` to back up and regenerate").to_string()),
            )
        }
    }
}

fn check_quarantine(fix: bool) -> DoctorCheck {
    let store = QuarantineStore::default_store();
    let mut fixed = false;
    let reconciled = if fix {
        let n = store.reconcile_pending_records();
        fixed = n > 0;
        n
    } else {
        0
    };
    let items = store.list_items();
    let unavailable = store.list_unavailable();
    let mut detail = format!(
        "{} {} 项",
        tr("可用隔离项", "Active quarantine items:"),
        items.len()
    );
    detail.push_str(&format!(
        ", {} {}",
        unavailable.len(),
        tr("项因卷离线/未挂载暂不可读（记录已保留）", "item(s) on offline/unmounted volumes (records kept)")
    ));
    if fixed {
        detail.push_str(&format!(", {reconciled} 条孤儿 pending 记录已清理"));
    }
    if unavailable.is_empty() {
        let mut c = ok("quarantine", detail);
        c.fixed = fixed;
        c
    } else {
        let mut c = warn("quarantine", detail, None);
        c.fixed = fixed;
        c
    }
}

fn plist_program_path(plist: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(plist).ok()?;
    let (_, rest) = text.split_once("<key>ProgramArguments</key>")?;
    let start = rest.find("<string>")? + "<string>".len();
    let end = rest[start..].find("</string>")? + start;
    Some(PathBuf::from(&rest[start..end]))
}

fn check_guard(fix: bool) -> DoctorCheck {
    let st = guard_status();
    let exe = std::env::current_exe().ok();
    if !st.installed {
        return ok(
            "guard",
            tr("Guard 服务未安装（可选后台守护）", "Guard service not installed (optional)"),
        );
    }
    let registered = plist_program_path(&st.plist_path);
    let path_mismatch = match (&registered, &exe) {
        (Some(reg), Some(cur)) => reg != cur,
        _ => false,
    };
    let detail = format!(
        "{} installed={}, running={}{}",
        tr("Guard 服务", "Guard service"),
        st.installed,
        st.running,
        registered
            .as_ref()
            .map(|p| format!(", program={}", shorten_home(p)))
            .unwrap_or_default()
    );
    if path_mismatch {
        let mut c = warn(
            "guard",
            format!("{detail} ({})", tr("服务二进制路径与当前 exe 不一致", "service binary path differs from current exe")),
            Some("devreaper guard install".to_string()),
        );
        if fix {
            c.detail.push_str(&format!(
                " — {}",
                tr("请手动运行 devreaper guard install 更新服务（--fix 不自动覆盖系统服务）", "run devreaper guard install manually (--fix does not overwrite system services)")
            ));
        }
        return c;
    }
    ok("guard", detail)
}

fn collect_hook_commands(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) if s.contains("devreaper") && s.contains("hook") => out.push(s.clone()),
        Value::Array(arr) => arr.iter().for_each(|item| collect_hook_commands(item, out)),
        Value::Object(map) => map.values().for_each(|item| collect_hook_commands(item, out)),
        _ => {}
    }
}

fn check_agent_hooks() -> DoctorCheck {
    let home = home_dir();
    let current_exe = std::env::current_exe().ok();
    let targets = [
        ("codex", home.join(".codex/hooks.json")),
        ("claude", home.join(".claude/settings.json")),
        ("cursor", home.join(".cursor/hooks.json")),
    ];
    let mut warnings = Vec::new();
    let mut hints = Vec::new();
    let mut checked = 0;
    for (target, path) in targets {
        if !path.is_file() {
            continue;
        }
        checked += 1;
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let mut cmds = Vec::new();
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            collect_hook_commands(&v, &mut cmds);
        }
        for cmd in cmds {
            let bin = cmd
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '"' || c == '\'');
            if !bin.contains("devreaper") || !(bin.starts_with('/') || bin.contains(":\\")) {
                continue;
            }
            let bin_path = Path::new(bin);
            if !bin_path.exists() || current_exe.as_deref() != Some(bin_path) {
                warnings.push(format!("{target}: {bin}"));
                let hint = format!("devreaper setup --target {target} --hooks");
                if !hints.contains(&hint) {
                    hints.push(hint);
                }
            }
        }
    }
    if warnings.is_empty() {
        ok(
            "agent_hooks",
            format!("{checked} {}", tr("个 AI 客户端 hook 配置指向正常", "AI client hook file(s) point to a valid binary")),
        )
    } else {
        warn(
            "agent_hooks",
            format!(
                "{}: {}",
                tr("发现失效或非当前版本的 hook 二进制路径", "Stale or mismatched hook binary paths"),
                warnings.join(", ")
            ),
            Some(hints.join(" ; ")),
        )
    }
}

pub fn cmd_doctor(args: DoctorArgs) -> Result<i32, String> {
    let checks = vec![
        check_config(args.fix),
        match find_lsof() {
            Some(p) => ok("lsof", format!("lsof: {}", p.display())),
            None => err(
                "lsof",
                tr("未找到可执行的 lsof（/usr/sbin/lsof 或 PATH）", "Executable lsof not found (/usr/sbin/lsof or PATH)"),
                None,
            ),
        },
        check_quarantine(args.fix),
        check_guard(args.fix),
        check_agent_hooks(),
    ];
    let healthy = checks.iter().all(|c| c.status != "error");
    if args.json {
        let report = DoctorReport { healthy, checks };
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        println!("{}", tr("DevReaper 环境体检", "DevReaper Health Check"));
        for c in &checks {
            let mark = match c.status {
                "ok" => "✓",
                "warn" => "!",
                _ => "×",
            };
            println!("  {mark} {}: {}", c.name, c.detail);
            if let Some(h) = &c.hint {
                println!("      → {h}");
            }
        }
    }
    Ok(if healthy { 0 } else { 1 })
}
