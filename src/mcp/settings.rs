use super::{McpServer, app_err, resolve_request_lang};
use crate::config::{Config, is_builtin_tmp_pattern, shorten_home};
use crate::i18n::{is_zh, resolve_lang, set_lang, tr, with_lang_override};
use crate::platform::reveal_in_file_manager;
use crate::platform::service::{
    guard_status, install_guard_service, service_manager_label, uninstall_guard_service,
};
use serde_json::{Value, json};
use std::path::Path;

impl McpServer {
    pub(super) fn tool_reveal_path(&mut self, args: &Value) -> Value {
        let Some(raw) = args.get("path").and_then(|v| v.as_str()) else {
            return app_err(tr("缺少 path 参数", "Missing required parameter: path"));
        };
        let path = Path::new(raw);
        if !path.is_absolute() {
            return app_err(tr("仅支持绝对路径", "Absolute path required"));
        }
        match reveal_in_file_manager(path) {
            Ok(()) => {
                let msg = if is_zh() {
                    format!("已在文件管理器中定位：{}", shorten_home(path))
                } else {
                    format!("Revealed in file manager: {}", shorten_home(path))
                };
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": { "ok": true, "message": msg }
                })
            }
            Err(e) => app_err(&e),
        }
    }

    pub(super) fn tool_toggle_guard(&mut self, args: &Value) -> Value {
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let res = match action {
            "install" => install_guard_service().map(|_| ()),
            "uninstall" => uninstall_guard_service(),
            _ => {
                return app_err(tr(
                    "action 仅支持 install 或 uninstall",
                    "Invalid action: expected 'install' or 'uninstall'",
                ));
            }
        };
        if let Err(e) = res {
            return app_err(&e);
        }
        let gs = guard_status();
        let retention_h = Config::load().quarantine.retention_hours;
        let msg = match action {
            "install" => {
                if is_zh() {
                    format!("已启用后台防爆守卫（{retention_h}h 隔离仓到期将自动释放）")
                } else {
                    format!(
                        "Background Guard enabled ({retention_h}h Quarantine auto-expiry is now active)"
                    )
                }
            }
            _ => tr(
                "已停用并卸载后台防爆守卫",
                "Background Guard stopped and uninstalled",
            )
            .to_string(),
        };
        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": {
                "ok": true,
                "guard": {
                    "installed": gs.installed,
                    "running": gs.running,
                    "pid": gs.pid,
                    "rss_bytes": gs.rss_bytes,
                    "manager": service_manager_label(),
                },
                "message": msg
            }
        })
    }

    pub(super) fn tool_toggle_protect(&mut self, args: &Value) -> Value {
        let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let target = args
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if target.is_empty() {
            return app_err(tr("缺少 target 参数", "Missing required parameter: target"));
        }
        let desired = match args.get("action") {
            Some(Value::String(action)) if action == "add" => Some(true),
            Some(Value::String(action)) if action == "remove" => Some(false),
            None => None, // Existing shield buttons still toggle.
            _ => return app_err(tr("不支持的保护操作", "Invalid protection action")),
        };
        if desired.is_some() && kind == "tmp" && is_builtin_tmp_pattern(target) {
            return app_err(tr("这条规则由系统管理。", "This is a built-in rule."));
        }
        let mut cfg = Config::load();
        let added = match kind {
            "env" => cfg.toggle_protected_env(Path::new(target)),
            "tmp" => cfg.toggle_protected_tmp_pattern(target),
            _ => {
                return app_err(tr(
                    "kind 仅支持 env 或 tmp",
                    "Invalid kind: expected 'env' or 'tmp'",
                ));
            }
        };
        // An alias or a second window may already have set the desired state.
        // Do not persist a toggle in the opposite direction.
        if let Some(wanted) = desired
            && wanted != added
        {
            return app_err(if wanted {
                tr(
                    "这条规则已在白名单中。",
                    "This rule is already on the allowlist.",
                )
            } else {
                tr("这条规则已移除。", "This rule was already removed.")
            });
        }
        if let Err(e) = cfg.save() {
            return app_err(&e);
        }
        let msg = if is_zh() {
            if added {
                format!("已加入保护白名单：{target}")
            } else {
                format!("已移出保护白名单：{target}")
            }
        } else if added {
            format!("Added to protection allowlist: {target}")
        } else {
            format!("Removed from protection allowlist: {target}")
        };
        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": { "ok": true, "protected": added, "message": msg }
        })
    }

    pub(super) fn tool_set_language(&mut self, args: &Value) -> Value {
        let raw = args
            .get("language")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !matches!(raw, "auto" | "zh" | "en") {
            return app_err(tr(
                "language 仅支持 auto、zh 或 en",
                "Invalid language: expected 'auto', 'zh', or 'en'",
            ));
        }
        let mut cfg = Config::load();
        if let Err(e) = cfg.set_field("language", raw) {
            return app_err(&e);
        }
        if let Err(e) = cfg.save() {
            return app_err(&e);
        }
        let resolved = resolve_lang(None, &cfg.language);
        set_lang(resolved);

        // 根据目标选择展示提示文案（auto 时遵循本次请求携带的宿主 locale）
        let display_zh = match raw {
            "zh" => true,
            "en" => false,
            _ => is_zh(),
        };
        let msg = if display_zh {
            match raw {
                "auto" => {
                    "语言已设为自动跟随（面板跟随 Antigravity，终端/Hook 跟随系统）".to_string()
                }
                "zh" => "语言已设为简体中文（已同步保存到 config.toml）".to_string(),
                _ => "Language set to English (saved to config.toml)".to_string(),
            }
        } else {
            match raw {
                "auto" => "Language set to Auto (Monitor follows Antigravity; CLI/Hook follows OS)"
                    .to_string(),
                "en" => "Language set to English (saved to config.toml)".to_string(),
                _ => "语言已设为简体中文（已同步保存到 config.toml）".to_string(),
            }
        };

        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": {
                "ok": true,
                "config_language": cfg.language,
                "detected_language": resolved.code(),
                "message": msg
            }
        })
    }

    pub(super) fn tool_update_config(&mut self, args: &Value) -> Value {
        let mut pairs: Vec<(String, String)> = Vec::new();
        if let Some(map) = args.get("updates").and_then(|v| v.as_object()) {
            for (k, v) in map {
                let val_str = match v {
                    Value::String(s) => s.clone(),
                    Value::Bool(b) => b.to_string(),
                    Value::Number(n) => n.to_string(),
                    _ => {
                        return app_err(&format!(
                            "{}: {k}",
                            tr("无效的配置值类型", "Invalid value type for key")
                        ));
                    }
                };
                pairs.push((k.clone(), val_str));
            }
        } else if let Some(key) = args.get("key").and_then(|v| v.as_str()) {
            let val = args.get("value").map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            });
            let Some(val_str) = val else {
                return app_err(tr("缺少 value 参数", "Missing required parameter: value"));
            };
            pairs.push((key.to_string(), val_str));
        }

        if pairs.is_empty() {
            return app_err(tr(
                "缺少配置更新项（请传入 key/value 或 updates）",
                "No config updates provided (expected key/value or updates)",
            ));
        }

        let mut cfg = Config::load();
        let mut updated: Vec<String> = Vec::with_capacity(pairs.len());
        let mut lang_changed = false;
        for (k, v) in &pairs {
            match cfg.set_field(k, v) {
                Ok(entry) => {
                    if k == "language" {
                        lang_changed = true;
                    }
                    updated.push(entry);
                }
                Err(e) => return app_err(&e),
            }
        }

        if cfg.scan.stale_days < cfg.scan.active_days {
            return app_err(tr(
                "闲置判定天数不能小于活跃判定天数",
                "scan.stale_days cannot be smaller than scan.active_days",
            ));
        }

        if let Err(e) = cfg.save() {
            return app_err(&e);
        }
        if lang_changed {
            let resolved = resolve_lang(None, &cfg.language);
            set_lang(resolved);
        }

        let msg = if updated.len() == 1 {
            if is_zh() {
                format!("已保存设置：{}", updated[0])
            } else {
                format!("Saved setting: {}", updated[0])
            }
        } else if is_zh() {
            format!("已保存 {} 项设置到 config.toml", updated.len())
        } else {
            format!("Saved {} setting(s) to config.toml", updated.len())
        };

        json!({
            "content": [{ "type": "text", "text": msg }],
            "structuredContent": {
                "ok": true,
                "updated": updated,
                "message": msg
            }
        })
    }

    pub(super) fn tool_manage_project_root(&mut self, args: &Value) -> Value {
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let raw_path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();

        let mut cfg = Config::load();
        match action {
            "add" => match cfg.add_project_root(raw_path) {
                Ok((stored, newly_added)) => {
                    if newly_added && let Err(e) = cfg.save() {
                        return app_err(&e);
                    }
                    let msg = if newly_added {
                        if is_zh() {
                            format!("已添加额外扫描目录：{stored}")
                        } else {
                            format!("Added extra scan root: {stored}")
                        }
                    } else if is_zh() {
                        format!("目录已在扫描列表中：{stored}")
                    } else {
                        format!("Directory already in scan roots: {stored}")
                    };
                    let state = self.live_reader().sessions();
                    json!({
                        "content": [{ "type": "text", "text": msg }],
                        "structuredContent": {
                            "ok": true,
                            "added": newly_added,
                            "path": stored,
                            "message": msg,
                            "state": state
                        }
                    })
                }
                Err(e) => app_err(&e),
            },
            "remove" => {
                if raw_path.is_empty() {
                    return app_err(tr("缺少 path 参数", "Missing required parameter: path"));
                }
                let removed = cfg.remove_project_root(raw_path);
                if !removed {
                    return app_err(tr(
                        "扫描列表中未找到该目录",
                        "Directory was not found in extra scan roots",
                    ));
                }
                if let Err(e) = cfg.save() {
                    return app_err(&e);
                }
                let msg = if is_zh() {
                    format!("已移除扫描目录：{raw_path}")
                } else {
                    format!("Removed extra scan root: {raw_path}")
                };
                let state = self.live_reader().sessions();
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "structuredContent": {
                        "ok": true,
                        "removed": true,
                        "path": raw_path,
                        "message": msg,
                        "state": state
                    }
                })
            }
            _ => app_err(tr(
                "无效 action，仅支持 add 或 remove",
                "Invalid action; expected add or remove",
            )),
        }
    }
}

/// Selection is a draft. Only manage_project_root can persist it.
pub(crate) fn pick_project_root(args: &Value) -> Value {
    use crate::platform::picker::{Pick, project_root};
    with_lang_override(resolve_request_lang(args, &Config::load()), || {
        let kind = match args["kind"].as_str() {
            Some("folder") => Pick::Folder,
            Some("file") => Pick::File,
            _ => return app_err(tr("请选择文件夹或文件。", "Choose a folder or file.")),
        };
        match project_root(kind) {
            Ok(path) => json!({
                "content": [],
                "structuredContent": { "ok": true, "path": path }
            }),
            Err(message) => app_err(message),
        }
    })
}
