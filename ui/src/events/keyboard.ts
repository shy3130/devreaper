import { volumeId } from '../volumes.ts';
import { openSmartClean } from '../actions/cleanup.ts';
import { openUsage, switchProjectTab, switchView } from '../actions/navigation.ts';
import { loadHeavyStorage, loadWorktrees } from '../actions/worktrees.ts';
import { isWideDesktop } from '../console/format.ts';
import { refreshNow, runHostScan, selectDisk } from '../console/refresh.ts';
import { inSettingsDetail, isHostView, visibleRowKeys } from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import { shortcutViews } from '../console/types.ts';
import { activeDiskInfo } from '../console/volume.ts';
import { cancelDiskHover, openPicker } from './pickers.ts';
import { render } from '../views/workspace.ts';

export function onKeyDown(ev: KeyboardEvent) {
  if (ev.key === 'Escape') cancelDiskHover();
  const picker = openPicker();
  if (picker) {
    if (ev.key === 'Escape') {
      ev.preventDefault();
      const restoreFocus = picker.contains(document.activeElement);
      picker.open = false;
      if (restoreFocus) picker.querySelector('summary')?.focus({ preventScroll: true });
    }
    return;
  }
  const tag = (document.activeElement?.tagName ?? '').toLowerCase();
  const inInput = tag === 'input' || tag === 'textarea' || tag === 'select';

  if (ev.key === 'Escape') {
    const capacity = document.querySelector<HTMLElement>('.rail-capacity:is(:hover, :focus-visible)');
    const tip = document.getElementById('disk-breakdown');
    if (capacity && tip && getComputedStyle(tip).visibility === 'visible') {
      capacity.dataset.tipDismissed = '';
      return;
    }
    if (ui.busyKey === 'entry') return;
    if (ui.smartClean) {
      if (!ui.smartClean.running) {
        ui.smartClean = null;
        render();
      }
      return;
    }
    if (ui.showShortcuts) {
      ui.showShortcuts = false;
      render();
      return;
    }
    if (ui.pendingAction) {
      ui.pendingAction = null;
      render();
      return;
    }
    if (inInput) {
      (document.activeElement as HTMLElement).blur();
      if (ui.searchQuery) {
        ui.searchQuery = '';
        render();
      }
      return;
    }
    if (inSettingsDetail()) {
      switchView('settings');
      return;
    }
    if (ui.activeView === 'sessions' && ui.usageGroup) {
      if (ui.selectedConvId && ui.usageGroup.key !== 'shared') switchProjectTab('history', ui.historyAgent);
      else openUsage('');
      return;
    }
    if (ui.checkedPaths.size > 0) {
      ui.checkedPaths.clear();
      render();
    }
    return;
  }

  if (ui.pendingAction || ui.smartClean || ui.showShortcuts) {
    if (ev.key === '?' && ui.showShortcuts) {
      ui.showShortcuts = false;
      render();
    }
    return;
  }
  if (inInput || ev.metaKey || ev.ctrlKey || ev.altKey || ev.isComposing) return;

  if (ev.key === '/') {
    const input = document.getElementById('view-search') as HTMLInputElement | null;
    if (input) {
      ev.preventDefault();
      input.focus();
      input.select();
    }
    return;
  }

  if (ev.key === '?') {
    ev.preventDefault();
    ui.showShortcuts = !ui.showShortcuts;
    render();
    return;
  }

  if (ev.key === 'c' && (isHostView(ui.activeView) || ui.activeView === 'sessions')) {
    if (!ui.pendingAction && !ui.smartClean && !ui.showShortcuts) {
      ev.preventDefault();
      const batch = document.querySelector<HTMLButtonElement>('.batch-actions [data-action="ask-batch-q"]');
      if (batch) batch.click();
      else openSmartClean();
    }
    return;
  }

  if (ev.key === 'd') {
    const disks = ui.live?.disks ?? [];
    if (disks.length > 1 && !ui.pendingAction && !ui.smartClean && !ui.showShortcuts) {
      ev.preventDefault();
      const cur = activeDiskInfo(ui.live!).current;
      const next = disks[cur ? disks.indexOf(cur) + 1 : 0];
      selectDisk(next ? volumeId(next) : 'all');
    }
    return;
  }

  if (ev.key === 'r') {
    ev.preventDefault();
    if (ui.activeView === 'worktrees') {
      void loadWorktrees(true);
      return;
    }
    if (ui.activeView === 'storage') {
      void loadHeavyStorage(ui.heavyStorageDocker, true);
      return;
    }
    void refreshNow(false);
    if (isHostView(ui.activeView) || ui.activeView === 'sessions') void runHostScan(ui.activeView !== 'sessions');
    return;
  }

  const keyLower = ev.key.toLowerCase();
  const shortcut = keyLower === 'p' ? 'ports'
    : keyLower === 'w' ? 'worktrees'
    : keyLower === 's' ? 'storage'
    : ev.key === ',' ? 'settings'
    : shortcutViews[Number(ev.key) - 1];
  if (shortcut) {
    ev.preventDefault();
    switchView(shortcut);
    return;
  }

  if (ev.key === 'j' || ev.key === 'ArrowDown' || ev.key === 'k' || ev.key === 'ArrowUp') {
    const keys = visibleRowKeys();
    if (keys.length === 0) return;
    ev.preventDefault();
    const cur = ui.selectedKey ? keys.indexOf(ui.selectedKey) : -1;
    const step = ev.key === 'j' || ev.key === 'ArrowDown' ? 1 : -1;
    const nextIdx =
      cur === -1 ? (step > 0 ? 0 : keys.length - 1) : Math.max(0, Math.min(keys.length - 1, cur + step));
    ui.selectedKey = keys[nextIdx];
    ui.pendingAction = null;
    render();
    const el = document.querySelector(`.grid-row[data-row-key="${CSS.escape(ui.selectedKey)}"]`);
    el?.scrollIntoView({ block: 'nearest' });
  }
}

export function onResize() {
  // Smoothly populate right inspector if user widens window across 1200px threshold
  if (isWideDesktop() && !ui.selectedKey) {
    const keys = visibleRowKeys();
    if (keys.length > 0) {
      ui.selectedKey = keys[0];
      render();
    }
  }
}
