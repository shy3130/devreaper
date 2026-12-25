//! Disposable space belongs to one explicit foreground run. A hook, idle timeout, or a
//! path mentioned in chat is never sufficient authority to clean a project directory.
mod environment;
pub(crate) mod finish;
mod monitor;

use crate::cleaner::ArchiveStore;
use crate::config::Config;
use crate::domain::format_bytes;
use crate::i18n::tr;
use chrono::{DateTime, Utc};
use clap::{Args, Subcommand, ValueEnum};
use environment::Selection;
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MIB: u64 = 1024 * 1024;

#[derive(Debug, Args)]
pub struct TaskArgs {
    #[command(subcommand)]
    action: TaskAction,
}

#[derive(Debug, Subcommand)]
enum TaskAction {
    /// Run one trusted job. Only its private scratch and outputs can be quarantined.
    Run(RunArgs),
    /// Show task folders still on disk (active, retained, failed or restored)
    List {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
enum PythonMode {
    Auto,
    Off,
    Temporary,
}

#[derive(Debug, Args)]
struct RunArgs {
    /// Agent-selected run. Respect the local automation switch and keep unverified outputs.
    #[arg(long, conflicts_with_all = ["stop_on_limit", "reuse_from"])]
    auto: bool,
    /// Select reusable results for archiving. Required to archive an agent-selected run.
    #[arg(long, conflicts_with = "scratch_only")]
    archive: bool,
    /// Only disposable scratch is expected. Quarantine it only if no results appear.
    #[arg(long)]
    scratch_only: bool,
    /// A short label for the archive. Defaults to the current project name.
    #[arg(long)]
    name: Option<String>,
    /// For python/python3: reuse a local venv, inherit the shell, or create a disposable venv
    #[arg(long, value_enum, default_value = "auto")]
    python: PythonMode,
    /// Explicitly reuse a trusted sibling worktree's Python env or Cargo target with matching inputs
    #[arg(long, conflicts_with = "python")]
    reuse_from: Option<PathBuf>,
    /// Budget for this private task directory, in MiB (default guard.tmp_max_gb)
    #[arg(long,value_parser=clap::value_parser!(u64).range(1..=1048576))]
    max_temp_mib: Option<u64>,
    /// Stop this job if observed over budget. Otherwise only warn.
    #[arg(long)]
    stop_on_limit: bool,
    /// 墙钟超时秒数（超时先 SIGTERM 再 SIGKILL 进程组）；默认不设超时
    #[arg(long, value_name = "SECS")]
    pub timeout_secs: Option<u64>,
    /// Keep the task directory even after a verified archive
    #[arg(long)]
    keep: bool,
    /// Inspect environment selection and budget without starting a job or writing files
    #[arg(long)]
    dry_run: bool,
    /// Emit the final JSON report on stderr, preserving the program's stdout
    #[arg(long)]
    json: bool,
    /// Foreground program and its arguments, following --
    #[arg(last=true,required=true,num_args=1..)]
    command: Vec<OsString>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum FinishMode {
    Retain,
    Archive,
    ScratchOnly,
}

impl RunArgs {
    fn finish_mode(&self, enabled: bool) -> FinishMode {
        if !enabled || (self.scratch_only && self.keep) {
            FinishMode::Retain
        } else if self.scratch_only {
            FinishMode::ScratchOnly
        } else if self.archive || !self.auto {
            // Manual runs still opt in by writing to the dedicated results folder.
            FinishMode::Archive
        } else {
            // An older agent may only pass --auto. Never infer consent from a log file.
            FinishMode::Retain
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    #[serde(default)]
    pub automatic: bool,
    // The directory keeps its identity across the same-volume quarantine rename.
    directory_key: Option<u64>,
    pub workspace: PathBuf,
    pub started_at: DateTime<Utc>,
    pub budget_bytes: u64,
    pub peak_bytes: u64,
    pub python_env: Option<PathBuf>,
    pub temporary_python: bool,
    pub cargo_target: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunAdvice {
    pub auto_manage: bool,
    pub auto_archive: bool,
    pub archive_policy: &'static str,
    pub command: &'static str,
    pub budget_bytes: u64,
    pub project_python_env: Option<PathBuf>,
    pub recent_archives: Vec<String>,
}

fn budget(config: &Config) -> u64 {
    ((config.guard.tmp_max_gb * 1024.0 * MIB as f64) as u64).max(MIB)
}

// Shared by session hooks and MCP initialization. Never include user-controlled
// paths, arguments or chat content in these model instructions.
pub(crate) fn agent_guidance(config: &Config) -> Option<&'static str> {
    config.session.automatic_tasks_enabled().then_some(
        "DevReaper: Skip routine builds, tests, lint, installs, quick checks, services, interactive, detached and already managed jobs. \
         For authorized long or scratch-heavy foreground jobs in trusted projects, check env_advise or `devreaper env advise --workspace . --json` first. \
         If managed_run.auto_manage is true, reuse compatible environments and manage the job once, even when DevReaper was not mentioned. \
         Judge result value independently of duration. If unsure or managed_run.auto_archive is false, use `devreaper task run --auto -- <program> [args]` and retain the folder. \
         Otherwise choose `--auto --archive` for reusable findings (backtest metrics, comparisons, training evaluations) or `--auto --scratch-only` for confirmed disposable scratch (large build with deliverables kept outside). \
         Put these flags before --. Use TMPDIR for scratch and DEVREAPER_RESULTS_DIR for small findings. Never archive routine logs or invent results. Keep datasets and checkpoints outside. \
         Respect opt-outs. Never repeat a job for tracking or clean other files. Report any archive, restore ID or retained folder.",
    )
}

pub fn advise(workspace: &Path, config: &Config) -> RunAdvice {
    let recent_archives = ArchiveStore::default_store()
        .list_archives()
        .into_iter()
        .filter(|m| m.task.as_ref().is_some_and(|t| t.workspace == workspace))
        .take(3)
        .map(|m| m.id)
        .collect();
    RunAdvice {
        auto_manage: config.session.automatic_tasks_enabled(),
        auto_archive: config.session.auto_archive_tasks,
        archive_policy: if !config.session.auto_archive_tasks {
            "Smart archiving is off. Leave the entire task folder in place. Do not archive or clean it without a separate request."
        } else if !config.session.automatic_tasks_enabled() {
            "Only manage a job on explicit request. Manual task runs archive nonempty selected results by default."
        } else {
            "Use --auto --archive for reusable findings only or --auto --scratch-only for known disposable files with no results. Place flags before --. Routine logs do not merit archiving. If unsure use --auto alone to retain everything."
        },
        command: if config.session.automatic_tasks_enabled() {
            "devreaper task run --auto -- <program> [args...]"
        } else {
            "devreaper task run -- <program> [args...]"
        },
        budget_bytes: budget(config),
        project_python_env: environment::project_python(workspace),
        recent_archives,
    }
}

fn task_dir() -> PathBuf {
    Config::data_dir().join("tasks")
}

pub fn execute(args: TaskArgs) -> Result<i32, String> {
    match args.action {
        TaskAction::Run(run) => launch(run),
        TaskAction::List { json } => {
            let root = task_dir();
            let mut paths = Vec::new();
            if root.try_exists().map_err(|e| e.to_string())? {
                for item in fs::read_dir(root).map_err(|e| e.to_string())? {
                    let item = item.map_err(|e| e.to_string())?;
                    if item.file_type().is_ok_and(|ft| ft.is_dir())
                        && item.file_name().to_string_lossy().starts_with("run-")
                    {
                        paths.push(item.path());
                    }
                }
            }
            paths.sort();
            if json {
                println!("{}", serde_json::json!({"directories":paths}));
            } else if paths.is_empty() {
                println!("{}", tr("没有保留的任务目录", "No task folders on disk"));
            } else {
                for path in paths {
                    println!("{}", path.display());
                }
            }
            Ok(0)
        }
    }
}

fn launch(args: RunArgs) -> Result<i32, String> {
    let config = Config::load_for_task();
    if args.auto {
        if !config.session.automatic_tasks_enabled() {
            return Err(tr(
                "自动托管已关闭，未启动程序",
                "Automatic task management is off. Program not started",
            )
            .into());
        }
        if std::env::var_os("DEVREAPER_TASK_ID").is_some() {
            return Err(tr(
                "当前已在托管任务中，未启动嵌套任务",
                "Already in a managed task. Nested job not started",
            )
            .into());
        }
    }
    let workspace = fs::canonicalize(".").map_err(|e| e.to_string())?;
    let selected = Selection::resolve(&args, &workspace)?;
    let limit = args
        .max_temp_mib
        .map(|n| n * MIB)
        .unwrap_or_else(|| budget(&config));
    let plan = args.finish_mode(config.session.auto_archive_tasks);
    if args.dry_run {
        println!(
            "{}",
            serde_json::json!({
                "dry_run":true,"automatic":args.auto,"workspace":workspace,"environment":selected,"python":args.python,
                "budget_bytes":limit,"stop_on_limit":args.stop_on_limit,"timeout_secs":args.timeout_secs,
                "finish_mode":plan,"auto_archive":plan == FinishMode::Archive,
                "quarantine_on_success":plan != FinishMode::Retain && !args.keep,
                "requires_nonempty_result":plan == FinishMode::Archive,
                "retention_hours":config.quarantine.retention_hours.max(1),
                "tasks_dir":task_dir()
            })
        );
        return Ok(0);
    }
    let base = task_dir();
    fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    if base.is_symlink() || !base.is_absolute() {
        return Err("Invalid task root".into());
    }
    let dir = tempfile::Builder::new()
        .prefix("run-")
        .rand_bytes(12)
        .tempdir_in(&base)
        .map_err(|e| e.to_string())?;
    let path = dir.path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    for sub in ["tmp", "results"] {
        fs::create_dir(path.join(sub)).map_err(|e| e.to_string())?;
    }
    let temporary_python = args.python == PythonMode::Temporary;
    if temporary_python {
        fs::create_dir(path.join(".venv")).map_err(|e| e.to_string())?;
    }
    let identity = finish::Layout::read(path, temporary_python)
        .ok_or("Unable to verify private task directories")?;
    // From this point on even failure to exec must leave every user file recoverable.
    let root = dir.keep();
    let id = root.file_name().unwrap().to_string_lossy().into_owned();
    let label = args
        .name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| workspace.file_name().and_then(OsStr::to_str))
        .unwrap_or("experiment");
    eprintln!(
        "[DevReaper] {} {} · {} {} · DEVREAPER_RESULTS_DIR={}",
        if args.auto {
            tr("自动托管", "Agent-managed task")
        } else {
            tr("任务", "Task")
        },
        id,
        tr("预算", "Budget"),
        format_bytes(limit),
        root.join("results").display()
    );
    let started_at = Utc::now();
    let mut report = finish::Report::default();
    let result = selected
        .prepare(&args, &root, limit)
        .and_then(|cmd| {
            monitor::run(
                cmd,
                &root,
                limit,
                args.stop_on_limit,
                args.timeout_secs.map(Duration::from_secs),
            )
        })
        .unwrap_or_else(|error| {
            report.reason = Some(error);
            monitor::Outcome {
                code: 1,
                peak: crate::scanner::size::measure_path(&root).bytes,
                ..Default::default()
            }
        });
    let task = TaskRecord {
        id,
        automatic: args.auto,
        directory_key: Some(identity.root),
        workspace: workspace.clone(),
        started_at,
        budget_bytes: limit,
        peak_bytes: result.peak,
        python_env: selected.python_env,
        temporary_python,
        cargo_target: selected.cargo_target,
    };
    // A user may switch archiving off during a long run. Never opt a job
    // into archiving retroactively if it started with the setting off.
    let current = Config::load_for_task();
    let enabled = config.session.auto_archive_tasks && current.session.auto_archive_tasks;
    let mode = args.finish_mode(enabled);
    let mut code = result.code;
    if code == 0 && !result.busy && mode == FinishMode::Retain {
        report.reason = Some(
            if !enabled {
                tr(
                    "智能归档已关闭，保留整个任务目录",
                    "Smart archiving is off. Entire task folder retained.",
                )
            } else {
                tr(
                    "未选择归档或隔离，保留整个任务目录",
                    "No archive or quarantine requested. Entire task folder retained.",
                )
            }
            .into(),
        );
    } else if code == 0 && !result.busy {
        if let Err(msg) =
            finish::complete(&root, &identity, &task, label, &args, &current, &mut report)
        {
            report.reason = Some(msg);
            code = 1;
        }
    } else if report.reason.is_none() {
        report.reason = Some(
            if result.busy {
                tr("仍有子进程，暂不归档", "Workers still active")
            } else if result.timed_out {
                tr("任务超出墙钟超时被终止", "Job killed after wall-clock timeout")
            } else if result.stopped {
                tr("任务已中止", "Job stopped")
            } else {
                tr("任务未成功完成", "Job did not complete successfully")
            }
            .into(),
        );
    }
    if args.json {
        eprintln!(
            "{}",
            serde_json::json!({"task":task,"exit_code":code,"root":root,"finish_mode":mode,"auto_archive":mode == FinishMode::Archive,
            "budget_exceeded":result.peak>limit,"stopped":result.stopped,"timed_out":result.timed_out,"outcome":report,
            "retention_hours":current.quarantine.retention_hours.max(1)})
        );
    } else {
        eprintln!(
            "[DevReaper] {} {} · {} {} · {} {}",
            tr("峰值", "Peak"),
            format_bytes(result.peak),
            tr("移入隔离仓", "Quarantined"),
            format_bytes(report.quarantined_bytes),
            tr("到期释放", "Expired and freed"),
            format_bytes(report.freed_bytes)
        );
        if let Some(archive) = report.archive_dir {
            eprintln!("{} {}", tr("归档", "Archive"), archive.display());
        }
        if let Some(id) = report.quarantine_id {
            eprintln!(
                "{} ({}h) devreaper restore apply {id}",
                tr("还原", "Restore"),
                current.quarantine.retention_hours.max(1)
            );
            if let Some(reason) = report.reason {
                eprintln!("[DevReaper] {reason}");
            }
        } else {
            eprintln!(
                "{} {} {}",
                tr("已保留", "Kept"),
                root.display(),
                report.reason.unwrap_or_default()
            );
        }
    }
    Ok(code)
}
