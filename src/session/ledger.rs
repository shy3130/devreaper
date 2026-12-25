use crate::config::Config;
use crate::domain::{EnvKind, stable_path_id};
use crate::platform::{is_special_file, normalize_for_match, system_tmp_path};
use crate::scanner::env_detector::{discover_envs_in_dir, is_uv_venv, is_valid_python_venv};
use crate::scanner::size::{measure_path, measure_path_with_budget};
use crate::scanner::tmp_scanner::{configured_tmp_roots, derive_tmp_group_key};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

const MAX_PENDING_SNAPSHOTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAgent {
    Antigravity,
    Claude,
    Codex,
    Cursor,
    Grok,
    Muse,
    Opencode,
    Pi,
    Dsh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvSource {
    PreExisting,
    ActiveInCmd,
    CreatedInSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionConfidence {
    Exact,
    Inferred,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackedEnv {
    pub path: PathBuf,
    pub name: String,
    pub kind: EnvKind,
    pub size_bytes: u64,
    pub source: EnvSource,
    pub exists: bool,
    pub first_seen_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackedTemp {
    pub path: PathBuf,
    pub name: String,
    pub group_key: String,
    pub size_bytes: u64,
    pub is_dir: bool,
    pub confidence: AttributionConfidence,
    pub origin_tool: String,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreToolSnapshot {
    pub captured_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<super::growth::Baseline>,
    /// 顶层临时条目路径 -> (mtime_secs, mtime_nanos)
    pub tmp_entries: HashMap<PathBuf, (i64, u32)>,
    /// 执行前目标目录下已发现的环境路径
    pub env_paths: Vec<PathBuf>,
    /// 本次命令解析到的工作目录列表
    pub target_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NoticeState {
    pub session_start_notified: bool,
    #[serde(default)]
    pub task_guidance_sent: bool,
    pub last_notified_env_paths: Vec<PathBuf>,
    pub last_notified_active_envs: Vec<PathBuf>,
    pub last_notified_temp_paths: Vec<PathBuf>,
    pub last_notified_temp_bytes: u64,
    pub last_disk_alert_bucket: Option<String>,
    pub last_session_tmp_warned_step: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionLedger {
    pub conversation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<SessionAgent>,
    pub workspace_paths: Vec<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub envs: Vec<TrackedEnv>,
    pub temps: Vec<TrackedTemp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub growth: Vec<super::growth::Growth>,
    #[serde(default)]
    pub pending_snapshots: HashMap<String, PreToolSnapshot>,
    #[serde(default)]
    pub notice_state: NoticeState,
}

impl SessionLedger {
    pub fn new(
        conversation_id: impl Into<String>,
        workspace_paths: Vec<PathBuf>,
        cwd: Option<PathBuf>,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            conversation_id: conversation_id.into(),
            agent: None,
            workspace_paths,
            cwd,
            started_at: now,
            updated_at: now,
            envs: Vec::new(),
            temps: Vec::new(),
            growth: Vec::new(),
            pending_snapshots: HashMap::new(),
            notice_state: NoticeState::default(),
        }
    }

    pub fn update_context(
        &mut self,
        workspace_paths: &[PathBuf],
        cwd: Option<&Path>,
        now: DateTime<Utc>,
    ) {
        for ws in workspace_paths {
            let norm = normalize_for_match(ws);
            if !self
                .workspace_paths
                .iter()
                .any(|p| normalize_for_match(p) == norm)
            {
                self.workspace_paths.push(ws.clone());
            }
        }
        if let Some(c) = cwd {
            self.cwd = Some(c.to_path_buf());
        }
        self.updated_at = now;
    }

    pub fn upsert_env(
        &mut self,
        path: PathBuf,
        name: String,
        kind: EnvKind,
        size_bytes: Option<u64>,
        source: EnvSource,
        now: DateTime<Utc>,
    ) {
        let norm = normalize_for_match(&path);
        let exists = path.exists();
        if let Some(existing) = self
            .envs
            .iter_mut()
            .find(|e| normalize_for_match(&e.path) == norm)
        {
            existing.exists = exists;
            existing.last_used_at = now;
            if let Some(sz) = size_bytes {
                existing.size_bytes = sz;
            }
            // CreatedInSession > ActiveInCmd > PreExisting
            existing.source = match (existing.source, source) {
                (EnvSource::CreatedInSession, _) | (_, EnvSource::CreatedInSession) => {
                    EnvSource::CreatedInSession
                }
                (EnvSource::ActiveInCmd, _) | (_, EnvSource::ActiveInCmd) => EnvSource::ActiveInCmd,
                _ => EnvSource::PreExisting,
            };
        } else {
            self.envs.push(TrackedEnv {
                path,
                name,
                kind,
                size_bytes: size_bytes.unwrap_or(0),
                source,
                exists,
                first_seen_at: now,
                last_used_at: now,
            });
        }
        self.updated_at = now;
    }

    pub fn upsert_temp(
        &mut self,
        path: PathBuf,
        name: String,
        size_bytes: Option<u64>,
        confidence: AttributionConfidence,
        origin_tool: &str,
        now: DateTime<Utc>,
    ) {
        let norm = normalize_for_match(&path);
        let metadata = path.metadata().ok();
        let exists = metadata.is_some();
        let is_dir = metadata.is_some_and(|meta| meta.is_dir());
        if let Some(existing) = self
            .temps
            .iter_mut()
            .find(|t| normalize_for_match(&t.path) == norm)
        {
            existing.exists = exists;
            existing.last_seen_at = now;
            existing.is_dir = is_dir;
            if let Some(sz) = size_bytes {
                existing.size_bytes = sz;
            }
            if confidence == AttributionConfidence::Exact {
                existing.confidence = AttributionConfidence::Exact;
            }
        } else {
            let group_key = derive_tmp_group_key(&name);
            self.temps.push(TrackedTemp {
                path,
                name,
                group_key,
                size_bytes: size_bytes.unwrap_or(0),
                is_dir,
                confidence,
                origin_tool: origin_tool.to_string(),
                first_seen_at: now,
                last_seen_at: now,
                exists,
            });
        }
        self.updated_at = now;
    }

    pub fn insert_snapshot(&mut self, tool_call_id: String, snap: PreToolSnapshot, now: DateTime<Utc>) {
        // 清理超过 10 分钟或超限的旧快照，保持账本极轻
        let cutoff = now - Duration::minutes(10);
        self.pending_snapshots
            .retain(|_, s| s.captured_at >= cutoff);
        if self.pending_snapshots.len() >= MAX_PENDING_SNAPSHOTS
            && let Some(oldest_key) = self
                .pending_snapshots
                .iter()
                .min_by_key(|(_, s)| s.captured_at)
                .map(|(k, _)| k.clone())
        {
            self.pending_snapshots.remove(&oldest_key);
        }
        self.pending_snapshots.insert(tool_call_id, snap);
        self.updated_at = now;
    }

    pub fn total_live_temp_bytes(&self) -> u64 {
        self.temps
            .iter()
            .filter(|t| t.exists)
            .map(|t| t.size_bytes)
            .sum()
    }

    pub fn live_temp_count(&self) -> usize {
        self.temps.iter().filter(|t| t.exists).count()
    }

    pub fn total_live_env_bytes(&self) -> u64 {
        self.envs
            .iter()
            .filter(|e| e.exists)
            .map(|e| e.size_bytes)
            .sum()
    }

    // Old ledgers lack an agent. Match only an exact local conversation directory,
    // without reading its contents or treating a tool name as an agent name.
    pub fn resolved_agent(&self, home: &Path) -> Option<SessionAgent> {
        self.agent.or_else(|| {
            let id = &self.conversation_id;
            if id.len() != 36
                || !id.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => b.is_ascii_hexdigit(),
                })
            {
                return None;
            }
            home.join(".gemini/antigravity/brain")
                .join(id)
                .is_dir()
                .then_some(SessionAgent::Antigravity)
        })
    }

    pub fn primary_workspace_label(&self) -> String {
        self.workspace_paths
            .first()
            .or(self.cwd.as_ref())
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "workspace".to_string())
    }

    pub fn matches_workspace(&self, filter: &Path) -> bool {
        let target = normalize_for_match(filter);
        self.workspace_paths.iter().any(|ws| {
            let norm = normalize_for_match(ws);
            norm == target || target.starts_with(&norm) || norm.starts_with(&target)
        }) || self.cwd.as_ref().is_some_and(|c| {
            let norm = normalize_for_match(c);
            norm == target || target.starts_with(&norm) || norm.starts_with(&target)
        })
    }

    /// 刷新已记录临时项与环境在磁盘上的实时存在性与体积（可选 deadline 限制以保护同步 Hook）
    pub fn refresh_live_sizes(&mut self, deadline: Option<Instant>) {
        for t in &mut self.temps {
            if !t.path.exists() {
                t.exists = false;
                t.size_bytes = 0;
                continue;
            }
            t.exists = true;
            match deadline {
                Some(dl) => {
                    if let Some(sz) = measure_path_with_budget(&t.path, dl) {
                        t.size_bytes = sz.bytes;
                    }
                }
                None => {
                    t.size_bytes = measure_path(&t.path).bytes;
                }
            }
        }

        for e in &mut self.envs {
            if !e.path.exists() {
                e.exists = false;
                e.size_bytes = 0;
                continue;
            }
            e.exists = true;
            match deadline {
                Some(dl) => {
                    if let Some(sz) = measure_path_with_budget(&e.path, dl) {
                        e.size_bytes = sz.bytes;
                    }
                }
                None => {
                    e.size_bytes = measure_path(&e.path).bytes;
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    root: PathBuf,
}

impl SessionStore {
    pub fn default_store() -> Self {
        Self {
            root: Config::sessions_dir(),
        }
    }

    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn session_path(&self, conversation_id: &str) -> PathBuf {
        self.root
            .join(format!("{}.json", sanitize_session_id(conversation_id)))
    }

    pub fn load(&self, conversation_id: &str) -> Option<SessionLedger> {
        let path = self.session_path(conversation_id);
        let raw = fs::read_to_string(&path).ok()?;
        serde_json::from_str::<SessionLedger>(&raw).ok()
    }

    pub fn save(&self, ledger: &SessionLedger) -> Result<(), String> {
        fs::create_dir_all(&self.root)
            .map_err(|e| format!("无法创建 sessions 目录 {}: {e}", self.root.display()))?;
        let dest = self.session_path(&ledger.conversation_id);
        let tmp = self.root.join(format!(
            ".{}.{}.tmp",
            sanitize_session_id(&ledger.conversation_id),
            std::process::id()
        ));
        let body = serde_json::to_string_pretty(ledger).map_err(|e| e.to_string())?;
        fs::write(&tmp, body).map_err(|e| format!("写入会话账本失败: {e}"))?;
        fs::rename(&tmp, &dest).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换会话账本失败: {e}")
        })?;
        Ok(())
    }

    pub fn list_all(&self) -> Vec<SessionLedger> {
        let Ok(rd) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut sessions = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path)
                && let Ok(parsed) = serde_json::from_str::<SessionLedger>(&raw)
            {
                sessions.push(parsed);
            }
        }
        sessions.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
        sessions
    }

    /// 轻量近期账本读取：只读取最近修改的至多 `max` 个账本文件，并受 `budget` 预算约束
    pub fn list_recent(&self, max: usize, budget: std::time::Duration) -> Vec<SessionLedger> {
        let start = Instant::now();
        let Ok(rd) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(UNIX_EPOCH);
            candidates.push((mtime, path));
        }
        candidates.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
        candidates.truncate(max);

        let mut sessions = Vec::new();
        for (_, path) in candidates {
            if Instant::now().duration_since(start) >= budget {
                break;
            }
            if let Ok(raw) = fs::read_to_string(&path)
                && let Ok(parsed) = serde_json::from_str::<SessionLedger>(&raw)
            {
                sessions.push(parsed);
            }
        }
        sessions.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
        sessions
    }

    pub fn prune_older_than(&self, days: u64, now: DateTime<Utc>) -> usize {
        self.prune_older_than_excluding(days, now, "")
    }

    pub fn prune_older_than_excluding(
        &self,
        days: u64,
        now: DateTime<Utc>,
        exclude_conversation_id: &str,
    ) -> usize {
        let cutoff = now - Duration::days(days.max(1) as i64);
        let cutoff_sys = if cutoff.timestamp() >= 0 {
            UNIX_EPOCH + std::time::Duration::from_secs(cutoff.timestamp() as u64)
        } else {
            UNIX_EPOCH
        };
        let Ok(rd) = fs::read_dir(&self.root) else {
            return 0;
        };
        let mut removed = 0usize;
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if !exclude_conversation_id.is_empty()
                && path.file_stem().and_then(|s| s.to_str())
                    == Some(sanitize_session_id(exclude_conversation_id).as_str())
            {
                continue;
            }
            // 先用文件 mtime 预筛，近期有写入的文件不读内容
            let old_mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .is_some_and(|mtime| mtime < cutoff_sys);
            if !old_mtime {
                continue;
            }
            let stale = fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<SessionLedger>(&raw).ok())
                .map(|l| l.conversation_id != exclude_conversation_id && l.updated_at < cutoff)
                .unwrap_or(false);
            if stale && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        removed
    }
}

pub fn sanitize_session_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "default".to_string();
    }
    let clean: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(80)
        .collect();
    if clean.len() == trimmed.len() && !clean.is_empty() {
        clean
    } else {
        let suffix = stable_path_id(Path::new(trimmed));
        if clean.is_empty() {
            format!("s-{suffix}")
        } else {
            format!("{clean}-{suffix}")
        }
    }
}

