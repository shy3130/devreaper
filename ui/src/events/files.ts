import { canQuarantineTemp, isSuggestedTemp, type CleanupScope } from '../cleanup.ts';
import { canQuarantineEnv, isSuggestedEnv, withoutNested } from '../envs.ts';
import { canEmptyVault, vaultRestorePlan } from '../management.ts';
import {
  openSmartClean, runBatchQuarantine, runCleanCache, runPurgeEnv, runPurgeTemp, runQuarantineEnv,
  runQuarantineTemp, runSmartClean,
} from '../actions/cleanup.ts';
import {
  runPurgeQuarantine, runRestore, runReveal, runToggleProtect, showArchiveFiles,
} from '../actions/management.ts';
import { setFilter } from '../actions/navigation.ts';
import { showToast } from '../console/feedback.ts';
import { tr } from '../console/format.ts';
import { allowlistKey, filteredEnvs, filteredTmpEntries, filteredVaultItems } from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import { activeDiskInfo } from '../console/volume.ts';
import { render } from '../views/workspace.ts';

let purgeStepClickTime = -Infinity;

export function onFileAction(actionEl: HTMLElement, ev: MouseEvent) {
  const action = actionEl.dataset.action;
  // Both steps share the rightmost button position. Ignore the second click of a double-click.
  if (action?.startsWith('step2-purge-')) purgeStepClickTime = ev.timeStamp;
  if (action?.startsWith('confirm-purge-') && ev.detail > 0 && ev.timeStamp - purgeStepClickTime < 400) return;

  if (action === 'toggle-check' && actionEl.dataset.path) {
    ev.stopPropagation();
    const p = actionEl.dataset.path;
    if (ui.checkedPaths.has(p)) ui.checkedPaths.delete(p);
    else ui.checkedPaths.add(p);
    if (ui.pendingAction?.kind === 'batch-quarantine') ui.pendingAction = null;
    render();
    return;
  }

  if (action === 'toggle-check-all') {
    ev.stopPropagation();
    const target = actionEl.dataset.target;
    const cleanable =
      target === 'tmp'
        ? filteredTmpEntries().filter(isSuggestedTemp)
        : filteredEnvs().filter(isSuggestedEnv);
    const allChecked =
      cleanable.length > 0 && cleanable.every((x) => ui.checkedPaths.has(x.path));
    if (allChecked) {
      for (const x of cleanable) ui.checkedPaths.delete(x.path);
    } else {
      for (const x of cleanable) ui.checkedPaths.add(x.path);
    }
    if (ui.pendingAction?.kind === 'batch-quarantine') ui.pendingAction = null;
    render();
    return;
  }

  if (action === 'clear-checks') {
    ui.checkedPaths.clear();
    if (ui.pendingAction?.kind === 'batch-quarantine') ui.pendingAction = null;
    render();
  } else if (action === 'ask-batch-q' && actionEl.dataset.target && !ui.busyKey) {
    const target = actionEl.dataset.target as 'tmp' | 'envs';
    const source =
      target === 'tmp'
        ? filteredTmpEntries().filter((t) => canQuarantineTemp(t) && ui.checkedPaths.has(t.path))
        : withoutNested(filteredEnvs().filter((e) => canQuarantineEnv(e) && ui.checkedPaths.has(e.path)));
    if (source.length > 0) {
      ui.pendingAction = {
        kind: 'batch-quarantine',
        target,
        paths: source.map((x) => x.path),
        totalBytes: source.reduce((s, x) => s + x.size_bytes, 0),
      };
      render();
    }
  } else if (action === 'confirm-batch-q' && ui.pendingAction?.kind === 'batch-quarantine') {
    void runBatchQuarantine(ui.pendingAction.target, ui.pendingAction.paths);
  } else if (action === 'ask-q-tmp' && actionEl.dataset.path && !ui.busyKey) {
    if (actionEl.dataset.rowKey) ui.selectedKey = actionEl.dataset.rowKey;
    ui.pendingAction = {
      kind: 'quarantine-tmp',
      path: actionEl.dataset.path,
      name: actionEl.dataset.name ?? actionEl.dataset.path,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
    };
    render();
  } else if (action === 'confirm-q-tmp' && actionEl.dataset.path) {
    void runQuarantineTemp(actionEl.dataset.path);
  } else if (action === 'ask-purge-tmp' && actionEl.dataset.path && !ui.busyKey) {
    if (actionEl.dataset.rowKey) ui.selectedKey = actionEl.dataset.rowKey;
    ui.pendingAction = {
      kind: 'purge-tmp',
      path: actionEl.dataset.path,
      name: actionEl.dataset.name ?? actionEl.dataset.path,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
      step: 1,
    };
    render();
  } else if (action === 'step2-purge-tmp' && actionEl.dataset.path) {
    ui.pendingAction = {
      kind: 'purge-tmp',
      path: actionEl.dataset.path,
      name: actionEl.dataset.name ?? actionEl.dataset.path,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
      step: 2,
    };
    render();
  } else if (action === 'confirm-purge-tmp' && actionEl.dataset.path) {
    void runPurgeTemp(actionEl.dataset.path);
  } else if (action === 'ask-q-env' && actionEl.dataset.path && !ui.busyKey) {
    if (actionEl.dataset.rowKey) ui.selectedKey = actionEl.dataset.rowKey;
    ui.pendingAction = {
      kind: 'quarantine-env',
      path: actionEl.dataset.path,
      name: actionEl.dataset.name ?? actionEl.dataset.path,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
    };
    render();
  } else if (action === 'confirm-q-env' && actionEl.dataset.path) {
    void runQuarantineEnv(actionEl.dataset.path);
  } else if (action === 'ask-purge-env' && actionEl.dataset.path && !ui.busyKey) {
    if (actionEl.dataset.rowKey) ui.selectedKey = actionEl.dataset.rowKey;
    ui.pendingAction = {
      kind: 'purge-env',
      path: actionEl.dataset.path,
      name: actionEl.dataset.name ?? actionEl.dataset.path,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
      step: 1,
    };
    render();
  } else if (action === 'step2-purge-env' && actionEl.dataset.path) {
    ui.pendingAction = {
      kind: 'purge-env',
      path: actionEl.dataset.path,
      name: actionEl.dataset.name ?? actionEl.dataset.path,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
      step: 2,
    };
    render();
  } else if (action === 'confirm-purge-env' && actionEl.dataset.path) {
    void runPurgeEnv(actionEl.dataset.path);
  } else if (action === 'ask-clean-cache' && actionEl.dataset.id && !ui.busyKey) {
    if (actionEl.dataset.rowKey) ui.selectedKey = actionEl.dataset.rowKey;
    ui.pendingAction = {
      kind: 'clean-cache',
      id: actionEl.dataset.id,
      name: actionEl.dataset.name ?? actionEl.dataset.id,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
      hint: actionEl.dataset.hint || undefined,
    };
    render();
  } else if (action === 'confirm-clean-cache' && actionEl.dataset.id) {
    void runCleanCache(actionEl.dataset.id);
  } else if (action === 'restore' && actionEl.dataset.id && !ui.busyKey) {
    void runRestore(actionEl.dataset.id);
  } else if (action === 'restore-renamed' && actionEl.dataset.id && !ui.busyKey) {
    void runRestore(actionEl.dataset.id, true);
  } else if (action === 'ask-restore-batch' && ui.live && ui.activeView === 'vault' && !ui.busyKey) {
    const plan = vaultRestorePlan(filteredVaultItems(ui.live), ui.live.disks ?? []);
    if (!plan.ready.length) {
      showToast(tr('暂无可还原项，请检查磁盘连接和原路径。', 'Check the drives and original paths. No items are available to restore.'), { isErr: true });
      return;
    }
    ui.pendingAction = { kind: 'restore-batch', scope: activeDiskInfo(ui.live).name, ...plan };
    render();
  } else if (action === 'toggle-restore-all' && ui.pendingAction?.kind === 'restore-batch') {
    if ((actionEl as HTMLInputElement).checked) {
      ui.pendingAction.selected = new Map([...ui.pendingAction.defaults, ...ui.pendingAction.selected]);
    } else ui.pendingAction.selected.clear();
    render();
  } else if (action === 'toggle-restore' && ui.pendingAction?.kind === 'restore-batch' && actionEl.dataset.id) {
    const item = ui.pendingAction.ready.find(q => q.id === actionEl.dataset.id);
    if (!item) return;
    if ((actionEl as HTMLInputElement).checked) ui.pendingAction.selected.set(item.original_path, item.id);
    else ui.pendingAction.selected.delete(item.original_path);
    render();
  } else if (action === 'confirm-restore-batch' && ui.pendingAction?.kind === 'restore-batch') {
    void runRestore(ui.pendingAction);
  } else if (action === 'ask-purge-q' && actionEl.dataset.id && !ui.busyKey) {
    if (actionEl.dataset.rowKey) ui.selectedKey = actionEl.dataset.rowKey;
    ui.pendingAction = {
      kind: 'purge-q',
      id: actionEl.dataset.id,
      name: actionEl.dataset.name ?? actionEl.dataset.id,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
      originalPath: actionEl.dataset.path || undefined,
      step: 1,
    };
    render();
  } else if (action === 'step2-purge-q' && actionEl.dataset.id) {
    ui.pendingAction = {
      kind: 'purge-q',
      id: actionEl.dataset.id,
      name: actionEl.dataset.name ?? actionEl.dataset.id,
      sizeBytes: Number(actionEl.dataset.size ?? '0'),
      originalPath: actionEl.dataset.path || undefined,
      step: 2,
    };
    render();
  } else if (action === 'confirm-purge-q' && actionEl.dataset.id) {
    void runPurgeQuarantine(actionEl.dataset.id);
  } else if (action === 'ask-purge-q-all' && ui.live && ui.activeView === 'vault' && !ui.busyKey
             && canEmptyVault(ui.live.quarantine_count, ui.live.quarantine_items, ui.filterMode, ui.searchQuery)) {
    ui.pendingAction = {
      kind: 'purge-q-all', ids: ui.live.quarantine_items.map(item => item.id),
      totalBytes: ui.live.quarantine_bytes, step: 1,
    };
    render();
  } else if (action === 'step2-purge-q-all' && ui.pendingAction?.kind === 'purge-q-all') {
    ui.pendingAction.step = 2;
    render();
  } else if (action === 'confirm-purge-q-all' && ui.pendingAction?.kind === 'purge-q-all' && ui.pendingAction.step === 2) {
    void runPurgeQuarantine(undefined, ui.pendingAction.ids);
  } else if (action === 'protect-env' && actionEl.dataset.path) {
    void runToggleProtect('env', actionEl.dataset.path);
  } else if (action === 'protect-tmp' && actionEl.dataset.pattern) {
    void runToggleProtect('tmp', actionEl.dataset.pattern);
  } else if (action === 'new-entry' && !ui.busyKey) {
    const mode = actionEl.dataset.mode;
    if (mode !== 'tmp' && mode !== 'env' && mode !== 'archive') return;
    ui.pendingAction = { kind: 'entry', mode, target: '', name: '', note: '', error: '' };
    render();
  } else if (action === 'rule-mode' && ui.pendingAction?.kind === 'entry' && !ui.busyKey) {
    const mode = actionEl.dataset.mode;
    const draft = ui.pendingAction;
    if ((mode === 'env' || mode === 'tmp') && mode !== draft.mode) {
      [draft.alternate, draft.target] = [draft.target, draft.alternate ?? ''];
      draft.mode = mode;
      draft.error = '';
      render();
    }
    document.getElementById('entry-target')?.focus();
  } else if (action === 'ask-remove-rule' && !ui.busyKey) {
    const rule = ui.live?.allowlist?.find(a => allowlistKey(a) === actionEl.dataset.rule);
    if (rule && !rule.builtin) {
      ui.pendingAction = { kind: 'remove-rule', rule };
      render();
    }
  } else if (action === 'confirm-remove-rule' && ui.pendingAction?.kind === 'remove-rule' && !ui.busyKey) {
    const rule = ui.pendingAction.rule;
    ui.pendingAction = null;
    if (!rule.builtin && (rule.kind === 'env' || rule.kind === 'tmp')) void runToggleProtect(rule.kind, rule.target, 'remove');
  } else if (action === 'archive-files') {
    const archive = ui.live?.archives?.find(a => a.id === actionEl.dataset.id);
    if (archive) void showArchiveFiles(archive);
  } else if (action === 'reset-list') {
    ui.searchQuery = '';
    setFilter(ui.activeView === 'allowlist' ? 'user' : 'all');
  } else if (action === 'reveal' && actionEl.dataset.path) {
    void runReveal(actionEl.dataset.path);
  } else if (action === 'project-preview' && ui.activeView === 'sessions') {
    openSmartClean('all', actionEl.dataset.group);
  } else if (action === 'open-smart-clean') {
    const s = actionEl.dataset.scope;
    const scope: CleanupScope =
      s === 'tmp' || s === 'envs' || s === 'caches' ? s : 'all';
    openSmartClean(scope);
  } else if (action === 'close-smart-clean') {
    if (ui.smartClean && !ui.smartClean.running) {
      ui.smartClean = null;
      render();
    }
  } else if (action === 'smart-expand-cat' && actionEl.dataset.cat && ui.smartClean && !ui.smartClean.running) {
    const cat = actionEl.dataset.cat as 'tmp' | 'envs' | 'caches';
    ui.smartClean.expandedCat = ui.smartClean.expandedCat === cat ? null : cat;
    render();
  } else if (action === 'smart-toggle-cat' && actionEl.dataset.cat && ui.smartClean && !ui.smartClean.running) {
    const cat = actionEl.dataset.cat as 'tmp' | 'envs' | 'caches';
    const cands = ui.smartClean.candidates;
    if (cat === 'tmp') {
      const all = cands.tmp.map((t) => t.path);
      ui.smartClean.selectedTmp =
        ui.smartClean.selectedTmp.size === all.length ? new Set() : new Set(all);
    } else if (cat === 'envs') {
      const all = cands.envs.map((e) => e.path);
      ui.smartClean.selectedEnvs =
        ui.smartClean.selectedEnvs.size === all.length ? new Set() : new Set(all);
    } else {
      const all = cands.caches.map((c) => c.id);
      ui.smartClean.selectedCaches =
        ui.smartClean.selectedCaches.size === all.length ? new Set() : new Set(all);
    }
    render();
  } else if (
    action === 'smart-toggle-item' &&
    actionEl.dataset.cat &&
    actionEl.dataset.key &&
    ui.smartClean &&
    !ui.smartClean.running
  ) {
    const cat = actionEl.dataset.cat as 'tmp' | 'envs' | 'caches';
    const k = actionEl.dataset.key;
    const set =
      cat === 'tmp'
        ? ui.smartClean.selectedTmp
        : cat === 'envs'
          ? ui.smartClean.selectedEnvs
          : ui.smartClean.selectedCaches;
    if (set.has(k)) set.delete(k);
    else set.add(k);
    render();
  } else if (action === 'confirm-smart-clean') {
    void runSmartClean();
  }
}
