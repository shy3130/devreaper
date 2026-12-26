use super::agents::{AgentIntegrationsView, collect_agent_integrations};

use super::{McpServer, resolve_request_lang};
use crate::cleaner::{ArchiveStore, QuarantineStore};
use crate::config::{
    Config, expand_tilde, glob_match, home_dir, is_builtin_tmp_pattern, shorten_home,
};
use crate::domain::format_bytes;
use crate::i18n::{resolve_lang, with_lang_override};
use crate::platform::disk::{list_disks, path_dev_id, volume_key};
use crate::platform::normalize_for_match;
use crate::platform::process::ProcessSnapshot;
use crate::platform::resources::{ProjectRoots, ResourceMonitor, ResourceReport};
use crate::platform::service::{guard_status_from, service_manager_label};
use crate::scanner::SharedCaches;
use crate::scanner::ports::{self, Listener};
use crate::scanner::size::{SizeCache, has_allocated_bytes};
use crate::scanner::tmp_scanner::configured_tmp_roots;
use crate::session::ledger::{
    AttributionConfidence, EnvSource, SessionAgent, SessionLedger, SessionStore, find_project_root,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Serialize)]
struct EnvView {
    path: String,
    dev_id: u64,
    short_path: String,
    name: String,
    kind: String,
    size_bytes: u64,
    source: String,
    exists: bool,
    protected: bool,
}

#[derive(Debug, Serialize)]
struct TempView {
    path: String,
    dev_id: u64,
    name: String,
    group_key: String,
    size_bytes: u64,
    is_dir: bool,
    confidence: String,
    origin_tool: String,
    exists: bool,
    protected: bool,
}

#[derive(Debug, Serialize)]
struct SessionView {
    conversation_id: String,
    agent: Option<SessionAgent>,
    agent_inferred: bool,
    workspace_label: String,
    workspace_paths: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    project_roots: BTreeMap<String, String>,
    updated_at: String,
    growth: Vec<crate::session::growth::Growth>,
    live_env_bytes: u64,
    live_temp_bytes: u64,
    live_env_count: usize,
    live_temp_count: usize,
    envs: Vec<EnvView>,
    temps: Vec<TempView>,
}

#[derive(Debug, Serialize)]
struct QuarantineView {
    id: String,
    name: String,
    original_path: String,
    original_occupied: bool,
    dev_id: u64,
    size_bytes: u64,
    quarantined_at: String,
    expires_at: String,
}

#[derive(Debug, Serialize)]
struct DiskView {
    volume_key: String,
    #[cfg(target_os = "macos")]
    #[serde(skip_serializing_if = "Option::is_none")]
    capacity: Option<crate::platform::disk::apfs::Capacity>,
    name: String,
    mount_point: String,
    dev_id: u64,
    available_bytes: u64,
    total_bytes: u64,
    used_bytes: u64,
    is_primary: bool,
}

#[derive(Debug, Serialize)]
struct GuardView {
    installed: bool,
    running: bool,
    pid: Option<u32>,
    rss_bytes: Option<u64>,
    manager: String,
}

#[derive(Debug, Serialize)]
struct ArchiveView {
    id: String,
    name: String,
    created_at: String,
    archive_dir: String,
    short_dir: String,
    source_paths: Vec<String>,
    source_file_count: u64,
    total_source_bytes: u64,
    total_preserved_bytes: u64,
    preserved_count: usize,
    note: String,
}

#[derive(Debug, Serialize)]
struct AllowlistEntryView {
    kind: String,
    target: String,
    resolved_path: Option<String>,
    exists: bool,
    matched_count: usize,
    builtin: bool,
}

#[derive(Debug, Serialize)]
struct ProjectRootView {
    raw: String,
    resolved: String,
    exists: bool,
    dev_id: u64,
}