/// 判断目录本身是否像独立代码项目（防止在多项目总目录如 ~/Project 下深扫 40 个无关仓库）
pub fn has_project_marker(dir: &Path) -> bool {
    const MARKERS: &[&str] = &[
        ".git",
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "requirements.txt",
        "setup.py",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "Gemfile",
        "composer.json",
        "Podfile",
        "Package.swift",
        "pubspec.yaml",
        "CMakeLists.txt",
        "Makefile",
        "GNUmakefile",
        "makefile",
        "pytest.ini",
        "setup.cfg",
    ];
    MARKERS.iter().any(|m| dir.join(m).exists())
        || crate::scanner::outputs::dotnet_manifest(dir).is_some()
}

/// 轻量扫描单个工作区目录内的虚拟环境（Hook 安全：独立项目最深 2 层，总工作区父目录仅看顶层）
pub fn scan_workspace_envs_shallow(
    workspace: &Path,
    config: &Config,
) -> Vec<(EnvKind, String, PathBuf, Option<PathBuf>)> {
    if !workspace.is_dir() {
        return Vec::new();
    }
    let max_depth = if has_project_marker(workspace) { 2 } else { 0 };
    discover_envs_in_dir(
        workspace,
        max_depth,
        config.scan.include_node_modules,
        config.scan.include_build_artifacts,
    )
}

