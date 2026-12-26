import { cacheInventory } from '../caches.ts';
import { canQuarantineTemp } from '../cleanup.ts';
import { canQuarantineEnv } from '../envs.ts';
import {
  liveOnVolume, sameVolumes, scanOnVolume, selectedVolume, volumeId, volumeMap,
  type HostScanView,
} from '../volumes.ts';
import { interactionInProgress } from './dom.ts';
import { showToast } from './feedback.ts';
import { currentLang, syncLangFromState, tr } from './format.ts';
import { needsClockUpdate, updateLiveMetrics } from './metrics.ts';
import { isHostView, pageScope, smartCleanCandidates, visibleSuggestions } from './selectors.ts';
import { transport, ui } from './store.ts';
import type { LiveState } from './types.ts';
import { stateSignature } from './volume.ts';
import { render } from '../views/workspace.ts';

let pollTimer: number | null = null;

function projectInventory() {
  const disk = selectedVolume(ui.machine?.disks ?? [], ui.selectedDiskKey);
  ui.live = ui.machine && liveOnVolume(ui.machine, disk);
  ui.hostScan = scanOnVolume(ui.inventory, disk);
  ui.overviewPreview = scanOnVolume(ui.previewInventory, disk);
}

function clearVolumeSelection() {
  ui.selectedKey = null;
  ui.checkedPaths.clear();
  if (!ui.smartClean?.running) ui.smartClean = null;
  if (isCleanupDialog()) ui.pendingAction = null;
}

function isCleanupDialog() {
  return !!ui.pendingAction && /^(quarantine-|purge-|restore-batch|batch-quarantine|clean-cache)/.test(ui.pendingAction.kind);
}

export function selectDisk(key: string) {
  if (!ui.machine || ui.busyKey || ui.pendingAction || ui.smartClean) return;
  if (key !== 'all' && !ui.machine.disks?.some(d => volumeId(d) === key)) return;
  const current = selectedVolume(ui.machine.disks ?? [], ui.selectedDiskKey);
  if (key === (current ? volumeId(current) : 'all')) return;
  ui.selectedDiskKey = key;
  clearVolumeSelection();
  projectInventory();
  render();
}

// Changes in free bytes must not trigger rescans. A changed mount, even at a
// reused device number, invalidates both a cached preview and checked paths.
export function acceptLive(next: LiveState, signature = stateSignature(next)) {
  const disks = next.disks ?? [];
  const changed = ui.machine && !sameVolumes(disks, volumeMap(ui.machine.disks ?? []));
  if (!ui.machine || changed) {
    // Pin a single visible volume so connecting another drive does not
    // silently expand a single-volume view or revive a stale device key.
    const disk = selectedVolume(disks, ui.selectedDiskKey);
    ui.selectedDiskKey = disk ? volumeId(disk) : 'all';
  }
  ui.machine = next;
  ui.lastStateSig = signature;
  if (changed) {
    clearVolumeSelection();
    ui.inventory = ui.previewInventory = null;
    showToast(tr('磁盘连接已变化，正在重新扫描。请重新确认清理范围。', 'Volumes changed. Rescanning. Review your selection again.'));
  }
  projectInventory();
  if (changed) void runHostScan();
  return Boolean(changed);
}

let refreshVersion = 0;
let refreshPending = false;
export async function refreshNow(fromPoll = false) {
  if (fromPoll && refreshPending) return;
  const request = ++refreshVersion;
  const includePorts = ui.activeView === 'ports';
  refreshPending = true;
  try {
    const includeSessions = ui.activeView === 'sessions';
    const sc = await transport.callTool<LiveState>('get_live_state', {
      locale: currentLang(),
      include_sessions: includeSessions,
      include_ports: includePorts,
      refresh_session_sizes: includeSessions && !fromPoll,
    });
    // Interaction or a mutation may have started while the request was in flight.
    if (request !== refreshVersion || (fromPoll && !canPoll())) return;
    // A poll started on another tab must not overwrite session details.
    if (!sc || (!includeSessions && ui.activeView === 'sessions') || includePorts !== (ui.activeView === 'ports')) return;
    if (fromPoll && (ui.smartClean || ui.pendingAction) && ui.machine &&
        sameVolumes(sc.disks ?? [], volumeMap(ui.machine.disks ?? []))) return;
    const sessionsChanged = includeSessions && fromPoll && ui.machine &&
      (ui.machine.sessions.length !== sc.sessions.length ||
        sc.sessions.some((s, i) => s.updated_at !== ui.machine!.sessions[i]?.updated_at));
    const nextSig = stateSignature(sc);
    const previous = ui.live;
    if (!previous) ui.toast = null;
    const metricsOnly = fromPoll && previous && nextSig === ui.lastStateSig;
    const volumesChanged = acceptLive(sc, nextSig);
    if (ui.busyKey !== 'lang') syncLangFromState(sc);

    if (!volumesChanged && sessionsChanged && ui.activeView === 'sessions') void runHostScan();
    if (metricsOnly && !needsClockUpdate(previous, sc)) {
      updateLiveMetrics(previous, ui.live!);
      return;
    }
    render();
  } catch (err) {
    if (request === refreshVersion && includePorts && ui.activeView === 'ports' && ui.machine) {
      // Don't leave stale service links on screen after a failed refresh.
      acceptLive({ ...ui.machine, ports: undefined, ports_error: String(err) });
      render();
    } else if (!fromPoll && request === refreshVersion) {
      showToast(tr(`刷新失败: ${String(err)}`, `Refresh failed: ${String(err)}`), { isErr: true });
      render();
    }
  } finally {
    if (request === refreshVersion) refreshPending = false;
  }
}