#[derive(Debug, Serialize)]
struct SettingsView {
    config_path: String,
    config_full_path: String,
    language: String,
    theme: String,
    quarantine_retention_hours: u64,
    quarantine_emergency_free_gb: f64,
    guard_interval_seconds: u64,
    guard_tmp_max_gb: f64,
    guard_low_disk_alert_gb: f64,
    guard_auto_reap_mode: String,
    tmp_keep_latest_per_group: usize,
    tmp_min_idle_minutes: u64,
    tmp_max_keep_age_hours: u64,
    scan_home_wide: bool,
    scan_project_roots: Vec<ProjectRootView>,
    scan_include_node_modules: bool,
    scan_include_build_artifacts: bool,
    scan_active_days: u64,
    scan_stale_days: u64,
    scan_max_depth: usize,
    scan_max_cleanable_envs: usize,
    scan_max_total_envs: usize,
    session_enabled: bool,
    session_auto_manage_tasks: bool,
    session_auto_archive_tasks: bool,
    session_guard_duplicate_venv: bool,
    session_temp_delta_hint_mb: u64,
    session_tmp_warn_gb: f64,
    session_retention_days: u64,
}

#[derive(Debug, Serialize)]
pub(super) struct LiveState {
    generated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    resources: Option<ResourceReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ports: Option<Vec<Listener>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ports_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_session_at: Option<BTreeMap<String, DateTime<Utc>>>,
    config_language: String,
    detected_language: String,
    lowest_free_bytes: u64,
    min_free_gb: f64,
    disk_warning: bool,
    primary_disk_name: String,
    disks: Vec<DiskView>,
    guard: GuardView,
    quarantine_count: usize,
    quarantine_bytes: u64,
    quarantine_items: Vec<QuarantineView>,
    archive_count: usize,
    archives: Vec<ArchiveView>,
    allowlist_user_count: usize,
    allowlist: Vec<AllowlistEntryView>,
    settings: SettingsView,
    agent_integrations: AgentIntegrationsView,
    session_count: usize,
    usage_session_count: usize,
    usage_project_count: usize,
    usage_projects_by_device: BTreeMap<u64, usize>,
    recorded_agents: Vec<SessionAgent>,
    sessions: Vec<SessionView>,
}

impl McpServer {
    pub(crate) fn live_reader(&self) -> LiveStateReader {
        LiveStateReader {
            session_store: self.session_store.clone(),
            quarantine_store: self.quarantine_store.clone(),
            archive_store: self.archive_store.clone(),
            shared_caches: Arc::clone(&self.shared_caches),
            resources: Arc::clone(&self.resources),
        }
    }
}

fn session_project_root(workspace: &Path, home: &Path) -> PathBuf {
    find_project_root(workspace, home)
        .unwrap_or(workspace)
        .to_owned()
}

/// Match the UI's splitProjects attribution without a full scan on the sidebar.
/// Resolve to checkout roots only after assigning paths to original workspaces.
fn usage_workspaces(
    s: &SessionLedger,
    mut occupied: impl FnMut(&Path) -> bool,
    include: impl Fn(&Path) -> bool,
) -> HashSet<&Path> {
    let mut roots: HashSet<_> = s.workspace_paths.iter().map(PathBuf::as_path).collect();
    if roots.is_empty() {
        roots.extend(s.cwd.as_deref());
    }
    roots.extend(s.growth.iter().map(|g| g.project.as_path()));
    if roots.is_empty() {
        roots.insert(Path::new("workspace"));
    }
    let mut active: HashSet<_> = s
        .growth
        .iter()
        .filter(|g| g.samples > 0 && g.added_bytes > 0 && include(&g.path))
        .map(|g| g.project.as_path())
        .collect();
    let envs = s
        .envs
        .iter()
        .filter(|e| {
            matches!(
                e.source,
                EnvSource::ActiveInCmd | EnvSource::CreatedInSession
            )
        })
        .map(|e| &e.path);
    let temps = s
        .temps
        .iter()
        .filter(|t| t.confidence == AttributionConfidence::Exact)
        .map(|t| &t.path);
    for path in envs.chain(temps).filter(|p| include(p)) {
        if active.len() == roots.len() {
            break;
        }
        let mut assigned = s
            .growth
            .iter()
            .filter(|g| g.path == *path)
            .map(|g| g.project.as_path())
            .peekable();
        if assigned.peek().is_some() {
            for origin in assigned {
                if !active.contains(origin) && occupied(path) {
                    active.insert(origin);
                }
            }
        } else if let Some(origin) = roots
            .iter()
            .copied()
            .filter(|root| roots.len() == 1 || path.starts_with(root))
            .max_by_key(|root| root.components().count())
            && !active.contains(origin)
            && occupied(path)
        {
            active.insert(origin);
        }
    }
    active
}

