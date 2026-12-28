import {
  askAgentArchive, copyText, runCopyUniversalSkill, runInstallAgentSkill, runSetupAgent,
  sendOrCopyAgentPrompt,
} from '../actions/agents.ts';
import { openUsage, setFilter, switchProjectTab, switchView } from '../actions/navigation.ts';
import { askStopPort, confirmStopPort, openPort } from '../actions/ports.ts';
import {
  askCleanWorktrees, confirmCleanWorktrees, loadHeavyStorage, loadWorktrees,
} from '../actions/worktrees.ts';
import {
  pickProjectRoot, runManageProjectRoot, runSetLanguage, runToggleGuard, runUpdateConfig,
  setRootDraft, submitProjectRootDraft,
} from '../actions/settings.ts';
import { dismissToast } from '../console/feedback.ts';
import { isWideDesktop, parseLangPref } from '../console/format.ts';
import { refreshNow, runHostScan, selectDisk, setupPolling } from '../console/refresh.ts';
import { isHostView } from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import type { SortField, ViewId } from '../console/types.ts';
import { onFileAction } from './files.ts';
import { openPicker } from './pickers.ts';
import { render } from '../views/workspace.ts';

export function onClick(ev: MouseEvent) {
  const rawTarget = ev.target as HTMLElement | null;
  if (!rawTarget) return;
  const picker = openPicker();
  if (picker && !picker.contains(rawTarget)) picker.open = false;

  // A backdrop also has data-action. Ignore it when the click came
  // from text or whitespace inside the dialog.
  const dialog = rawTarget.closest('[data-stop="1"]');
  const actionEl = rawTarget.closest('[data-action]') as HTMLElement | null;
  if (dialog && (!actionEl || !dialog.contains(actionEl))) return;
  if (actionEl) {
    const action = actionEl.dataset.action;

    if (action === 'refresh') {
      if (ui.activeView === 'worktrees') {
        void loadWorktrees(true);
      } else if (ui.activeView === 'storage') {
        void loadHeavyStorage(ui.heavyStorageDocker, true);
      } else {
        void refreshNow(false);
        if (isHostView(ui.activeView) || ui.activeView === 'sessions') void runHostScan(ui.activeView !== 'sessions');
      }
    } else if (action === 'rescan-host') {
      void runHostScan(true);
    } else if (action === 'toggle-poll') {
      ui.autoRefresh = !ui.autoRefresh;
      setupPolling();
      render();
    } else if (action === 'toggle-theme') {
      const isDarkNow =
        ui.manualTheme === 'dark' ||
        (ui.manualTheme === null && window.matchMedia?.('(prefers-color-scheme: dark)').matches);
      const next: 'light' | 'dark' = isDarkNow ? 'light' : 'dark';
      ui.manualTheme = next;
      render();
      void runUpdateConfig('theme', next);
    } else if (action === 'set-theme' && actionEl.dataset.theme) {
      const t = actionEl.dataset.theme;
      const next = t === 'light' || t === 'dark' ? t : 'auto';
      ui.manualTheme = next === 'auto' ? null : next;
      render();
      void runUpdateConfig('theme', next);
    } else if (action === 'set-config' && actionEl.dataset.key && actionEl.dataset.value !== undefined) {
      void runUpdateConfig(actionEl.dataset.key, actionEl.dataset.value);
    } else if (action === 'set-lang' && actionEl.dataset.lang) {
      void runSetLanguage(parseLangPref(actionEl.dataset.lang));
    } else if (action === 'switch-view' && actionEl.dataset.view) {
      switchView(actionEl.dataset.view as ViewId, actionEl.dataset.filter || undefined);
      if (actionEl.dataset.view === 'overview') {
        document.querySelector('.ov-canvas')?.scrollTo(0, 0);
      }
    } else if (action === 'select-disk' && actionEl.dataset.devId !== undefined) {
      if (picker?.classList.contains('disk-picker') && picker.contains(actionEl)) {
        picker.open = false;
        picker.querySelector('summary')?.focus({ preventScroll: true });
      }
      selectDisk(actionEl.dataset.devId);
    } else if (action === 'pick-project-root') {
      void pickProjectRoot(actionEl.dataset.kind === 'file' ? 'file' : 'folder');
    } else if (action === 'select-root-drive' && actionEl.dataset.path) {
      setRootDraft(actionEl.dataset.path);
      render();
      document.getElementById('project-root-input')?.focus({ preventScroll: true });
    } else if (action === 'add-project-root') {
      void submitProjectRootDraft();
    } else if (action === 'add-project-root-path' && actionEl.dataset.path) {
      void runManageProjectRoot('add', actionEl.dataset.path);
    } else if (action === 'remove-project-root' && actionEl.dataset.path) {
      void runManageProjectRoot('remove', actionEl.dataset.path);
    } else if (action === 'install-skill' && actionEl.dataset.target) {
      void runInstallAgentSkill(actionEl.dataset.target);
    } else if (action === 'setup-agent' && actionEl.dataset.target) {
      void runSetupAgent(actionEl.dataset.target, 'install');
    } else if (action === 'ask-agent-disconnect' && actionEl.dataset.target) {
      ui.pendingAction = {
        kind: 'agent-disconnect',
        target: actionEl.dataset.target,
        name: actionEl.dataset.name ?? actionEl.dataset.target,
      };
      render();
    } else if (action === 'confirm-agent-disconnect' && actionEl.dataset.target) {
      ui.pendingAction = null;
      void runSetupAgent(actionEl.dataset.target, 'uninstall');
    } else if (action === 'toggle-agent-detail' && actionEl.dataset.target) {
      const id = actionEl.dataset.target;
      ui.expandedAgentId = ui.expandedAgentId === id ? null : id;
      render();
    } else if (action === 'toggle-manual-config') {
      ui.showManualAgentConfig = !ui.showManualAgentConfig;
      render();
    } else if (action === 'toggle-session-thresholds') {
      ui.showSessionThresholds = !ui.showSessionThresholds;
      render();
    } else if (action === 'copy-universal-skill') {
      void runCopyUniversalSkill();
    } else if (action === 'send-or-copy-prompt' && actionEl.dataset.prompt) {
      void sendOrCopyAgentPrompt(actionEl.dataset.prompt);
    } else if (action === 'set-agent-snippet' && actionEl.dataset.tab) {
      const t = actionEl.dataset.tab;
      if (t === 'mcp' || t === 'codex' || t === 'cli') {
        ui.agentSnippetTab = t;
        render();
      }
    } else if (action === 'toggle-all-agents') {
      ui.showAllAgents = !ui.showAllAgents;
      render();
    } else if (action === 'set-filter' && actionEl.dataset.filter) {
      setFilter(actionEl.dataset.filter);
    } else if (action === 'sort' && actionEl.dataset.field) {
      const f = actionEl.dataset.field as SortField;
      if (ui.sortField === f) {
        ui.sortDir = ui.sortDir === 'desc' ? 'asc' : 'desc';
      } else {
        ui.sortField = f;
        ui.sortDir = f === 'size' || f === 'time' ? 'desc' : 'asc';
      }
      render();
    } else if (action === 'clear-search') {
      ui.searchQuery = '';
      render();
      document.getElementById('view-search')?.focus();
    } else if (action === 'usage-open' || action === 'usage-back') {
      openUsage(actionEl.dataset.group || '', actionEl.dataset.agent);
    } else if (action === 'project-tab') {
      const tab = actionEl.dataset.tab;
      if (tab === 'agents' || tab === 'history' || tab === 'files') switchProjectTab(tab);
    } else if (action === 'agent-history') {
      switchProjectTab('history', actionEl.dataset.agent);
    } else if (action === 'choose-session' && ui.usageGroup) {
      switchProjectTab('files', ui.historyAgent, actionEl.dataset.conversation);
    } else if (action === 'finish-projects' && picker) {
      picker.open = false;
      picker.querySelector('summary')?.focus();
    } else if (action === 'session-project' || action === 'session-agent' || action === 'reset-sessions') {
      if (action === 'session-project') {
        const path = actionEl.dataset.project;
        if (!path) ui.selectedProjects.clear();
        else if (!ui.selectedProjects.delete(path)) ui.selectedProjects.add(path);
        ui.selectedAgent = '';
      } else if (action === 'session-agent') {
        ui.selectedAgent = actionEl.dataset.agent || '';
      } else if (action === 'reset-sessions') {
        ui.usageKey = '';
        ui.selectedProjects.clear();
        ui.selectedAgent = ui.searchQuery = '';
        ui.filterMode = 'all';
        ui.hideCleaned = true;
      }
      const closeMenu = picker && action !== 'session-project';
      if (closeMenu) picker.open = false;
      ui.selectedConvId = '';
      ui.selectedKey = null;
      ui.pendingAction = null;
      render();
      document.querySelector('.table-scroll')?.scrollTo(0, 0);
      if (closeMenu) picker.querySelector('summary')?.focus();
    } else if (action === 'toggle-hide-cleaned') {
      ui.hideCleaned = !ui.hideCleaned;
      render();
    } else if (action === 'open-shortcuts') {
      ui.showShortcuts = true;
      render();
    } else if (action === 'close-shortcuts') {
      ui.showShortcuts = false;
      render();
    } else if (action === 'dismiss-toast') {
      dismissToast();
      render();
    } else if (action === 'cancel-pending') {
      if (ui.busyKey === 'entry') return;
      ui.pendingAction = null;
      render();
    } else if (action === 'ask-stop-port') {
      void askStopPort(Number(actionEl.dataset.pid), Number(actionEl.dataset.port), Number(actionEl.dataset.started));
    } else if (action === 'confirm-stop-port') {
      void confirmStopPort();
    } else if (action === 'ask-clean-worktrees') {
      const only = actionEl.dataset.only ? [actionEl.dataset.only] : undefined;
      void askCleanWorktrees(only);
    } else if (action === 'confirm-clean-worktrees') {
      void confirmCleanWorktrees();
    } else if (action === 'probe-docker-storage') {
      void loadHeavyStorage(true, true);
    } else if (action === 'open-port' && actionEl.dataset.address) {
      const { pid, port, started, address } = actionEl.dataset;
      void openPort(Number(pid), Number(port), Number(started), address);
    } else if (action === 'copy-address' && actionEl.dataset.address) {
      void copyText(actionEl.dataset.address, 'address');
    } else if (action === 'copy-path' && actionEl.dataset.path) {
      void copyText(actionEl.dataset.path, 'path');
    } else if (action === 'guard-install') {
      void runToggleGuard('install');
    } else if (action === 'ask-guard-uninstall') {
      ui.pendingAction = {
        kind: 'guard-uninstall',
        manager: actionEl.dataset.manager ?? ui.live?.guard?.manager ?? 'launchd',
      };
      render();
    } else if (action === 'confirm-guard-uninstall') {
      ui.pendingAction = null;
      void runToggleGuard('uninstall');
    } else if (action === 'archive' && actionEl.dataset.path) {
      void askAgentArchive(actionEl.dataset.path);
    } else if (action === 'jump-item' && actionEl.dataset.view) {
      const nextView = actionEl.dataset.view as ViewId;
      const key = actionEl.dataset.rowKey ?? null;
      switchView(nextView);
      if (key) {
        ui.selectedKey = key;
        render();
        document.querySelector(`.grid-row[data-row-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: 'nearest' });
      }
    } else {
      onFileAction(actionEl, ev);
    }
    return;
  }

  // Row selection
  const rowEl = rawTarget.closest('.grid-row[data-row-key]') as HTMLElement | null;
  if (rowEl && rowEl.dataset.rowKey) {
    const key = rowEl.dataset.rowKey;
    if (ui.selectedKey === key && !isWideDesktop()) {
      ui.selectedKey = null;
    } else {
      ui.selectedKey = key;
    }
    ui.pendingAction = null;
    render();
  }
}