// If an action finishes during a scan, wait for one fresh pass. Coalesce
// requests that arrived while the same scan was running.
let activeScan: Promise<void> | undefined;
let queuedScan: Promise<void> | undefined;
export function runHostScan(forceToast = false, preferSnapshot = false): Promise<void> {
  if (activeScan) {
    if (preferSnapshot) return activeScan;
    return queuedScan ??= activeScan.then(() => {
      queuedScan = undefined;
      return runHostScan(forceToast);
    });
  }
  activeScan = performScan(forceToast, preferSnapshot).finally(() => { activeScan = undefined; });
  return activeScan;
}

async function performScan(forceToast: boolean, preferSnapshot: boolean) {
  ui.hostScanning = true;
  ui.scanRound++;
  render();
  try {
    const scan = async (prefer: boolean) => {
      const result = await transport.callTool<HostScanView>('get_host_scan', {
        locale: currentLang(),
        prefer_snapshot: prefer,
      });
      if (!result) return;
      if (result.volumes && !sameVolumes(ui.machine?.disks ?? [], result.volumes)) {
        await refreshNow();
        if (!sameVolumes(ui.machine?.disks ?? [], result.volumes)) return;
      }
      return { ...result, ...cacheInventory(result.caches) };
    };
    let sc = await scan(preferSnapshot);
    if (sc?.refresh_required) {
      ui.previewInventory = sc;
      projectInventory();
      render();
      sc = await scan(false);
    }
    if (sc && !queuedScan) {
      ui.inventory = sc;
      projectInventory();
      sc = ui.hostScan!;
      // Prune stale selections that no longer exist
      const validPaths = new Set<string>([
        ...sc.tmp_entries.filter(canQuarantineTemp).map((t) => t.path),
        ...sc.envs.filter(canQuarantineEnv).map((e) => e.path),
      ]);
      for (const p of [...ui.checkedPaths]) {
        if (!validPaths.has(p)) ui.checkedPaths.delete(p);
      }
      if (forceToast) {
        const scope = pageScope();
        const { tmp, envs, caches } = smartCleanCandidates(sc);
        const count = scope === 'all' ? tmp.length + envs.length + caches.length : visibleSuggestions(scope)[scope].length;
        const result = count
          ? tr(`扫描完成，当前清单有 ${count} 项建议清理`, `Scan complete · ${count} cleanup candidate${count === 1 ? '' : 's'}`)
          : tr('扫描完成，当前清单没有建议批量清理的项目', 'Scan complete · nothing to clean');
        showToast(`${result} · ${sc.duration_ms} ms`);
      }
    }
  } catch (err) {
    showToast(tr(`整机扫描失败: ${String(err)}`, `Host scan failed: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    if (!queuedScan) ui.previewInventory = ui.overviewPreview = null;
    ui.hostScanning = Boolean(queuedScan);
    render();
  }
}

export async function afterMutationRefresh(refreshHost = false) {
  await refreshNow(false);
  if (refreshHost || ui.activeView === 'sessions' || (isHostView(ui.activeView) && ui.hostScan)) {
    await runHostScan(false);
  }
}

function canPoll() {
  return ui.autoRefresh && !document.hidden && !ui.showShortcuts && !document.querySelector('.session-picker[open]') && !ui.busyKey && (!ui.pendingAction || isCleanupDialog()) && !ui.smartClean?.running &&
    (ui.activeView === 'ports' || (!ui.hostScanning && !document.activeElement?.matches('#view-search, #project-root-input, .setting-input'))) &&
    !interactionInProgress();
}

export function onVisibilityChange() {
  if (canPoll()) void refreshNow(true);
}

export function setupPolling() {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer);
    pollTimer = null;
  }
  if (ui.autoRefresh) {
    pollTimer = window.setInterval(() => {
      if (canPoll()) void refreshNow(true);
    }, 3000);
  }
}
