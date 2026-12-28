//! Git worktree discovery, safety inspection and deterministic cleanup.
//!
//! Only linked worktrees are ever candidates for cleanup; main checkouts are
//! never targeted. Cleanup refuses dirty, locked, in-use, whitelisted,
//! `.env`-bearing or unmerged worktrees and invokes `git worktree remove`
//! without `--force` so Git itself enforces a second safety barrier.

use crate::cleaner::audit::append_audit;
use crate::cleaner::safety::{EXTERNAL_VAULT, in_quarantine, validate_safe_target};
use crate::config::{Config, home_dir, shorten_home};
use crate::domain::{AuditAction, AuditRecord, CleanMode, format_bytes};
use crate::i18n::{is_zh, tr};
use crate::platform::open_files::OpenFileSnapshot;
use crate::platform::process::ProcessSnapshot;
use crate::platform::{normalize_for_match, path_is_inside};
use crate::scanner::size::measure_path;
use crate::session::ledger::scan_workspace_envs_shallow;
use chrono::Utc;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const GIT_QUERY_TIMEOUT: Duration = Duration::from_secs(4);
const GIT_REMOVE_TIMEOUT: Duration = Duration::from_secs(60);

const WALK_PRUNE_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".venv",
    "venv",
    "__pycache__",
    ".cache",
    ".cargo",
    ".rustup",
    ".Trash",
    "Library",
    "Pods",
    ".gradle",
    ".m2",
    ".dart_tool",
    ".build",
    "DerivedData",
    "vendor",
];

