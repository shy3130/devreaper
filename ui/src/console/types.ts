import type { cleanupPreview, CleanupScope } from '../cleanup.ts';
import type {
  vaultRestorePlan, AllowlistEntryView, ArchiveView, EntryMode, QuarantineView,
} from '../management.ts';
import type { ProjectRootView } from '../scan-roots.ts';
import type { SessionView } from '../sessions.ts';
import type { DiskView, HostTmpView } from '../volumes.ts';

export type Lang = 'zh' | 'en';
export type LangPref = 'auto' | 'zh' | 'en';
export const mainViews = ['overview', 'sessions', 'envs', 'tmp', 'caches', 'vault', 'ports', 'worktrees', 'storage'] as const;
export const views = [...mainViews, 'allowlist', 'archives', 'settings'] as const;
export type MainView = typeof mainViews[number];
export type ViewId = typeof views[number];
// Ports uses P, Worktrees uses W, Storage uses S. Keep established 1–9 shortcuts unchanged.
export const shortcutViews = views.filter(view => view !== 'ports' && view !== 'worktrees' && view !== 'storage');

export type SortField = 'size' | 'name' | 'status' | 'time';
export type SortDir = 'asc' | 'desc';

interface GuardView {
  installed: boolean;
  running: boolean;
  pid?: number | null;
  rss_bytes?: number | null;
  manager: string;
}

export interface SettingsView {
  config_path: string;
  config_full_path: string;
  language: string;
  theme?: string;
  quarantine_retention_hours: number;
  quarantine_emergency_free_gb: number;
  guard_interval_seconds: number;
  guard_tmp_max_gb: number;
  guard_low_disk_alert_gb: number;
  guard_auto_reap_mode: string;
  tmp_keep_latest_per_group: number;
  tmp_min_idle_minutes: number;
  tmp_max_keep_age_hours: number;
  scan_home_wide: boolean;
  scan_project_roots?: ProjectRootView[];
  scan_include_node_modules: boolean;
  scan_include_build_artifacts: boolean;
  scan_active_days: number;
  scan_stale_days: number;
  scan_max_depth: number;
  scan_max_cleanable_envs: number;
  scan_max_total_envs: number;
  session_enabled: boolean;
  session_auto_manage_tasks: boolean;
  session_auto_archive_tasks: boolean;
  session_guard_duplicate_venv: boolean;
  session_temp_delta_hint_mb: number;
  session_tmp_warn_gb: number;
  session_retention_days: number;
}

export interface AgentIntegrationItem {
  id: string;
  name: string;
  detected: boolean;
  skill_installed: boolean;
  skill_up_to_date: boolean;
  skill_path: string;
  skill_short_path: string;
  mcp_configured: boolean;
  hook_configured: boolean;
  supports_mcp: boolean;
  supports_hook: boolean;
  managed_by_plugin?: boolean;
}

interface AgentIntegrationsView {
  binary_path: string;
  installed_count: number;
  detected_count: number;
  model_tool_count?: number;
  items: AgentIntegrationItem[];
}

export interface PortListener {
  port: number;
  pid: number | null;
  addresses: string[];
  process: string | null;
  cwd: string | null;
  project: string | null;
  open_started_at?: number;
  stop_started_at?: number;
}

export interface StopPortPreview {
  confirmation_id: string;
  listener: PortListener;
  ports: number[];
  shared_ports: number[];
}

export type WorktreeStatus = 'prunable' | 'merged' | 'active' | 'stale_unmerged' | 'protected';

export interface WorktreeEmbeddedEnvView {
  name: string;
  kind: string;
  path: string;
  short_path: string;
  size_bytes: number;
}

export interface WorktreeEntryView {
  main_repo: string;
  main_repo_short: string;
  repo_name: string;
  name: string;
  path: string;
  short_path: string;
  branch: string | null;
  detached: boolean;
  head_sha: string | null;
  exists: boolean;
  prunable: boolean;
  locked: boolean;
  lock_reason: string | null;
  dirty: boolean;
  modified_count: number;
  untracked_count: number;
  local_env_files: string[];
  ignored_local_count: number | null;
  ahead_count: number | null;
  merged: boolean;
  in_use: boolean;
  active_pids: number[];
  protected: boolean;
  idle_days: number;
  total_bytes: number;
  env_bytes: number;
  envs: WorktreeEmbeddedEnvView[];
  status: WorktreeStatus;
  cleanable: boolean;
  reason: string;
}

export interface WorktreeReportView {
  duration_ms: number;
  stale_days: number;
  repo_count: number;
  worktree_count: number;
  total_bytes: number;
  env_bytes: number;
  cleanable_count: number;
  cleanable_bytes: number;
  prunable_count: number;
  merged_count: number;
  protected_count: number;
  worktrees: WorktreeEntryView[];
}

