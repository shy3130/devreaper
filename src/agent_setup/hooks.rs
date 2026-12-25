use super::*;

type Event = (&'static str, Option<&'static str>);

fn events(agent: &str) -> &'static [Event] {
    const GROK: &str = "^(run_terminal_command|run_terminal_cmd|search_replace|write_file|edit_file|Bash|Write|Edit|MultiEdit)$";
    const MUSE: &str = "bash|powershell|shell|write_file|edit_file|Bash|Edit|Write|MultiEdit";
    match agent {
        "codex" => &[
            ("SessionStart", None),
            ("PreToolUse", Some("^(Bash|exec_command|shell)$")),
            ("PostToolUse", Some("^(Bash|exec_command|shell|apply_patch)$")),
        ],
        "cursor" => &[
            ("sessionStart", None),
            ("beforeShellExecution", None),
            ("afterShellExecution", None),
            ("afterFileEdit", None),
        ],
        "grok" => &[
            ("SessionStart", None),
            ("PreToolUse", Some(GROK)),
            ("PostToolUse", Some(GROK)),
            ("PostToolUseFailure", Some(GROK)),
        ],
        "muse" => &[
            ("SessionStart", None),
            ("PreToolUse", Some(MUSE)),
            ("PostToolUse", Some(MUSE)),
            ("PostToolUseFailure", Some(MUSE)),
        ],
        _ => unreachable!("only supported hook targets"),
    }
}

fn hook_path(home: &Path, agent: &str) -> PathBuf {
    match agent {
        "codex" => override_dir(home, "CODEX_HOME")
            .unwrap_or_else(|| home.join(".codex"))
            .join("hooks.json"),
        "cursor" => home.join(".cursor/hooks.json"),
        "grok" => grok_dir(home).join("hooks/devreaper.json"),
        "muse" => muse_dir(home).join("settings.json"),
        _ => unreachable!("only supported hook targets"),
    }
}

fn hook_command(binary: &str, agent: &str) -> String {
    #[cfg(unix)]
    let binary = binary
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!("\"{binary}\" hook --format {agent}")
}

pub(crate) fn configured(home: &Path, agent: &str, binary: &str) -> bool {
    let Ok(root) = read_json_object(&hook_path(home, agent)) else {
        return false;
    };
    let Some(hooks) = root.get("hooks") else {
        return false;
    };
    let command = hook_command(binary, agent);
    events(agent).iter().all(|&(event, matcher)| {
        hooks[event].as_array().is_some_and(|groups| {
            groups.iter().any(|g| {
                if agent == "cursor" {
                    return g["command"] == command
                        && g.get("matcher").is_none()
                        && g["enabled"] != false;
                }
                g["matcher"].as_str() == matcher
                    && g["hooks"].as_array().is_some_and(|handlers| {
                        handlers
                            .iter()
                            .any(|h| h["type"] == "command" && h["command"] == command)
                    })
            })
        })
    })
}

fn owned(handler: &Value, command: &str, agent: &str) -> bool {
    if handler["type"] != "command" && !(agent == "cursor" && handler.get("type").is_none()) {
        return false;
    }
    let Some(cmd) = handler["command"].as_str() else {
        return false;
    };
    // Match only our standalone handler, including after a binary relocation.
    // A user's script mentioning devreaper or a sibling handler is not ours.
    cmd == command
        || cmd
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix(&format!("\" hook --format {agent}")))
            .is_some_and(|s| {
                !s.contains('"')
                    && matches!(
                        Path::new(s).file_name().and_then(|s| s.to_str()),
                        Some("devreaper" | "devreaper.exe")
                    )
            })
}

fn merge(
    root: &mut Map<String, Value>,
    agent: &str,
    binary: &str,
    uninstall: bool,
) -> Result<(), String> {
    if uninstall && !root.contains_key("hooks") {
        return Ok(());
    }
    if !uninstall {
        match agent {
            "cursor" => {
                root.entry("version").or_insert(json!(1));
            }
            "muse" => {
                root.entry("schema_version").or_insert(json!(1));
            }
            _ => {}
        }
    }
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| {
            msg(
                "hooks 必须是对象，未修改文件",
                "Expected a hooks object. File unchanged.",
            )
        })?;
    let command = hook_command(binary, agent);
    for &(event, matcher) in events(agent) {
        if uninstall && !hooks.contains_key(event) {
            continue;
        }
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| format!("hooks.{event} must be an array"))?;
        if agent == "cursor" {
            groups.retain(|entry| !owned(entry, &command, agent));
            if !uninstall {
                groups.push(json!({"command":command}));
            }
            continue;
        }
        // Keep the index of an existing group stable. Moving other entries can
        // invalidate their Codex trust decisions.
        let mut installed = false;
        let mut group = json!({"hooks": [{"type":"command", "command":command, "timeout":5}]});
        if let Some(pattern) = matcher {
            group["matcher"] = json!(pattern);
        }
        groups.retain_mut(|current| {
            let Some(handlers) = current.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let len = handlers.len();
            handlers.retain(|h| !owned(h, &command, agent));
            if len == handlers.len() || !handlers.is_empty() {
                return true;
            }
            if uninstall || installed {
                return false;
            }
            *current = group.clone();
            installed = true;
            true
        });
        if !uninstall && !installed {
            groups.push(group);
        }
    }
    Ok(())
}

pub(crate) fn setup(
    home: &Path,
    agent: &str,
    binary: &str,
    dry_run: bool,
    uninstall: bool,
) -> SetupChangeItem {
    let path = hook_path(home, agent);
    let report = |status: &str, detail: String| SetupChangeItem {
        agent: agent.into(),
        component: "hooks".into(),
        path: path.display().to_string(),
        short_path: shorten_home(&path),
        status: status.into(),
        detail,
    };
    let mut root = match read_json_object(&path) {
        Ok(root) => root,
        Err(e) => return report("error", e),
    };
    let original = root.clone();
    if let Err(e) = merge(&mut root, agent, binary, uninstall) {
        return report("error", e);
    }
    let review = if agent == "codex" {
        msg(
            "请在 Codex 的 Hooks 设置或 CLI 的 /hooks 中检查并信任 DevReaper 的三个事件。",
            "Review and trust the three DevReaper hooks in Codex settings or /hooks in the CLI.",
        )
    } else {
        msg(
            "已配置追踪，请在客户端开启新会话验证。",
            "Hooks configured. Verify in a new session.",
        )
    };
    if root == original {
        return report(
            "unchanged",
            if uninstall {
                msg("未配置 DevReaper Hook", "No DevReaper hooks configured")
            } else {
                review
            },
        );
    }
    if dry_run {
        if uninstall {
            return report(
                "would_remove",
                msg(
                    "将移除 DevReaper 的追踪事件",
                    "Would remove DevReaper hooks",
                ),
            );
        }
        return report(
            "would_update",
            format!(
                "{} {}",
                msg("将配置", "Would configure"),
                events(agent)
                    .iter()
                    .map(|(name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    let mut result = finish_json_write(&path, agent, "hooks", &Value::Object(root), uninstall);
    if result.status == "updated" {
        result.detail = review;
    }
    result
}