// One conversation can span multiple repositories. Only attribute the last
// event to its working directory, keeping older evidence for the other roots.
fn session_activity(s: &SessionLedger) -> impl Iterator<Item = (&Path, DateTime<Utc>)> {
    let current = s.cwd.as_deref().or(match s.workspace_paths.as_slice() {
        [only] => Some(only.as_path()),
        _ => None,
    });
    current
        .into_iter()
        .map(|path| (path, s.updated_at))
        .chain(
            s.growth
                .iter()
                .map(|g| (g.project.as_path(), g.finished_at)),
        )
        .chain(
            s.envs
                .iter()
                .filter(|e| {
                    matches!(
                        e.source,
                        EnvSource::ActiveInCmd | EnvSource::CreatedInSession
                    )
                })
                .map(|e| (e.path.as_path(), e.last_used_at)),
        )
        .chain(
            s.temps
                .iter()
                .filter(|t| t.confidence == AttributionConfidence::Exact)
                .map(|t| (t.path.as_path(), t.last_seen_at)),
        )
}

/// Read-only handles for the live UI. A lightweight request touches neither
/// the scan caches nor the mutable state used by cleanup and full scans.
pub(crate) struct LiveStateReader {
    session_store: SessionStore,
    quarantine_store: QuarantineStore,
    archive_store: ArchiveStore,
    shared_caches: Arc<SharedCaches>,
    resources: Arc<Mutex<ResourceMonitor>>,
}

#[derive(Default)]
pub(super) struct LiveOptions {
    pub include_sessions: bool,
    pub fresh: bool,
    pub include_resources: bool,
    pub include_ports: bool,
}

impl LiveStateReader {
    pub(super) fn sessions(&self) -> LiveState {
        let options = LiveOptions {
            include_sessions: true,
            ..Default::default()
        };
        self.build(Config::load(), None, options)
    }

    pub(crate) fn get_live_state(&self, args: &Value) -> Value {
        let cfg = Config::load();
        let lang = resolve_request_lang(args, &cfg);
        let workspace = args
            .get("workspace")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(Path::new);
        let options = LiveOptions {
            include_sessions: args["include_sessions"] != false,
            fresh: args["refresh_session_sizes"] == true,
            include_resources: args["include_resources"] == true,
            include_ports: args["include_ports"] == true,
        };
        let live = with_lang_override(lang, || self.build(cfg, workspace, options));
        json!({
            "content": [{ "type": "text", "text": "ok" }],
            "structuredContent": live
        })
    }