/// 毫秒级拍摄 /private/tmp 与 $TMPDIR 顶层快照（不递归、不算大小）
pub fn capture_tmp_top_snapshot(config: &Config) -> HashMap<PathBuf, (i64, u32)> {
    let mut map = HashMap::new();
    for (_root_kind, root_path) in configured_tmp_roots(config) {
        let Ok(rd) = fs::read_dir(&root_path) else {
            continue;
        };
        for item in rd.flatten() {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if config.is_tmp_protected_name(&name) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() || is_special_file(&ft) {
                continue;
            }
            let stamp = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| (d.as_secs() as i64, d.subsec_nanos()))
                .unwrap_or((0, 0));
            map.insert(normalize_for_match(&path), stamp);
        }
    }
    map
}

/// 将任意临时子路径折叠为其所属临时根目录下的顶层条目（如 `/tmp/exp1/a/b.csv` -> `(/private/tmp/exp1, "exp1")`）
pub fn collapse_to_tmp_top_entry(raw_path: &Path, config: &Config) -> Option<(PathBuf, String)> {
    let norm = normalize_path_lexical(raw_path);
    let mut roots: Vec<PathBuf> = configured_tmp_roots(config)
        .into_iter()
        .map(|(_, p)| normalize_for_match(&p))
        .collect();
    // 额外兼容 /tmp -> /private/tmp 未真实存在时的词法匹配
    let sys_tmp = normalize_for_match(&system_tmp_path());
    if !roots.contains(&sys_tmp) {
        roots.push(sys_tmp);
    }
    // A client can run with TMPDIR=/tmp/<sandbox>/tmp. Prefer the nested
    // root so a single output never gets attributed to the entire sandbox.
    roots.sort_by_key(|p| std::cmp::Reverse(p.components().count()));

    // 处理 macOS 上 /tmp/... 尚未创建时 canonicalize 无法展开软链的情况
    let candidates: Vec<PathBuf> = if let Ok(rest) = norm.strip_prefix("/tmp") {
        let mut v = vec![normalize_for_match(&norm)];
        v.push(system_tmp_path().join(rest));
        v
    } else {
        vec![normalize_for_match(&norm)]
    };

    for cand in candidates {
        for root in &roots {
            if cand == *root {
                return None;
            }
            if let Ok(rel) = cand.strip_prefix(root) {
                let mut comps = rel.components();
                let Some(Component::Normal(first)) = comps.next() else {
                    continue;
                };
                let name = first.to_string_lossy().into_owned();
                if name.is_empty() || config.is_tmp_protected_name(&name) {
                    return None;
                }
                return Some((root.join(first), name));
            }
        }
    }
    None
}

