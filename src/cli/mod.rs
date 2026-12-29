use crate::agent_setup::{SetupComponents, run_agent_setup_default};
use crate::cleaner::{
    ArchiveCreateOptions, ArchiveStore, QuarantineStore, execute_plan,
    plan_from_archived_sources, plan_from_envs, plan_from_tmp_entries, plan_mixed,
    read_recent_audit,
};
use crate::config::{Config, expand_tilde, home_dir, shorten_home};
use crate::domain::{
    AuditAction, CacheEntry, CleanMode, DiskUsage, EnvStatus, ScanReport, TmpDisposition, format_age,
    format_bytes, format_cache_estimate,
};
use crate::guard::GuardEngine;
use crate::i18n::{is_zh, pad_right, tr};
use crate::mcp::run_stdio_server;
use crate::web::run_web_ui;
use crate::platform::disk::list_disks;
use crate::platform::process::signal_process;
use crate::platform::service::{guard_status, install_guard_service, uninstall_guard_service};
use crate::scanner::env_advise::advise_workspace_envs;
use crate::scanner::dev_cache::{CacheFilter, clean_cache_measured, resolve_cache, scan_dev_caches};
use crate::scanner::env_detector::discover_env_candidates;
use crate::scanner::tmp_scanner::scan_tmp_roots;
use crate::scanner::{ScanOptions, run_full_scan};
use crate::session::{HookFormat, SessionStore, handle_hook_json_with_format};
use chrono::Utc;
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub const EMBEDDED_SKILL_MD: &str = include_str!("../../skills/devreaper/SKILL.md");

#[derive(Debug, Parser)]
#[command(
    name = "devreaper",
    version,
    about = "Fast virtual environment auditor & AI temporary disk guard (run without args for full-screen TUI)"
)]
pub struct Cli {
    /// Override UI/output language: auto | zh | en
    #[arg(long, global = true, value_name = "LANG")]
    pub lang: Option<String>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Fast disk & temp budget check (exit 0=ok, 2=threshold exceeded; ideal for hooks & AI agents)
    Check(CheckArgs),
    /// Read-only scan of virtual environments, developer caches, and temp directories
    Scan(ScanArgs),
    /// Safely clean virtual environments or temporary directories (Dry-Run by default; pass --apply to execute)
    Clean(CleanArgs),
    /// List and clean local developer caches via official tools
    Cache(CacheArgs),
    /// Manage the delayed quarantine vault (list / restore / purge expired or all)
    Restore(RestoreArgs),
    /// Deterministic experiment archive engine (preserve small artifacts + manifest + summary before reaping)
    Archive(ArchiveArgs),
    /// Safely freeze (SIGSTOP) or resume (SIGCONT) busy compute processes
    Process(ProcessArgs),
    /// Show local TCP listening ports, their processes and working directories
    Ports(PortsArgs),
    /// Audit linked Git worktrees across repositories and safely clean merged/prunable ones
    Worktree(WorktreeArgs),
    /// Read-only footprint inspection for local AI models, browser runtimes, and container/VM disks
    Storage(StorageArgs),
    /// Lightweight background disk guard daemon (auto-reap old temp runs + low disk alerts)
    Guard(GuardArgs),
    /// Manage configuration, whitelists, and policy thresholds (~/.config/devreaper/config.toml)
    Config(ConfigArgs),
    /// Print or install the built-in AI Agent Skill (SKILL.md)
    Skill(SkillArgs),
    /// One-click configure Skill, MCP server, and Hooks for local AI agents (Claude Code, Cursor, Codex, Grok Build, Muse Code and others)
    Setup(SetupArgs),
    /// Pre-flight workspace environment & git worktree duplicate advisor for AI agents
    Env(EnvArgs),
    /// Run a foreground job with managed scratch space and selective result archiving
    Task(crate::task::TaskArgs),
    /// Handle an AI agent lifecycle event from stdin
    Hook(HookArgs),
    /// Inspect or prune tracked AI agent sessions (per-project envs & temporary files)
    Session(SessionArgs),
    /// Run the built-in stdio MCP server + MCP App real-time Monitor UI
    Mcp {
        /// Serve only the Codex sidebar and conversation panel, without a second set of agent tools
        #[arg(long)]
        panel: bool,
    },
    /// Open the local Web Console, reusing the running instance if available
    Ui(UiArgs),
}