    pub(super) fn build(
        &self,
        cfg: Config,
        workspace_filter: Option<&Path>,
        options: LiveOptions,
    ) -> LiveState {
        let LiveOptions {
            include_sessions,
            fresh,
            include_resources,
            include_ports,
        } = options;
        let now = Utc::now();
        let disks = list_disks();
        let primary = disks
            .iter()
            .find(|d| d.is_primary)
            .or_else(|| disks.first());
        let lowest_free_bytes = disks.iter().map(|d| d.available_bytes).min().unwrap_or(0);
        let min_free_bytes = (cfg.guard.low_disk_alert_gb * 1024.0 * 1024.0 * 1024.0) as u64;

        let q_raw = self.quarantine_store.list_items();
        let quarantine_bytes: u64 = q_raw.iter().map(|i| i.size_bytes).sum();
        let quarantine_items: Vec<QuarantineView> = q_raw
            .iter()
            .map(|i| QuarantineView {
                id: i.id.clone(),
                name: i.name.clone(),
                original_path: i.original_path.display().to_string(),
                // Mirror restore_item's no-overwrite check, including dangling links.
                // The actual restore still checks again before moving the payload.
                original_occupied: fs::symlink_metadata(&i.original_path).is_ok(),
                dev_id: i.dev_id,
                size_bytes: i.size_bytes,
                quarantined_at: i.quarantined_at.to_rfc3339(),
                expires_at: i.expires_at.to_rfc3339(),
            })
            .collect();
        let raw_archives = self.archive_store.list_archives();
        let archive_count = raw_archives.len();
        let archives: Vec<ArchiveView> = raw_archives
            .into_iter()
            .map(|a| ArchiveView {
                id: a.id,
                name: a.name,
                created_at: a.created_at.to_rfc3339(),
                short_dir: shorten_home(&a.archive_dir),
                source_paths: a
                    .sources
                    .iter()
                    .map(|s| s.path.display().to_string())
                    .collect(),
                source_file_count: a.sources.iter().map(|s| s.file_count).sum(),
                archive_dir: a.archive_dir.display().to_string(),
                total_source_bytes: a.total_source_bytes,
                total_preserved_bytes: a.total_preserved_bytes,
                preserved_count: a.preserved_files.len(),
                note: a.note,
            })
            .collect();

        #[cfg(target_os = "macos")]
        let mut capacities = crate::platform::disk::apfs::capacities(&disks);
        let disk_views: Vec<DiskView> = disks
            .iter()
            .map(|d| DiskView {
                volume_key: volume_key(&d.mount_point),
                #[cfg(target_os = "macos")]
                capacity: capacities.remove(&d.dev_id),
                name: d.name.clone(),
                mount_point: d.mount_point.display().to_string(),
                dev_id: d.dev_id,
                available_bytes: d.available_bytes,
                total_bytes: d.total_bytes,
                used_bytes: d.used_bytes,
                is_primary: d.is_primary,
            })
            .collect();

        let mut raw_sessions = self.session_store.list_all();
        if let Some(ws) = workspace_filter {
            raw_sessions.retain(|s| s.matches_workspace(ws));
        }
        let session_count = raw_sessions.len();
        let home = home_dir();
        let mut recorded_agents = Vec::new();
        for agent in raw_sessions.iter().filter_map(|s| s.resolved_agent(&home)) {
            if !recorded_agents.contains(&agent) {
                recorded_agents.push(agent);
            }
        }
        let details = if include_sessions {
            raw_sessions.as_slice()
        } else {
            &[]
        };

        // A workspace can recur in many sessions. Measure each existing path
        // once, sharing the host scan's mtime caches when switching tabs.
        let mut revisions = HashMap::<PathBuf, i64>::new();
        for g in details.iter().flat_map(|s| &s.growth) {
            let rev = revisions.entry(normalize_for_match(&g.path)).or_default();
            *rev = (*rev).max(g.finished_at.timestamp_micros());
        }
        let measure = |paths: HashSet<&PathBuf>, cache: &std::sync::Mutex<SizeCache>| {
            if paths.is_empty() {
                return HashMap::new();
            }
            let paths: Vec<_> = paths.into_iter().filter(|p| p.exists()).cloned().collect();
            let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            for path in &paths {
                let revision = revisions
                    .get(&normalize_for_match(path))
                    .copied()
                    .unwrap_or(0);
                cache.refresh_session_path(path, revision, fresh);
            }
            cache.measure_batch_parallel(&paths)
        };
        let env_sizes = measure(
            details
                .iter()
                .flat_map(|s| s.envs.iter().map(|e| &e.path))
                .collect(),
            &self.shared_caches.envs_and_caches,
        );
        let temp_sizes = measure(
            details
                .iter()
                .flat_map(|s| s.temps.iter().map(|t| &t.path))
                .collect(),
            &self.shared_caches.tmp,
        );

        let mut probes = HashMap::new();
        let mut project_cache = HashMap::new();
        let mut usage_projects = HashSet::new();
        let mut usage_session_count = 0;
        let mut device_projects = BTreeMap::<u64, HashSet<PathBuf>>::new();
        let mut devices = HashMap::<PathBuf, u64>::new();
        for session in &raw_sessions {
            let mut occupied = |path: &Path| {
                if include_sessions {
                    return env_sizes
                        .get(path)
                        .or_else(|| temp_sizes.get(path))
                        .is_some_and(|s| s.bytes > 0);
                }
                *probes
                    .entry(path.to_owned())
                    .or_insert_with(|| path.exists() && has_allocated_bytes(path))
            };
            let workspaces = usage_workspaces(session, &mut occupied, |_| true);
            if !workspaces.is_empty() && disks.len() > 1 {
                for path in session
                    .envs
                    .iter()
                    .map(|e| &e.path)
                    .chain(session.temps.iter().map(|e| &e.path))
                    .chain(session.growth.iter().map(|g| &g.path))
                {
                    devices.entry(path.clone()).or_insert_with(|| {
                        let dev = path_dev_id(path);
                        if dev != 0 {
                            return dev;
                        }
                        // A removed file with growth history can still be attributed
                        // to the most specific mounted path.
                        disks
                            .iter()
                            .filter(|d| {
                                path.starts_with(&d.mount_point)
                                    && !(d.is_primary && path.starts_with("/Volumes"))
                            })
                            .max_by_key(|d| d.mount_point.components().count())
                            .map_or(0, |d| d.dev_id)
                    });
                }
                for disk in &disks {
                    let roots = usage_workspaces(session, &mut occupied, |path| {
                        devices.get(path) == Some(&disk.dev_id)
                    });
                    for workspace in roots {
                        let root = project_cache
                            .entry(workspace.to_owned())
                            .or_insert_with(|| session_project_root(workspace, &home));
                        device_projects
                            .entry(disk.dev_id)
                            .or_default()
                            .insert(root.clone());
                    }
                }
            }
            if !workspaces.is_empty() {
                usage_session_count += 1;
            }
            for workspace in workspaces {
                let root = project_cache
                    .entry(workspace.to_owned())
                    .or_insert_with(|| session_project_root(workspace, &home));
                usage_projects.insert(root.clone());
            }
        }
        // The project list needs accurate activity even when CPU / memory
        // sampling is off. Full reports already include this map.
        let last_session_at = (include_sessions && !include_resources).then(|| {
            ProjectRoots::new(&usage_projects, &home)
                .last_activity(details.iter().flat_map(session_activity))
        });
        let (gs, resources, ports, ports_error) = {
            // Serialize counter reads as well as updates when collecting CPU deltas.
            let monitor = include_resources
                .then(|| self.resources.lock().unwrap_or_else(|e| e.into_inner()));
            let (snapshot, processes) = ProcessSnapshot::capture_with_system(include_ports);
            let guard = guard_status_from(&snapshot);
            drop(snapshot);
            let resources = monitor.map(|mut monitor| {
                let activity = include_sessions.then(|| details.iter().flat_map(session_activity));
                monitor.sample(&processes, &usage_projects, &home, activity)
            });
            let (ports, error) = match include_ports.then(|| ports::for_monitor(&processes)) {
                Some(Ok(rows)) => (Some(rows), None),
                Some(Err(error)) => (None, Some(error)),
                None => (None, None),
            };
            (guard, resources, ports, error)
        };
        let mut sessions = Vec::with_capacity(details.len());
        if !include_sessions {
            raw_sessions.clear();
        }
        for s in raw_sessions {
            let mut env_views = Vec::with_capacity(s.envs.len());
            let mut live_env_bytes = 0u64;
            let mut live_env_count = 0usize;
            for e in &s.envs {
                let size = env_sizes.get(&e.path);
                let exists = size.is_some();
                let size_bytes = size.map_or(0, |s| s.bytes);
                if exists {
                    live_env_bytes = live_env_bytes.saturating_add(size_bytes);
                    live_env_count += 1;
                }
                env_views.push(EnvView {
                    dev_id: path_dev_id(&e.path),
                    path: e.path.display().to_string(),
                    short_path: shorten_home(&e.path),
                    name: e.name.clone(),
                    kind: e.kind.short_label().to_string(),
                    size_bytes,
                    source: serde_json::to_value(e.source)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_else(|| "pre_existing".to_string()),
                    exists,
                    protected: cfg.is_protected_env(&e.path),
                });
            }

            let mut temp_views = Vec::with_capacity(s.temps.len());
            let mut live_temp_bytes = 0u64;
            let mut live_temp_count = 0usize;
            for t in &s.temps {
                let size = temp_sizes.get(&t.path);
                let exists = size.is_some();
                let size_bytes = size.map_or(0, |s| s.bytes);
                if exists {
                    live_temp_bytes = live_temp_bytes.saturating_add(size_bytes);
                    live_temp_count += 1;
                }
                temp_views.push(TempView {
                    dev_id: path_dev_id(&t.path),
                    path: t.path.display().to_string(),
                    name: t.name.clone(),
                    group_key: t.group_key.clone(),
                    size_bytes,
                    is_dir: t.is_dir,
                    confidence: serde_json::to_value(t.confidence)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_else(|| "inferred".to_string()),
                    origin_tool: t.origin_tool.clone(),
                    exists,
                    protected: cfg.is_tmp_protected_name(&t.name),
                });
            }

            temp_views.sort_by(|a, b| {
                b.exists
                    .cmp(&a.exists)
                    .then_with(|| b.size_bytes.cmp(&a.size_bytes))
            });

            let agent = s.resolved_agent(&home);
            let workspaces = if s.workspace_paths.is_empty() {
                s.cwd.as_slice()
            } else {
                s.workspace_paths.as_slice()
            };
            // Older ledgers may only mention a subdirectory in a growth record.
            // Preserve both original attributions and actual file paths.
            let project_roots = workspaces
                .iter()
                .chain(s.growth.iter().map(|g| &g.project))
                .filter_map(|path| {
                    let root = project_cache
                        .entry(path.clone())
                        .or_insert_with(|| session_project_root(path, &home));
                    (root != path).then(|| (path.display().to_string(), root.display().to_string()))
                })
                .collect();
            sessions.push(SessionView {
                conversation_id: s.conversation_id.clone(),
                agent,
                agent_inferred: agent.is_some() && s.agent.is_none(),
                workspace_label: s.primary_workspace_label(),
                workspace_paths: workspaces.iter().map(|p| p.display().to_string()).collect(),
                project_roots,
                updated_at: s.updated_at.to_rfc3339(),
                growth: s.growth,
                live_env_bytes,
                live_temp_bytes,
                live_env_count,
                live_temp_count,
                envs: env_views,
                temps: temp_views,
            });
        }

        let detected_language = resolve_lang(None, &cfg.language).code().to_string();

        // 轻量盘点当前 /tmp 与 $TMPDIR 顶层条目名，用于白名单命中数统计（零递归，亚毫秒级）
        let mut tmp_top_items: Vec<(String, PathBuf)> = Vec::new();
        for (_root_kind, root_path) in configured_tmp_roots(&cfg) {
            if let Ok(rd) = fs::read_dir(&root_path) {
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    tmp_top_items.push((name, entry.path()));
                }
            }
        }

