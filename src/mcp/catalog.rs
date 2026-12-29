use super::MONITOR_URI;
use serde_json::{Value, json};

/// The desktop plugin can coexist with the normal MCP integration. Keep its
/// entire tool list app-only, including the two archive calls shared with agents.
pub(super) fn panel_tools() -> Vec<Value> {
    let Value::Array(mut tools) = tool_definitions() else {
        unreachable!("tool catalog is an array");
    };
    tools.retain_mut(|tool| {
        let name = tool["name"].as_str().unwrap_or_default();
        if name == "open_monitor" {
            tool["title"] = json!("DevReaper");
            tool["description"] = json!("Open the local DevReaper dashboard for projects, listening ports and disk usage.");
            tool["annotations"] = json!({
                "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false
            });
            tool["_meta"] = json!({
                "ui": { "resourceUri": MONITOR_URI },
                "openai/ui": { "entrypoints": [{"type": "global"}, {"type": "thread"}] }
            });
            // Reuse the self-contained app icon without making network requests.
            if let Some((_, rest)) = super::EMBEDDED_MONITOR_HTML.split_once("href=\"data:image/svg+xml,")
                && let Some((icon, _)) = rest.split_once('"')
            {
                tool["icons"] = json!([{
                    "src": format!("data:image/svg+xml,{}", icon.replace(' ', "%20")),
                    "mimeType": "image/svg+xml",
                    "sizes": ["any"]
                }]);
            }
        } else if !matches!(name, "archive_search" | "archive_create") {
            return tool["_meta"]["ui"]["visibility"] == json!(["app"]);
        }
        tool["_meta"]["ui"]["visibility"] = json!(["app"]);
        true
    });
    tools
}