/// 检查给定路径是否为本机某个 Python 虚拟环境并推断类型
pub fn classify_env_path(path: &Path) -> Option<EnvKind> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name == "node_modules" && path.is_dir() {
        return Some(EnvKind::NodeModules);
    }
    if let Some(output) = crate::scanner::outputs::inspect(path) {
        return Some(output.kind);
    }
    if path.join("conda-meta").is_dir() {
        return Some(EnvKind::Conda);
    }
    if is_valid_python_venv(path) {
        if is_uv_venv(path) {
            return Some(EnvKind::UvEnv);
        }
        return Some(EnvKind::PythonVenv);
    }
    None
}

/// 在项目目录内寻找已存在的 Python 虚拟环境（供防重复新建护栏使用）
pub fn find_existing_python_venvs(project_dir: &Path, config: &Config) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for (kind, _name, path, _proj) in scan_workspace_envs_shallow(project_dir, config) {
        if kind.is_python() {
            let norm = normalize_for_match(&path);
            if seen.insert(norm) {
                found.push(path);
            }
        }
    }
    // 也直接检查 project_dir 顶层常见的 .venv / venv（即便 project_dir 没有 .git）
    for candidate in [".venv", "venv"] {
        let p = project_dir.join(candidate);
        if p.is_dir() && is_valid_python_venv(&p) {
            let norm = normalize_for_match(&p);
            if seen.insert(norm) {
                found.push(p);
            }
        }
    }
    found
}

pub fn normalize_path_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