export interface WorktreeCleanItemView {
  main_repo: string;
  repo_name: string;
  name: string;
  path: string;
  short_path: string;
  branch: string | null;
  status: WorktreeStatus;
  action: string;
  size_bytes: number;
  env_bytes: number;
  reason: string;
}

export interface WorktreeCleanPlanView {
  dry_run: boolean;
  item_count: number;
  total_reclaim_bytes: number;
  items: WorktreeCleanItemView[];
  skipped: { repo_name: string; name: string; short_path: string; reason: string }[];
}

export interface WorktreeCleanPreview {
  confirmation_id: string;
  plan: WorktreeCleanPlanView;
}

export type StorageCategory = 'ai_models' | 'containers' | 'browser_runtimes';

export interface StorageEntryView {
  id: string;
  category: StorageCategory;
  name: string;
  path: string;
  short_path: string;
  dev_id: number;
  size_bytes: number;
  file_count: number;
  read_only: boolean;
  manage_hint: string;
  top_items?: { name: string; path: string; short_path: string; size_bytes: number }[];
}

export interface DockerDfItemView {
  kind: string;
  total_count: string;
  active_count: string;
  size_raw: string;
  size_bytes: number;
  reclaimable_raw: string;
  reclaimable_bytes: number;
  manage_hint: string;
}

export interface StorageReportView {
  duration_ms: number;
  read_only: boolean;
  total_bytes: number;
  ai_models_bytes: number;
  containers_bytes: number;
  browser_runtimes_bytes: number;
  entries: StorageEntryView[];
  docker?: {
    available: boolean;
    total_bytes: number;
    reclaimable_bytes: number;
    error?: string;
    items: DockerDfItemView[];
  };
}

export interface LiveState {
  ports?: PortListener[];
  ports_error?: string;
  generated_at: string;
  last_session_at?: Record<string, string>;
  config_language?: string;
  detected_language?: string;
  lowest_free_bytes: number;
  min_free_gb: number;
  disk_warning: boolean;
  primary_disk_name: string;
  disks?: DiskView[];
  guard?: GuardView;
  quarantine_count: number;
  quarantine_bytes: number;
  quarantine_items: QuarantineView[];
  archive_count: number;
  archives?: ArchiveView[];
  allowlist_user_count?: number;
  allowlist?: AllowlistEntryView[];
  settings?: SettingsView;
  agent_integrations?: AgentIntegrationsView;
  session_count?: number;
  usage_project_count?: number;
  usage_projects_by_device?: Record<string, number>;
  recorded_agents?: string[];
  sessions: SessionView[];
}

export type EntryForm = { kind: 'entry'; mode: EntryMode; target: string; alternate?: string; name: string; note: string; error: string };
export type RestoreBatch = ReturnType<typeof vaultRestorePlan> & { kind: 'restore-batch'; scope: string };

export function selectedRestores(plan: RestoreBatch) {
  return plan.ready.filter(q => plan.selected.get(q.original_path) === q.id);
}

export type PendingAction =
  | EntryForm
  | RestoreBatch
  | { kind: 'stop-port'; preview: StopPortPreview }
  | { kind: 'clean-worktrees'; preview: WorktreeCleanPreview }
  | { kind: 'remove-rule'; rule: AllowlistEntryView }
  | { kind: 'archive-files'; archive: ArchiveView; files?: { rel_path: string; size_bytes: number }[]; error?: string }
  | { kind: 'quarantine-tmp'; path: string; name: string; sizeBytes: number }
  | { kind: 'purge-tmp'; path: string; name: string; sizeBytes: number; step: 1 | 2 }
  | { kind: 'quarantine-env'; path: string; name: string; sizeBytes: number }
  | { kind: 'purge-env'; path: string; name: string; sizeBytes: number; step: 1 | 2 }
  | { kind: 'clean-cache'; id: string; name: string; sizeBytes: number; hint?: string }
  | { kind: 'purge-q'; id: string; name: string; sizeBytes: number; originalPath?: string; step: 1 | 2 }
  | { kind: 'purge-q-all'; ids: string[]; totalBytes: number; step: 1 | 2 }
  | { kind: 'batch-quarantine'; target: 'tmp' | 'envs'; paths: string[]; totalBytes: number }
  | { kind: 'guard-uninstall'; manager: string }
  | { kind: 'agent-disconnect'; target: string; name: string };

export interface SmartCleanState extends ReturnType<typeof cleanupPreview<HostTmpView>> {
  project?: { key: string; title: string };
  expandedCat: 'tmp' | 'envs' | 'caches' | null;
  running: boolean;
  progressText: string;
  doneSteps: number;
  totalSteps: number;
}

export type CleanupView = Exclude<CleanupScope, 'all'>;

export type ProjectTab = 'files' | 'agents' | 'history';