pub(super) fn tool_definitions() -> Value {
    let mut tools = match json!([
        {
            "name": "open_monitor",
            "title": "DevReaper Monitor",
            "description": "Open the real-time devreaper monitor panel showing per-project virtual environments, tracked session temp directories, disk free space, and the Quarantine vault.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace": {
                        "type": "string",
                        "description": "Optional workspace path filter"
                    }
                }
            },
            "_meta": {
                "ui": {
                    "resourceUri": MONITOR_URI
                },
                "com.google.antigravity/ui": {
                    "entrypoints": [
                        { "type": "aux_pane", "title": "DevReaper Monitor" },
                        { "type": "global", "title": "DevReaper Monitor" }
                    ]
                }
            }
        },
        {
            "name": "get_live_state",
            "title": "Get Live devreaper State",
            "description": "Fetch live session envs, temp directory sizes, disk status, and quarantine vault for the Monitor UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace": { "type": "string" },
                    "refresh_session_sizes": { "type": "boolean", "default": false },
                    "include_ports": { "type": "boolean", "default": false, "description": "Include local TCP listeners with process and project paths for the Ports view." },
                    "include_resources": { "type": "boolean", "default": false, "description": "Sample live memory, CPU power where available and uptime. Project processes are included only with session details." },
                    "include_sessions": { "type": "boolean", "default": true, "description": "Set false to omit file details and full size scans. session_count includes all ledgers. usage_session_count and usage_project_count count conversations and project roots with current disk usage or measured growth." }
                }
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "open_local_port",
            "title": "Open a local listening port in the browser",
            "description": "Verify the selected local TCP binding and its owning process before asking the default browser to open it over HTTP.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                    "pid": { "type": "integer", "minimum": 1 },
                    "address": { "type": "string", "enum": ["127.0.0.1", "0.0.0.0", "::1", "::"] },
                    "started_at": { "type": "integer", "minimum": 1 },
                    "locale": { "type": "string" }
                },
                "required": ["port", "pid", "address", "started_at"],
                "additionalProperties": false
            },
            "_meta": { "ui": { "visibility": ["app"] } }
        },
        {
            "name": "stop_project_port",
            "title": "Stop a project listener",
            "description": "Preview one project process and its TCP listeners. Confirm only after the user reviews and accepts this specific stop request.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["preview", "confirm"] },
                    "pid": { "type": "integer", "minimum": 2, "maximum": 2147483647 },
                    "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                    "started_at": { "type": "integer", "minimum": 1 },
                    "confirmation_id": { "type": "string" },
                    "locale": { "type": "string" }
                },
                "required": ["action", "pid", "port", "started_at"],
                "additionalProperties": false
            },
            "_meta": { "ui": { "visibility": ["app"] } }
        },
        {
            "name": "quarantine_temp",
            "title": "Quarantine Tracked Temp Item",
            "description": "Safely move a tracked temporary directory/file into reversible Quarantine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_key": { "type": "string", "description": "Limit this action to the reviewed volume from get_live_state." },
                    "path": { "type": "string" },
                    "apply": { "type": "boolean" },
                    "locale": { "type": "string" }
                },
                "required": ["path"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "purge_temp",
            "title": "Permanently Delete Tracked Temp Item",
            "description": "Immediately and permanently delete a tracked temporary directory/file to free disk space (requires apply=true and confirm_permanent=true after double confirmation).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_key": { "type": "string", "description": "Limit this action to the reviewed volume from get_live_state." },
                    "path": { "type": "string" },
                    "apply": { "type": "boolean" },
                    "confirm_permanent": { "type": "boolean" },
                    "locale": { "type": "string" }
                },
                "required": ["path"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "restore_quarantine",
            "title": "Restore Quarantined Items",
            "description": "Restore one item by id or selected items by full ID and reviewed volume. Occupied paths are skipped.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_key": { "type": "string", "description": "Limit this action to the reviewed volume from get_live_state." },
                    "id": { "type": "string" },
                    "items": {
                        "type": "array", "minItems": 1, "uniqueItems": true,
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string", "minLength": 1 },
                                "volume_key": { "type": "string", "minLength": 1 }
                            },
                            "required": ["id", "volume_key"]
                        }
                    },
                    "locale": { "type": "string" }
                },
                "oneOf": [{ "required": ["id"] }, { "required": ["items"] }]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "purge_quarantine",
            "title": "Permanently Purge Quarantined Item(s)",
            "description": "Permanently purge a confirmed item or all reviewed items. For all=true, pass expected_ids from the displayed vault. Requires confirm_permanent=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_key": { "type": "string", "description": "Limit this action to the reviewed volume from get_live_state." },
                    "id": { "type": "string" },
                    "all": { "type": "boolean" },
                    "expected_ids": { "type": "array", "items": { "type": "string" } },
                    "confirm_permanent": { "type": "boolean" },
                    "locale": { "type": "string" }
                }
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "toggle_protect",
            "title": "Toggle Whitelist Protection",
            "description": "Add or remove an env path or temp pattern from devreaper's protection whitelist.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["env", "tmp"] },
                    "target": { "type": "string" },
                    "action": { "type": "string", "enum": ["add", "remove"], "description": "Omit to toggle an existing shield." },
                    "locale": { "type": "string" }
                },
                "required": ["kind", "target"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "set_language",
            "title": "Set devreaper Language",
            "description": "Persist UI/CLI/Hook language preference (auto | zh | en) to ~/.config/devreaper/config.toml.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "language": { "type": "string", "enum": ["auto", "zh", "en"] },
                    "locale": { "type": "string" }
                },
                "required": ["language"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "get_host_scan",
            "title": "Run Full Host Scan",
            "description": "Scan all host /tmp entries, project environments/build artifacts, and developer caches using shared mtime cache.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "locale": { "type": "string" },
                    "prefer_snapshot": { "type": "boolean", "default": false, "description": "On page load, return the last matching scan. After 30 seconds refresh_required marks a read-only preview that must be revalidated." }
                }
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "quarantine_env",
            "title": "Quarantine Project Environment",
            "description": "Safely move a recognized virtual environment or rebuildable build directory into reversible Quarantine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_key": { "type": "string", "description": "Limit this action to the reviewed volume from get_live_state." },
                    "path": { "type": "string" },
                    "paths": { "type":"array", "minItems":1, "maxItems":32, "items":{"type":"string"}, "description":"Exact build output paths from the confirmed selection. Reversible only." },
                    "apply": { "type": "boolean" },
                    "locale": { "type": "string" }
                },
                "oneOf": [{"required":["path"]},{"required":["paths"]}]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "purge_env",
            "title": "Permanently Delete Project Environment",
            "description": "Immediately and permanently delete a recognized virtual environment or rebuildable build directory (requires apply=true and confirm_permanent=true).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_key": { "type": "string", "description": "Limit this action to the reviewed volume from get_live_state." },
                    "path": { "type": "string" },
                    "apply": { "type": "boolean" },
                    "confirm_permanent": { "type": "boolean" },
                    "locale": { "type": "string" }
                },
                "required": ["path"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "clean_cache",
            "title": "Clean Developer Package Cache",
            "description": "Run the official cleanup command for one cache and measure the change in eligible bytes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume_key": { "type": "string", "description": "Limit this action to the reviewed volume from get_live_state." },
                    "id": { "type": "string" },
                    "locale": { "type": "string" }
                },
                "required": ["id"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "reveal_path",
            "title": "Reveal Path in File Manager",
            "description": "Highlight an existing local file or directory in Finder / file manager.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "locale": { "type": "string" }
                },
                "required": ["path"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "toggle_guard",
            "title": "Install or Uninstall Background Guard",
            "description": "Enable or disable the lightweight background disk guard daemon (launchd / systemd).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["install", "uninstall"] },
                    "locale": { "type": "string" }
                },
                "required": ["action"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "update_config",
            "title": "Update DevReaper Configuration",
            "description": "Validate and persist one or more configuration fields (e.g. quarantine.retention_hours, guard.tmp_max_gb) to ~/.config/devreaper/config.toml.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string" },
                    "value": {},
                    "updates": { "type": "object" },
                    "locale": { "type": "string" }
                }
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "pick_project_root",
            "title": "Choose a Scan Folder",
            "description": "Open a local system dialog. Return the chosen folder or a file's parent directory, or null on cancellation. Does not save settings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["folder", "file"] },
                    "locale": { "type": "string" }
                },
                "required": ["kind"]
            },
            "_meta": { "ui": { "visibility": ["app"] } }
        },
        {
            "name": "manage_project_root",
            "title": "Add or Remove Extra Project Scan Root",
            "description": "Add or remove an extra project scan directory (such as an external SSD volume or custom workspace) in scan.project_roots and persist to ~/.config/devreaper/config.toml.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["add", "remove"] },
                    "path": { "type": "string" },
                    "locale": { "type": "string" }
                },
                "required": ["action", "path"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        }
    ]) {
        Value::Array(items) => items,
        _ => unreachable!(),
    };
    if let Value::Array(mut rest) = json!([
        {
            "name": "check_budget",
            "title": "Check Disk, Temp & Env Budget",
            "description": "Read-only pre-flight health check of disk free space, temp dir usage, quarantine vault, and optional virtual env count limits.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "fast": { "type": "boolean", "description": "Skip temp/env scan for <5ms disk + quarantine check" },
                    "with_envs": { "type": "boolean", "description": "Also evaluate stale/orphan env soft caps" },
                    "min_free_gb": { "type": "number", "description": "Optional override for low-disk alert threshold in GiB" },
                    "max_tmp_gb": { "type": "number", "description": "Optional override for temp budget in GiB" }
                }
            }
        },
        {
            "name": "scan_host",
            "title": "Compact Host or Workspace Storage Scan",
            "description": "Read-only audit of temp groups, environments, builds and developer caches. Use env_total_bytes to avoid counting nested Vite caches twice. Use cleanable_bytes for cache savings. On-demand caches and shared repositories count only toward occupancy.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "enum": ["all", "tmp", "envs", "caches", "workspace"], "default": "all" },
                    "cache_filter": { "type": "string", "enum": ["all", "cleanable", "read-only"], "default": "all" },
                    "workspace": { "type": "string", "description": "Optional workspace path to scope env scanning" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 15 }
                }
            }
        },
        {
            "name": "env_advise",
            "title": "Pre-Flight Workspace Environment Advisor",
            "description": "Check this workspace before heavy jobs. Inspect existing virtualenvs, Git worktree duplicates, reuse options, the managed task budget and previous task archive IDs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace": { "type": "string", "description": "Workspace directory path to analyze" }
                }
            }
        },
        {
            "name": "preview_clean",
            "title": "Preview Safe Cleanup Plan (Dry-Run)",
            "description": "Dry-run preview of reclaimable temp directories or stale/orphan environments and idle rebuildable outputs. Returns exact byte counts and a confirm_token for quarantine_apply after user confirmation.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "enum": ["tmp", "envs"], "default": "tmp" },
                    "only": { "type": "array", "items": { "type": "string" }, "description": "Optional name/prefix/path substrings to filter targets" },
                    "status": { "type": "string", "enum": ["orphan", "stale", "rebuildable", "orphan,stale", "orphan,rebuildable", "stale,rebuildable", "orphan,stale,rebuildable"], "default": "orphan,stale,rebuildable" }
                }
            }
        },
        {
            "name": "quarantine_apply",
            "title": "Execute Previewed Plan into Reversible Quarantine",
            "description": "Move previously previewed targets into reversible Quarantine using the confirm_token returned by preview_clean or archive_create. NEVER deletes permanently; call ONLY after explicit user confirmation.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "confirm_token": { "type": "string", "description": "Token returned by preview_clean or archive_create" }
                },
                "required": ["confirm_token"]
            }
        },
        {
            "name": "quarantine_vault",
            "title": "List or Restore Reversible Quarantine Items",
            "description": "Inspect items currently held in delayed reversible Quarantine or restore them back to their original paths.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "restore"], "default": "list" },
                    "id": { "type": "string", "description": "Quarantine record ID (or prefix) when restoring a single item" },
                    "all": { "type": "boolean", "description": "Set true to restore all quarantined items" }
                }
            }
        },
        {
            "name": "archive_search",
            "title": "Search or Read Experiment Archives",
            "description": "Search past experiment archives by keyword across ARCHIVE.md, notes, and filenames, or read a specific archive by id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Keyword(s) to search across archives (omit to list newest)" },
                    "id": { "type": "string", "description": "Exact archive ID or prefix to read its full ARCHIVE.md" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 30, "default": 10 }
                }
            }
        },
        {
            "name": "archive_create",
            "title": "Archive Experiment Results Before Reaping",
            "description": "Deterministically preserve small artifacts (<=5 MiB), top-20 file inventory, Git commit, and structured summary into an archive, optionally returning a confirm_token to quarantine the large source dirs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Short experiment or task name" },
                    "from": { "type": "array", "items": { "type": "string" }, "description": "One or more source directories/files to archive" },
                    "summary_markdown": { "type": "string", "description": "Structured markdown summary (conclusions, metrics, pitfalls, reproduction recipe)" },
                    "note": { "type": "string", "description": "Optional one-line note" },
                    "out_dir": { "type": "string", "description": "Optional custom output directory" },
                    "max_copy_mb": { "type": "integer", "minimum": 1, "maximum": 50, "default": 5 },
                    "preview_reap": { "type": "boolean", "default": true, "description": "Generate a reversible Quarantine preview token for archived sources" }
                },
                "required": ["name", "from"]
            }
        },
        {
            "name": "clean_cache_safe",
            "title": "Clean Developer Package Cache Safely",
            "description": "Run one official cache cleanup after user confirmation. Reports measured before_bytes, after_bytes and freed_bytes. A successful command may free zero bytes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Cache ID from scan_host or unique name (e.g. pnpm, go-build, go-mod, conda). Only entries with cleanable=true." }
                },
                "required": ["name"]
            }
        },
        {
            "name": "list_ports",
            "title": "List Local TCP Listening Ports",
            "description": "Read-only snapshot of local TCP listeners grouped by process and port, with working directories and project roots (never returns process command-line arguments). Use before starting a dev server to reuse existing servers or spot duplicate project listeners.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace": { "type": "string", "description": "Optional directory path to filter listeners working inside it" },
                    "port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "Optional TCP port filter" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 50 }
                }
            }
        },
        {
            "name": "list_worktrees",
            "title": "Audit Linked Git Worktrees",
            "description": "Read-only audit of linked Git worktrees across repositories or one workspace. Reports branch, dirty/merged status, active process locks, local .env and Git-ignored file protection, total bytes, and embedded env/build sizes. Never removes files.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace": { "type": "string", "description": "Optional workspace path to audit only that repository's linked worktrees" },
                    "stale_days": { "type": "integer", "minimum": 1, "maximum": 365, "default": 14 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 30 }
                }
            }
        },
        {
            "name": "inspect_storage",
            "title": "Inspect Heavy Local AI Model & Container Footprint",
            "description": "Strictly read-only footprint audit of local AI model stores (HuggingFace, Ollama, LM Studio, ModelScope, PyTorch), Playwright browsers, and container/VM disks (OrbStack, Docker, Colima) using allocated disk blocks. Docker CLI probing runs only when include_docker=true.",
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "min_mb": { "type": "integer", "minimum": 0, "maximum": 102400, "default": 10 },
                    "include_docker": { "type": "boolean", "default": false, "description": "Set true to explicitly probe `docker system df` (read-only, 3s timeout)" }
                }
            }
        },
        {
            "name": "install_agent_skill",
            "title": "Install or Update DevReaper Agent Skill",
            "description": "Install or refresh DevReaper's built-in SKILL.md into one or all detected local AI agent skill directories.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "enum": ["all", "antigravity", "claude", "codex", "cursor", "grok", "muse", "pi", "opencode", "dsh", "agents"]
                    },
                    "locale": { "type": "string" }
                },
                "required": ["target"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "setup_agent",
            "title": "One-Click Configure Agent Skill, MCP & Hooks",
            "description": "Safely merge or remove DevReaper Skill, MCP server, and Hook configs for local AI agents with automatic backup.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "enum": ["all", "antigravity", "claude", "codex", "cursor", "grok", "muse", "pi", "opencode", "dsh", "agents"]
                    },
                    "action": { "type": "string", "enum": ["install", "uninstall"] },
                    "skill": { "type": "boolean" },
                    "mcp": { "type": "boolean" },
                    "hooks": { "type": "boolean" },
                    "dry_run": { "type": "boolean" },
                    "locale": { "type": "string" }
                },
                "required": ["target"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "get_skill_markdown",
            "title": "Get Built-in Universal Agent Skill Markdown",
            "description": "Return the built-in SKILL.md content so the UI can copy it directly for any custom AI agent.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "get_worktrees",
            "title": "Audit Linked Git Worktrees (UI)",
            "description": "Scan linked Git worktrees across configured roots and return status, protection reasons, and embedded env sizes for the Console UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "stale_days": { "type": "integer", "minimum": 1, "maximum": 365 },
                    "locale": { "type": "string" }
                }
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "clean_worktrees",
            "title": "Preview or Execute Safe Worktree Cleanup (UI)",
            "description": "Preview or confirm cleanup of merged or prunable Git worktrees. Rechecks ignored local files before removal. Recognized build outputs and dependencies may be removed with the worktree. Never uses --force.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["preview", "confirm"] },
                    "only": { "type": "array", "items": { "type": "string" } },
                    "confirmation_id": { "type": "string" },
                    "locale": { "type": "string" }
                },
                "required": ["action"]
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        },
        {
            "name": "get_heavy_storage",
            "title": "Inspect Heavy Local Storage Footprint (UI)",
            "description": "Read-only allocated-block footprint of local AI models, Playwright browsers, and container/VM disks. Probing Docker runs only when include_docker=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "min_mb": { "type": "integer", "minimum": 0, "maximum": 102400 },
                    "include_docker": { "type": "boolean" },
                    "locale": { "type": "string" }
                }
            },
            "_meta": {
                "ui": { "visibility": ["app"] }
            }
        }
    ]) {
        tools.append(&mut rest);
    }
    Value::Array(tools)
}