const HOME_ROOT_SKIP: &[&str] = &[
    "Library",
    "Applications",
    "Movies",
    "Music",
    "Pictures",
    "Downloads",
    "Public",
    "OrbStack",
    "go",
    "AppData",
    "OneDrive",
    "Videos",
    "Contacts",
    "Favorites",
    "Links",
    "Saved Games",
    "Searches",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeStatus {
    Prunable,
    Merged,
    Active,
    StaleUnmerged,
    Protected,
}

impl WorktreeStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Prunable => tr("已失效(可修剪)", "prunable"),
            Self::Merged => tr("已合并(可回收)", "merged"),
            Self::Active => tr("活跃/未合并", "active"),
            Self::StaleUnmerged => tr("闲置未合并(需核对)", "stale_unmerged"),
            Self::Protected => tr("受保护", "protected"),
        }
    }

    pub fn is_cleanable_by_default(self) -> bool {
        matches!(self, Self::Prunable | Self::Merged)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeEmbeddedEnv {
    pub name: String,
    pub kind: String,
    pub path: PathBuf,
    pub short_path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeEntry {
    pub main_repo: PathBuf,
    pub main_repo_short: String,
    pub repo_name: String,
    pub name: String,
    pub path: PathBuf,
    pub short_path: String,
    pub branch: Option<String>,
    pub detached: bool,
    pub head_sha: Option<String>,
    pub exists: bool,
    pub prunable: bool,
    pub locked: bool,
    pub lock_reason: Option<String>,
    pub dirty: bool,
    pub modified_count: usize,
    pub untracked_count: usize,
    pub local_env_files: Vec<String>,
    pub ahead_count: Option<u64>,
    pub merged: bool,
    pub in_use: bool,
    pub active_pids: Vec<u32>,
    pub protected: bool,
    pub idle_days: u64,
    pub total_bytes: u64,
    pub env_bytes: u64,
    pub envs: Vec<WorktreeEmbeddedEnv>,
    pub status: WorktreeStatus,
    pub cleanable: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeReport {
    pub duration_ms: u64,
    pub stale_days: u64,
    pub repo_count: usize,
    pub worktree_count: usize,
    pub total_bytes: u64,
    pub env_bytes: u64,
    pub cleanable_count: usize,
    pub cleanable_bytes: u64,
    pub prunable_count: usize,
    pub merged_count: usize,
    pub protected_count: usize,
    pub worktrees: Vec<WorktreeEntry>,
}

#[derive(Debug, Clone)]
pub struct WorktreeScanOptions {
    pub workspace: Option<PathBuf>,
    pub extra_roots: Vec<PathBuf>,
    pub scan_home_wide: bool,
    pub stale_days: u64,
    pub check_open_files: bool,
}

impl Default for WorktreeScanOptions {
    fn default() -> Self {
        Self {
            workspace: None,
            extra_roots: Vec::new(),
            scan_home_wide: true,
            stale_days: 14,
            check_open_files: true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeCleanItem {
    pub main_repo: PathBuf,
    pub repo_name: String,
    pub name: String,
    pub path: PathBuf,
    pub short_path: String,
    pub branch: Option<String>,
    pub status: WorktreeStatus,
    pub action: String,
    pub size_bytes: u64,
    pub env_bytes: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeCleanSkip {
    pub repo_name: String,
    pub name: String,
    pub path: PathBuf,
    pub short_path: String,
    pub status: WorktreeStatus,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeCleanPlan {
    pub dry_run: bool,
    pub item_count: usize,
    pub total_reclaim_bytes: u64,
    pub items: Vec<WorktreeCleanItem>,
    pub skipped: Vec<WorktreeCleanSkip>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorktreeCleanOutcome {
    pub ok: bool,
    pub removed_count: usize,
    pub pruned_count: usize,
    pub skipped_runtime: usize,
    pub failed: usize,
    pub reclaimed_bytes: u64,
    pub errors: Vec<String>,
    pub skipped: Vec<WorktreeCleanSkip>,
}

struct RawWorktreeRef {
    main_repo: PathBuf,
    admin_dir: PathBuf,
    name: String,
    path: PathBuf,
}

pub fn scan_worktrees(config: &Config, opts: &WorktreeScanOptions) -> WorktreeReport {
    let start = Instant::now();
    let repos = discover_repos_with_worktrees(config, opts);
    let repo_count = repos.len();

    let mut raw_refs = Vec::new();
    let mut seen_admin: HashSet<PathBuf> = HashSet::new();
    for (common_git_dir, main_repo) in &repos {
        for wt in enumerate_linked_worktrees(common_git_dir, main_repo) {
            let key = normalize_for_match(&wt.admin_dir);
            if seen_admin.insert(key) {
                raw_refs.push(wt);
            }
        }
    }

    let procs = ProcessSnapshot::capture();
    let existing_paths: Vec<PathBuf> = raw_refs
        .iter()
        .filter(|r| r.path.is_dir())
        .map(|r| r.path.clone())
        .collect();
    let open_map = if opts.check_open_files && !existing_paths.is_empty() {
        OpenFileSnapshot::capture_current_user().pids_holding_targets(&existing_paths)
    } else {
        HashMap::new()
    };
    let current_cwd = std::env::current_dir()
        .ok()
        .map(|p| normalize_for_match(&p));
    let main_heads: HashMap<PathBuf, Option<String>> = repos
        .iter()
        .map(|(_, main_repo)| {
            (
                main_repo.clone(),
                resolve_main_target_ref(main_repo),
            )
        })
        .collect();

    let mut worktrees: Vec<WorktreeEntry> = raw_refs
        .into_par_iter()
        .map(|raw| {
            let main_ref = main_heads.get(&raw.main_repo).and_then(Clone::clone);
            inspect_worktree(
                raw,
                config,
                &procs,
                &open_map,
                current_cwd.as_deref(),
                main_ref.as_deref(),
                opts.stale_days,
            )
        })
        .collect();

    worktrees.sort_by(|a, b| {
        b.cleanable
            .cmp(&a.cleanable)
            .then_with(|| b.total_bytes.cmp(&a.total_bytes))
            .then_with(|| a.main_repo.cmp(&b.main_repo))
            .then_with(|| a.name.cmp(&b.name))
    });

    let total_bytes: u64 = worktrees.iter().map(|w| w.total_bytes).sum();
    let env_bytes: u64 = worktrees.iter().map(|w| w.env_bytes).sum();
    let cleanable_count = worktrees.iter().filter(|w| w.cleanable).count();
    let cleanable_bytes: u64 = worktrees
        .iter()
        .filter(|w| w.cleanable)
        .map(|w| w.total_bytes)
        .sum();
    let prunable_count = worktrees
        .iter()
        .filter(|w| w.status == WorktreeStatus::Prunable)
        .count();
    let merged_count = worktrees
        .iter()
        .filter(|w| w.status == WorktreeStatus::Merged)
        .count();
    let protected_count = worktrees
        .iter()
        .filter(|w| w.status == WorktreeStatus::Protected)
        .count();

    WorktreeReport {
        duration_ms: start.elapsed().as_millis() as u64,
        stale_days: opts.stale_days,
        repo_count,
        worktree_count: worktrees.len(),
        total_bytes,
        env_bytes,
        cleanable_count,
        cleanable_bytes,
        prunable_count,
        merged_count,
        protected_count,
        worktrees,
    }
}

pub fn plan_worktree_clean(
    report: &WorktreeReport,
    only: &[String],
    min_idle_days: u64,
) -> WorktreeCleanPlan {
    let filters: Vec<String> = only
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut items = Vec::new();
    let mut skipped = Vec::new();

    for wt in &report.worktrees {
        if !filters.is_empty() {
            let name_l = wt.name.to_ascii_lowercase();
            let repo_l = wt.repo_name.to_ascii_lowercase();
            let path_l = wt.path.to_string_lossy().to_ascii_lowercase();
            let branch_l = wt
                .branch
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !filters.iter().any(|f| {
                name_l.contains(f)
                    || repo_l.contains(f)
                    || path_l.contains(f)
                    || branch_l.contains(f)
            }) {
                continue;
            }
        }

        if !wt.cleanable {
            skipped.push(WorktreeCleanSkip {
                repo_name: wt.repo_name.clone(),
                name: wt.name.clone(),
                path: wt.path.clone(),
                short_path: wt.short_path.clone(),
                status: wt.status,
                reason: wt.reason.clone(),
            });
            continue;
        }

        if wt.status == WorktreeStatus::Merged && wt.idle_days < min_idle_days {
            skipped.push(WorktreeCleanSkip {
                repo_name: wt.repo_name.clone(),
                name: wt.name.clone(),
                path: wt.path.clone(),
                short_path: wt.short_path.clone(),
                status: wt.status,
                reason: if is_zh() {
                    format!(
                        "距最近活动仅 {} 天（低于 --min-idle-days {} 阈值）",
                        wt.idle_days, min_idle_days
                    )
                } else {
                    format!(
                        "Idle {}d (below --min-idle-days {} threshold)",
                        wt.idle_days, min_idle_days
                    )
                },
            });
            continue;
        }

        let action = match wt.status {
            WorktreeStatus::Prunable => "git worktree prune",
            _ => "git worktree remove",
        };
        items.push(WorktreeCleanItem {
            main_repo: wt.main_repo.clone(),
            repo_name: wt.repo_name.clone(),
            name: wt.name.clone(),
            path: wt.path.clone(),
            short_path: wt.short_path.clone(),
            branch: wt.branch.clone(),
            status: wt.status,
            action: action.to_string(),
            size_bytes: wt.total_bytes,
            env_bytes: wt.env_bytes,
            reason: wt.reason.clone(),
        });
    }

    let total_reclaim_bytes = items.iter().map(|i| i.size_bytes).sum();
    WorktreeCleanPlan {
        dry_run: true,
        item_count: items.len(),
        total_reclaim_bytes,
        items,
        skipped,
    }
}

pub fn execute_worktree_clean(plan: &WorktreeCleanPlan, config: &Config) -> WorktreeCleanOutcome {
    let mut outcome = WorktreeCleanOutcome {
        ok: true,
        removed_count: 0,
        pruned_count: 0,
        skipped_runtime: 0,
        failed: 0,
        reclaimed_bytes: 0,
        errors: Vec::new(),
        skipped: Vec::new(),
    };

    if plan.items.is_empty() {
        return outcome;
    }

    let procs = ProcessSnapshot::capture();
    let targets: Vec<PathBuf> = plan
        .items
        .iter()
        .filter(|i| i.status != WorktreeStatus::Prunable && i.path.is_dir())
        .map(|i| i.path.clone())
        .collect();
    let open_map = if targets.is_empty() {
        HashMap::new()
    } else {
        OpenFileSnapshot::capture_current_user().pids_holding_targets(&targets)
    };
    let current_cwd = std::env::current_dir()
        .ok()
        .map(|p| normalize_for_match(&p));
    let mut repos_to_prune: BTreeSet<PathBuf> = BTreeSet::new();

    for item in &plan.items {
        if item.status == WorktreeStatus::Prunable {
            if item.path.exists() {
                outcome.skipped_runtime += 1;
                outcome.skipped.push(WorktreeCleanSkip {
                    repo_name: item.repo_name.clone(),
                    name: item.name.clone(),
                    path: item.path.clone(),
                    short_path: item.short_path.clone(),
                    status: WorktreeStatus::Protected,
                    reason: tr(
                        "执行前复核发现目录已重新存在，已跳过修剪",
                        "Directory reappeared during pre-flight check; skipped prune",
                    )
                    .into(),
                });
                continue;
            }
            repos_to_prune.insert(item.main_repo.clone());
            continue;
        }

        // Re-validate every safety guard right before removing (TOCTOU protection).
        if let Err(reason) = revalidate_removable(item, config, &procs, &open_map, current_cwd.as_deref()) {
            outcome.skipped_runtime += 1;
            outcome.skipped.push(WorktreeCleanSkip {
                repo_name: item.repo_name.clone(),
                name: item.name.clone(),
                path: item.path.clone(),
                short_path: item.short_path.clone(),
                status: WorktreeStatus::Protected,
                reason,
            });
            continue;
        }

        let target_arg = item.path.to_string_lossy().into_owned();
        match run_git(
            &item.main_repo,
            &["worktree", "remove", "--", &target_arg],
            GIT_REMOVE_TIMEOUT,
        ) {
            Ok(_) => {
                outcome.removed_count += 1;
                outcome.reclaimed_bytes = outcome.reclaimed_bytes.saturating_add(item.size_bytes);
                let _ = append_audit(&AuditRecord {
                    timestamp: Utc::now(),
                    action: AuditAction::ManualClean,
                    mode: Some(CleanMode::Permanent),
                    target_path: Some(item.path.clone()),
                    target_name: format!("worktree:{}/{}", item.repo_name, item.name),
                    bytes: item.size_bytes,
                    backup_path: None,
                    status: "ok".to_string(),
                    message: format!(
                        "Removed merged Git worktree {} ({})",
                        item.short_path,
                        format_bytes(item.size_bytes)
                    ),
                });
            }
            Err(err) => {
                outcome.failed += 1;
                outcome.ok = false;
                outcome
                    .errors
                    .push(format!("{} ({}): {err}", item.short_path, item.name));
            }
        }
    }

    for main_repo in repos_to_prune {
        let count_before = plan
            .items
            .iter()
            .filter(|i| i.status == WorktreeStatus::Prunable && i.main_repo == main_repo)
            .count();
        match run_git(&main_repo, &["worktree", "prune"], GIT_QUERY_TIMEOUT) {
            Ok(_) => {
                outcome.pruned_count += count_before;
                let _ = append_audit(&AuditRecord {
                    timestamp: Utc::now(),
                    action: AuditAction::ManualClean,
                    mode: Some(CleanMode::Permanent),
                    target_path: Some(main_repo.clone()),
                    target_name: format!("worktree-prune:{}", repo_label(&main_repo)),
                    bytes: 0,
                    backup_path: None,
                    status: "ok".to_string(),
                    message: format!("Pruned {count_before} missing Git worktree metadata entry(ies)"),
                });
            }
            Err(err) => {
                outcome.failed += 1;
                outcome.ok = false;
                outcome
                    .errors
                    .push(format!("{} (prune): {err}", shorten_home(&main_repo)));
            }
        }
    }

    outcome
}

fn revalidate_removable(
    item: &WorktreeCleanItem,
    config: &Config,
    procs: &ProcessSnapshot,
    open_map: &HashMap<PathBuf, Vec<u32>>,
    current_cwd: Option<&Path>,
) -> Result<(), String> {
    if !item.path.is_dir() {
        return Err(tr("工作树目录已不存在", "Worktree directory no longer exists").into());
    }
    validate_safe_target(&item.path, config)?;
    let main_norm = normalize_for_match(&item.main_repo);
    let wt_norm = normalize_for_match(&item.path);
    if wt_norm == main_norm {
        return Err(tr("拒绝移除主仓库目录", "Refused main repository checkout").into());
    }
    if current_cwd.is_some_and(|cwd| path_is_inside(cwd, &item.path)) {
        return Err(tr("当前终端位于该 Worktree 目录内", "Current working directory is inside this worktree").into());
    }
    if !procs.matches_dir(&item.path).is_empty() {
        return Err(tr("检测到活跃进程正在使用该 Worktree", "Active process detected in this worktree").into());
    }
    if open_map.get(&item.path).is_some_and(|pids| !pids.is_empty()) {
        return Err(tr("检测到打开的文件句柄锁定该 Worktree", "Open file handles detected in this worktree").into());
    }
    let admin_locked = item
        .main_repo
        .join(".git")
        .join("worktrees")
        .join(&item.name)
        .join("locked");
    if admin_locked.exists() {
        return Err(tr("Worktree 已被 `git worktree lock` 锁定", "Worktree is locked").into());
    }
    let env_files = find_local_env_files(&item.path);
    if !env_files.is_empty() {
        return Err(if is_zh() {
            format!("检测到本地敏感配置文件（{}），已保护跳过", env_files.join(", "))
        } else {
            format!("Local env file(s) detected ({}); protected", env_files.join(", "))
        });
    }
    match query_git_status(&item.path) {
        Some((0, 0)) => {}
        Some((m, u)) => {
            return Err(if is_zh() {
                format!("存在未提交改动（已修改 {m} / 未跟踪 {u}），已中止移除")
            } else {
                format!("Uncommitted changes detected ({m} modified, {u} untracked)")
            });
        }
        None => {
            return Err(tr("无法验证 Git 状态，已中止移除", "Could not verify git status").into());
        }
    }
    let main_ref = resolve_main_target_ref(&item.main_repo)
        .ok_or_else(|| tr("无法解析主仓库 HEAD，已中止移除", "Could not resolve main repo HEAD").to_string())?;
    let wt_sha = query_head_sha(&item.path)
        .ok_or_else(|| tr("无法解析 Worktree HEAD，已中止移除", "Could not resolve worktree HEAD").to_string())?;
    match query_ahead_count(&item.main_repo, &main_ref, &wt_sha) {
        Some(0) => Ok(()),
        Some(n) => Err(if is_zh() {
            format!("存在 {n} 个未合并到主仓库的提交，已中止移除")
        } else {
            format!("{n} unmerged commit(s) ahead of main checkout")
        }),
        None => Err(tr("无法核验分支合并状态，已中止移除", "Could not verify merge status").into()),
    }
}

fn inspect_worktree(
    raw: RawWorktreeRef,
    config: &Config,
    procs: &ProcessSnapshot,
    open_map: &HashMap<PathBuf, Vec<u32>>,
    current_cwd: Option<&Path>,
    main_ref: Option<&str>,
    stale_days: u64,
) -> WorktreeEntry {
    let repo_name = repo_label(&raw.main_repo);
    let main_repo_short = shorten_home(&raw.main_repo);
    let short_path = shorten_home(&raw.path);

    let lock_path = raw.admin_dir.join("locked");
    let locked = lock_path.exists();
    let lock_reason = if locked {
        fs::read_to_string(&lock_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let (branch, detached, head_from_file) = read_admin_head(&raw.admin_dir);
    let exists = raw.path.is_dir() && raw.path.join(".git").exists();
    let prunable = !exists;

    if prunable {
        let protected = locked;
        let status = if protected {
            WorktreeStatus::Protected
        } else {
            WorktreeStatus::Prunable
        };
        let reason = if locked {
            tr(
                "目录已缺失但被 git worktree lock 锁定",
                "Directory missing, but locked with `git worktree lock`",
            )
            .into()
        } else {
            tr(
                "Worktree 目录已不存在，可通过 `git worktree prune` 清理残留元数据",
                "Worktree directory is missing on disk; stale Git metadata can be pruned",
            )
            .into()
        };
        return WorktreeEntry {
            main_repo: raw.main_repo,
            main_repo_short,
            repo_name,
            name: raw.name,
            path: raw.path,
            short_path,
            branch,
            detached,
            head_sha: head_from_file,
            exists: false,
            prunable: true,
            locked,
            lock_reason,
            dirty: false,
            modified_count: 0,
            untracked_count: 0,
            local_env_files: Vec::new(),
            ahead_count: None,
            merged: false,
            in_use: false,
            active_pids: Vec::new(),
            protected,
            idle_days: 0,
            total_bytes: 0,
            env_bytes: 0,
            envs: Vec::new(),
            status,
            cleanable: !protected,
            reason,
        };
    }

    let size = measure_path(&raw.path);
    let total_bytes = size.bytes;

    let mut envs = Vec::new();
    let mut env_bytes = 0u64;
    for (kind, name, path, _proj) in scan_workspace_envs_shallow(&raw.path, config) {
        let sz = measure_path(&path).bytes;
        env_bytes = env_bytes.saturating_add(sz);
        envs.push(WorktreeEmbeddedEnv {
            name,
            kind: kind.short_label().to_string(),
            short_path: shorten_home(&path),
            path,
            size_bytes: sz,
        });
    }
    envs.sort_by_key(|e| std::cmp::Reverse(e.size_bytes));

    let local_env_files = find_local_env_files(&raw.path);
    let status_res = query_git_status(&raw.path);
    let (status_unknown, modified_count, untracked_count) = match status_res {
        Some((m, u)) => (false, m, u),
        None => (true, 0, 0),
    };
    let dirty = modified_count > 0 || untracked_count > 0;

    let full_sha = query_head_sha(&raw.path);
    let head_sha = full_sha
        .as_deref()
        .map(|s| s.chars().take(10).collect::<String>())
        .or(head_from_file);
    let ahead_count = match (main_ref, full_sha.as_deref()) {
        (Some(mref), Some(sha)) => query_ahead_count(&raw.main_repo, mref, sha),
        _ => None,
    };
    let merged = ahead_count == Some(0);

    let mut active_pids: Vec<u32> = procs
        .matches_dir(&raw.path)
        .into_iter()
        .map(|h| h.pid)
        .collect();
    if let Some(open_pids) = open_map.get(&raw.path) {
        active_pids.extend(open_pids.iter().copied());
    }
    active_pids.sort_unstable();
    active_pids.dedup();
    let cwd_inside = current_cwd.is_some_and(|cwd| path_is_inside(cwd, &raw.path));
    let in_use = cwd_inside || !active_pids.is_empty();

    let whitelisted = config.is_protected_env(&raw.path)
        || validate_safe_target(&raw.path, config).is_err();

    let idle_days = compute_idle_days(&raw.path, size.latest_mtime);

    let (status, cleanable, protected, reason) = if locked {
        (
            WorktreeStatus::Protected,
            false,
            true,
            match &lock_reason {
                Some(r) => format!("{} ({r})", tr("已锁定", "Locked")),
                None => tr("已被 git worktree lock 锁定", "Locked by `git worktree lock`").into(),
            },
        )
    } else if whitelisted {
        (
            WorktreeStatus::Protected,
            false,
            true,
            tr("在保护白名单或安全规则保护范围内", "Protected by whitelist or safety rules").into(),
        )
    } else if in_use {
        (
            WorktreeStatus::Protected,
            false,
            true,
            if cwd_inside {
                tr("当前终端正位于该 Worktree 目录内", "Current working directory is inside this worktree").into()
            } else if is_zh() {
                format!("正被活跃进程占用（{} 个 PID）", active_pids.len())
            } else {
                format!("In use by {} active process(es)", active_pids.len())
            },
        )
    } else if dirty {
        (
            WorktreeStatus::Protected,
            false,
            true,
            if is_zh() {
                format!("有未提交改动（已修改 {modified_count}，未跟踪 {untracked_count}）")
            } else {
                format!("Uncommitted changes ({modified_count} modified, {untracked_count} untracked)")
            },
        )
    } else if status_unknown {
        (
            WorktreeStatus::Protected,
            false,
            true,
            tr("无法确认 Git 工作区状态，已保守保护", "Could not verify git status; kept safe").into(),
        )
    } else if !local_env_files.is_empty() {
        (
            WorktreeStatus::Protected,
            false,
            true,
            if is_zh() {
                format!("含本地配置文件（{}），避免误删凭据", local_env_files.join(", "))
            } else {
                format!("Contains local env file(s) ({}); kept safe", local_env_files.join(", "))
            },
        )
    } else if merged {
        (
            WorktreeStatus::Merged,
            true,
            false,
            if is_zh() {
                format!("工作区干净且提交已全部并入主仓库（可回收 {}）", format_bytes(total_bytes))
            } else {
                format!("Clean and fully merged into main checkout ({} reclaimable)", format_bytes(total_bytes))
            },
        )
    } else if idle_days >= stale_days {
        (
            WorktreeStatus::StaleUnmerged,
            false,
            false,
            match ahead_count {
                Some(n) if is_zh() => format!("闲置 {idle_days} 天，但仍有 {n} 个未合并提交（需人工确认）"),
                Some(n) => format!("Idle {idle_days}d with {n} unmerged commit(s); review manually"),
                None => tr("闲置且无法确认合并状态（需人工确认）", "Idle with unknown merge state; review manually").into(),
            },
        )
    } else {
        (
            WorktreeStatus::Active,
            false,
            false,
            match ahead_count {
                Some(n) if is_zh() => format!("存在 {n} 个未合并提交（最近活动 {idle_days} 天前）"),
                Some(n) => format!("{n} unmerged commit(s) ahead of main ({idle_days}d idle)"),
                None => tr("活跃工作树", "Active worktree").into(),
            },
        )
    };

    WorktreeEntry {
        main_repo: raw.main_repo,
        main_repo_short,
        repo_name,
        name: raw.name,
        path: raw.path,
        short_path,
        branch,
        detached,
        head_sha,
        exists: true,
        prunable: false,
        locked,
        lock_reason,
        dirty,
        modified_count,
        untracked_count,
        local_env_files,
        ahead_count,
        merged,
        in_use,
        active_pids,
        protected,
        idle_days,
        total_bytes,
        env_bytes,
        envs,
        status,
        cleanable,
        reason,
    }
}

fn discover_repos_with_worktrees(
    config: &Config,
    opts: &WorktreeScanOptions,
) -> Vec<(PathBuf, PathBuf)> {
    let mut repos: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut seen_common: HashSet<PathBuf> = HashSet::new();

    if let Some(ws) = &opts.workspace {
        if let Some((common_git, main_repo)) = resolve_repo_for_path(ws) {
            let key = normalize_for_match(&common_git);
            if common_git.join("worktrees").is_dir() && seen_common.insert(key) {
                repos.push((common_git, main_repo));
            }
        }
        return repos;
    }

    let mut roots: Vec<(PathBuf, usize)> = Vec::new();
    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    let configured_roots = if !opts.extra_roots.is_empty() {
        opts.extra_roots.clone()
    } else {
        config.resolved_project_roots()
    };

    for root in configured_roots {
        if !root.is_dir() {
            continue;
        }
        let canon = fs::canonicalize(&root).unwrap_or(root);
        if !in_quarantine(&canon) && seen_roots.insert(canon.clone()) {
            roots.push((canon, 0));
        }
    }

    if opts.extra_roots.is_empty() && opts.scan_home_wide && config.scan.scan_home_wide {
        let home = home_dir();
        if let Ok(rd) = fs::read_dir(&home) {
            for entry in rd.flatten() {
                let path = entry.path();
                let Ok(ft) = entry.file_type() else { continue };
                if !ft.is_dir() || ft.is_symlink() {
                    continue;
                }
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if name_str.starts_with('.') || HOME_ROOT_SKIP.contains(&name_str.as_ref()) {
                    continue;
                }
                let canon = fs::canonicalize(&path).unwrap_or(path);
                if !in_quarantine(&canon) && seen_roots.insert(canon.clone()) {
                    roots.push((canon, 1));
                }
            }
        }
    }

    let max_depth = config.scan.max_depth;
    for (root, start_depth) in roots {
        walk_git_repos(&root, start_depth, max_depth, &mut seen_common, &mut repos);
    }

    repos
}

fn walk_git_repos(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    seen_common: &mut HashSet<PathBuf>,
    out: &mut Vec<(PathBuf, PathBuf)>,
) {
    if depth > max_depth || in_quarantine(dir) {
        return;
    }
    let dot_git = dir.join(".git");
    if let Ok(meta) = fs::symlink_metadata(&dot_git) {
        if meta.is_dir() {
            let wt_dir = dot_git.join("worktrees");
            if wt_dir.is_dir() {
                let common = fs::canonicalize(&dot_git).unwrap_or(dot_git);
                let main = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
                if seen_common.insert(normalize_for_match(&common)) {
                    out.push((common, main));
                }
            }
            // Don't descend inside a git repository except when looking at depth 0? Wait:
            // worktrees might live as sibling dirs, rarely nested, and submodules don't carry worktrees.
            return;
        } else if meta.is_file() {
            if let Some((common, main)) = resolve_common_from_git_file(dir, &dot_git)
                && common.join("worktrees").is_dir()
                && seen_common.insert(normalize_for_match(&common))
            {
                out.push((common, main));
            }
            return;
        }
    }

    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.eq_ignore_ascii_case(EXTERNAL_VAULT)
            || WALK_PRUNE_DIRS.contains(&name_str.as_ref())
        {
            continue;
        }
        walk_git_repos(&path, depth + 1, max_depth, seen_common, out);
    }
}

fn resolve_repo_for_path(ws: &Path) -> Option<(PathBuf, PathBuf)> {
    let start = fs::canonicalize(ws).unwrap_or_else(|_| ws.to_path_buf());
    for ancestor in start.ancestors() {
        let dot_git = ancestor.join(".git");
        let Ok(meta) = fs::symlink_metadata(&dot_git) else {
            continue;
        };
        if meta.is_dir() {
            let common = fs::canonicalize(&dot_git).unwrap_or(dot_git);
            let main = fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf());
            return Some((common, main));
        }
        if meta.is_file() {
            return resolve_common_from_git_file(ancestor, &dot_git);
        }
    }
    None
}

fn resolve_common_from_git_file(dir: &Path, dot_git: &Path) -> Option<(PathBuf, PathBuf)> {
    let raw = fs::read_to_string(dot_git).ok()?;
    let gitdir_str = raw
        .lines()
        .find_map(|l| l.trim().strip_prefix("gitdir:"))?
        .trim();
    let gitdir = {
        let p = PathBuf::from(gitdir_str);
        let abs = if p.is_absolute() { p } else { dir.join(p) };
        fs::canonicalize(&abs).unwrap_or(abs)
    };
    let common_git = if let Ok(commondir_raw) = fs::read_to_string(gitdir.join("commondir")) {
        let rel = commondir_raw.trim();
        let p = PathBuf::from(rel);
        let abs = if p.is_absolute() { p } else { gitdir.join(p) };
        fs::canonicalize(&abs).unwrap_or(abs)
    } else if gitdir
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        == Some("worktrees")
    {
        gitdir.parent()?.parent()?.to_path_buf()
    } else {
        return None;
    };
    let main_repo = common_git
        .parent()
        .map(|p| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()))?;
    Some((common_git, main_repo))
}

fn enumerate_linked_worktrees(common_git_dir: &Path, main_repo: &Path) -> Vec<RawWorktreeRef> {
    let wt_admin_root = common_git_dir.join("worktrees");
    let Ok(rd) = fs::read_dir(&wt_admin_root) else {
        return Vec::new();
    };
    let main_norm = normalize_for_match(main_repo);
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let admin_dir = entry.path();
        if !admin_dir.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(raw_gitdir) = fs::read_to_string(admin_dir.join("gitdir")) else {
            continue;
        };
        let raw_trimmed = raw_gitdir.trim();
        if raw_trimmed.is_empty() {
            continue;
        }
        let gitdir_path = {
            let p = PathBuf::from(raw_trimmed);
            if p.is_absolute() {
                p
            } else {
                admin_dir.join(p)
            }
        };
        let Some(wt_root) = gitdir_path.parent() else {
            continue;
        };
        let resolved_wt = fs::canonicalize(wt_root).unwrap_or_else(|_| wt_root.to_path_buf());
        if normalize_for_match(&resolved_wt) == main_norm {
            continue;
        }
        out.push(RawWorktreeRef {
            main_repo: main_repo.to_path_buf(),
            admin_dir,
            name,
            path: resolved_wt,
        });
    }
    out
}

fn read_admin_head(admin_dir: &Path) -> (Option<String>, bool, Option<String>) {
    let Ok(raw) = fs::read_to_string(admin_dir.join("HEAD")) else {
        return (None, false, None);
    };
    let line = raw.trim();
    if let Some(rest) = line.strip_prefix("ref:") {
        let r = rest.trim();
        let branch = r.strip_prefix("refs/heads/").unwrap_or(r).to_string();
        (Some(branch), false, None)
    } else if !line.is_empty() {
        let sha = line.chars().take(10).collect();
        (None, true, Some(sha))
    } else {
        (None, false, None)
    }
}

fn find_local_env_files(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        let is_env = lower == ".env"
            || (lower.starts_with(".env.")
                && !matches!(
                    lower.as_str(),
                    ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
                ));
        if is_env {
            found.push(name);
        }
    }
    found.sort();
    found
}

fn compute_idle_days(wt_path: &Path, latest_fs_mtime: Option<SystemTime>) -> u64 {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut latest_secs = latest_fs_mtime
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Some(commit_ts) = query_head_timestamp(wt_path) {
        latest_secs = latest_secs.max(commit_ts);
    }
    if latest_secs == 0 || now_secs <= latest_secs {
        0
    } else {
        (now_secs - latest_secs) / 86_400
    }
}

fn repo_label(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| shorten_home(path))
}

fn resolve_main_target_ref(main_repo: &Path) -> Option<String> {
    run_git(main_repo, &["rev-parse", "--verify", "HEAD"], GIT_QUERY_TIMEOUT)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn query_head_sha(wt_path: &Path) -> Option<String> {
    run_git(wt_path, &["rev-parse", "--verify", "HEAD"], GIT_QUERY_TIMEOUT)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn query_head_timestamp(wt_path: &Path) -> Option<u64> {
    run_git(wt_path, &["show", "-s", "--format=%ct", "HEAD"], GIT_QUERY_TIMEOUT)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

fn query_git_status(wt_path: &Path) -> Option<(usize, usize)> {
    let out = run_git(
        wt_path,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
        GIT_QUERY_TIMEOUT,
    )
    .ok()?;
    let mut modified = 0usize;
    let mut untracked = 0usize;
    for line in out.lines() {
        if line.is_empty() {
            continue;
        }
        if line.starts_with("??") {
            untracked += 1;
        } else {
            modified += 1;
        }
    }
    Some((modified, untracked))
}

fn query_ahead_count(main_repo: &Path, base_ref: &str, wt_sha: &str) -> Option<u64> {
    let range = format!("{base_ref}..{wt_sha}");
    run_git(main_repo, &["rev-list", "--count", &range], GIT_QUERY_TIMEOUT)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}

fn run_git(dir: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to launch git: {e}"))?;

    let stdout_handle = child.stdout.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = String::new();
            let _ = pipe.read_to_string(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = String::new();
            let _ = pipe.read_to_string(&mut buf);
            buf
        })
    });

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!("git timed out after {}s", timeout.as_secs()));
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("failed waiting for git: {e}"));
            }
        }
    }?;

    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if status.success() {
        Ok(stdout)
    } else {
        let msg = stderr.trim();
        if msg.is_empty() {
            Err(format!("git exited with status {:?}", status.code()))
        } else {
            Err(msg.to_string())
        }
    }
}
