import type { HostCacheView } from '../caches.ts';
import {
  cacheTier, cleanupCandidates, cleanupOrder, envTier, projectCandidates, tempTier,
  type CleanupScope, type CleanupTier,
} from '../cleanup.ts';
import type { HostEnvView } from '../envs.ts';
import {
  archiveFields, matchesArchive, matchesRule, matchesVault, type AllowlistEntryView,
  type ArchiveView, type QuarantineView,
} from '../management.ts';
import type { UsageGroup } from '../sessions.ts';
import type { HostTmpView } from '../volumes.ts';
import { ui } from './store.ts';
import type { LiveState, ViewId } from './types.ts';

export function isHostView(v: ViewId): boolean {
  return v === 'overview' || v === 'tmp' || v === 'envs' || v === 'caches';
}

export function matchesSearch(fields: string[]): boolean {
  const q = ui.searchQuery.trim().toLowerCase();
  if (!q) return true;
  return fields.some((f) => f.toLowerCase().includes(q));
}

function cmpDir(delta: number): number {
  return ui.sortDir === 'asc' ? delta : -delta;
}

function matchesTier(tier: CleanupTier) {
  return !['cleanable', 'review', 'keep'].includes(ui.filterMode) || ui.filterMode === tier;
}

export function matchingTemp(t: HostTmpView) {
  return matchesSearch([t.name, t.path, t.group_key, t.root_label, t.reason]);
}

export function matchingEnv(e: HostEnvView) {
  return matchesSearch([e.name, e.project_name, e.short_path, e.kind, e.manifest_summary]);
}

export function matchingCache(c: HostCacheView) {
  return matchesSearch([c.name, c.short_path, c.path, c.id, c.clean_hint]);
}

export function filteredTmpEntries(): HostTmpView[] {
  if (!ui.hostScan) return [];
  const list = ui.hostScan.tmp_entries.filter((t) => {
    if (!matchesTier(tempTier(t))) return false;
    if (ui.filterMode === 'running' && !t.busy && t.disposition !== 'locked_by_process') return false;
    if ((ui.filterMode === 'keep_latest' || ui.filterMode === 'cooling_down') && t.disposition !== ui.filterMode) return false;
    if (ui.filterMode === 'protected' && !t.protected && t.disposition !== 'protected_system') {
      return false;
    }
    return matchingTemp(t);
  });
  return [...list].sort((a, b) => {
    if (ui.sortField === 'name') return cmpDir(a.name.localeCompare(b.name));
    if (ui.sortField === 'status') {
      return cleanupOrder(a, b, tempTier, ui.sortDir === 'asc');
    }
    if (ui.sortField === 'time') {
      const ta = a.modified_at ? Date.parse(a.modified_at) || 0 : 0;
      const tb = b.modified_at ? Date.parse(b.modified_at) || 0 : 0;
      return cmpDir(ta - tb);
    }
    return cmpDir(a.size_bytes - b.size_bytes);
  });
}

export function filteredEnvs(): HostEnvView[] {
  if (!ui.hostScan) return [];
  const list = ui.hostScan.envs.filter((e) => {
    if (!matchesTier(envTier(e))) return false;
    if (ui.filterMode === 'read_only' && e.status !== 'read_only') return false;
    if (ui.filterMode === 'running' && e.status !== 'running') return false;
    if (ui.filterMode === 'no_manifest' && e.has_manifest) return false;
    if (ui.filterMode === 'protected' && !e.protected) return false;
    return matchingEnv(e);
  });
  return [...list].sort((a, b) => {
    if (ui.sortField === 'name') {
      return cmpDir(`${a.project_name}/${a.name}`.localeCompare(`${b.project_name}/${b.name}`));
    }
    if (ui.sortField === 'status') {
      return cleanupOrder(a, b, envTier, ui.sortDir === 'asc');
    }
    return cmpDir(a.size_bytes - b.size_bytes);
  });
}

export function filteredCaches(): HostCacheView[] {
  if (!ui.hostScan) return [];
  return ui.hostScan.caches
    .filter((c) => matchesTier(cacheTier(c)) && matchingCache(c))
    .sort((a, b) => ui.sortField === 'status' ? cleanupOrder(a, b, cacheTier, ui.sortDir === 'asc')
      : ui.sortField === 'name' ? cmpDir(a.name.localeCompare(b.name)) : cmpDir(a.size_bytes - b.size_bytes));
}

export function vaultSearch(item: QuarantineView) {
  return matchesSearch([item.name, item.original_path, item.id]);
}