pub(super) fn prompt_definitions() -> Value {
    json!([
        {
            "name": "managed_experiment",
            "description": "Reuse a project environment and archive the results of a foreground experiment in a private task directory.",
            "arguments": []
        },
        {
            "name": "audit_and_clean",
            "description": "Run a safe disk/temp/env audit, present a Dry-Run cleanup plan, and move confirmed targets into reversible Quarantine.",
            "arguments": [
                { "name": "workspace", "description": "Optional workspace path", "required": false }
            ]
        },
        {
            "name": "archive_before_reap",
            "description": "Preserve conclusions, parameters, plots, and reproduction recipe from a large experiment temp directory before quarantining it.",
            "arguments": [
                { "name": "source_dir", "description": "Temp/experiment directory to archive", "required": true },
                { "name": "name", "description": "Short experiment name", "required": false }
            ]
        },
        {
            "name": "preflight_env_check",
            "description": "Check existing project envs, sibling git worktree duplicates, and disk headroom before installing packages or creating a venv.",
            "arguments": [
                { "name": "workspace", "description": "Target workspace directory", "required": false }
            ]
        }
    ])
}

pub(super) fn build_prompt_response(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "managed_experiment" => Ok(json!({
            "description": "Managed experiment",
            "messages": [{"role":"user", "content":{"type":"text",
                "text":"For the experiment I requested, check env_advise and check_budget first. Review recent results and reuse a compatible environment. Follow managed_run.archive_policy. For an agent-selected job use devreaper task run --auto once. Choose --archive for reusable findings or --scratch-only for verified disposable scratch. If uncertain or archiving is off, retain the folder. Use TMPDIR for disposable files and DEVREAPER_RESULTS_DIR for small results. Keep datasets and checkpoints outside. Report any archive, restore ID or retained folder. Do not clean other files."
            }}]
        })),
        "audit_and_clean" => {
            let ws = args
                .get("workspace")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|w| format!(" Focus on workspace `{w}` when relevant."))
                .unwrap_or_default();
            Ok(json!({
                "description": "Safe DevReaper disk & environment audit workflow",
                "messages": [
                    {
                        "role": "user",
                        "content": {
                            "type": "text",
                            "text": format!("Audit my machine storage with DevReaper.{ws} Follow this strict safe workflow:\n1. Call `check_budget` with `with_envs: true` and `scan_host`.\n2. Summarize disk free space, top temp groups, stale/orphan environments, and cleanable caches.\n3. Call `preview_clean` for safe reclaimable targets and present the exact item count and bytes to me.\n4. Wait for my explicit confirmation before calling `quarantine_apply` with the confirm_token. Never delete permanently.")
                        }
                    }
                ]
            }))
        }
        "archive_before_reap" => {
            let src = args
                .get("source_dir")
                .and_then(|v| v.as_str())
                .unwrap_or("<temp-dir>");
            let exp_name = args
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("experiment-run");
            Ok(json!({
                "description": "Archive experiment results before releasing temporary outputs",
                "messages": [
                    {
                        "role": "user",
                        "content": {
                            "type": "text",
                            "text": format!("Archive the experiment outputs in `{src}` under name `{exp_name}` before cleaning:\n1. Inspect key results in `{src}` and draft a 5-section summary (Objective & Conclusion, Parameters & Metrics, Rejected Approaches/Pitfalls, Exact Reproduction Recipe, Protected Raw Assets).\n2. Call `archive_create` with `from: [\"{src}\"]`, `name: \"{exp_name}\"`, `summary_markdown`, and `preview_reap: true`.\n3. Report the saved archive path, preserved files, and the Quarantine preview size, then wait for my confirmation before calling `quarantine_apply`.")
                        }
                    }
                ]
            }))
        }
        "preflight_env_check" => {
            let ws = args
                .get("workspace")
                .and_then(|v| v.as_str())
                .unwrap_or(".");
            Ok(json!({
                "description": "Pre-flight check before creating virtual environments or installing dependencies",
                "messages": [
                    {
                        "role": "user",
                        "content": {
                            "type": "text",
                            "text": format!("Before creating any virtual environment or installing heavy dependencies in `{ws}`, call `env_advise(workspace=\"{ws}\")` and `check_budget(fast=true)`. Reuse existing compatible environments or shared worktree caches (`CARGO_TARGET_DIR`, `uv`, `pnpm`) wherever possible.")
                        }
                    }
                ]
            }))
        }
        other => Err(format!("Unknown prompt: {other}")),
    }
}
