use super::{McpServer, app_err};
use crate::agent_setup::{
    SetupComponents, claude_hook_entry_is_devreaper, dsh_dir, grok_dir, has_pi_app, hooks,
    is_pi_detected, muse_dir, opencode_dir, pi_skill_file, plugins, resolve_devreaper_binary,
    run_agent_setup_default,
};
use crate::config::{home_dir, shorten_home};
use crate::i18n::{is_zh, tr};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Serialize)]
struct AgentIntegrationItem {
    id: String,
    name: String,
    detected: bool,
    skill_installed: bool,
    skill_up_to_date: bool,
    skill_path: String,
    skill_short_path: String,
    mcp_configured: bool,
    hook_configured: bool,
    supports_mcp: bool,
    supports_hook: bool,
    managed_by_plugin: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct AgentIntegrationsView {
    binary_path: String,
    installed_count: usize,
    detected_count: usize,
    model_tool_count: usize,
    items: Vec<AgentIntegrationItem>,
}

impl McpServer {
    pub(super) fn tool_setup_agent(&mut self, args: &Value) -> Value {
        let target = args
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("all")
            .trim();
        let uninstall = args
            .get("action")
            .and_then(|v| v.as_str())
            .is_some_and(|a| {
                a.eq_ignore_ascii_case("uninstall") || a.eq_ignore_ascii_case("remove")
            });
        let dry_run = args
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let components = SetupComponents {
            skill: args.get("skill").and_then(|v| v.as_bool()).unwrap_or(true),
            mcp: args.get("mcp").and_then(|v| v.as_bool()).unwrap_or(true),
            hooks: args.get("hooks").and_then(|v| v.as_bool()).unwrap_or(true),
        };
        match run_agent_setup_default(target, components, dry_run, uninstall) {
            Ok(report) => {
                let changed = report.changed_count();
                let has_err = report.has_errors();
                let msg = if has_err {
                    let first_err = report
                        .changes
                        .iter()
                        .find(|c| c.status == "error")
                        .map(|c| c.detail.as_str())
                        .unwrap_or("error");
                    if is_zh() {
                        format!("部分配置失败：{first_err}")
                    } else {
                        format!("Some setup steps failed: {first_err}")
                    }
                } else if uninstall {
                    if changed == 0 {
                        report
                            .changes
                            .iter()
                            .find(|c| c.detail.contains("插件") || c.detail.contains("plugin"))
                            .map(|c| c.detail.clone())
                            .unwrap_or_else(|| {
                                tr("该工具当前未接入，无需断开", "Already disconnected").to_string()
                            })
                    } else if is_zh() {
                        "已安全断开接入，原有配置不受影响（重启对应客户端后完全生效）".to_string()
                    } else {
                        "Safely disconnected — restart the client to fully apply (existing configs untouched)".to_string()
                    }
                } else if changed == 0 {
                    tr("接入配置已是最新状态", "Already connected and up to date").to_string()
                } else if is_zh() {
                    "已接入完成并自动备份原配置（新开对话或重启对应客户端后生效）".to_string()
                } else {
                    "Connected with auto-backup (open a new chat or restart the client to apply)"
                        .to_string()
                };
                let state = self.live_reader().sessions();
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": {
                        "ok": !has_err,
                        "message": msg,
                        "report": report,
                        "state": state
                    }
                })
            }
            Err(e) => app_err(&e),
        }
    }

    pub(super) fn tool_install_agent_skill(&mut self, args: &Value) -> Value {
        let target = args
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("all")
            .trim();
        match crate::cli::install_skill_by_target(target) {
            Ok(files) => {
                let paths: Vec<String> = files.iter().map(|p| shorten_home(p)).collect();
                let msg = if files.len() == 1 {
                    if is_zh() {
                        format!("已安装 Skill：{}", paths[0])
                    } else {
                        format!("Installed skill: {}", paths[0])
                    }
                } else if is_zh() {
                    format!(
                        "已同步 {} 处 Agent Skill（{}）",
                        files.len(),
                        paths.join("、")
                    )
                } else {
                    format!(
                        "Synced {} agent skill(s) ({})",
                        files.len(),
                        paths.join(", ")
                    )
                };
                let state = self.live_reader().sessions();
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": {
                        "ok": true,
                        "message": msg,
                        "paths": paths,
                        "state": state
                    }
                })
            }
            Err(e) => app_err(&e),
        }
    }

    pub(super) fn tool_get_skill_markdown(&self) -> Value {
        json!({
            "content": [{ "type": "text", "text": "ok" }],
            "structuredContent": {
                "ok": true,
                "markdown": crate::cli::EMBEDDED_SKILL_MD
            }
        })
    }
}