        let mut allowlist: Vec<AllowlistEntryView> = Vec::new();
        for raw in &cfg.scan.protected_env_paths {
            let expanded = expand_tilde(raw);
            let exists = expanded.exists();
            allowlist.push(AllowlistEntryView {
                kind: "env".to_string(),
                target: raw.clone(),
                resolved_path: Some(expanded.display().to_string()),
                exists,
                matched_count: usize::from(exists),
                builtin: false,
            });
        }
        for pat in &cfg.tmp.protected_patterns {
            let builtin = is_builtin_tmp_pattern(pat);
            let matched: Vec<&PathBuf> = tmp_top_items
                .iter()
                .filter(|(name, _)| glob_match(pat, name))
                .map(|(_, p)| p)
                .collect();
            let matched_count = matched.len();
            let resolved_path = if matched_count == 1 {
                Some(matched[0].display().to_string())
            } else {
                None
            };
            allowlist.push(AllowlistEntryView {
                kind: "tmp".to_string(),
                target: pat.clone(),
                resolved_path,
                exists: matched_count > 0,
                matched_count,
                builtin,
            });
        }
        let allowlist_user_count = allowlist.iter().filter(|a| !a.builtin).count();
        let cfg_path_buf = Config::config_path();
        let scan_project_roots: Vec<ProjectRootView> = cfg
            .scan
            .project_roots
            .iter()
            .map(|raw| {
                let expanded = expand_tilde(raw);
                let exists = expanded.is_dir();
                let dev_id = if exists { path_dev_id(&expanded) } else { 0 };
                ProjectRootView {
                    raw: raw.clone(),
                    resolved: expanded.display().to_string(),
                    exists,
                    dev_id,
                }
            })
            .collect();
        let settings = SettingsView {
            config_path: shorten_home(&cfg_path_buf),
            config_full_path: cfg_path_buf.display().to_string(),
            language: cfg.language.clone(),
            theme: cfg.theme.clone(),
            quarantine_retention_hours: cfg.quarantine.retention_hours,
            quarantine_emergency_free_gb: cfg.quarantine.emergency_free_gb,
            guard_interval_seconds: cfg.guard.interval_seconds,
            guard_tmp_max_gb: cfg.guard.tmp_max_gb,
            guard_low_disk_alert_gb: cfg.guard.low_disk_alert_gb,
            guard_auto_reap_mode: cfg.guard.auto_reap_mode.clone(),
            tmp_keep_latest_per_group: cfg.tmp.keep_latest_per_group,
            tmp_min_idle_minutes: cfg.tmp.min_idle_minutes,
            tmp_max_keep_age_hours: cfg.tmp.max_keep_age_hours,
            scan_home_wide: cfg.scan.scan_home_wide,
            scan_project_roots,
            scan_include_node_modules: cfg.scan.include_node_modules,
            scan_include_build_artifacts: cfg.scan.include_build_artifacts,
            scan_active_days: cfg.scan.active_days,
            scan_stale_days: cfg.scan.stale_days,
            scan_max_depth: cfg.scan.max_depth,
            scan_max_cleanable_envs: cfg.scan.max_cleanable_envs,
            scan_max_total_envs: cfg.scan.max_total_envs,
            session_enabled: cfg.session.enabled,
            session_auto_manage_tasks: cfg.session.auto_manage_tasks,
            session_auto_archive_tasks: cfg.session.auto_archive_tasks,
            session_guard_duplicate_venv: cfg.session.guard_duplicate_venv,
            session_temp_delta_hint_mb: cfg.session.temp_delta_hint_mb,
            session_tmp_warn_gb: cfg.session.session_tmp_warn_gb,
            session_retention_days: cfg.session.retention_days,
        };

