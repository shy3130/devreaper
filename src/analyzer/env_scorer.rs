use crate::config::Config;
use crate::domain::{EnvEntry, EnvKind, EnvStatus, ReconstructInfo, stable_path_id};
use crate::guard::history::ActivityLedger;
use crate::i18n::{is_zh, tr};
use crate::platform::disk::path_dev_id;
use crate::platform::open_files::OpenFileSnapshot;
use crate::platform::process::{ProcessSnapshot, ScheduledTaskIndex};
use crate::scanner::env_detector::RawEnv;
use crate::scanner::outputs;
use chrono::{DateTime, Utc};
use std::fs;
use std::path::{Path, PathBuf};

pub fn analyze_envs(
    raw_envs: Vec<RawEnv>,
    config: &Config,
    procs: &ProcessSnapshot,
    open_files: &OpenFileSnapshot,
    scheduled: &ScheduledTaskIndex,
    ledger: &ActivityLedger,
    now: DateTime<Utc>,
) -> Vec<EnvEntry> {
    let mut target_paths: Vec<PathBuf> = raw_envs.iter().map(|e| e.path.clone()).collect();
    target_paths.extend(
        raw_envs
            .iter()
            .filter(|e| e.kind.is_build_artifact())
            .filter_map(|e| e.project_dir.clone()),
    );
    let open_map = open_files.pids_holding_targets(&target_paths);

    let mut project_locks = std::collections::HashMap::new();
    let mut analyzed: Vec<EnvEntry> = raw_envs
        .into_iter()
        .map(|raw| {
            let mut active_pids = procs.matches_dir(&raw.path);
            if let Some(open_pids) = open_map.get(&raw.path) {
                for pid in open_pids {
                    if !active_pids.iter().any(|p| p.pid == *pid) {
                        active_pids.push(procs.hit_for_pid(*pid));
                    }
                }
            }

            let scheduled_refs = scheduled.references_dir(&raw.path);
            let broken_reason = check_broken_or_orphan(&raw);
            let build = raw.kind.is_build_artifact();
            let ide_bound = !build && raw
                .project_dir
                .as_deref()
                .is_some_and(|proj| is_bound_by_ide(proj, &raw.path));

            let project_activity = raw
                .project_dir
                .as_deref()
                .filter(|_| !build)
                .and_then(latest_project_activity);
            let env_mtime = raw.size.latest_mtime.map(DateTime::<Utc>::from);
            let ledger_seen = ledger.last_seen(&raw.path);

            let last_active_at = [project_activity, env_mtime, ledger_seen]
                .into_iter()
                .flatten()
                .max();

            let output = build.then(|| outputs::inspect(&raw.path)).flatten()
                .filter(|o| o.kind == raw.kind && raw.project_dir.as_ref() == Some(&o.project));
            let reconstruct = if let Some(o) = &output {
                ReconstructInfo { has_manifest: true, manifest_files: vec![o.marker.clone()] }
            } else {
                detect_reconstruct_info(raw.kind, raw.project_dir.as_deref())
            };

            let (status, reasons) = if config.is_protected_env(&raw.path) {
                (
                    EnvStatus::Active,
                    vec![
                        tr(
                            "已加入用户保护白名单，禁止清理（按 i 可取消保护）",
                            "Protected by user whitelist (press i to unprotect)",
                        )
                        .to_string(),
                    ],
                )
            } else if raw.kind.is_build_artifact() && active_pids.is_empty() && scheduled_refs.is_empty() {
                // Recent source edits affect the cost of rebuilding, not whether
                // an idle output directory may be proposed for quarantine.
                if output.as_ref().is_none_or(|o| !outputs::can_rebuild(&raw.path, o))
                    || crate::cleaner::validate_safe_target(&raw.path, config).is_err()
                {
                    (EnvStatus::ReadOnly, vec![tr(
                        "无法确认整个目录都能重新生成，可能包含发布文件或手动修改的内容。仅统计占用。",
                        "This directory may contain published or edited files. Its size is shown for reference only.",
                    ).into()])
                } else if let Some(project) = raw.project_dir.as_deref()
                    && *project_locks.entry((project.to_path_buf(), raw.kind)).or_insert_with(||
                        procs.build_project_busy(project, raw.kind, open_map.get(project).map_or(&[], Vec::as_slice)))
                {
                    (EnvStatus::Running, vec![tr(
                        "项目正在运行或构建，已锁定构建产物",
                        "The project is running or building. Its outputs are locked",
                    ).into()])
                } else {
                    (EnvStatus::Rebuildable, vec![tr(
                        "未检测到项目运行或构建占用。隔离后下次构建需要重新生成这些文件。",
                        "No running project or build detected. The next build will regenerate these files.",
                    ).into()])
                }
            } else if reconstruct.has_manifest == false
                && ((raw.kind == EnvKind::UvEnv && raw.name.starts_with("uv-tool:"))
                    || (raw.kind == EnvKind::Pyenv && raw.project_dir.is_none()))
            {
                (
                    EnvStatus::Active,
                    vec![tr(
                        "工具专用环境，无项目依赖清单，默认保留（仍可手动选择清理）",
                        "Tool-dedicated environment without a project manifest; kept by default (can still be selected manually)",
                    )
                    .to_string()],
                )
            } else {
                classify_env(
                    &active_pids,
                    &scheduled_refs,
                    broken_reason,
                    ide_bound,
                    last_active_at,
                    ledger_seen,
                    config,
                    now,
                )
            };

            EnvEntry {
                id: stable_path_id(&raw.path),
                kind: raw.kind,
                name: raw.name,
                dev_id: path_dev_id(&raw.path),
                path: raw.path,
                project_dir: raw.project_dir,
                size_bytes: raw.size.bytes,
                file_count: raw.size.file_count,
                status,
                reasons,
                active_pids,
                scheduled_refs,
                last_active_at,
                reconstruct,
            }
        })
        .collect();

    // A cache can be cleaned on its own. If the whole dependency directory
    // qualifies, keep only the parent. Propagate locks in both directions.
    let mut locks = std::collections::HashMap::new();
    for child in &analyzed {
        if child.kind == EnvKind::ViteBuild
            && let Some(parent) = child.path.parent().filter(|p| p.ends_with("node_modules"))
            && (child.is_locked() || config.is_protected_env(&child.path))
        {
            let status = locks
                .entry(parent.to_owned())
                .or_insert(EnvStatus::ReadOnly);
            if child.status == EnvStatus::Running {
                *status = EnvStatus::Running;
            }
        }
    }
    let mut parents = std::collections::HashMap::new();
    for e in analyzed
        .iter_mut()
        .filter(|e| e.kind == EnvKind::NodeModules)
    {
        if !e.is_locked()
            && let Some(&status) = locks.get(&e.path)
        {
            e.status = status;
            let reason = if status == EnvStatus::Running {
                tr("项目正在使用构建缓存", "The project is using a build cache")
            } else {
                tr(
                    "包含受保护或仅统计的构建缓存",
                    "Contains a protected or inventory-only build cache",
                )
            };
            e.reasons = vec![reason.into()];
        }
        parents.insert(e.path.clone(), e.status);
    }
    analyzed.retain_mut(|e| {
        if e.kind == EnvKind::ViteBuild
            && let Some(&status) = e.path.parent().and_then(|p| parents.get(p))
        {
            if status.is_cleanable_by_default() {
                return false;
            }
            if status == EnvStatus::Running && !e.is_locked() {
                e.status = EnvStatus::Running;
                e.reasons = vec![tr("项目依赖正在使用", "Project dependencies are in use").into()];
            }
        }
        true
    });

    // 默认按“可清理优先级高 -> 体积大”排序
    analyzed.sort_by(|a, b| {
        a.status
            .cmp(&b.status)
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    analyzed
}

#[allow(clippy::too_many_arguments)]
fn classify_env(
    active_pids: &[crate::domain::ProcessHit],
    scheduled_refs: &[String],
    broken_reason: Option<String>,
    ide_bound: bool,
    last_active_at: Option<DateTime<Utc>>,
    ledger_seen: Option<DateTime<Utc>>,
    config: &Config,
    now: DateTime<Utc>,
) -> (EnvStatus, Vec<String>) {
    let mut reasons = Vec::new();

    if !active_pids.is_empty() || !scheduled_refs.is_empty() {
        if !active_pids.is_empty() {
            reasons.push(if is_zh() {
                format!("检测到 {} 个运行中进程占用", active_pids.len())
            } else {
                format!("Held by {} running process(es)", active_pids.len())
            });
        }
        if !scheduled_refs.is_empty() {
            reasons.push(if is_zh() {
                format!("被后台定时任务引用 ({})", scheduled_refs.join(", "))
            } else {
                format!("Referenced by scheduled task ({})", scheduled_refs.join(", "))
            });
        }
        return (EnvStatus::Running, reasons);
    }

    if let Some(reason) = broken_reason {
        reasons.push(reason);
        return (EnvStatus::OrphanOrBroken, reasons);
    }

    let idle_days = last_active_at
        .map(|dt| (now - dt).num_days().max(0) as u64)
        .unwrap_or(999);

    if let Some(seen) = ledger_seen {
        let seen_days = (now - seen).num_days().max(0) as u64;
        if seen_days <= config.scan.active_days {
            reasons.push(if is_zh() {
                format!("守卫账本记录 {seen_days} 天前真实运行过")
            } else {
                format!("Guard ledger recorded real execution {seen_days}d ago")
            });
            return (EnvStatus::Active, reasons);
        }
    }

    if ide_bound {
        reasons.push(
            tr(
                "被项目编辑器配置 (.vscode / .idea) 绑定",
                "Bound in project IDE config (.vscode / .idea)",
            )
            .to_string(),
        );
    }

    if idle_days <= config.scan.active_days {
        reasons.push(if is_zh() {
            format!("最近活跃于 {idle_days} 天前")
        } else {
            format!("Last active {idle_days}d ago")
        });
        return (EnvStatus::Active, reasons);
    }

    if idle_days >= config.scan.stale_days && !ide_bound {
        reasons.push(if is_zh() {
            format!("已超过 {idle_days} 天无代码改动或包更新")
        } else {
            format!("No code or package changes for {idle_days}d")
        });
        return (EnvStatus::Stale, reasons);
    }

    if ide_bound {
        reasons.push(if is_zh() {
            format!("已 {idle_days} 天未变动，但仍被编辑器引用")
        } else {
            format!("Idle for {idle_days}d, but still referenced by IDE")
        });
        (EnvStatus::Active, reasons)
    } else {
        reasons.push(if is_zh() {
            format!("已 {idle_days} 天未变动（介于活跃与闲置区间）")
        } else {
            format!("Idle for {idle_days}d (between active and stale thresholds)")
        });
        (EnvStatus::Active, reasons)
    }
}

fn check_broken_or_orphan(raw: &RawEnv) -> Option<String> {
    if let Some(proj) = &raw.project_dir
        && !proj.exists()
    {
        return Some(if is_zh() {
            format!("原项目目录已不存在 ({})", proj.display())
        } else {
            format!("Source project directory no longer exists ({})", proj.display())
        });
    }

    if raw.kind.is_python() {
        let cfg_path = raw.path.join("pyvenv.cfg");
        if let Ok(content) = fs::read_to_string(&cfg_path) {
            for line in content.lines() {
                if let Some((k, v)) = line.split_once('=')
                    && k.trim() == "home"
                {
                    let base = PathBuf::from(v.trim());
                    if !base.exists() {
                        return Some(if is_zh() {
                            format!("底层 Python 解释器目录已丢失 ({})", base.display())
                        } else {
                            format!("Base Python interpreter missing ({})", base.display())
                        });
                    }
                }
            }
        }
        // 检查 bin/python 符号链接是否断裂
        for bin_name in ["python", "python3"] {
            let bin = raw.path.join("bin").join(bin_name);
            if fs::symlink_metadata(&bin).is_ok() && !bin.exists() {
                return Some(if is_zh() {
                    format!("环境内 bin/{bin_name} 软链接已断裂（解释器失效）")
                } else {
                    format!("Broken symlink bin/{bin_name} (invalid interpreter)")
                });
            }
        }
    }

    None
}

fn is_bound_by_ide(project_dir: &Path, env_path: &Path) -> bool {
    let vscode = project_dir.join(".vscode").join("settings.json");
    if let Ok(body) = fs::read_to_string(&vscode) {
        let env_str = env_path.to_string_lossy();
        if body.contains(env_str.as_ref()) || body.contains(".venv") {
            return true;
        }
    }
    let idea = project_dir.join(".idea");
    if idea.is_dir()
        && let Ok(rd) = fs::read_dir(&idea)
    {
        for item in rd.flatten() {
            let p = item.path();
            if p.extension().and_then(|e| e.to_str()) == Some("iml")
                && let Ok(body) = fs::read_to_string(&p)
                && body.contains("Python")
            {
                return true;
            }
        }
    }
    false
}

/// 快速获取项目活跃时间：优先读 .git/logs/HEAD 与顶层源码文件 mtime（无需 spawn git 进程）
fn latest_project_activity(project_dir: &Path) -> Option<DateTime<Utc>> {
    let mut latest: Option<DateTime<Utc>> = None;
    let mut push_mtime = |p: &Path| {
        if let Ok(mt) = fs::metadata(p).and_then(|m| m.modified()) {
            let dt = DateTime::<Utc>::from(mt);
            if latest.is_none_or(|cur| dt > cur) {
                latest = Some(dt);
            }
        }
    };

    push_mtime(&project_dir.join(".git/logs/HEAD"));
    push_mtime(&project_dir.join(".git/HEAD"));
    push_mtime(&project_dir.join(".git/index"));

    // 浅层扫描项目根目录及 1 层子目录源码文件修改时间
    if let Ok(rd) = fs::read_dir(project_dir) {
        for item in rd.flatten() {
            let name = item.file_name();
            let s = name.to_string_lossy();
            if matches!(
                s.as_ref(),
                ".git"
                    | ".venv"
                    | "venv"
                    | "node_modules"
                    | "target"
                    | "build"
                    | ".next"
                    | ".nuxt"
                    | ".svelte-kit"
                    | "Pods"
                    | "vendor"
            ) {
                continue;
            }
            let p = item.path();
            push_mtime(&p);
            if p.is_dir()
                && let Ok(sub) = fs::read_dir(&p)
            {
                for sub_item in sub.flatten().take(40) {
                    push_mtime(&sub_item.path());
                }
            }
        }
    }

    latest
}

fn detect_reconstruct_info(kind: EnvKind, project_dir: Option<&Path>) -> ReconstructInfo {
    let Some(dir) = project_dir else {
        return ReconstructInfo {
            has_manifest: false,
            manifest_files: Vec::new(),
        };
    };

    let candidates: &[&str] = match kind {
        EnvKind::PythonVenv
        | EnvKind::Conda
        | EnvKind::Poetry
        | EnvKind::UvEnv
        | EnvKind::Pyenv => &[
            "pyproject.toml",
            "uv.lock",
            "requirements.txt",
            "environment.yml",
            "environment.yaml",
            "Pipfile",
            "poetry.lock",
        ],
        EnvKind::NodeModules => &[
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "bun.lock",
            "bun.lockb",
            "package.json",
        ],
        EnvKind::CocoaPods => &["Podfile", "Podfile.lock"],
        EnvKind::PhpVendor => &["composer.json", "composer.lock"],
        EnvKind::RubyBundle => &["Gemfile", "Gemfile.lock"],
        // outputs::inspect supplies the exact marker for each build.
        _ => &[],
    };

    let found: Vec<String> = candidates
        .iter()
        .filter(|name| dir.join(name).is_file())
        .map(|s| (*s).to_string())
        .collect();

    ReconstructInfo {
        has_manifest: !found.is_empty(),
        manifest_files: found,
    }
}