const MAX_AGENT_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

fn read_config_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_AGENT_CONFIG_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn read_json_config(path: &Path) -> Option<Value> {
    let raw = read_config_text(path)?;
    serde_json::from_str::<Value>(&raw).ok()
}

fn json_has_nested_key(path: &Path, keys: &[&str]) -> bool {
    let Some(mut cur) = read_json_config(path) else {
        return false;
    };
    for (idx, k) in keys.iter().enumerate() {
        let Some(obj) = cur.as_object() else {
            return false;
        };
        if idx + 1 == keys.len() {
            return obj.contains_key(*k);
        }
        let Some(next) = obj.get(*k) else {
            return false;
        };
        cur = next.clone();
    }
    false
}

fn toml_has_nested_key(path: &Path, keys: &[&str]) -> bool {
    let Some(raw) = read_config_text(path) else {
        return false;
    };
    let Ok(val) = toml::from_str::<toml::Value>(&raw) else {
        return false;
    };
    let mut cur = &val;
    for (idx, k) in keys.iter().enumerate() {
        let Some(table) = cur.as_table() else {
            return false;
        };
        if idx + 1 == keys.len() {
            return table.contains_key(*k);
        }
        let Some(next) = table.get(*k) else {
            return false;
        };
        cur = next;
    }
    false
}

fn json_has_claude_hook(path: &Path) -> bool {
    let Some(val) = read_json_config(path) else {
        return false;
    };
    val.get("hooks")
        .and_then(|v| v.as_object())
        .is_some_and(|hooks| {
            hooks.values().any(|arr| {
                arr.as_array()
                    .is_some_and(|entries| entries.iter().any(claude_hook_entry_is_devreaper))
            })
        })
}

fn muse_mcp_configured(dir: &Path) -> bool {
    let Some(settings) = read_json_config(&dir.join("settings.json")) else {
        return false;
    };
    let servers = settings
        .get("mcpServers")
        .or_else(|| settings.get("mcp_servers"));
    servers.and_then(|m| m.get("devreaper")).is_some_and(|s| {
        s["enabled"] != false && s["command"].is_string() && s["args"] == json!(["mcp"])
    })
}

fn grok_mcp_configured(dir: &Path) -> bool {
    let Some(raw) = read_config_text(&dir.join("config.toml")) else {
        return false;
    };
    let Ok(cfg) = toml::from_str::<toml::Value>(&raw) else {
        return false;
    };
    let disabled = cfg
        .get("disabled_mcp_servers")
        .and_then(|d| d.as_array())
        .is_some_and(|l| l.iter().any(|s| s.as_str() == Some("devreaper")));
    !disabled
        && cfg
            .get("mcp_servers")
            .and_then(|m| m.get("devreaper"))
            .is_some_and(|s| {
                s.get("enabled").and_then(|v| v.as_bool()) != Some(false)
                    && s.get("command").is_some_and(|v| v.is_str())
                    && s.get("args")
                        .and_then(|a| a.as_array())
                        .is_some_and(|args| args.len() == 1 && args[0].as_str() == Some("mcp"))
            })
}

pub(super) fn collect_agent_integrations() -> AgentIntegrationsView {
    collect_agent_integrations_in(&home_dir(), has_pi_app())
}

