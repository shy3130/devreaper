import { measuredFreed, type CacheResult } from '../caches.ts';
import { cleanupPreview, quarantineGroups, type CleanupScope } from '../cleanup.ts';
import { showToast } from '../console/feedback.ts';
import { currentLang, fmtBytes, retentionHours, tr } from '../console/format.ts';
import { afterMutationRefresh, runHostScan } from '../console/refresh.ts';
import {
  canRunSmartClean, filteredCaches, isHostView, pageScope, projectSuggestions, visibleSuggestions,
} from '../console/selectors.ts';
import { transport, ui } from '../console/store.ts';
import { volumeArgs } from '../console/volume.ts';
import { usageTitle } from '../views/projects.ts';
import { render } from '../views/workspace.ts';

export async function runQuarantineTemp(path: string) {
  if (ui.busyKey) return;
  ui.busyKey = `q:${path}`;
  ui.pendingAction = null;
  render();
  try {
    const sc = await transport.callTool<{
      ok?: boolean;
      message?: string;
      quarantine_id?: string;
    }>('quarantine_temp', { ...volumeArgs(path), path, apply: true, locale: currentLang() });
    ui.checkedPaths.delete(path);
    const rh = retentionHours(ui.live);
    showToast(
      sc?.message || tr(`已移入 ${rh}h 可撤回隔离仓`, `Moved into ${rh}h reversible Quarantine`),
      { isErr: sc?.ok === false, undoId: sc?.quarantine_id },
    );
    await afterMutationRefresh(isHostView(ui.activeView));
  } catch (err) {
    showToast(tr(`隔离失败: ${String(err)}`, `Quarantine failed: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runPurgeTemp(path: string) {
  if (ui.busyKey) return;
  ui.busyKey = `pt:${path}`;
  ui.pendingAction = null;
  render();
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>('purge_temp', {
      ...volumeArgs(path), path,
      apply: true,
      confirm_permanent: true,
      locale: currentLang(),
    });
    ui.checkedPaths.delete(path);
    showToast(sc?.message || tr('已永久释放临时项', 'Permanently deleted temporary item'), {
      isErr: sc?.ok === false,
    });
    await afterMutationRefresh(isHostView(ui.activeView));
  } catch (err) {
    showToast(tr(`释放失败: ${String(err)}`, `Permanent delete failed: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runQuarantineEnv(path: string) {
  if (ui.busyKey) return;
  ui.busyKey = `qe:${path}`;
  ui.pendingAction = null;
  render();
  try {
    const sc = await transport.callTool<{
      ok?: boolean;
      message?: string;
      quarantine_id?: string;
    }>('quarantine_env', { ...volumeArgs(path), path, apply: true, locale: currentLang() });
    ui.checkedPaths.delete(path);
    const rh = retentionHours(ui.live);
    showToast(sc?.message || tr(`已将环境移入 ${rh}h 隔离仓`, `Moved environment into ${rh}h Quarantine`), {
      isErr: sc?.ok === false,
      undoId: sc?.quarantine_id,
    });
    await afterMutationRefresh(true);
  } catch (err) {
    showToast(
      tr(`隔离环境失败: ${String(err)}`, `Failed to quarantine environment: ${String(err)}`),
      { isErr: true },
    );
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runPurgeEnv(path: string) {
  if (ui.busyKey) return;
  ui.busyKey = `pe:${path}`;
  ui.pendingAction = null;
  render();
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>('purge_env', {
      ...volumeArgs(path), path,
      apply: true,
      confirm_permanent: true,
      locale: currentLang(),
    });
    ui.checkedPaths.delete(path);
    showToast(sc?.message || tr('已永久释放环境目录', 'Permanently deleted environment'), {
      isErr: sc?.ok === false,
    });
    await afterMutationRefresh(true);
  } catch (err) {
    showToast(tr(`释放环境失败: ${String(err)}`, `Failed to delete environment: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    ui.busyKey = null;
    render();
  }
}

async function quarantineSelection(target: 'tmp' | 'envs', paths: string[]) {
  try {
    const result = await transport.callTool<{ok?: boolean; moved?: string[]; size_bytes?: number}>(
      target === 'tmp' ? 'quarantine_temp' : 'quarantine_env',
      { ...volumeArgs(paths[0]), ...(paths.length === 1 ? {path: paths[0]} : {paths}), apply: true, locale: currentLang() },
    );
    const moved = paths.filter(path => paths.length === 1 ? result?.ok : result?.moved?.includes(path));
    for (const path of moved) ui.checkedPaths.delete(path);
    return { count: moved.length, bytes: result?.size_bytes ?? 0 };
  } catch {
    return { count: 0, bytes: 0 };
  }
}

export async function runBatchQuarantine(target: 'tmp' | 'envs', paths: string[]) {
  if (ui.busyKey) return;
  ui.busyKey = 'batch';
  ui.pendingAction = null;
  let okCount = 0;
  let failCount = 0;
  const groups = quarantineGroups(paths, target === 'envs' ? ui.hostScan?.envs ?? [] : []);

  try {
    for (const group of groups) {
      const i = okCount + failCount;
      ui.batchProgress = tr(
        `正在移入隔离仓 (${i + 1}/${paths.length})...`,
        `Quarantining (${i + 1}/${paths.length})...`,
      );
      render();
      const moved = await quarantineSelection(target, group);
      okCount += moved.count;
      failCount += group.length - moved.count;
    }
    showToast(
      failCount === 0
        ? tr(
            `已批量将 ${okCount} 项移入 ${retentionHours(ui.live)}h 隔离仓`,
            `Moved ${okCount} item(s) to ${retentionHours(ui.live)}h Quarantine`,
          )
        : tr(
            `批量隔离完成：成功 ${okCount} 项，失败 ${failCount} 项`,
            `Batch quarantine: ${okCount} succeeded, ${failCount} failed`,
          ),
      { isErr: failCount > 0 },
    );
    await afterMutationRefresh(true);
  } finally {
    ui.batchProgress = null;
    ui.busyKey = null;
    render();
  }
}

export async function runCleanCache(id: string) {
  if (ui.busyKey) return;
  ui.busyKey = `cache:${id}`;
  ui.pendingAction = null;
  render();
  try {
    const sc = await transport.callTool<CacheResult>('clean_cache', {
      ...volumeArgs(id), id,
      locale: currentLang(),
    });
    const bytes = measuredFreed(sc);
    const result = bytes === undefined
      ? tr('未取得本次释放量，请重新扫描。', 'Space freed is unknown. Rescan to check usage.')
      : tr(`本次释放 ${fmtBytes(bytes)}`, `Freed ${fmtBytes(bytes)}`);
    showToast(sc?.message || result, { isErr: sc?.ok === false, duration: 7500 });
    render();
  } catch (err) {
    showToast(tr(`缓存清理失败: ${String(err)}`, `Cache cleanup failed: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    // A failed package manager command may have already removed files.
    await afterMutationRefresh(true);
    ui.busyKey = null;
    render();
  }
}

export function openSmartClean(scope: CleanupScope = pageScope(), projectKey?: string) {
  if (ui.busyKey || ui.smartClean || ui.pendingAction) return;
  const project = ui.usageGroup ?? ui.usageSummary?.rows.find(row => row.key === projectKey);
  if (ui.activeView === 'sessions' && (!project || project.key === 'shared' || ui.projectTab !== 'files')) {
    showToast(project?.key === 'shared'
      ? tr('共用文件可能影响多个项目，请逐项查看。', 'Review shared files individually. They can affect more than one project.')
      : tr('进入项目的「空间明细」即可预览该项目的清理项。', 'Open a project’s Files tab to review its cleanup list.'));
    render();
    return;
  }
  if (!ui.hostScan) {
    showToast(tr('清单还没列好，盘点完再试一次。', 'The cleanup list is still taking shape. Try again after the scan.'));
    if (ui.hostScanning) render();
    else void runHostScan(false);
    return;
  }
  const preview = project
    ? cleanupPreview(projectSuggestions(project), 'all')
    : cleanupPreview(visibleSuggestions(scope), scope);
  const { tmp, envs, caches } = preview.candidates;
  if (!tmp.length && !envs.length && !caches.length) {
    showToast(scope === 'caches' && filteredCaches().some(c => c.cleanable)
      ? tr('这些缓存需单独清理，释放量在执行后确定。', 'Clean these caches individually. Savings are measured after cleanup.')
      : tr('当前没有符合条件的清理项。', 'No eligible items here.'));
    render();
    return;
  }
  ui.showShortcuts = false;
  ui.smartClean = {
    ...preview,
    project: project ? { key: project.key, title: usageTitle(project) } : undefined,
    expandedCat: project ? (envs.length ? 'envs' : 'tmp') : scope === 'all' ? null : scope,
    running: false,
    progressText: '',
    doneSteps: 0,
    totalSteps: 0,
  };
  render();
}

export async function runSmartClean() {
  if (!canRunSmartClean() || !ui.smartClean) return;
  const cands = ui.smartClean.candidates;
  const tmpItems = cands.tmp.filter((t) => ui.smartClean!.selectedTmp.has(t.path));
  const envItems = cands.envs.filter((e) => ui.smartClean!.selectedEnvs.has(e.path));
  const cacheItems = cands.caches.filter((c) => ui.smartClean!.selectedCaches.has(c.id));
  const totalSteps = tmpItems.length + envItems.length + cacheItems.length;
  if (totalSteps === 0) return;
  if (ui.smartClean.project) {
    // If a live update makes a file shared or protected, require a new preview.
    const row = ui.usageGroup ?? ui.usageSummary?.rows.find(r => r.key === ui.smartClean?.project?.key);
    const current = row && projectSuggestions(row);
    const currentTemp = new Set(current?.tmp.map(t => t.path));
    const currentEnvs = new Set(current?.envs.map(e => e.path));
    if (row?.key !== ui.smartClean.project.key || !current
        || tmpItems.some(t => !currentTemp.has(t.path)) || envItems.some(e => !currentEnvs.has(e.path))) {
      ui.smartClean = null;
      showToast(tr('项目文件已变化，请重新预览清理范围。', 'Project files changed. Review the selection again.'));
      render();
      return;
    }
  }

  ui.busyKey = 'smart-clean';
  ui.smartClean.running = true;
  ui.smartClean.doneSteps = 0;
  ui.smartClean.totalSteps = totalSteps;
  render();

  let qOk = 0;
  let cacheOk = 0;
  let failCount = 0;
  let quarantinedBytes = 0;
  let cacheFreedBytes = 0;
  let unchanged = 0;
  let unknown = 0;

  try {
    for (const item of tmpItems) {
      if (!ui.smartClean) break;
      ui.smartClean.progressText = tr(
        `移入隔离仓：${item.name}`,
        `Quarantining: ${item.name}`,
      );
      render();
      try {
        const sc = await transport.callTool<{ ok?: boolean; size_bytes?: number }>('quarantine_temp', {
          ...volumeArgs(item.path), path: item.path,
          apply: true,
          locale: currentLang(),
        });
        if (!sc?.ok) failCount++;
        else {
          qOk++;
          quarantinedBytes += sc.size_bytes ?? item.size_bytes;
          ui.checkedPaths.delete(item.path);
        }
      } catch {
        failCount++;
      }
      if (ui.smartClean) ui.smartClean.doneSteps++;
    }

    for (const group of quarantineGroups(envItems.map(e => e.path), envItems)) {
      if (!ui.smartClean) break;
      ui.smartClean.progressText = tr(
        `隔离环境与构建 · 本批 ${group.length} 项`,
        `Quarantining ${group.length} environment or build item(s)`,
      );
      render();
      const moved = await quarantineSelection('envs', group);
      qOk += moved.count;
      quarantinedBytes += moved.bytes;
      failCount += group.length - moved.count;
      if (ui.smartClean) ui.smartClean.doneSteps += group.length;
    }

    for (const item of cacheItems) {
      if (!ui.smartClean) break;
      ui.smartClean.progressText = tr(
        `官方清理缓存：${item.name}`,
        `Pruning cache: ${item.name}`,
      );
      render();
      try {
        const sc = await transport.callTool<CacheResult>('clean_cache', {
          ...volumeArgs(item.id), id: item.id,
          locale: currentLang(),
        });
        if (!sc?.ok) failCount++;
        else {
          cacheOk++;
          const bytes = measuredFreed(sc);
          if (bytes === undefined) unknown++;
          else if (bytes === 0) unchanged++;
          else cacheFreedBytes += bytes;
        }
      } catch {
        failCount++;
      }
      if (ui.smartClean) ui.smartClean.doneSteps++;
    }

    const rh = retentionHours(ui.live);
    const parts: string[] = [];
    if (qOk > 0) parts.push(tr(`移入 ${rh}h 隔离仓 ${qOk} 项（${fmtBytes(quarantinedBytes)}）`, `Quarantined ${qOk} (${fmtBytes(quarantinedBytes)})`));
    if (cacheOk > unknown) parts.push(tr(`缓存实际减少 ${fmtBytes(cacheFreedBytes)}`, `Cache usage decreased by ${fmtBytes(cacheFreedBytes)}`));
    if (unchanged) parts.push(tr(`${unchanged} 项缓存占用未减少`, `${unchanged} with no decrease`));
    if (unknown) parts.push(tr(`${unknown} 项释放量未知`, `${unknown} unmeasured`));
    if (failCount > 0) parts.push(tr(`跳过或失败 ${failCount} 项`, `${failCount} skipped or failed`));
    showToast(parts.join(' · '), {
      isErr: failCount > 0 && qOk === 0 && cacheOk === 0,
      duration: 7500,
    });
    render();
    ui.smartClean = null;
    await afterMutationRefresh(true);
  } finally {
    if (ui.smartClean) {
      ui.smartClean.running = false;
    }
    ui.busyKey = null;
    render();
  }
}
