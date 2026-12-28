import { refreshNow, runHostScan } from '../console/refresh.ts';
import { loadHeavyStorage, loadWorktrees } from './worktrees.ts';
import { inSettingsDetail, isHostView, pageScope } from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import type { ProjectTab, ViewId } from '../console/types.ts';
import { render } from '../views/workspace.ts';

let projectScroll = 0;
export function openUsage(key: string, agent?: string) {
  const previous = ui.usageKey;
  if (!previous && key) projectScroll = document.querySelector('.table-scroll')?.scrollTop ?? 0;
  ui.usageKey = key;
  ui.projectTab = agent ? 'history' : 'files';
  ui.historyAgent = agent ?? '';
  ui.selectedConvId = ui.searchQuery = '';
  ui.filterMode = key ? 'current' : 'all';
  ui.hideCleaned = true;
  ui.selectedKey = null;
  ui.pendingAction = null;
  render();
  document.querySelector('.table-scroll')?.scrollTo(0, key ? 0 : projectScroll);
  const selector = key ? '[data-action="usage-back"]' : `[data-action="usage-open"][data-group="${CSS.escape(previous)}"]`;
  document.querySelector<HTMLElement>(selector)?.focus({preventScroll:true});
}

export function switchProjectTab(tab: ProjectTab, agent = '', conversation = '') {
  ui.projectTab = tab;
  ui.historyAgent = agent;
  ui.selectedConvId = conversation;
  ui.filterMode = conversation ? 'recorded' : 'current';
  ui.hideCleaned = !conversation;
  ui.selectedKey = null;
  ui.pendingAction = null;
  ui.searchQuery = '';
  render();
  document.querySelector('.table-scroll')?.scrollTo(0, 0);
}

export function setFilter(value: string) {
  ui.filterMode = value;
  if (ui.activeView === 'sessions') ui.hideCleaned = ui.filterMode !== 'recorded';
  ui.pendingAction = null;
  render();
  document.querySelector('.table-scroll')?.scrollTo(0, 0);
}

export function switchView(next: ViewId, initialFilter?: string) {
  const nextFilter =
    initialFilter ?? (next === 'allowlist' ? 'user' : next === 'settings' ? 'general' : 'all');
  if (ui.activeView === next && ui.filterMode === nextFilter &&
      !(next === 'sessions' && ui.usageKey) && !(next === 'ports' && ui.searchQuery)) return;
  const returnTo = inSettingsDetail() && next === 'settings' && nextFilter === 'general' ? ui.activeView : null;
  ui.usageKey = ui.selectedConvId = '';
  ui.projectTab = 'files';
  ui.historyAgent = '';
  ui.hideCleaned = true;
  ui.activeView = next;
  ui.filterMode = nextFilter;
  ui.sortField = next === 'archives' ? 'time' : pageScope() === 'all' ? 'size' : 'status';
  ui.sortDir = ui.sortField === 'status' ? 'asc' : 'desc';
  ui.searchQuery = '';
  ui.pendingAction = null;
  if (ui.smartClean && !ui.smartClean.running) ui.smartClean = null;
  ui.selectedKey = null;
  ui.checkedPaths.clear();
  render();
  document.querySelector('.table-scroll')?.scrollTo(0, 0);
  document.querySelector('.rail-item.active')?.scrollIntoView({ block: 'nearest' });
  document.querySelector('.m-tab.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  if (inSettingsDetail()) document.querySelector<HTMLElement>('.crumb-back')?.focus({ preventScroll: true });
  if (returnTo) document.querySelector<HTMLElement>(`.setting-link[data-view="${returnTo}"]`)?.focus();
  if (next === 'overview' || next === 'ports') void refreshNow();
  if (next === 'worktrees') void loadWorktrees(false);
  if (next === 'storage') void loadHeavyStorage(ui.heavyStorageDocker, false);
  if (isHostView(next) && !ui.hostScan && !ui.hostScanning) {
    void runHostScan(false, true);
  } else if (next === 'sessions') {
    void refreshNow();
    void runHostScan();
  }
}