fn collect_agent_integrations_in(home: &Path, pi_app_exists: bool) -> AgentIntegrationsView {
    let binary_path = resolve_devreaper_binary(home);

    let embedded_trimmed = crate::cli::EMBEDDED_SKILL_MD.trim();
    let check_skill = |path: &Path| -> (bool, bool) {
        match read_config_text(path) {
            Some(content) => (true, content.trim() == embedded_trimmed),
            None => (false, false),
        }
    };

    let agy_plugin_dir = home.join(".gemini/config/plugins/devreaper");
    let agy_skill_file = if agy_plugin_dir.join("skills/devreaper").exists() {
        agy_plugin_dir.join("skills/devreaper/SKILL.md")
    } else {
        home.join(".gemini/config/skills/devreaper/SKILL.md")
    };
    let (agy_skill, agy_up) = check_skill(&agy_skill_file);
    let agy_mcp = agy_plugin_dir.join("mcp_config.json").is_file()
        || json_has_nested_key(
            &home.join(".gemini/antigravity/mcp_config.json"),
            &["mcpServers", "devreaper"],
        );
    let agy_hook = agy_plugin_dir.join("hooks.json").is_file();

    let claude_skill_file = home.join(".claude/skills/devreaper/SKILL.md");
    let (claude_skill, claude_up) = check_skill(&claude_skill_file);
    let claude_settings_path = home.join(".claude/settings.json");
    let claude_mcp = json_has_nested_key(&home.join(".claude.json"), &["mcpServers", "devreaper"])
        || json_has_nested_key(&claude_settings_path, &["mcpServers", "devreaper"]);
    let claude_hook = json_has_claude_hook(&claude_settings_path);

    let codex_skill_file = home.join(".codex/skills/devreaper/SKILL.md");
    let (codex_skill, codex_up) = check_skill(&codex_skill_file);
    let codex_mcp = toml_has_nested_key(
        &home.join(".codex/config.toml"),
        &["mcp_servers", "devreaper"],
    );

    let cursor_skill_file = home.join(".cursor/skills/devreaper/SKILL.md");
    let (cursor_skill, cursor_up) = check_skill(&cursor_skill_file);
    let cursor_mcp =
        json_has_nested_key(&home.join(".cursor/mcp.json"), &["mcpServers", "devreaper"]);
    let cursor_hook = hooks::configured(home, "cursor", &binary_path);

    let opencode_skill_file = opencode_dir(home).join("skills/devreaper/SKILL.md");
    let (opencode_skill, opencode_up) = check_skill(&opencode_skill_file);
    let opencode_mcp = json_has_nested_key(
        &opencode_dir(home).join("opencode.json"),
        &["mcp", "devreaper"],
    );

    let pi_skill_file = pi_skill_file(home, pi_app_exists);
    let (pi_skill, pi_up) = check_skill(&pi_skill_file);

    let dsh_skill_file = dsh_dir(home).join("skills/devreaper/SKILL.md");
    let (dsh_skill, dsh_up) = check_skill(&dsh_skill_file);

    let agents_skill_file = home.join(".agents/skills/devreaper/SKILL.md");
    let (agents_skill, agents_up) = check_skill(&agents_skill_file);

    let mut items = vec![
        AgentIntegrationItem {
            id: "antigravity".into(),
            name: "Antigravity".into(),
            detected: home.join(".gemini").exists(),
            skill_installed: agy_skill,
            skill_up_to_date: agy_up,
            skill_path: agy_skill_file.display().to_string(),
            skill_short_path: shorten_home(&agy_skill_file),
            mcp_configured: agy_mcp,
            hook_configured: agy_hook,
            supports_mcp: true,
            supports_hook: true,
            managed_by_plugin: agy_plugin_dir.exists(),
        },
        AgentIntegrationItem {
            id: "claude".into(),
            name: "Claude Code".into(),
            detected: home.join(".claude").exists() || home.join(".claude.json").exists(),
            skill_installed: claude_skill,
            skill_up_to_date: claude_up,
            skill_path: claude_skill_file.display().to_string(),
            skill_short_path: shorten_home(&claude_skill_file),
            mcp_configured: claude_mcp,
            hook_configured: claude_hook,
            supports_mcp: true,
            supports_hook: true,
            managed_by_plugin: false,
        },
        AgentIntegrationItem {
            id: "codex".into(),
            name: "Codex".into(),
            detected: home.join(".codex").exists(),
            skill_installed: codex_skill,
            skill_up_to_date: codex_up,
            skill_path: codex_skill_file.display().to_string(),
            skill_short_path: shorten_home(&codex_skill_file),
            mcp_configured: codex_mcp,
            hook_configured: hooks::configured(home, "codex", &binary_path),
            supports_mcp: true,
            supports_hook: true,
            managed_by_plugin: false,
        },
        AgentIntegrationItem {
            id: "cursor".into(),
            name: "Cursor".into(),
            detected: home.join(".cursor").exists(),
            skill_installed: cursor_skill,
            skill_up_to_date: cursor_up,
            skill_path: cursor_skill_file.display().to_string(),
            skill_short_path: shorten_home(&cursor_skill_file),
            mcp_configured: cursor_mcp,
            hook_configured: cursor_hook,
            supports_mcp: true,
            supports_hook: true,
            managed_by_plugin: false,
        },
        AgentIntegrationItem {
            id: "opencode".into(),
            name: "OpenCode".into(),
            detected: opencode_dir(home).exists(),
            skill_installed: opencode_skill,
            skill_up_to_date: opencode_up,
            skill_path: opencode_skill_file.display().to_string(),
            skill_short_path: shorten_home(&opencode_skill_file),
            mcp_configured: opencode_mcp,
            hook_configured: plugins::configured(home, "opencode", &binary_path, pi_app_exists),
            supports_mcp: true,
            supports_hook: true,
            managed_by_plugin: false,
        },
        AgentIntegrationItem {
            id: "pi".into(),
            name: "Pi".into(),
            detected: is_pi_detected(home, pi_app_exists),
            skill_installed: pi_skill,
            skill_up_to_date: pi_up,
            skill_path: pi_skill_file.display().to_string(),
            skill_short_path: shorten_home(&pi_skill_file),
            mcp_configured: false,
            hook_configured: plugins::configured(home, "pi", &binary_path, pi_app_exists),
            supports_mcp: false,
            supports_hook: true,
            managed_by_plugin: false,
        },
        AgentIntegrationItem {
            id: "dsh".into(),
            name: "DeepSeek Harness".into(),
            detected: dsh_dir(home).is_dir(),
            skill_installed: dsh_skill,
            skill_up_to_date: dsh_up,
            skill_path: dsh_skill_file.display().to_string(),
            skill_short_path: shorten_home(&dsh_skill_file),
            mcp_configured: false,
            hook_configured: plugins::configured(home, "dsh", &binary_path, pi_app_exists),
            supports_mcp: false,
            supports_hook: true,
            managed_by_plugin: false,
        },
        AgentIntegrationItem {
            id: "agents".into(),
            name: "Universal (~/.agents)".into(),
            detected: home.join(".agents").exists(),
            skill_installed: agents_skill,
            skill_up_to_date: agents_up,
            skill_path: agents_skill_file.display().to_string(),
            skill_short_path: shorten_home(&agents_skill_file),
            mcp_configured: false,
            hook_configured: false,
            supports_mcp: false,
            supports_hook: false,
            managed_by_plugin: false,
        },
    ];

    let grok = grok_dir(home);
    let muse = muse_dir(home);
    for (id, name, dir, mcp_configured) in [
        ("grok", "Grok Build", &grok, grok_mcp_configured(&grok)),
        ("muse", "Muse Code", &muse, muse_mcp_configured(&muse)),
    ] {
        let skill_path = dir.join("skills/devreaper/SKILL.md");
        let (skill_installed, skill_up_to_date) = check_skill(&skill_path);
        items.push(AgentIntegrationItem {
            id: id.into(),
            name: name.into(),
            detected: dir.is_dir(),
            skill_installed,
            skill_up_to_date,
            skill_short_path: shorten_home(&skill_path),
            skill_path: skill_path.display().to_string(),
            mcp_configured,
            hook_configured: hooks::configured(home, id, &binary_path),
            supports_mcp: true,
            supports_hook: true,
            managed_by_plugin: false,
        });
    }
    items.sort_by_key(|a| (!a.detected, !a.skill_installed));
    let installed_count = items.iter().filter(|a| a.skill_installed).count();
    let detected_count = items.iter().filter(|a| a.detected).count();

    AgentIntegrationsView {
        binary_path,
        installed_count,
        detected_count,
        model_tool_count: 10,
        items,
    }
}

#[cfg(test)]
mod tests;