export function filteredVaultItems(st: LiveState, now = Date.now()): QuarantineView[] {
  return st.quarantine_items.filter(q => vaultSearch(q) && matchesVault(q, ui.filterMode, now)).sort((a, b) => {
    if (ui.sortField === 'name') return cmpDir(a.original_path.localeCompare(b.original_path));
    if (ui.sortField === 'status') {
      return cmpDir((Date.parse(a.expires_at ?? '') || Infinity) - (Date.parse(b.expires_at ?? '') || Infinity));
    }
    if (ui.sortField === 'time') return cmpDir(Date.parse(a.quarantined_at) - Date.parse(b.quarantined_at));
    return cmpDir(a.size_bytes - b.size_bytes);
  });
}

export function filteredArchives(st: LiveState): ArchiveView[] {
  return (st.archives ?? []).filter(a => matchesSearch(archiveFields(a)) && matchesArchive(a, ui.filterMode))
    .sort((a, b) => {
      if (ui.sortField === 'name') return cmpDir(a.name.localeCompare(b.name));
      if (ui.sortField === 'time') return cmpDir(Date.parse(a.created_at) - Date.parse(b.created_at));
      if (ui.sortField === 'status') return cmpDir(a.preserved_count - b.preserved_count);
      return cmpDir(a.total_preserved_bytes - b.total_preserved_bytes);
    });
}

export function allowlistKey(a: AllowlistEntryView): string {
  return `allow:${a.kind}:${a.target}`;
}

export function ruleSearch(a: AllowlistEntryView) {
  return matchesSearch([a.target, a.resolved_path ?? '', a.kind]);
}

export function filteredAllowlist(st: LiveState): AllowlistEntryView[] {
  return (st.allowlist ?? []).filter(a => matchesRule(a, ui.filterMode) && ruleSearch(a));
}

export function visibleRowKeys(): string[] {
  if (!ui.live) return [];
  if (ui.activeView === 'settings' || ui.activeView === 'overview') return [];
  if (ui.activeView === 'tmp') return filteredTmpEntries().map((t) => `tmp:${t.path}`);
  if (ui.activeView === 'envs') return filteredEnvs().map((e) => `env:${e.path}`);
  if (ui.activeView === 'caches') return filteredCaches().map((c) => `cache:${c.id}`);
  if (ui.activeView === 'sessions') {
    if (!ui.sessionList || !ui.usageGroup || ui.projectTab !== 'files') return [];
    return [
      ...ui.sessionList.envs.map(e => `senv:${e.path}`),
      ...ui.sessionList.temps.map(t => `stmp:${t.path}`),
    ];
  }
  if (ui.activeView === 'vault') return filteredVaultItems(ui.live).map((q) => `vault:${q.id}`);
  if (ui.activeView === 'allowlist') return filteredAllowlist(ui.live).map(allowlistKey);
  return filteredArchives(ui.live).map((a) => `arch:${a.id}`);
}

export function smartCleanCandidates(scan = ui.hostScan) {
  return cleanupCandidates<HostTmpView>(scan);
}

export function pageScope(): CleanupScope {
  return ui.activeView === 'tmp' || ui.activeView === 'envs' || ui.activeView === 'caches' ? ui.activeView : 'all';
}

export function visibleSuggestions(scope: CleanupScope) {
  if (scope !== ui.activeView || (!ui.searchQuery.trim() && ui.filterMode === 'all')) return smartCleanCandidates();
  return cleanupCandidates({
    tmp_entries: scope === 'tmp' ? filteredTmpEntries() : [],
    envs: scope === 'envs' ? filteredEnvs() : [],
    caches: scope === 'caches' ? filteredCaches() : [],
  });
}

export function projectSuggestions(row: UsageGroup) {
  const visible = ui.usageGroup && ui.sessionList
    ? new Set([...ui.sessionList.envs, ...ui.sessionList.temps].filter(f => f.exists && !f.protected).map(f => f.path))
    : undefined;
  return projectCandidates(smartCleanCandidates(), row, visible);
}

export function inSettingsDetail() {
  return ui.activeView === 'allowlist' || ui.activeView === 'archives';
}

export function canRunSmartClean(): boolean {
  const sc = ui.smartClean;
  if (ui.busyKey || !sc || sc.running || !ui.hostScan) return false;
  return sc.candidates.tmp.some(t => sc.selectedTmp.has(t.path))
    || sc.candidates.envs.some(e => sc.selectedEnvs.has(e.path))
    || sc.candidates.caches.some(c => sc.selectedCaches.has(c.id));
}