        let guard = GuardView {
            installed: gs.installed,
            running: gs.running,
            pid: gs.pid,
            rss_bytes: gs.rss_bytes,
            manager: service_manager_label().to_string(),
        };
        LiveState {
            resources,
            ports,
            ports_error,
            last_session_at,
            generated_at: now.to_rfc3339(),
            config_language: cfg.language,
            detected_language,
            lowest_free_bytes,
            min_free_gb: cfg.guard.low_disk_alert_gb,
            disk_warning: lowest_free_bytes < min_free_bytes,
            primary_disk_name: primary
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "Disk".to_string()),
            disks: disk_views,
            guard,
            quarantine_count: q_raw.len(),
            quarantine_bytes,
            quarantine_items,
            archive_count,
            archives,
            allowlist_user_count,
            allowlist,
            settings,
            agent_integrations: collect_agent_integrations(),
            session_count,
            usage_session_count,
            usage_project_count: usage_projects.len(),
            usage_projects_by_device: if disks.len() == 1 {
                BTreeMap::from([(disks[0].dev_id, usage_projects.len())])
            } else {
                device_projects
                    .into_iter()
                    .map(|(dev, projects)| (dev, projects.len()))
                    .collect()
            },
            recorded_agents,
            sessions,
        }
    }
}

pub(super) fn format_live_text_summary(live: &LiveState) -> String {
    if let Some(latest) = live.sessions.first() {
        format!(
            "devreaper Monitor: disk free {} | latest session [{}] envs: {} ({}), temp: {} ({}) | quarantine: {} ({})",
            format_bytes(live.lowest_free_bytes),
            latest.workspace_label,
            latest.live_env_count,
            format_bytes(latest.live_env_bytes),
            latest.live_temp_count,
            format_bytes(latest.live_temp_bytes),
            live.quarantine_count,
            format_bytes(live.quarantine_bytes),
        )
    } else {
        format!(
            "devreaper Monitor: disk free {} | no tracked agent sessions yet | quarantine: {} ({})",
            format_bytes(live.lowest_free_bytes),
            live.quarantine_count,
            format_bytes(live.quarantine_bytes),
        )
    }
}

#[cfg(test)]
mod tests;