#[derive(Debug, Args)]
pub struct PortsArgs {
    /// Only processes working in this directory or one of its descendants
    #[arg(long)]
    pub workspace: Option<String>,
    /// Only show listeners on this TCP port
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    pub port: Option<u16>,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct WorktreeArgs {
    #[command(subcommand)]
    pub action: WorktreeSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum WorktreeSubcommand {
    /// List linked Git worktrees with branch, dirty/merged status, active locks, and embedded env sizes
    List {
        /// Inspect linked worktrees for the Git repository containing this workspace
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Scan specific root directories instead of default project roots (repeatable)
        #[arg(long = "path")]
        paths: Vec<PathBuf>,
        /// Do not scan other home folders outside configured project_roots
        #[arg(long)]
        no_home_wide: bool,
        /// Idle threshold in days to flag unmerged worktrees as stale (default: 14)
        #[arg(long, default_value_t = 14)]
        stale_days: u64,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Preview cleanup of missing or clean, fully merged linked worktrees. Pass --apply to execute.
    ///
    /// Git-ignored local data blocks removal. Recognized dependencies and build outputs may be removed with the worktree.
    Clean {
        /// Scope cleanup to the Git repository containing this workspace
        #[arg(long)]
        workspace: Option<PathBuf>,
        /// Scan specific root directories instead of default project roots (repeatable)
        #[arg(long = "path")]
        paths: Vec<PathBuf>,
        /// Do not scan other home folders outside configured project_roots
        #[arg(long)]
        no_home_wide: bool,
        /// Filter to worktrees matching repo name, worktree name, branch, or path substring (repeatable)
        #[arg(long = "only", value_name = "NAME_OR_BRANCH")]
        only: Vec<String>,
        /// Require merged worktrees to be idle at least N days before removing (default: 0)
        #[arg(long, default_value_t = 0)]
        min_idle_days: u64,
        /// Execute cleanup (Dry-Run preview only when omitted)
        #[arg(long)]
        apply: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub struct StorageArgs {
    /// Minimum allocated size in MiB to include (default: 10; pass 0 to list all non-empty stores)
    #[arg(long, default_value_t = 10)]
    pub min_mb: u64,
    /// Explicitly query `docker system df` (read-only, 3s timeout) for live image/build-cache breakdown
    #[arg(long)]
    pub docker: bool,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct UiArgs {
    /// Port for the first launch (0 = automatic). Later launches reuse the active port
    #[arg(long, default_value_t = 0)]
    pub port: u16,
    /// Print the console URL without opening the browser, including on reuse
    #[arg(long)]
    pub no_open: bool,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Ultra-fast mode (< 5ms): check statvfs disk free & quarantine only (skip temp & env walk)
    #[arg(long)]
    pub fast: bool,
    /// Minimum free disk threshold in GiB (defaults to config guard.low_disk_alert_gb)
    #[arg(long)]
    pub min_free_gb: Option<f64>,
    /// Maximum system temp total size in GiB (defaults to config guard.tmp_max_gb)
    #[arg(long)]
    pub max_tmp_gb: Option<f64>,
    /// Soft cap for total virtual environments across home workspaces (defaults to config scan.max_total_envs)
    #[arg(long)]
    pub max_envs: Option<usize>,
    /// Soft cap for cleanable environments and builds (enables env status analysis)
    #[arg(long)]
    pub max_cleanable_envs: Option<usize>,
    /// Also analyze env statuses to check cleanable env count against config scan.max_cleanable_envs
    #[arg(long)]
    pub with_envs: bool,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ScanArgs {
    /// Scan official/system base runtimes only (protected, do not clean)
    #[arg(long)]
    pub runtimes: bool,
    /// Scan virtual environments only
    #[arg(long)]
    pub envs: bool,
    /// Scan temporary directories (/private/tmp & $TMPDIR) only
    #[arg(long)]
    pub tmp: bool,
    /// Scan developer caches and shared dependency stores only
    #[arg(long)]
    pub caches: bool,
    /// Override project scan roots (repeatable)
    #[arg(long = "path")]
    pub paths: Vec<String>,
    /// Do not scan other home folders outside configured project_roots
    #[arg(long)]
    pub no_home_wide: bool,
    /// Skip node_modules scanning
    #[arg(long)]
    pub no_node_modules: bool,
    /// Skip project build artifacts scanning (Rust/Java target, Gradle build, .next, Pods, vendor)
    #[arg(long)]
    pub no_build_artifacts: bool,
    /// Output structured JSON (for scripts or AI agents)
    #[arg(long)]
    pub json: bool,
    /// Compact JSON summary tailored for AI agents (omits hundreds of raw temp sub-entries)
    #[arg(long)]
    pub compact: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CleanTargetArg {
    All,
    Envs,
    Tmp,
}

#[derive(Debug, Args)]
pub struct CleanArgs {
    /// Target scope: all / envs / tmp
    #[arg(long, value_enum, default_value_t = CleanTargetArg::Tmp)]
    pub target: CleanTargetArg,
    /// Environment statuses (orphan,stale,rebuildable). Defaults to orphan unless --only is used.
    #[arg(long)]
    pub status: Option<String>,
    /// Clean only items matching name, path, or temp prefix group (repeatable)
    #[arg(long = "only", value_name = "NAME_OR_PREFIX")]
    pub only: Vec<String>,
    /// Override latest batches to keep per temp prefix group
    #[arg(long)]
    pub keep_latest: Option<usize>,
    /// Override temp directory idle cooldown in minutes
    #[arg(long)]
    pub min_idle_minutes: Option<u64>,
    /// Move to OS Trash instead of delayed Quarantine vault
    #[arg(long)]
    pub trash: bool,
    /// Delete permanently immediately (skipping Quarantine & Trash)
    #[arg(long)]
    pub permanent: bool,
    /// Auto-export requirements backup before cleaning manifest-less Python envs
    #[arg(long, default_value_t = true)]
    pub backup_deps: bool,
    /// Execute cleanup (Dry-Run preview only when omitted)
    #[arg(long)]
    pub apply: bool,
    /// Output JSON plan or execution outcome
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct CacheArgs {
    #[command(subcommand)]
    pub action: CacheSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum CacheSubcommand {
    /// List developer caches and shared dependency stores (at least 10 MiB)
    List {
        #[arg(long, value_enum, default_value = "all")]
        filter: CacheFilter,
        #[arg(long)]
        json: bool,
    },
    /// Safely clean one cache using its official CLI command (with lock pre-check & 45s timeout)
    Clean {
        /// Cache ID, name or tool (e.g. uv, pnpm, go-build, go-mod, conda)
        name: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub struct ArchiveArgs {
    #[command(subcommand)]
    pub action: ArchiveSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum ArchiveSubcommand {
    /// Preserve small high-value artifacts, file inventory & summary into a structured archive (optionally reaping sources into Quarantine)
    Create {
        /// Short experiment or task name (used in archive ID and heading)
        #[arg(long)]
        name: String,
        /// One or more source directories/files to archive (repeatable)
        #[arg(long = "from", required = true)]
        from: Vec<PathBuf>,
        /// Optional markdown file containing the agent's structured business summary & metrics
        #[arg(long)]
        summary_file: Option<PathBuf>,
        /// Custom output directory (defaults to ~/.local/share/devreaper/archives/<ID>)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Short one-line note stored in manifest
        #[arg(long, default_value = "")]
        note: String,
        /// Max single file size to copy into artifacts/ in MiB (default: 5)
        #[arg(long, default_value_t = 5)]
        max_copy_mb: u64,
        /// Max total preserved artifacts size per archive in MiB (default: 50)
        #[arg(long, default_value_t = 50)]
        max_total_copy_mb: u64,
        /// Additional file extensions to preserve (repeatable, e.g. --keep-ext html)
        #[arg(long = "keep-ext")]
        keep_ext: Vec<String>,
        /// After archiving succeeds, plan moving the archived sources into Quarantine (Dry-Run unless --apply is also passed)
        #[arg(long)]
        reap: bool,
        /// Execute the post-archive Quarantine move (requires --reap)
        #[arg(long)]
        apply: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// List all stored experiment archives (newest first)
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show a specific archive's ARCHIVE.md report & manifest (supports ID prefix or exact name)
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Full-text search across experiment archives (ARCHIVE.md, notes, names, artifact paths)
    Search {
        /// Space-separated search keywords
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub struct ProcessArgs {
    #[command(subcommand)]
    pub action: ProcessSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum ProcessSubcommand {
    /// Pause (SIGSTOP) one or more PIDs without losing in-memory progress
    Freeze {
        #[arg(required = true)]
        pids: Vec<u32>,
        #[arg(long)]
        json: bool,
    },
    /// Resume (SIGCONT) previously paused PIDs
    Resume {
        #[arg(required = true)]
        pids: Vec<u32>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub struct RestoreArgs {
    #[command(subcommand)]
    pub action: RestoreSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum RestoreSubcommand {
    /// List all reversible items currently held in delayed quarantine
    List {
        #[arg(long)]
        json: bool,
    },
    /// Restore one quarantined item by ID or --all items back to their original paths
    Apply {
        /// Quarantine record ID (prefix match supported)
        id: Option<String>,
        /// Restore all items currently held in quarantine
        #[arg(long)]
        all: bool,
    },
    /// Permanently purge a specific ID, expired items, or --all quarantined items immediately
    Purge {
        /// Optional quarantine record ID (prefix match supported) to purge a single item
        id: Option<String>,
        #[arg(long)]
        all: bool,
    },
}

#[derive(Debug, Args)]
pub struct GuardArgs {
    #[command(subcommand)]
    pub action: GuardSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum GuardSubcommand {
    /// Run guard loop (invoked by launchd; pass --once for a single check)
    Run {
        #[arg(long)]
        once: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Install and start background guard service (macOS launchd / Linux systemd --user)
    Install,
    /// Stop and uninstall background guard service (macOS launchd / Linux systemd --user)
    Uninstall,
    /// Show guard daemon status and memory usage
    Status {
        #[arg(long)]
        json: bool,
    },
    /// View recent cleanup and alert audit logs
    Logs {
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub action: ConfigSubcommand,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ProtectKindArg {
    Env,
    Tmp,
}

#[derive(Debug, Subcommand)]
pub enum ConfigSubcommand {
    /// Create default config file if missing
    Init,
    /// Print config file path
    Path,
    /// Print effective configuration
    Show,
    /// Add a virtual env path or temp filename glob pattern to the protection whitelist
    Protect {
        #[arg(value_enum)]
        kind: ProtectKindArg,
        target: String,
    },
    /// Remove a virtual env path or temp filename glob pattern from the protection whitelist
    Unprotect {
        #[arg(value_enum)]
        kind: ProtectKindArg,
        target: String,
    },
    /// Update a policy threshold safely (e.g. `devreaper config set guard.tmp_max_gb 25`)
    Set { key: String, value: String },
}

#[derive(Debug, Args)]
pub struct SkillArgs {
    #[command(subcommand)]
    pub action: SkillSubcommand,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SkillTargetArg {
    All,
    Antigravity,
    Claude,
    Codex,
    Cursor,
    #[value(alias = "grok-build")]
    Grok,
    #[value(alias = "muse-code")]
    Muse,
    Pi,
    Opencode,
    Dsh,
    Agents,
}

#[derive(Debug, Subcommand)]
pub enum SkillSubcommand {
    /// Print the embedded SKILL.md to stdout (for copy-pasting into any AI client)
    Print,
    /// Install SKILL.md into local AI agent skill directories
    Install {
        /// Target agent(s): all (detected installed agents) | antigravity | claude | codex | cursor | grok | muse | pi | opencode | dsh | agents
        #[arg(long, value_enum, default_value_t = SkillTargetArg::All)]
        target: SkillTargetArg,
        /// Install into a custom directory instead of default agent skill roots
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Target agent(s): all | claude | codex | cursor | grok | muse | opencode | antigravity | pi | dsh | agents
    #[arg(long, value_enum, default_value_t = SkillTargetArg::All)]
    pub target: SkillTargetArg,
    /// Configure SKILL.md only (combinable with --mcp / --hooks; default configures all)
    #[arg(long)]
    pub skill: bool,
    /// Configure MCP server entry only (combinable with --skill / --hooks)
    #[arg(long)]
    pub mcp: bool,
    /// Configure lifecycle hooks only (combinable with --skill / --mcp)
    #[arg(long)]
    pub hooks: bool,
    /// Preview config changes without writing files
    #[arg(long)]
    pub dry_run: bool,
    /// Safely remove DevReaper Skill/MCP/Hook entries (preserving other user settings)
    #[arg(long)]
    pub uninstall: bool,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct EnvArgs {
    #[command(subcommand)]
    pub action: EnvSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum EnvSubcommand {
    /// Inspect existing project envs, sibling git worktrees, and disk headroom before installing deps
    Advise {
        /// Workspace path (defaults to current working directory)
        #[arg(long)]
        workspace: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum HookFormatArg {
    Auto,
    Antigravity,
    Claude,
    Codex,
    Cursor,
    #[value(alias = "grok-build")]
    Grok,
    #[value(alias = "muse-code")]
    Muse,
    Opencode,
    Pi,
    Dsh,
}

#[derive(Debug, Args)]
pub struct HookArgs {
    /// Hook JSON protocol format (pass the client explicitly for overlapping event schemas)
    #[arg(long, value_enum, default_value_t = HookFormatArg::Auto)]
    pub format: HookFormatArg,
}

#[derive(Debug, Args)]
pub struct SessionArgs {
    #[command(subcommand)]
    pub action: SessionSubcommand,
}

#[derive(Debug, Subcommand)]
pub enum SessionSubcommand {
    /// List tracked agent sessions with live env & temp usage
    List {
        /// Filter sessions matching a workspace directory
        #[arg(long)]
        workspace: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Show detailed envs & temp files for a session (defaults to latest matching workspace)
    Show {
        /// Optional conversation ID (or prefix)
        id: Option<String>,
        /// Filter to latest session matching this workspace path
        #[arg(long)]
        workspace: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Remove stale session ledger files older than N days
    Prune {
        /// Retention days (defaults to config session.retention_days)
        #[arg(long)]
        days: Option<u64>,
    },
}

pub fn run_command(cmd: Commands) -> Result<i32, String> {
    match cmd {
        Commands::Check(args) => cmd_check(args),
        Commands::Scan(args) => cmd_scan(args).map(|()| 0),
        Commands::Clean(args) => cmd_clean(args).map(|()| 0),
        Commands::Cache(args) => cmd_cache(args).map(|()| 0),
        Commands::Restore(args) => cmd_restore(args).map(|()| 0),
        Commands::Archive(args) => cmd_archive(args).map(|()| 0),
        Commands::Ports(args) => cmd_ports(args).map(|()| 0),
        Commands::Worktree(args) => cmd_worktree(args).map(|()| 0),
        Commands::Storage(args) => cmd_storage(args).map(|()| 0),
        Commands::Process(args) => cmd_process(args).map(|()| 0),
        Commands::Guard(args) => cmd_guard(args).map(|()| 0),
        Commands::Config(args) => cmd_config(args).map(|()| 0),
        Commands::Skill(args) => cmd_skill(args).map(|()| 0),
        Commands::Setup(args) => cmd_setup(args).map(|()| 0),
        Commands::Env(args) => cmd_env(args).map(|()| 0),
        Commands::Task(args) => crate::task::execute(args),
        Commands::Hook(args) => cmd_hook(args).map(|()| 0),
        Commands::Session(args) => cmd_session(args).map(|()| 0),
        Commands::Mcp { panel: true } => crate::mcp::run_panel_server().map(|()| 0),
        Commands::Mcp { panel: false } => run_stdio_server().map(|()| 0),
        Commands::Ui(args) => run_web_ui(args.port, args.no_open).map(|()| 0),
    }
}

#[derive(Debug, Serialize)]
struct CheckDisk {
    #[serde(flatten)]
    disk: DiskUsage,
    #[cfg(target_os = "macos")]
    #[serde(skip_serializing_if = "Option::is_none")]
    capacity: Option<crate::platform::disk::apfs::Capacity>,
}

#[derive(Debug, Serialize)]
struct CheckReport {
    status: &'static str,
    exit_code: i32,
    fast_mode: bool,
    min_free_gb: f64,
    max_tmp_gb: f64,
    max_total_envs: usize,
    max_cleanable_envs: usize,
    lowest_free_bytes: u64,
    tmp_total_bytes: Option<u64>,
    total_envs: Option<usize>,
    cleanable_envs: Option<usize>,
    quarantine_items: usize,
    quarantine_bytes: u64,
    archive_count: usize,
    storage: crate::platform::disk::StorageSummary,
    disks: Vec<CheckDisk>,
    warnings: Vec<String>,
}

fn cmd_check(args: CheckArgs) -> Result<i32, String> {
    let cfg = Config::load();
    let min_free_gb = args.min_free_gb.unwrap_or(cfg.guard.low_disk_alert_gb);
    let max_tmp_gb = args.max_tmp_gb.unwrap_or(cfg.guard.tmp_max_gb);
    let max_total_envs = args.max_envs.unwrap_or(cfg.scan.max_total_envs);
    let max_cleanable_envs = args
        .max_cleanable_envs
        .unwrap_or(cfg.scan.max_cleanable_envs);
    let min_free_bytes = (min_free_gb * 1024.0 * 1024.0 * 1024.0) as u64;
    let max_tmp_bytes = (max_tmp_gb * 1024.0 * 1024.0 * 1024.0) as u64;

    let disks = list_disks();
    let lowest_free_bytes = disks
        .iter()
        .map(|d| d.available_bytes)
        .min()
        .unwrap_or(u64::MAX);

    let q_items = QuarantineStore::default_store().list_items();
    let quarantine_items = q_items.len();
    let quarantine_bytes: u64 = q_items.iter().map(|i| i.size_bytes).sum();
    let archive_count = ArchiveStore::default_store().list_archives().len();

    let tmp_total_bytes = if args.fast {
        None
    } else {
        let raw = scan_tmp_roots(&cfg, None);
        Some(raw.entries.iter().map(|e| e.size.bytes).sum())
    };

    let (total_envs, cleanable_envs) = if args.fast {
        (None, None)
    } else if args.with_envs || args.max_cleanable_envs.is_some() {
        let mut env_cfg = cfg.clone();
        env_cfg.scan.include_build_artifacts = false; // 虚拟环境个数软上限只计虚拟环境，不把 Rust/Java target 算作多余 venv
        let rep = run_full_scan(
            &env_cfg,
            ScanOptions {
                scan_runtimes: false,
                scan_envs: true,
                scan_tmp: false,
                scan_caches: false,
                check_open_files: false,
            },
            |_| {},
        );
        let cleanable = rep
            .envs
            .iter()
            .filter(|e| e.status.is_cleanable_by_default())
            .count();
        (Some(rep.envs.len()), Some(cleanable))
    } else {
        // 仅计数虚拟环境目录（几十毫秒，零体积遍历）
        let mut env_cfg = cfg.clone();
        env_cfg.scan.include_build_artifacts = false;
        (Some(discover_env_candidates(&env_cfg).len()), None)
    };

    let mut warnings = Vec::new();
    for d in &disks {
        if d.available_bytes < min_free_bytes {
            warnings.push(if is_zh() {
                format!(
                    "磁盘 {} ({}) 可用仅剩 {}，低于警戒线 {:.0} GiB（建议先归档再释放临时盘）",
                    d.name,
                    d.mount_point.display(),
                    format_bytes(d.available_bytes),
                    min_free_gb
                )
            } else {
                format!(
                    "Low disk on {} ({}): {} free < {:.0} GiB threshold (archive then reclaim temp runs)",
                    d.name,
                    d.mount_point.display(),
                    format_bytes(d.available_bytes),
                    min_free_gb
                )
            });
        }
    }
    if let Some(tmp_b) = tmp_total_bytes
        && tmp_b > max_tmp_bytes
    {
        warnings.push(if is_zh() {
            format!(
                "临时目录总计 {}，超过上限 {:.0} GiB（请先用 `devreaper archive create` 总结归档再释放）",
                format_bytes(tmp_b),
                max_tmp_gb
            )
        } else {
            format!(
                "Temporary directories total {} > {:.0} GiB limit (run `devreaper archive create` before reaping)",
                format_bytes(tmp_b),
                max_tmp_gb
            )
        });
    }
    if let Some(tot) = total_envs
        && tot > max_total_envs
    {
        warnings.push(if is_zh() {
            format!(
                "本机虚拟环境总数已达 {tot} 个（软上限 {max_total_envs} 个），请优先复用现有环境并排查闲置环境"
            )
        } else {
            format!(
                "Total virtual environments ({tot}) exceeds soft limit ({max_total_envs}); reuse existing envs and prune stale ones"
            )
        });
    }
    if let Some(cln) = cleanable_envs
        && cln > max_cleanable_envs
    {
        warnings.push(if is_zh() {
            format!(
                "可清理环境与构建产物已达 {cln} 个（软上限 {max_cleanable_envs} 个），建议尽快回收"
            )
        } else {
            format!(
                "Cleanable environments and builds ({cln}) exceeds soft limit ({max_cleanable_envs})"
            )
        });
    }

    let exit_code = if warnings.is_empty() { 0 } else { 2 };
    #[cfg(target_os = "macos")]
    let (storage, mut capacities) = {
        let caps = crate::platform::disk::apfs::capacities(&disks);
        let sum = crate::platform::disk::apfs::summarize(&disks, &caps);
        (sum, caps)
    };
    #[cfg(not(target_os = "macos"))]
    let storage = crate::platform::disk::combined_space(&disks);

    let check_disks: Vec<CheckDisk> = disks
        .into_iter()
        .map(|disk| {
            #[cfg(target_os = "macos")]
            let capacity = capacities.remove(&disk.dev_id);
            CheckDisk {
                disk,
                #[cfg(target_os = "macos")]
                capacity,
            }
        })
        .collect();

    let report = CheckReport {
        status: if exit_code == 0 { "ok" } else { "warn" },
        exit_code,
        fast_mode: args.fast,
        min_free_gb,
        max_tmp_gb,
        max_total_envs,
        max_cleanable_envs,
        lowest_free_bytes: if lowest_free_bytes == u64::MAX {
            0
        } else {
            lowest_free_bytes
        },
        tmp_total_bytes,
        total_envs,
        cleanable_envs,
        quarantine_items,
        quarantine_bytes,
        archive_count,
        storage,
        disks: check_disks,
        warnings,
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else if report.exit_code == 0 {
        let tmp_str = report
            .tmp_total_bytes
            .map(format_bytes)
            .unwrap_or_else(|| tr("已跳过(--fast)", "skipped(--fast)").to_string());
        let env_str = report
            .total_envs
            .map(|n| format!("{n}/{max_total_envs}"))
            .unwrap_or_else(|| "-".to_string());
        if is_zh() {
            println!(
                "✓ 预算健康: 最低可用 {} (警戒 {:.0} GiB) | 临时盘 {} (上限 {:.0} GiB) | 虚拟环境 {} | 隔离仓 {} 项 ({}) | 历史归档 {} 份",
                format_bytes(report.lowest_free_bytes),
                min_free_gb,
                tmp_str,
                max_tmp_gb,
                env_str,
                report.quarantine_items,
                format_bytes(report.quarantine_bytes),
                report.archive_count
            );
        } else {
            println!(
                "✓ OK: min free {} (min {:.0} GiB) | temp {} (max {:.0} GiB) | envs {} | quarantine {} ({}) | archives {}",
                format_bytes(report.lowest_free_bytes),
                min_free_gb,
                tmp_str,
                max_tmp_gb,
                env_str,
                report.quarantine_items,
                format_bytes(report.quarantine_bytes),
                report.archive_count
            );
        }
    } else {
        for w in &report.warnings {
            println!("! {w}");
        }
    }

    Ok(exit_code)
}

#[derive(Debug, Serialize)]
pub struct CompactScanReport {
    pub generated_at: chrono::DateTime<Utc>,
    pub duration_ms: u64,
    pub disks: Vec<DiskUsage>,
    pub total_reclaimable_bytes: u64,
    pub official_runtimes_count: usize,
    pub official_runtimes_bytes: u64,
    pub official_runtimes: Vec<CompactRuntime>,
    pub envs_summary: CompactEnvSummary,
    pub cleanable_envs: Vec<CompactEnv>,
    pub running_envs: Vec<CompactEnv>,
    pub tmp_summary: CompactTmpSummary,
    pub top_tmp_groups: Vec<CompactTmpGroup>,
    pub cache_total_bytes: u64,
    pub cache_occupied_bytes: u64,
    pub cache_cleanable_bytes: u64,
    pub caches: Vec<CompactCache>,
    pub quarantine_items: usize,
    pub quarantine_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct CompactRuntime {
    pub name: String,
    pub category: String,
    pub size_bytes: u64,
    pub used_by_count: usize,
    pub path: String,
}

#[derive(Debug, Serialize)]
pub struct CompactEnvSummary {
    pub total: usize,
    pub running: usize,
    pub orphan: usize,
    pub stale: usize,
    pub rebuildable: usize,
    pub active: usize,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct CompactEnv {
    pub name: String,
    pub kind: String,
    pub status: String,
    pub size_bytes: u64,
    pub has_manifest: bool,
    pub pids: Vec<u32>,
    pub path: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CompactTmpSummary {
    pub group_count: usize,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
    pub protected_count: usize,
    pub last_24h_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct CompactTmpGroup {
    pub group_key: String,
    pub root: String,
    pub item_count: usize,
    pub total_bytes: u64,
    pub reclaimable_count: usize,
    pub reclaimable_bytes: u64,
    pub locked_count: usize,
}

#[derive(Debug, Serialize)]
pub struct CompactCache {
    pub id: String,
    pub category: crate::domain::CacheCategory,
    pub cleanable_bytes: u64,
    pub name: String,
    pub size_bytes: u64,
    pub auto_cleanable: bool,
    pub clean_hint: String,
    pub path: String,
}

pub fn build_compact_report(report: &ScanReport) -> CompactScanReport {
    let q_items = QuarantineStore::default_store().list_items();
    let quarantine_bytes: u64 = q_items.iter().map(|i| i.size_bytes).sum();

    let official_runtimes: Vec<CompactRuntime> = report
        .runtimes
        .iter()
        .map(|r| CompactRuntime {
            name: r.name.clone(),
            category: r.category.short_label().to_string(),
            size_bytes: r.size_bytes,
            used_by_count: r.used_by_envs.len(),
            path: shorten_home(&r.path),
        })
        .collect();

    let to_compact_env = |e: &crate::domain::EnvEntry| CompactEnv {
        name: e.name.clone(),
        kind: e.kind.short_label().to_string(),
        status: format!("{:?}", e.status),
        size_bytes: e.size_bytes,
        has_manifest: e.reconstruct.has_manifest,
        pids: e.active_pids.iter().map(|p| p.pid).collect(),
        path: shorten_home(&e.path),
        reasons: e.reasons.clone(),
    };

    let cleanable_envs: Vec<CompactEnv> = report
        .envs
        .iter()
        .filter(|e| e.status.is_cleanable_by_default())
        .map(to_compact_env)
        .collect();

    let running_envs: Vec<CompactEnv> = report
        .envs
        .iter()
        .filter(|e| e.status == EnvStatus::Running)
        .map(to_compact_env)
        .collect();

    let mut top_tmp_groups: Vec<CompactTmpGroup> = report
        .tmp_groups
        .iter()
        .map(|g| CompactTmpGroup {
            group_key: g.group_key.clone(),
            root: g.root.label().to_string(),
            item_count: g.item_count,
            total_bytes: g.total_bytes,
            reclaimable_count: g.reclaimable_count,
            reclaimable_bytes: g.reclaimable_bytes,
            locked_count: g.locked_count,
        })
        .collect();
    top_tmp_groups.sort_by_key(|item| std::cmp::Reverse(item.total_bytes));
    top_tmp_groups.truncate(15);

    let caches = report
        .visible_caches()
        .map(|c| CompactCache {
            id: c.id.clone(),
            category: c.category,
            cleanable_bytes: c.cleanable_bytes,
            name: c.name.clone(),
            size_bytes: c.size_bytes,
            auto_cleanable: c.disk_bytes() > 0,
            clean_hint: c.clean_hint.clone(),
            path: shorten_home(&c.path),
        })
        .collect();

    CompactScanReport {
        generated_at: report.generated_at,
        duration_ms: report.duration_ms,
        disks: report.disks.clone(),
        total_reclaimable_bytes: report.total_reclaimable_bytes(),
        official_runtimes_count: report.runtimes.len(),
        official_runtimes_bytes: report.total_runtime_bytes(),
        official_runtimes,
        envs_summary: CompactEnvSummary {
            total: report.envs.len(),
            running: report
                .envs
                .iter()
                .filter(|e| e.status == EnvStatus::Running)
                .count(),
            orphan: report
                .envs
                .iter()
                .filter(|e| e.status == EnvStatus::OrphanOrBroken)
                .count(),
            stale: report
                .envs
                .iter()
                .filter(|e| e.status == EnvStatus::Stale)
                .count(),
            rebuildable: report.rebuildable_env_count(),
            active: report
                .envs
                .iter()
                .filter(|e| e.status == EnvStatus::Active)
                .count(),
            total_bytes: report.total_env_bytes(),
            reclaimable_bytes: report.reclaimable_env_bytes(),
        },
        cleanable_envs,
        running_envs,
        tmp_summary: CompactTmpSummary {
            group_count: report.tmp_groups.len(),
            total_bytes: report.total_tmp_bytes(),
            reclaimable_bytes: report.reclaimable_tmp_bytes(),
            protected_count: report.tmp_protected_count,
            last_24h_bytes: report.tmp_last_24h_bytes,
        },
        top_tmp_groups,
        cache_total_bytes: report.total_cache_bytes(),
        cache_occupied_bytes: report.occupied_cache_bytes(),
        cache_cleanable_bytes: report.cleanable_cache_bytes(),
        caches,
        quarantine_items: q_items.len(),
        quarantine_bytes,
    }
}

fn cmd_scan(args: ScanArgs) -> Result<(), String> {
    let mut cfg = Config::load();
    if !args.paths.is_empty() {
        cfg.scan.project_roots = args.paths;
        cfg.scan.scan_home_wide = false;
    }
    if args.no_home_wide {
        cfg.scan.scan_home_wide = false;
    }
    if args.no_node_modules {
        cfg.scan.include_node_modules = false;
    }
    if args.no_build_artifacts {
        cfg.scan.include_build_artifacts = false;
    }

    let any_flag = args.runtimes || args.envs || args.tmp || args.caches;
    let opts = if any_flag {
        ScanOptions {
            scan_runtimes: args.runtimes,
            scan_envs: args.envs || args.runtimes, // 查正式环境时顺带算好依赖它的 venv 数量
            scan_tmp: args.tmp,
            scan_caches: args.caches,
            check_open_files: true,
        }
    } else {
        ScanOptions::default()
    };

    let mut report = run_full_scan(&cfg, opts, |_| {});
    if any_flag && args.runtimes && !args.envs {
        report.envs.clear();
    }
    if args.json || args.compact {
        let out = if args.compact {
            serde_json::to_string_pretty(&build_compact_report(&report))
        } else {
            serde_json::to_string_pretty(&report)
        }
        .map_err(|e| format!("{}: {e}", tr("JSON 序列化失败", "JSON serialization failed")))?;
        println!("{out}");
        return Ok(());
    }

    print_scan_report(&report);
    Ok(())
}

fn cmd_clean(args: CleanArgs) -> Result<(), String> {
    let mut cfg = Config::load();
    if let Some(k) = args.keep_latest {
        cfg.tmp.keep_latest_per_group = k;
    }
    if let Some(m) = args.min_idle_minutes {
        cfg.tmp.min_idle_minutes = m;
    }

    let scan_envs = matches!(args.target, CleanTargetArg::All | CleanTargetArg::Envs);
    let scan_tmp = matches!(args.target, CleanTargetArg::All | CleanTargetArg::Tmp);

    let report = run_full_scan(
        &cfg,
        ScanOptions {
            scan_runtimes: false,
            scan_envs,
            scan_tmp,
            scan_caches: false,
            check_open_files: true,
        },
        |_| {},
    );

    let only_filters: Vec<String> = args
        .only
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let matches_only = |haystacks: &[String]| -> bool {
        if only_filters.is_empty() {
            return true;
        }
        only_filters.iter().any(|needle| {
            haystacks
                .iter()
                .any(|h| h.to_lowercase().contains(needle.as_str()))
        })
    };

    let env_refs: Vec<_> = report
        .envs
        .iter()
        .filter(|e| {
            if e.is_locked() || args.status.as_deref().is_some_and(|s| !e.status.selected_by(s)) {
                return false;
            }
            if !only_filters.is_empty() {
                let fields = [
                    e.name.clone(),
                    e.path.display().to_string(),
                    shorten_home(&e.path),
                    e.id.clone(),
                ];
                return matches_only(&fields);
            }
            args.status.is_some() || e.status == EnvStatus::OrphanOrBroken
        })
        .collect();

    let tmp_refs: Vec<_> = report
        .tmp_groups
        .iter()
        .flat_map(|g| g.entries.iter())
        .filter(|e| {
            if !only_filters.is_empty() {
                if !e.disposition.is_deletable_manually() {
                    return false;
                }
                let fields = [
                    e.group_key.clone(),
                    e.name.clone(),
                    e.path.display().to_string(),
                ];
                return matches_only(&fields);
            }
            e.disposition == TmpDisposition::Reclaimable
        })
        .collect();

    let mode = if args.permanent {
        CleanMode::Permanent
    } else if args.trash {
        CleanMode::Trash
    } else {
        CleanMode::Quarantine
    };

    let plan = match args.target {
        CleanTargetArg::Envs => plan_from_envs(&env_refs, mode, args.backup_deps, &cfg),
        CleanTargetArg::Tmp => plan_from_tmp_entries(&tmp_refs, mode, false, &cfg),
        CleanTargetArg::All => plan_mixed(&env_refs, &tmp_refs, mode, args.backup_deps, false, &cfg),
    };

    if !args.apply {
        if args.json {
            let out = serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?;
            println!("{out}");
            return Ok(());
        }
        println!(
            "{}",
            tr(
                "=== Dry-Run 预览模式（未删除任何文件，加 --apply 才执行）===",
                "=== Dry-Run Preview (no files modified; pass --apply to execute) ===",
            )
        );
        if is_zh() {
            println!(
                "清理方式: {} | 待清理: {} 项 | 预计释放: {} | 已跳过保护项: {} 项\n",
                plan.mode.label(),
                plan.items.len(),
                format_bytes(plan.total_reclaim_bytes()),
                plan.skipped.len()
            );
        } else {
            println!(
                "Mode: {} | Items: {} | Reclaimable: {} | Protected/Skipped: {}\n",
                plan.mode.label(),
                plan.items.len(),
                format_bytes(plan.total_reclaim_bytes()),
                plan.skipped.len()
            );
        }
        let tag = tr("[待清]", "[plan]");
        for item in plan.items.iter().take(40) {
            println!(
                "  {} {:>10}  {}  ({})",
                tag,
                format_bytes(item.size_bytes),
                shorten_home(&item.path),
                item.reason
            );
        }
        if plan.items.len() > 40 {
            if is_zh() {
                println!("  ... 其余 {} 项已省略", plan.items.len() - 40);
            } else {
                println!("  ... {} more items omitted", plan.items.len() - 40);
            }
        }
        return Ok(());
    }

    let outcome = execute_plan(&plan, AuditAction::ManualClean, &cfg, 60);
    if args.json {
        let out = serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())?;
        println!("{out}");
        return Ok(());
    }

    if is_zh() {
        println!(
            "清理完成：成功 {} 项，已释放 {}，移入延迟隔离仓 {}，二次验锁跳过 {} 项，失败 {} 项。",
            outcome.succeeded,
            format_bytes(outcome.freed_bytes),
            format_bytes(outcome.quarantined_bytes),
            outcome.skipped_runtime,
            outcome.failed
        );
    } else {
        println!(
            "Cleanup complete: {} succeeded, freed {}, quarantined {}, {} skipped busy, {} failed.",
            outcome.succeeded,
            format_bytes(outcome.freed_bytes),
            format_bytes(outcome.quarantined_bytes),
            outcome.skipped_runtime,
            outcome.failed
        );
    }
    for bp in &outcome.backups_created {
        println!(
            "  {} {}",
            tr("[已备份依赖]", "[backup]"),
            shorten_home(bp)
        );
    }
    for err in &outcome.errors {
        eprintln!("  {} {err}", tr("[错误]", "[error]"));
    }
    Ok(())
}

fn cmd_restore(args: RestoreArgs) -> Result<(), String> {
    let store = QuarantineStore::default_store();
    let now = Utc::now();
    match args.action {
        RestoreSubcommand::List { json } => {
            let items = store.list_items();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if items.is_empty() {
                println!(
                    "{}",
                    tr("延迟隔离仓当前为空。", "Quarantine vault is currently empty.")
                );
                return Ok(());
            }
            let total: u64 = items.iter().map(|i| i.size_bytes).sum();
            if is_zh() {
                println!(
                    "延迟隔离仓共 {} 项 · 总计 {}（使用 `devreaper restore apply <ID>` 一键原路还原）:\n",
                    items.len(),
                    format_bytes(total)
                );
            } else {
                println!(
                    "Quarantine vault: {} items · {} total (run `devreaper restore apply <ID>` to restore):\n",
                    items.len(),
                    format_bytes(total)
                );
            }
            for item in items {
                let left_h = (item.expires_at - now).num_hours();
                let exp_label = if left_h <= 0 {
                    tr("已到期", "expired").to_string()
                } else if is_zh() {
                    format!("剩 {left_h}h")
                } else {
                    format!("{left_h}h left")
                };
                println!(
                    "  {:<26} {:>10}  {:<10}  {}",
                    item.id,
                    format_bytes(item.size_bytes),
                    exp_label,
                    shorten_home(&item.original_path)
                );
            }
            Ok(())
        }
        RestoreSubcommand::Apply { id, all } => {
            if all && id.is_some() {
                return Err(tr(
                    "--all 与指定单条 ID 不能同时使用",
                    "--all cannot be combined with a specific item ID",
                )
                .to_string());
            }
            if all {
                let summary = store.restore_all(true);
                if is_zh() {
                    println!(
                        "隔离仓全部还原完成：成功 {} 项 ({})，跳过/错误 {} 项。",
                        summary.restored_count,
                        format_bytes(summary.restored_bytes),
                        summary.errors.len()
                    );
                } else {
                    println!(
                        "Restored all from quarantine: {} item(s) ({}), {} skipped/error(s).",
                        summary.restored_count,
                        format_bytes(summary.restored_bytes),
                        summary.errors.len()
                    );
                }
                for e in summary.errors {
                    eprintln!("  [error] {e}");
                }
                return Ok(());
            }
            let Some(prefix) = id else {
                return Err(tr(
                    "请提供隔离项 ID，或加上 --all 还原全部隔离项",
                    "Provide a quarantine ID, or pass --all to restore everything",
                )
                .to_string());
            };
            let target_id = store.resolve_item(&prefix)?.id;
            let restored = store.restore_item(&target_id, true)?;
            if is_zh() {
                println!(
                    "已原路还原: {} ({})",
                    shorten_home(&restored.original_path),
                    format_bytes(restored.size_bytes)
                );
            } else {
                println!(
                    "Restored: {} ({})",
                    shorten_home(&restored.original_path),
                    format_bytes(restored.size_bytes)
                );
            }
            Ok(())
        }
        RestoreSubcommand::Purge { id, all } => {
            if all && id.is_some() {
                return Err(tr(
                    "--all 与指定单条 ID 不能同时使用",
                    "--all cannot be combined with a specific item ID",
                )
                .to_string());
            }
            if let Some(prefix) = id {
                let target_id = store.resolve_item(&prefix)?.id;
                let reason = tr(
                    "用户手动提前永久清除单条隔离项",
                    "Manually purged single quarantine item",
                );
                let freed = store.purge_one(&target_id, reason, true)?;
                if is_zh() {
                    println!(
                        "已永久清除单条隔离项: {} (释放 {})",
                        target_id,
                        format_bytes(freed)
                    );
                } else {
                    println!(
                        "Permanently purged item {} (freed {})",
                        target_id,
                        format_bytes(freed)
                    );
                }
                return Ok(());
            }
            let summary = if all {
                store.purge_all(true)
            } else {
                store.purge_expired(now, true)
            };
            if is_zh() {
                println!(
                    "隔离仓清理完成：彻底释放 {} 项 ({})，错误 {} 项。",
                    summary.purged_count,
                    format_bytes(summary.freed_bytes),
                    summary.errors.len()
                );
            } else {
                println!(
                    "Quarantine purge complete: permanently freed {} items ({}), {} errors.",
                    summary.purged_count,
                    format_bytes(summary.freed_bytes),
                    summary.errors.len()
                );
            }
            for e in summary.errors {
                eprintln!("  [error] {e}");
            }
            Ok(())
        }
    }
}

fn cmd_guard(args: GuardArgs) -> Result<(), String> {
    let cfg = Config::load();
    match args.action {
        GuardSubcommand::Run { once, dry_run } => {
            let mut engine = GuardEngine::new(cfg);
            if once {
                let r = engine.run_once(dry_run);
                let handled = r.freed_bytes + r.quarantined_bytes;
                if is_zh() {
                    println!(
                        "Guard 巡检完成 ({}): 可用磁盘 {} | 临时目录 {} | 拟处理 {} 项 ({}) | 到期释放 {} 项 ({}) | 低盘预警: {}",
                        if dry_run { "dry-run" } else { "live" },
                        format_bytes(r.disk_available_bytes),
                        format_bytes(r.tmp_total_bytes),
                        r.reaped_items,
                        format_bytes(handled),
                        r.purged_quarantine_items,
                        format_bytes(r.purged_quarantine_bytes),
                        if r.low_disk_alerted { "是" } else { "否" }
                    );
                } else {
                    println!(
                        "Guard tick ({}): disk free {} | temp total {} | handle {} items ({}) | expire purge {} ({}) | low-disk alert: {}",
                        if dry_run { "dry-run" } else { "live" },
                        format_bytes(r.disk_available_bytes),
                        format_bytes(r.tmp_total_bytes),
                        r.reaped_items,
                        format_bytes(handled),
                        r.purged_quarantine_items,
                        format_bytes(r.purged_quarantine_bytes),
                        if r.low_disk_alerted { "yes" } else { "no" }
                    );
                }
                return Ok(());
            }

            let stop = Arc::new(AtomicBool::new(false));
            crate::platform::register_term_signal(Arc::clone(&stop));
            engine.run_loop(stop);
            Ok(())
        }
        GuardSubcommand::Install => {
            let plist = install_guard_service()?;
            if is_zh() {
                println!("后台守护已安装并启动: {}", shorten_home(&plist));
            } else {
                println!("Guard daemon installed and started: {}", shorten_home(&plist));
            }
            Ok(())
        }
        GuardSubcommand::Uninstall => {
            uninstall_guard_service()?;
            println!(
                "{}",
                tr("后台守护已停止并卸载。", "Guard daemon stopped and uninstalled.")
            );
            Ok(())
        }
        GuardSubcommand::Status { json } => {
            let st = guard_status();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&st).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if is_zh() {
                println!(
                    "Guard 后台服务: {} | 已安装: {}",
                    if st.running { "● 运行中" } else { "○ 未运行" },
                    if st.installed { "是" } else { "否" }
                );
            } else {
                println!(
                    "Guard daemon: {} | Installed: {}",
                    if st.running { "● Running" } else { "○ Stopped" },
                    if st.installed { "yes" } else { "no" }
                );
            }
            if let Some(pid) = st.pid {
                let rss = st.rss_bytes.map(format_bytes).unwrap_or_else(|| "-".into());
                if is_zh() {
                    println!("  PID: {pid} | 常驻内存: {rss}");
                } else {
                    println!("  PID: {pid} | RSS Memory: {rss}");
                }
            }
            println!(
                "  {}: {}",
                tr("服务文件", "Plist"),
                shorten_home(&st.plist_path)
            );
            Ok(())
        }
        GuardSubcommand::Logs { limit, json } => {
            let logs = read_recent_audit(limit);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&logs).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if logs.is_empty() {
                println!(
                    "{}",
                    tr("暂无清理或预警记录。", "No cleanup or alert records yet.")
                );
                return Ok(());
            }
            for rec in logs {
                println!(
                    "[{}] {:<12} {:>10}  {}  ({})",
                    rec.timestamp.format("%m-%d %H:%M"),
                    rec.status,
                    format_bytes(rec.bytes),
                    rec.target_name,
                    rec.message
                );
            }
            Ok(())
        }
    }
}

fn print_cache_inventory(caches: &[&CacheEntry], show_id: bool) {
    let occupied = caches.iter().map(|c| c.size_bytes).sum();
    let estimate = caches.iter().map(|c| c.disk_bytes()).sum();
    println!(
        "[{}] {} · {} {} · {} {}",
        tr("开发缓存", "Developer caches"),
        caches.len(),
        tr("实际占用", "On disk"),
        format_bytes(occupied),
        tr("预计可释放", "Est. savings"),
        format_cache_estimate(occupied, estimate),
    );
    for c in caches {
        let id = if show_id { format!("{}  ", c.id) } else { String::new() };
        println!(
            "  {id}{}  {} {}  {} {}  {}  ({})",
            pad_right(&c.name, 24),
            tr("占用", "Size"),
            pad_right(&format_bytes(c.size_bytes), 10),
            tr("预计释放", "Est. savings"),
            pad_right(&c.estimate_label(), 13),
            shorten_home(&c.path),
            c.clean_hint,
        );
    }
}

fn cmd_cache(args: CacheArgs) -> Result<(), String> {
    let caches = scan_dev_caches();
    match args.action {
        CacheSubcommand::List { json, filter } => {
            let caches: Vec<_> = caches.iter().filter(|c| filter.matches(c)).collect();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&caches).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if caches.is_empty() {
                println!(
                    "{}",
                    tr("没有符合条件的开发缓存（至少 10 MiB）。", "No matching caches (minimum 10 MiB).")
                );
                return Ok(());
            }
            print_cache_inventory(&caches, true);
            Ok(())
        }
        CacheSubcommand::Clean { name, json } => {
            let target = resolve_cache(&caches, &name)?;
            let result = clean_cache_measured(target)?;
            let msg = result.message;
            if json {
                let payload = serde_json::json!({
                    "ok": true,
                    "cache": target.name,
                    "command": target.clean_hint,
                    "before_bytes": result.before_bytes,
                    "after_bytes": result.after_bytes,
                    "freed_bytes": result.freed_bytes,
                    "message": msg,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            } else {
                println!("✓ {msg}");
            }
            Ok(())
        }
    }
}

fn cmd_archive(args: ArchiveArgs) -> Result<(), String> {
    let store = ArchiveStore::default_store();
    match args.action {
        ArchiveSubcommand::Create {
            name,
            from,
            summary_file,
            out,
            note,
            max_copy_mb,
            max_total_copy_mb,
            keep_ext,
            reap,
            apply,
            json,
        } => {
            if apply && !reap {
                return Err(tr(
                    "`--apply` 需要配合 `--reap` 使用",
                    "`--apply` requires `--reap`",
                )
                .to_string());
            }
            let summary_markdown = match summary_file {
                Some(p) => {
                    let expanded = expand_tilde(&p.to_string_lossy());
                    Some(
                        fs::read_to_string(&expanded)
                            .map_err(|e| format!("读取总结文件失败 ({}): {e}", expanded.display()))?,
                    )
                }
                None => None,
            };
            let sources: Vec<PathBuf> = from
                .into_iter()
                .map(|p| expand_tilde(&p.to_string_lossy()))
                .collect();
            let out_dir = out.map(|p| expand_tilde(&p.to_string_lossy()));

            let mut manifest = store.create_archive(
                ArchiveCreateOptions {
                    name,
                    sources,
                    out_dir,
                    summary_markdown,
                    note,
                    max_copy_bytes: max_copy_mb.max(1) * 1024 * 1024,
                    max_total_copy_bytes: max_total_copy_mb.max(1) * 1024 * 1024,
                    extra_extensions: keep_ext,
                },
                Utc::now(),
            )?;

            let mut reap_plan = None;
            let mut reap_outcome = None;
            let cfg = Config::load();
            let retention_h = cfg.quarantine.retention_hours;
            if reap {
                let plan = plan_from_archived_sources(&manifest.sources, &manifest.id, &cfg);
                if apply {
                    // 归档已落盘校验成功，现经 5 道安全锁将源目录移入可逆隔离仓
                    let outcome = execute_plan(&plan, AuditAction::ManualClean, &cfg, 5);
                    if outcome.quarantined_bytes > 0 {
                        let _ = store.record_reaped(&mut manifest, outcome.quarantined_bytes, Vec::new());
                    }
                    reap_outcome = Some(outcome);
                } else {
                    reap_plan = Some(plan);
                }
            }

            if json {
                let payload = serde_json::json!({
                    "manifest": manifest,
                    "archive_md": manifest.archive_dir.join("ARCHIVE.md"),
                    "reap_dry_run_plan": reap_plan,
                    "reap_outcome": reap_outcome,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
                return Ok(());
            }

            if is_zh() {
                println!(
                    "✓ 实验归档已创建: {} ({})\n  目录: {}\n  源总计: {} | 已保全小文件: {} 项 ({}) | 跳过大文件: {} 项 ({})",
                    manifest.id,
                    manifest.name,
                    shorten_home(&manifest.archive_dir),
                    format_bytes(manifest.total_source_bytes),
                    manifest.preserved_files.len(),
                    format_bytes(manifest.total_preserved_bytes),
                    manifest.skipped_large_count,
                    format_bytes(manifest.skipped_large_bytes),
                );
            } else {
                println!(
                    "✓ Archive created: {} ({})\n  Dir: {}\n  Sources: {} | Preserved: {} file(s) ({}) | Skipped large: {} ({})",
                    manifest.id,
                    manifest.name,
                    shorten_home(&manifest.archive_dir),
                    format_bytes(manifest.total_source_bytes),
                    manifest.preserved_files.len(),
                    format_bytes(manifest.total_preserved_bytes),
                    manifest.skipped_large_count,
                    format_bytes(manifest.skipped_large_bytes),
                );
            }

            if let Some(plan) = reap_plan {
                if is_zh() {
                    println!(
                        "  [Dry-Run 预览] 拟移入 {retention_h}h 隔离仓: {} 项 ({}) · 跳过保护项: {} 项（加 --apply 执行）",
                        plan.items.len(),
                        format_bytes(plan.total_reclaim_bytes()),
                        plan.skipped.len()
                    );
                } else {
                    println!(
                        "  [Dry-Run] Would quarantine for {retention_h}h: {} item(s) ({}) · skipped: {} (pass --apply to execute)",
                        plan.items.len(),
                        format_bytes(plan.total_reclaim_bytes()),
                        plan.skipped.len()
                    );
                }
            }
            if let Some(out) = reap_outcome {
                if is_zh() {
                    println!(
                        "  ✓ 已安全移入 {retention_h}h 隔离仓: {} 项 ({}) · 验锁跳过: {} · 失败: {}",
                        out.succeeded,
                        format_bytes(out.quarantined_bytes),
                        out.skipped_runtime,
                        out.failed
                    );
                } else {
                    println!(
                        "  ✓ Moved to {retention_h}h Quarantine: {} item(s) ({}) · skipped busy: {} · failed: {}",
                        out.succeeded,
                        format_bytes(out.quarantined_bytes),
                        out.skipped_runtime,
                        out.failed
                    );
                }
            }
            Ok(())
        }
        ArchiveSubcommand::List { json } => {
            let items = store.list_archives();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if items.is_empty() {
                println!(
                    "{}",
                    tr("暂无实验归档记录。", "No experiment archives stored yet.")
                );
                return Ok(());
            }
            let total_kept: u64 = items.iter().map(|i| i.total_preserved_bytes).sum();
            if is_zh() {
                println!(
                    "历史实验归档共 {} 份 · 保全小成果总计 {}（用 `devreaper archive show <ID>` 查看详情）:\n",
                    items.len(),
                    format_bytes(total_kept)
                );
            } else {
                println!(
                    "Experiment archives: {} total · {} preserved (`devreaper archive show <ID>` to inspect):\n",
                    items.len(),
                    format_bytes(total_kept)
                );
            }
            for m in &items {
                println!(
                    "  {:<30}  源 {:>9} -> 存 {:>8} ({} 文件)  {}",
                    m.id,
                    format_bytes(m.total_source_bytes),
                    format_bytes(m.total_preserved_bytes),
                    m.preserved_files.len(),
                    shorten_home(&m.archive_dir)
                );
            }
            Ok(())
        }
        ArchiveSubcommand::Show { id, json } => {
            let (manifest, md) = store.load_archive(&id)?;
            if json {
                let payload = serde_json::json!({
                    "manifest": manifest,
                    "archive_markdown": md,
                });
                println!("{}", serde_json::to_string_pretty(&payload).unwrap());
            } else {
                println!("{md}");
            }
            Ok(())
        }
        ArchiveSubcommand::Search { query, limit, json } => {
            let hits = store.search_archives(&query, limit);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&hits).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if hits.is_empty() {
                if is_zh() {
                    println!("未找到匹配 `{query}` 的实验归档。");
                } else {
                    println!("No experiment archives matched `{query}`.");
                }
                return Ok(());
            }
            if is_zh() {
                println!("匹配 `{query}` 的归档共 {} 份：\n", hits.len());
            } else {
                println!("Matched {} archive(s) for `{query}`:\n", hits.len());
            }
            for h in &hits {
                println!(
                    "  {:<30}  [{}]  存 {:>8}  {}",
                    h.manifest.id,
                    h.manifest.name,
                    format_bytes(h.manifest.total_preserved_bytes),
                    shorten_home(&h.manifest.archive_dir)
                );
                if let Some(ref snip) = h.snippet {
                    println!("    ↳ {snip}");
                }
            }
            Ok(())
        }
    }
}

fn cmd_ports(args: PortsArgs) -> Result<(), String> {
    let workspace = args
        .workspace
        .as_deref()
        .map(|raw| {
            let path = expand_tilde(raw);
            if !path.is_dir() {
                return Err(format!("{}: {raw}", tr("无效工作目录", "Invalid workspace")));
            }
            path.canonicalize().map_err(|err| format!("{raw}: {err}"))
        })
        .transpose()?;
    let mut rows = crate::scanner::ports::list()?;
    rows.retain(|row| {
        args.port.is_none_or(|port| port == row.port)
            && workspace.as_ref().is_none_or(|root| {
                row.cwd.as_deref().is_some_and(|path| {
                    crate::platform::path_is_inside(std::path::Path::new(path), root)
                })
            })
    });
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?
        );
    } else if rows.is_empty() {
        println!(
            "{}",
            tr("没有匹配的 TCP 监听端口", "No matching TCP listeners")
        );
    } else {
        println!(
            "{}  {:>7}  {}  {}",
            pad_right(tr("TCP 监听地址", "TCP listener"), 22),
            "PID",
            pad_right(tr("进程", "Process"), 18),
            tr("工作目录", "Working directory")
        );
        for row in rows {
            let pid = row.pid.map(|p| p.to_string()).unwrap_or_else(|| "—".into());
            println!(
                "{:<22}  {pid:>7}  {}  {}",
                row.endpoints(),
                pad_right(&row.process_label(), 18),
                row.directory()
            );
        }
    }
    Ok(())
}

fn cmd_process(args: ProcessArgs) -> Result<(), String> {
    let (freeze, pids, json) = match args.action {
        ProcessSubcommand::Freeze { pids, json } => (true, pids, json),
        ProcessSubcommand::Resume { pids, json } => (false, pids, json),
    };
    let mut succeeded = Vec::new();
    let mut errors = Vec::new();
    for pid in pids {
        match signal_process(pid, freeze) {
            Ok(()) => succeeded.push(pid),
            Err(e) => errors.push(e),
        }
    }
    if json {
        let payload = serde_json::json!({
            "action": if freeze { "freeze" } else { "resume" },
            "signal": if freeze { "SIGSTOP" } else { "SIGCONT" },
            "succeeded_pids": succeeded,
            "errors": errors,
        });
        println!("{}", serde_json::to_string_pretty(&payload).unwrap());
        if succeeded.is_empty() && !errors.is_empty() {
            return Err(errors.join("; "));
        }
        return Ok(());
    }
    if !succeeded.is_empty() {
        let pid_str = succeeded
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        if is_zh() {
            if freeze {
                println!("✓ 已冻结进程 (SIGSTOP): {pid_str}（可使用 `devreaper process resume {pid_str}` 恢复）");
            } else {
                println!("✓ 已恢复进程继续运行 (SIGCONT): {pid_str}");
            }
        } else if freeze {
            println!("✓ Frozen PID(s) (SIGSTOP): {pid_str}");
        } else {
            println!("✓ Resumed PID(s) (SIGCONT): {pid_str}");
        }
    }
    for e in &errors {
        eprintln!("! {e}");
    }
    if succeeded.is_empty() && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    Ok(())
}

fn cmd_config(args: ConfigArgs) -> Result<(), String> {
    match args.action {
        ConfigSubcommand::Init => {
            let path = Config::save_default_if_missing()?;
            if is_zh() {
                println!("配置文件已就绪: {}", shorten_home(&path));
            } else {
                println!("Config ready at: {}", shorten_home(&path));
            }
            Ok(())
        }
        ConfigSubcommand::Path => {
            println!("{}", Config::config_path().display());
            Ok(())
        }
        ConfigSubcommand::Show => {
            let cfg = Config::load();
            let raw = toml::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
            println!("{raw}");
            Ok(())
        }
        ConfigSubcommand::Protect { kind, target } => {
            let mut cfg = Config::load();
            match kind {
                ProtectKindArg::Env => {
                    let path = expand_tilde(&target);
                    if !cfg.is_protected_env(&path) {
                        cfg.toggle_protected_env(&path);
                    }
                    cfg.save()?;
                    println!("✓ {}: {}", tr("已加入虚拟环境保护白名单", "Protected env"), shorten_home(&path));
                }
                ProtectKindArg::Tmp => {
                    if !cfg.tmp.protected_patterns.iter().any(|p| p == &target) {
                        cfg.toggle_protected_tmp_pattern(&target);
                    }
                    cfg.save()?;
                    println!("✓ {}: {target}", tr("已加入临时目录保护白名单", "Protected temp pattern"));
                }
            }
            Ok(())
        }
        ConfigSubcommand::Unprotect { kind, target } => {
            let mut cfg = Config::load();
            match kind {
                ProtectKindArg::Env => {
                    let path = expand_tilde(&target);
                    if cfg.is_protected_env(&path) {
                        cfg.toggle_protected_env(&path);
                        cfg.save()?;
                        println!("✓ {}: {}", tr("已移出虚拟环境保护白名单", "Unprotected env"), shorten_home(&path));
                    } else {
                        println!("{}", tr("该路径原本不在保护白名单中", "Path was not in env whitelist"));
                    }
                }
                ProtectKindArg::Tmp => {
                    if cfg.tmp.protected_patterns.iter().any(|p| p == &target) {
                        cfg.toggle_protected_tmp_pattern(&target);
                        cfg.save()?;
                        println!("✓ {}: {target}", tr("已移出临时目录保护白名单", "Unprotected temp pattern"));
                    } else {
                        println!("{}", tr("该模式原本不在保护白名单中", "Pattern was not in temp whitelist"));
                    }
                }
            }
            Ok(())
        }
        ConfigSubcommand::Set { key, value } => {
            let mut cfg = Config::load();
            let applied = cfg.set_field(&key, &value)?;
            cfg.save()?;
            if is_zh() {
                println!("✓ 已保存配置: {applied}（后台守护将自动热重载生效）");
            } else {
                println!("✓ Saved config: {applied} (guard daemon hot-reloads automatically)");
            }
            Ok(())
        }
    }
}

pub fn install_skill_by_target(target_name: &str) -> Result<Vec<PathBuf>, String> {
    let target = match target_name.trim().to_ascii_lowercase().as_str() {
        "all" => SkillTargetArg::All,
        "antigravity" => SkillTargetArg::Antigravity,
        "claude" => SkillTargetArg::Claude,
        "codex" => SkillTargetArg::Codex,
        "cursor" => SkillTargetArg::Cursor,
        "grok" | "grok-build" => SkillTargetArg::Grok,
        "muse" | "muse-code" => SkillTargetArg::Muse,
        "pi" => SkillTargetArg::Pi,
        "opencode" => SkillTargetArg::Opencode,
        "dsh" => SkillTargetArg::Dsh,
        "agents" => SkillTargetArg::Agents,
        other => {
            return Err(if is_zh() {
                format!("不支持的 Agent 目标: {other}")
            } else {
                format!("Unsupported agent target: {other}")
            });
        }
    };
    let destinations = resolve_skill_install_dirs(target, None);
    let mut written = Vec::with_capacity(destinations.len());
    for dest in &destinations {
        fs::create_dir_all(dest)
            .map_err(|e| format!("无法创建 Skill 目录 ({}): {e}", dest.display()))?;
        let file = dest.join("SKILL.md");
        fs::write(&file, EMBEDDED_SKILL_MD)
            .map_err(|e| format!("写入 SKILL.md 失败 ({}): {e}", file.display()))?;
        written.push(file);
    }
    Ok(written)
}

fn cmd_skill(args: SkillArgs) -> Result<(), String> {
    match args.action {
        SkillSubcommand::Print => {
            print!("{EMBEDDED_SKILL_MD}");
            Ok(())
        }
        SkillSubcommand::Install { target, dir } => {
            let destinations = resolve_skill_install_dirs(target, dir);
            for dest in &destinations {
                fs::create_dir_all(dest)
                    .map_err(|e| format!("无法创建 Skill 目录 ({}): {e}", dest.display()))?;
                let file = dest.join("SKILL.md");
                fs::write(&file, EMBEDDED_SKILL_MD)
                    .map_err(|e| format!("写入 SKILL.md 失败 ({}): {e}", file.display()))?;
                if is_zh() {
                    println!("✓ 已安装 Skill: {}", shorten_home(&file));
                } else {
                    println!("✓ Installed skill: {}", shorten_home(&file));
                }
            }
            Ok(())
        }
    }
}

fn resolve_skill_install_dirs(target: SkillTargetArg, custom_dir: Option<PathBuf>) -> Vec<PathBuf> {
    if let Some(d) = custom_dir {
        return vec![d];
    }
    let home = home_dir();
    let has_pi_desktop = crate::agent_setup::has_pi_desktop(&home, crate::agent_setup::has_pi_app());

    match target {
        SkillTargetArg::Antigravity => {
            let plugin_skill = home.join(".gemini/config/plugins/devreaper/skills/devreaper");
            if plugin_skill.exists() {
                vec![plugin_skill]
            } else {
                vec![home.join(".gemini/config/skills/devreaper")]
            }
        }
        SkillTargetArg::Claude => vec![home.join(".claude/skills/devreaper")],
        SkillTargetArg::Codex => vec![home.join(".codex/skills/devreaper")],
        SkillTargetArg::Cursor => vec![home.join(".cursor/skills/devreaper")],
        SkillTargetArg::Grok => vec![crate::agent_setup::grok_dir(&home).join("skills/devreaper")],
        SkillTargetArg::Muse => vec![crate::agent_setup::muse_dir(&home).join("skills/devreaper")],
        SkillTargetArg::Pi => vec![crate::agent_setup::pi_skill_dir(&home, crate::agent_setup::has_pi_app())],
        SkillTargetArg::Opencode => vec![crate::agent_setup::opencode_dir(&home).join("skills/devreaper")],
        SkillTargetArg::Dsh => vec![crate::agent_setup::dsh_dir(&home).join("skills/devreaper")],
        SkillTargetArg::Agents => vec![home.join(".agents/skills/devreaper")],
        SkillTargetArg::All => {
            let mut dirs = Vec::new();
            if home.join(".gemini").exists() {
                let plugin_skill = home.join(".gemini/config/plugins/devreaper/skills/devreaper");
                if plugin_skill.exists() {
                    dirs.push(plugin_skill);
                } else {
                    dirs.push(home.join(".gemini/config/skills/devreaper"));
                }
            }
            for (parent, skill_dir) in [
                (home.join(".claude"), home.join(".claude/skills/devreaper")),
                (home.join(".codex"), home.join(".codex/skills/devreaper")),
                (home.join(".cursor"), home.join(".cursor/skills/devreaper")),
                (
                    crate::agent_setup::opencode_dir(&home),
                    crate::agent_setup::opencode_dir(&home).join("skills/devreaper"),
                ),
                (crate::agent_setup::dsh_dir(&home), crate::agent_setup::dsh_dir(&home).join("skills/devreaper")),
            ] {
                if parent.exists() {
                    dirs.push(skill_dir);
                }
            }
            for dir in [crate::agent_setup::grok_dir(&home), crate::agent_setup::muse_dir(&home)] {
                if dir.is_dir() {
                    dirs.push(dir.join("skills/devreaper"));
                }
            }
            // Pi Desktop (`Pi.app` p4)、Pi CLI (`pi-coding-agent`) 等均原生读取通用路径 `~/.agents/skills/`
            if has_pi_desktop || home.join(".pi").exists() || home.join(".agents").exists() {
                dirs.push(home.join(".agents/skills/devreaper"));
            }
            if dirs.is_empty() {
                dirs.push(home.join(".agents/skills/devreaper"));
            }
            dirs
        }
    }
}

fn cmd_setup(args: SetupArgs) -> Result<(), String> {
    let any_flag = args.skill || args.mcp || args.hooks;
    let components = if any_flag {
        SetupComponents {
            skill: args.skill,
            mcp: args.mcp,
            hooks: args.hooks,
        }
    } else {
        SetupComponents::ALL
    };
    let target = match args.target {
        SkillTargetArg::All => "all",
        SkillTargetArg::Antigravity => "antigravity",
        SkillTargetArg::Claude => "claude",
        SkillTargetArg::Codex => "codex",
        SkillTargetArg::Cursor => "cursor",
        SkillTargetArg::Grok => "grok",
        SkillTargetArg::Muse => "muse",
        SkillTargetArg::Pi => "pi",
        SkillTargetArg::Opencode => "opencode",
        SkillTargetArg::Dsh => "dsh",
        SkillTargetArg::Agents => "agents",
    };

    let report = run_agent_setup_default(target, components, args.dry_run, args.uninstall)?;
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
        if report.has_errors() {
            return Err("One or more agent setup steps failed".to_string());
        }
        return Ok(());
    }

    if is_zh() {
        println!(
            "◆ DevReaper Agent 接入配置 ({}) · 二进制: {}\n",
            if args.dry_run {
                "Dry-Run 预览"
            } else if args.uninstall {
                "移除模式"
            } else {
                "写入生效"
            },
            report.binary_path
        );
    } else {
        println!(
            "◆ DevReaper Agent Setup ({}) · binary: {}\n",
            if args.dry_run {
                "Dry-Run"
            } else if args.uninstall {
                "Uninstall"
            } else {
                "Applied"
            },
            report.binary_path
        );
    }

    for c in &report.changes {
        let mark = match c.status.as_str() {
            "updated" | "removed" => "✓",
            "would_update" | "would_remove" => "~",
            "error" => "✕",
            _ => "·",
        };
        println!(
            "  {mark} {:<11} {:<6} {:<12} {}  ({})",
            c.agent, c.component, c.status, c.short_path, c.detail
        );
    }

    if report.has_errors() {
        return Err(tr("部分 Agent 配置写入失败，请查看上方详情", "Some agent setup steps failed").to_string());
    }
    Ok(())
}

fn cmd_env(args: EnvArgs) -> Result<(), String> {
    let cfg = Config::load();
    match args.action {
        EnvSubcommand::Advise { workspace, json } => {
            let ws = match workspace {
                Some(p) => p,
                None => std::env::current_dir().map_err(|e| e.to_string())?,
            };
            if !ws.exists() {
                return Err(format!("工作区路径不存在: {}", ws.display()));
            }
            let report = advise_workspace_envs(&ws, &cfg);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if is_zh() {
                println!(
                    "◆ 工作区环境诊断 [{}]  (磁盘 {}: 可用 {})\n",
                    report.workspace_short,
                    report.disk_name,
                    format_bytes(report.disk_available_bytes)
                );
            } else {
                println!(
                    "◆ Workspace Env Advice [{}]  ({}: {} free)\n",
                    report.workspace_short,
                    report.disk_name,
                    format_bytes(report.disk_available_bytes)
                );
            }
            if !report.workspace_envs.is_empty() {
                println!("{}", tr("[当前工作区已有环境]", "[Workspace Environments]"));
                for e in &report.workspace_envs {
                    let ver = e
                        .python_version
                        .as_deref()
                        .map(|v| format!(" Python {v}"))
                        .unwrap_or_default();
                    println!(
                        "  ● {:<6} {:>10}  {}{}",
                        e.kind,
                        format_bytes(e.size_bytes),
                        e.short_path,
                        ver
                    );
                }
                println!();
            }
            if !report.sibling_envs.is_empty() {
                println!(
                    "{} ({})",
                    tr("[Git Worktree 兄弟环境]", "[Sibling Git Worktree Envs]"),
                    format_bytes(report.duplicate_worktree_bytes)
                );
                for s in &report.sibling_envs {
                    println!(
                        "  · {:<6} {:>10}  {} ({})",
                        s.kind,
                        format_bytes(s.size_bytes),
                        shorten_home(std::path::Path::new(&s.env_path)),
                        s.worktree_short
                    );
                }
                println!();
            }
            println!("{}", tr("[建议]", "[Recommendations]"));
            for rec in &report.recommendations {
                println!("  → {rec}");
            }
            let policy = if report.managed_run.auto_manage {
                tr("Agent 自动托管已开启", "Agent-managed runs enabled")
            } else {
                tr("仅手动托管", "Manual runs only")
            };
            println!("  → {policy} · {}", report.managed_run.command);
            if report.managed_run.auto_manage {
                println!("  → {}", if report.managed_run.auto_archive {
                    tr("智能归档 · 可复用成果选 --archive，纯临时文件选 --scratch-only，未选择时保留现场",
                       "Smart archiving · --archive for reusable results, --scratch-only for disposable files, omit both to retain")
                } else {
                    tr("智能归档已关闭，保留整个任务目录", "Smart archiving is off. The entire task folder is retained.")
                });
            }
            for id in &report.managed_run.recent_archives {
                println!("  → {} devreaper archive show {id}", tr("上次结果", "Previous result"));
            }
            Ok(())
        }
    }
}

fn cmd_hook(args: HookArgs) -> Result<(), String> {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let cfg = Config::load();
    let store = SessionStore::default_store();
    let fmt = match args.format {
        HookFormatArg::Auto => HookFormat::Auto,
        HookFormatArg::Antigravity => HookFormat::Antigravity,
        HookFormatArg::Claude => HookFormat::Claude,
        HookFormatArg::Codex => HookFormat::Codex,
        HookFormatArg::Cursor => HookFormat::Cursor,
        HookFormatArg::Grok => HookFormat::Grok,
        HookFormatArg::Muse => HookFormat::Muse,
        HookFormatArg::Opencode => HookFormat::Opencode,
        HookFormatArg::Pi => HookFormat::Pi,
        HookFormatArg::Dsh => HookFormat::Dsh,
    };
    let out = handle_hook_json_with_format(&raw, fmt, &cfg, &store);
    println!("{out}");
    Ok(())
}

fn cmd_session(args: SessionArgs) -> Result<(), String> {
    let cfg = Config::load();
    let store = SessionStore::default_store();
    let now = Utc::now();

    match args.action {
        SessionSubcommand::List { workspace, json } => {
            let mut sessions = store.list_all();
            if let Some(ws) = workspace.as_deref() {
                sessions.retain(|s| s.matches_workspace(ws));
            }
            for s in &mut sessions {
                s.refresh_live_sizes(None);
            }
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&sessions).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if sessions.is_empty() {
                println!(
                    "{}",
                    tr(
                        "暂无已追踪的 Agent 会话记录。",
                        "No tracked agent sessions yet."
                    )
                );
                return Ok(());
            }
            for s in &sessions {
                let id_short: String = s.conversation_id.chars().take(12).collect();
                let live_envs = s.envs.iter().filter(|e| e.exists).count();
                let live_temps = s.live_temp_count();
                let tmp_bytes = s.total_live_temp_bytes();
                let env_bytes = s.total_live_env_bytes();
                if is_zh() {
                    println!(
                        "  {:<12}  {:<22}  环境 {:>2} ({:>9})  临时 {:>2} ({:>9})  更新于 {}",
                        id_short,
                        pad_right(&s.primary_workspace_label(), 22),
                        live_envs,
                        format_bytes(env_bytes),
                        live_temps,
                        format_bytes(tmp_bytes),
                        format_age(Some(s.updated_at), now),
                    );
                } else {
                    println!(
                        "  {:<12}  {:<22}  envs {:>2} ({:>9})  tmp {:>2} ({:>9})  updated {}",
                        id_short,
                        pad_right(&s.primary_workspace_label(), 22),
                        live_envs,
                        format_bytes(env_bytes),
                        live_temps,
                        format_bytes(tmp_bytes),
                        format_age(Some(s.updated_at), now),
                    );
                }
            }
            Ok(())
        }
        SessionSubcommand::Show {
            id,
            workspace,
            json,
        } => {
            let mut sessions = store.list_all();
            if let Some(ws) = workspace.as_deref() {
                sessions.retain(|s| s.matches_workspace(ws));
            }
            let target = if let Some(prefix) = id.as_deref() {
                sessions
                    .into_iter()
                    .find(|s| s.conversation_id == prefix || s.conversation_id.starts_with(prefix))
            } else {
                sessions.into_iter().next()
            };
            let Some(mut session) = target else {
                if json {
                    println!("null");
                    return Ok(());
                }
                return Err(tr("未找到匹配的会话记录", "No matching session found").to_string());
            };
            session.refresh_live_sizes(None);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&session).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            println!(
                "{} {} [{}]",
                tr("会话", "Session"),
                session.conversation_id,
                session.primary_workspace_label()
            );
            if !session.envs.is_empty() {
                println!("\n{}", tr("[项目环境]", "[Project Envs]"));
                for e in &session.envs {
                    let state = if e.exists { "●" } else { "×" };
                    println!(
                        "  {state} {:<6} {:>10}  {:?}  {}",
                        e.kind.short_label(),
                        format_bytes(e.size_bytes),
                        e.source,
                        shorten_home(&e.path)
                    );
                }
            }
            if !session.temps.is_empty() {
                println!("\n{}", tr("[临时目录与文件]", "[Tracked Temps]"));
                for t in &session.temps {
                    let state = if t.exists { "●" } else { "×" };
                    println!(
                        "  {state} {:>10}  {:?}  {}  ({})",
                        format_bytes(t.size_bytes),
                        t.confidence,
                        t.path.display(),
                        t.origin_tool
                    );
                }
            }
            Ok(())
        }
        SessionSubcommand::Prune { days } => {
            let keep_days = days.unwrap_or(cfg.session.retention_days);
            let removed = store.prune_older_than(keep_days, now);
            if is_zh() {
                println!("✓ 已清理 {removed} 条超过 {keep_days} 天的历史会话账本");
            } else {
                println!("✓ Pruned {removed} session ledger(s) older than {keep_days} day(s)");
            }
            Ok(())
        }
    }
}

fn print_scan_report(report: &ScanReport) {
    let now = Utc::now();
    if is_zh() {
        println!("\n◆ devreaper 体检报告  (耗时 {} ms)", report.duration_ms);
    } else {
        println!("\n◆ devreaper Audit Report  ({} ms)", report.duration_ms);
    }

    for (idx, d) in report.disks.iter().enumerate() {
        let reclaim_suffix = if idx == 0 {
            if is_zh() {
                format!("  |  安全可回收约 {}", format_bytes(report.total_reclaimable_bytes()))
            } else {
                format!("  |  Safe reclaimable: ~{}", format_bytes(report.total_reclaimable_bytes()))
            }
        } else {
            String::new()
        };
        if is_zh() {
            println!(
                "  磁盘 [{}] ({}): 可用 {} / 总计 {}{}",
                d.name,
                d.mount_point.display(),
                format_bytes(d.available_bytes),
                format_bytes(d.total_bytes),
                reclaim_suffix
            );
        } else {
            println!(
                "  Disk [{}] ({}): {} free / {} total{}",
                d.name,
                d.mount_point.display(),
                format_bytes(d.available_bytes),
                format_bytes(d.total_bytes),
                reclaim_suffix
            );
        }
    }

    if !report.runtimes.is_empty() {
        if is_zh() {
            println!(
                "\n[正式基础环境 · 无需清理/受保护] 共 {} 项 · 工具链体积 {}",
                report.runtimes.len(),
                format_bytes(report.total_runtime_bytes())
            );
        } else {
            println!(
                "\n[Official Base Runtimes · Protected / Do Not Clean] {} total · {}",
                report.runtimes.len(),
                format_bytes(report.total_runtime_bytes())
            );
        }
        for rt in &report.runtimes {
            let sz = if rt.size_bytes > 0 {
                format_bytes(rt.size_bytes)
            } else {
                tr("系统/单文件", "sys/bin").to_string()
            };
            let dep = if !rt.used_by_envs.is_empty() {
                if is_zh() {
                    format!(" [被 {} 个项目环境依赖]", rt.used_by_envs.len())
                } else {
                    format!(" [used by {} venv(s)]", rt.used_by_envs.len())
                }
            } else {
                String::new()
            };
            println!(
                "  {} {:<7} {:>10}  {}  {}{}",
                pad_right(tr("🛡 正式", "🛡 Base"), 7),
                rt.category.short_label(),
                sz,
                pad_right(&rt.name, 30),
                shorten_home(&rt.path),
                dep
            );
        }
    }

    if !report.envs.is_empty() {
        if is_zh() {
            println!(
                "\n[环境与构建] 共 {} 项 · 总计 {} · 运行中 {} · 孤儿/损坏 {} · 长期闲置 {} · 可重建 {}",
                report.envs.len(),
                format_bytes(report.total_env_bytes()),
                report.running_env_count(),
                report.orphan_env_count(),
                report.stale_env_count(),
                report.rebuildable_env_count()
            );
        } else {
            println!(
                "\n[Environments & builds] {} total · {} · running {} · orphan/broken {} · stale {} · rebuildable {}",
                report.envs.len(),
                format_bytes(report.total_env_bytes()),
                report.running_env_count(),
                report.orphan_env_count(),
                report.stale_env_count(),
                report.rebuildable_env_count()
            );
        }
        for env in &report.envs {
            let ram = if env.total_rss_bytes() > 0 {
                format!(" [RAM {}]", format_bytes(env.total_rss_bytes()))
            } else {
                String::new()
            };
            let manifest = if env.reconstruct.has_manifest {
                tr("✓有清单", "✓manifest")
            } else {
                tr("!无清单", "!no-lock ")
            };
            println!(
                "  {} {:<6} {:>10}  {} {}  ({}){}",
                pad_right(env.status.badge(), 7),
                env.kind.short_label(),
                format_bytes(env.size_bytes),
                pad_right(&env.name, 38),
                pad_right(manifest, 9),
                format_age(env.last_active_at, now),
                ram
            );
        }
    }

    let caches: Vec<_> = report.visible_caches().collect();
    if !caches.is_empty() {
        println!();
        print_cache_inventory(&caches, false);
    }

    if !report.tmp_groups.is_empty() {
        if is_zh() {
            println!(
                "\n[临时目录聚合] 共 {} 组 · 总计 {} · 可安全回收 {} · 近24h新增 {} · 已保护系统项 {}",
                report.tmp_groups.len(),
                format_bytes(report.total_tmp_bytes()),
                format_bytes(report.reclaimable_tmp_bytes()),
                format_bytes(report.tmp_last_24h_bytes),
                report.tmp_protected_count
            );
        } else {
            println!(
                "\n[Temp Groups] {} groups · {} total · {} reclaimable · {} last 24h · {} protected",
                report.tmp_groups.len(),
                format_bytes(report.total_tmp_bytes()),
                format_bytes(report.reclaimable_tmp_bytes()),
                format_bytes(report.tmp_last_24h_bytes),
                report.tmp_protected_count
            );
        }
        for g in report.tmp_groups.iter().take(20) {
            let lock_str = if g.locked_count > 0 {
                if is_zh() {
                    format!(" [{}占用]", g.locked_count)
                } else {
                    format!(" [{} busy]", g.locked_count)
                }
            } else {
                String::new()
            };
            if is_zh() {
                println!(
                    "  {:>10}  {}  {:>4} 项  {:<13}  可收 {:>10} ({}项){}",
                    format_bytes(g.total_bytes),
                    pad_right(&g.group_key, 18),
                    g.item_count,
                    g.root.label(),
                    format_bytes(g.reclaimable_bytes),
                    g.reclaimable_count,
                    lock_str
                );
            } else {
                println!(
                    "  {:>10}  {}  {:>4} runs  {:<13}  free {:>10} ({}){}",
                    format_bytes(g.total_bytes),
                    pad_right(&g.group_key, 18),
                    g.item_count,
                    g.root.label(),
                    format_bytes(g.reclaimable_bytes),
                    g.reclaimable_count,
                    lock_str
                );
            }
        }
        if report.tmp_groups.len() > 20 {
            if is_zh() {
                println!(
                    "  ... 其余 {} 个小组已折叠，直接运行 `devreaper` 进入交互界面查看全部",
                    report.tmp_groups.len() - 20
                );
            } else {
                println!(
                    "  ... {} more groups collapsed; run `devreaper` for the interactive TUI",
                    report.tmp_groups.len() - 20
                );
            }
        }
    }
    println!();
}

fn cmd_worktree(args: WorktreeArgs) -> Result<(), String> {
    use crate::scanner::worktrees::{
        WorktreeScanOptions, execute_worktree_clean, plan_worktree_clean, scan_worktrees,
    };

    let cfg = Config::load();
    match args.action {
        WorktreeSubcommand::List {
            workspace,
            paths,
            no_home_wide,
            stale_days,
            json,
        } => {
            if let Some(ws) = &workspace
                && !ws.exists()
            {
                return Err(format!(
                    "{}: {}",
                    tr("无效工作目录", "Invalid workspace"),
                    ws.display()
                ));
            }
            let report = scan_worktrees(
                &cfg,
                &WorktreeScanOptions {
                    workspace,
                    extra_roots: paths,
                    scan_home_wide: !no_home_wide,
                    stale_days,
                    check_open_files: true,
                },
            );
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if report.worktrees.is_empty() {
                println!(
                    "{}",
                    tr(
                        "未发现关联的 Git Worktree。",
                        "No linked Git worktrees found."
                    )
                );
                return Ok(());
            }
            if is_zh() {
                println!(
                    "◆ Git Worktree 审计（{} ms）· {} 个仓库 · {} 个 Worktree · 总占 {}（内含环境/构建 {}）· 可安全回收 {} 项 ({})\n",
                    report.duration_ms,
                    report.repo_count,
                    report.worktree_count,
                    format_bytes(report.total_bytes),
                    format_bytes(report.env_bytes),
                    report.cleanable_count,
                    format_bytes(report.cleanable_bytes),
                );
            } else {
                println!(
                    "◆ Git Worktree Audit ({} ms) · {} repo(s) · {} worktree(s) · {} total ({} envs/builds) · {} cleanable ({})\n",
                    report.duration_ms,
                    report.repo_count,
                    report.worktree_count,
                    format_bytes(report.total_bytes),
                    format_bytes(report.env_bytes),
                    report.cleanable_count,
                    format_bytes(report.cleanable_bytes),
                );
            }
            for wt in &report.worktrees {
                let branch = wt
                    .branch
                    .as_deref()
                    .or(wt.head_sha.as_deref())
                    .unwrap_or("detached");
                let marker = if wt.cleanable { "✓" } else { "·" };
                println!(
                    "  {marker} {:>10}  {}  {}  [{}]  {}",
                    format_bytes(wt.total_bytes),
                    pad_right(wt.status.label(), 18),
                    pad_right(&format!("{}/{}", wt.repo_name, wt.name), 26),
                    branch,
                    wt.short_path
                );
                println!("      ↳ {}", wt.reason);
            }
            if report.cleanable_count > 0 {
                println!(
                    "\n{}",
                    tr(
                        "提示：运行 `devreaper worktree clean` 预览回收计划，确认后再加 `--apply` 执行。",
                        "Tip: Run `devreaper worktree clean` to preview cleanup, then add `--apply` after review."
                    )
                );
            }
            Ok(())
        }
        WorktreeSubcommand::Clean {
            workspace,
            paths,
            no_home_wide,
            only,
            min_idle_days,
            apply,
            json,
        } => {
            if let Some(ws) = &workspace
                && !ws.exists()
            {
                return Err(format!(
                    "{}: {}",
                    tr("无效工作目录", "Invalid workspace"),
                    ws.display()
                ));
            }
            let report = scan_worktrees(
                &cfg,
                &WorktreeScanOptions {
                    workspace,
                    extra_roots: paths,
                    scan_home_wide: !no_home_wide,
                    stale_days: 14,
                    check_open_files: true,
                },
            );
            let plan = plan_worktree_clean(&report, &only, min_idle_days);
            if !apply {
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?
                    );
                    return Ok(());
                }
                if plan.items.is_empty() {
                    println!(
                        "{}",
                        tr(
                            "预览未找到可清理的 Git Worktree。运行 devreaper worktree list 可查看保护原因，包括 Git 忽略的本地文件。",
                            "No cleanable Git worktrees. Run devreaper worktree list to see protection reasons, including Git-ignored local files."
                        )
                    );
                    return Ok(());
                }
                if is_zh() {
                    println!(
                        "◆ Git Worktree 清理预览（Dry-Run）：{} 项可安全回收，预计释放 {}（跳过受保护 {} 项）\n",
                        plan.item_count,
                        format_bytes(plan.total_reclaim_bytes),
                        plan.skipped.len()
                    );
                } else {
                    println!(
                        "◆ Git Worktree Cleanup Preview (Dry-Run): {} item(s), {} total ({} protected/skipped)\n",
                        plan.item_count,
                        format_bytes(plan.total_reclaim_bytes),
                        plan.skipped.len()
                    );
                }
                for item in &plan.items {
                    println!(
                        "  {:>10}  {:<19}  {}  ({})",
                        format_bytes(item.size_bytes),
                        item.action,
                        item.short_path,
                        item.reason
                    );
                }
                println!(
                    "\n{}",
                    tr(
                        "核对无误后请追加 `--apply` 执行（不使用 `--force`，Git 会再次校验无未提交改动）。",
                        "Review paths above and re-run with `--apply` to execute (runs without `--force`)."
                    )
                );
                return Ok(());
            }

            let outcome = execute_worktree_clean(&plan, &cfg);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())?
                );
                return if outcome.ok {
                    Ok(())
                } else {
                    Err(outcome.errors.join("; "))
                };
            }
            if is_zh() {
                println!(
                    "✓ Git Worktree 清理完成：移除 {} 个 · 修剪元数据 {} 个 · 运行时保护跳过 {} 个 · 失败 {} 个 · 释放 {}",
                    outcome.removed_count,
                    outcome.pruned_count,
                    outcome.skipped_runtime,
                    outcome.failed,
                    format_bytes(outcome.reclaimed_bytes)
                );
            } else {
                println!(
                    "✓ Git Worktree cleanup complete: {} removed · {} pruned · {} skipped at runtime · {} failed · {} reclaimed",
                    outcome.removed_count,
                    outcome.pruned_count,
                    outcome.skipped_runtime,
                    outcome.failed,
                    format_bytes(outcome.reclaimed_bytes)
                );
            }
            for err in &outcome.errors {
                eprintln!("  ! {err}");
            }
            if outcome.ok {
                Ok(())
            } else {
                Err(outcome.errors.join("; "))
            }
        }
    }
}

fn cmd_storage(args: StorageArgs) -> Result<(), String> {
    use crate::scanner::storage::{StorageScanOptions, scan_heavy_storage};

    let report = scan_heavy_storage(StorageScanOptions {
        min_bytes: args.min_mb.saturating_mul(1024 * 1024),
        include_docker: args.docker,
        top_items_limit: 5,
    });
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if report.entries.is_empty() && report.docker.is_none() {
        println!(
            "{}",
            tr(
                "未发现大于阈值的本地 AI 模型、浏览器运行时或容器虚拟盘占用（只读透视）。",
                "No local AI model stores, browser runtimes or container VM disks found above the threshold (read-only)."
            )
        );
        return Ok(());
    }
    if is_zh() {
        println!(
            "◆ 重型资产占用只读透视（{} ms · 按真实分配磁盘块计，绝不自动删除）\n  合计 {} · AI 模型 {} · 容器/虚拟盘 {} · 浏览器运行时 {}\n",
            report.duration_ms,
            format_bytes(report.total_bytes),
            format_bytes(report.ai_models_bytes),
            format_bytes(report.containers_bytes),
            format_bytes(report.browser_runtimes_bytes),
        );
    } else {
        println!(
            "◆ Heavy Local Storage Footprint ({} ms · read-only, allocated disk blocks)\n  Total {} · AI models {} · Containers/VMs {} · Browser runtimes {}\n",
            report.duration_ms,
            format_bytes(report.total_bytes),
            format_bytes(report.ai_models_bytes),
            format_bytes(report.containers_bytes),
            format_bytes(report.browser_runtimes_bytes),
        );
    }
    for entry in &report.entries {
        println!(
            "  {:>10}  {}  {}  {}",
            format_bytes(entry.size_bytes),
            pad_right(entry.category.label(), 16),
            pad_right(&entry.name, 22),
            entry.short_path
        );
        for child in &entry.top_items {
            println!("      · {:>10}  {}", format_bytes(child.size_bytes), child.name);
        }
        println!(
            "      ↳ {}: {}",
            tr("官方管理命令", "Manage with"),
            entry.manage_hint
        );
    }
    if let Some(docker) = &report.docker {
        println!();
        if docker.available {
            if is_zh() {
                println!(
                    "[Docker 实时明细] 总占 {} · 可安全回收 {}",
                    format_bytes(docker.total_bytes),
                    format_bytes(docker.reclaimable_bytes)
                );
            } else {
                println!(
                    "[Docker Live Breakdown] {} total · {} reclaimable",
                    format_bytes(docker.total_bytes),
                    format_bytes(docker.reclaimable_bytes)
                );
            }
            for item in &docker.items {
                println!(
                    "  {:<15} {:>10}  ({}: {})  ↳ {}",
                    item.kind,
                    item.size_raw,
                    tr("可回收", "reclaimable"),
                    item.reclaimable_raw,
                    item.manage_hint
                );
            }
        } else if let Some(err) = &docker.error {
            println!("  [Docker] {err}");
        }
    } else {
        println!(
            "\n{}",
            tr(
                "提示：如需查看 Docker 镜像与构建缓存细分，请追加 `--docker`（只读查询 `docker system df`）。",
                "Tip: Pass `--docker` to include a read-only `docker system df` breakdown."
            )
        );
    }
    Ok(())
}
