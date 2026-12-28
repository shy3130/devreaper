import { projectFileStates, sumBytes } from '../cleanup.ts';
import { icons } from '../icons.ts';
import { loadingLine } from '../loading.ts';
import { groupSessions, selectUsageConversation, summarizeSessions } from '../sessions.ts';
import { interactionInProgress, patchScreen } from '../console/dom.ts';
import {
  currentLang, esc, fmtBytes, isWideDesktop, retentionHours, shortDateTime, shortTime, tr,
} from '../console/format.ts';
import { updatedLabel } from '../console/metrics.ts';
import {
  filteredArchives, filteredVaultItems, inSettingsDetail, isHostView, pageScope,
  projectSuggestions, smartCleanCandidates, visibleRowKeys, visibleSuggestions,
} from '../console/selectors.ts';
import { transport, ui, visit } from '../console/store.ts';
import { activeDiskInfo, freeSpaceLabel } from '../console/volume.ts';
import { renderCachesView, renderEnvsView, renderTmpView } from './cleanup-lists.ts';
import { renderSmartCleanModal } from './cleanup-preview.ts';
import { renderConfirmModal } from './confirmation.ts';
import { renderLangBtn } from './controls.ts';
import { cleanupSummary, renderRightInspector } from './inspectors.ts';
import { renderAllowlistView, renderArchivesView, renderVaultView } from './management.ts';
import { navigation, railItem, renderRailDisk } from './navigation.ts';
import { renderOverviewView, volumeCountLabel } from './overview.ts';
import { portSummary, renderPortsView } from './ports.ts';
import { renderStorageView, renderWorktreesView, storageSummary, worktreeSummary } from './worktrees.ts';
import { breadcrumb, renderSessionsView, usageTotals } from './projects.ts';
import { usageProjectCount } from './session-details.ts';
import { renderSettingsView } from './settings.ts';

// The entry point supplies form bindings once so views do not import actions.
let bindFormControls: (root: HTMLElement) => void;

export function mountWorkspace(bind: typeof bindFormControls) {
  bindFormControls = bind;
  render();
}

let deferredRender: number | undefined;
let dialogOpener: HTMLElement | null = null;

function syncDialogFocus(root: HTMLElement) {
  const dialog = root.querySelector<HTMLElement>('[role="dialog"]');
  if (dialog && !dialog.contains(document.activeElement)) {
    const close = dialog.querySelector<HTMLElement>('.icon-btn, [data-action="close-shortcuts"]');
    (dialog.querySelector<HTMLInputElement>('#entry-target:enabled') ?? close ?? dialog).focus({ preventScroll: true });
  } else if (!dialog && dialogOpener) {
    if (dialogOpener.isConnected) dialogOpener.focus({ preventScroll: true });
    dialogOpener = null;
  }
}

export function render() {
  const root = document.getElementById('root');
  if (!root) return;

  // A scan, timer or already-started poll can finish after the interaction began.
  // Wait until the click lands before moving rows or changing picker options.
  window.clearTimeout(deferredRender);
  if (interactionInProgress()) {
    deferredRender = window.setTimeout(render, 120);
    return;
  }

  const page = document.documentElement;
  const lang = currentLang() === 'zh' ? 'zh-CN' : 'en';
  if (page.lang !== lang) page.lang = lang;
  if (page.dataset.shell !== transport.shell) page.dataset.shell = transport.shell;
  if (transport.shell !== 'mcp' && page.dataset.theme !== (ui.manualTheme ?? undefined)) {
    if (ui.manualTheme) page.dataset.theme = ui.manualTheme;
    else delete page.dataset.theme;
  }

  if (!ui.live) {
    const errMsg = ui.toast?.isErr ? ui.toast.text : null;
    patchScreen(root, `<div class="boot-screen">
      <div class="boot-inner">
        <div class="boot-brand"><span class="wordmark-mark">${icons.logo('boot')}</span><span>DevReaper</span></div>
        ${
          errMsg
            ? `<div class="boot-err">${esc(errMsg)}</div>
               <button class="btn btn-xs" data-action="refresh">${icons.refresh(12)}<span>${esc(tr('重试连接', 'Retry'))}</span></button>`
            : `<div class="boot-bar"><div class="boot-bar-fill"></div></div>
               <div class="boot-text">${esc(loadingLine('boot', visit, currentLang()))}</div>`
        }
      </div>
    </div>`);
    return;
  }

  const st = ui.live;
  const disk = activeDiskInfo(st);
  const displayedScan = ui.hostScan ?? ui.overviewPreview;
  const suggestions = smartCleanCandidates(displayedScan);
  const scope = pageScope();
  const pageItems = scope === 'all' || !ui.hostScan ? [] : visibleSuggestions(scope)[scope];
  const pageCount = pageItems.length;
  const scanningHere = ui.hostScanning && (isHostView(ui.activeView) || ui.activeView === 'sessions');
  const guardOn = Boolean(st.guard?.running);
  const rh = retentionHours(st);

  // Rows, keyboard navigation and the inspector share the same filtered snapshot.
  ui.usageSummary = undefined;
  ui.usageGroup = undefined;
  ui.sessionList = null;
  if (ui.activeView === 'sessions') {
    ui.fileState = projectFileStates(ui.hostScan);
    const candidates = smartCleanCandidates();
    const eligible = ui.hostScan ? new Set([...candidates.envs, ...candidates.tmp].map(item => item.path)) : null;
    ui.usageSummary = summarizeSessions(st.sessions, { projects: ui.selectedProjects, agent: ui.selectedAgent }, eligible);
    if (st.sessions.length && (ui.selectedProjects.size || ui.selectedAgent)) {
      // A cleanup or a poll can remove the last visible entry of a selection.
      const available = ui.usageSummary.projectRoots;
      for (const project of ui.selectedProjects) {
        if (!available.has(project)) ui.selectedProjects.delete(project);
      }
      if (!ui.usageSummary.rows.length && available.size) {
        ui.selectedAgent = '';
        ui.usageSummary = summarizeSessions(st.sessions, { projects: ui.selectedProjects, agent: ui.selectedAgent }, eligible);
      }
      if (!available.size) ui.selectedAgent = '';
    }
    ui.usageGroup = ui.usageSummary.rows.find(row => row.key === ui.usageKey);
    if (!ui.usageGroup && ui.usageKey && (st.sessions.length || !usageProjectCount(st))) {
      ui.usageKey = ui.selectedConvId = ui.searchQuery = '';
      ui.projectTab = 'files';
      ui.historyAgent = '';
      ui.filterMode = 'all';
    }
    if (ui.usageGroup && ui.historyAgent && !ui.usageGroup.agents.has(ui.historyAgent)) ui.historyAgent = '';
    if (ui.usageGroup && ui.selectedConvId) {
      if (ui.usageGroup.sessions.some(s => s.conversation_id === ui.selectedConvId)) {
        ui.usageGroup = selectUsageConversation(ui.usageGroup, ui.selectedConvId);
      } else {
        ui.selectedConvId = ui.searchQuery = '';
        ui.filterMode = 'current';
        ui.hideCleaned = true;
      }
    }
    ui.sessionList = groupSessions(ui.usageGroup?.sessions ?? ui.usageSummary.usageSessions, {
      projects: ui.usageGroup ? new Set<string>() : ui.selectedProjects, agent: ui.usageGroup ? '' : ui.selectedAgent,
      conversation: ui.selectedConvId, query: ui.searchQuery, hideCleaned: ui.hideCleaned, kind: ui.filterMode,
      exclusivePaths: ui.usageGroup?.exclusivePaths, sharedPaths: ui.usageGroup?.sharedPaths, cleanPaths: ui.usageGroup?.cleanPaths,
    });
  }

  // Ensure sensible auto-selection on wide desktop (3-pane) without forcing expansion on narrow screens
  const keys = visibleRowKeys();
  if (ui.selectedKey && !keys.includes(ui.selectedKey)) {
    ui.selectedKey = null;
  }
  if (!ui.selectedKey && isWideDesktop() && keys.length > 0) {
    ui.selectedKey = keys[0];
  }

  const isDarkNow =
    ui.manualTheme === 'dark' ||
    (ui.manualTheme === null &&
      typeof window !== 'undefined' &&
      window.matchMedia?.('(prefers-color-scheme: dark)').matches);

  const viewHeader = (() => {
    if (ui.activeView === 'overview') {
      const totalSafe = suggestions.total;
      return {
        icon: icons.overview(14),
        tone: 't-ok',
        title: tr('概况', 'Overview'),
        summary: ui.hostScan
          ? tr(
              `预计可清理 <strong>${fmtBytes(totalSafe)}</strong> · ${esc(disk.name)} 可用 <strong data-disk-free>${fmtBytes(disk.availBytes)}</strong>`,
              `<strong>${fmtBytes(totalSafe)}</strong> Smart Clean estimate · ${esc(disk.name)} <strong data-disk-free>${fmtBytes(disk.availBytes)}</strong> free`,
            )
          : ui.overviewPreview
            ? esc(tr(`先看上次的结果 · ${shortDateTime(ui.overviewPreview.scanned_at)}`, `Previous results · ${shortDateTime(ui.overviewPreview.scanned_at)}`))
            : tr('全机磁盘与开发环境体检总览', 'Host disk & dev environment overview'),
      };
    }
    if (scope !== 'all') {
      const config = {
        tmp: { icon: icons.folder(14), tone: 't-teal', title: tr('临时目录', 'Temp Directories') },
        envs: { icon: icons.box(14), tone: 't-blue', title: tr('环境与构建', 'Envs & Builds') },
        caches: { icon: icons.layers(14), tone: 't-amber', title: tr('开发缓存', 'Developer Caches') },
      };
      return { ...config[scope], summary: ui.hostScan ? cleanupSummary(scope, ui.hostScan, pageItems) : '' };
    }
    if (ui.activeView === 'sessions' && ui.sessionList) {
      const { projectCount } = ui.sessionList;
      const counts = tr(`${projectCount} 个项目`, `${projectCount} project${projectCount === 1 ? '' : 's'}`);
      return {
        icon: icons.folderOpen(14),
        tone: 't-accent',
        title: tr('项目空间', 'Project space'),
        summary: ui.usageSummary?.usageSessions.length
          ? `${ui.usageGroup ? '' : `<span class="usage-counts">${counts} · </span>`}<span class="usage-totals">${usageTotals()}</span>`
          : tr('开发环境、构建产物和临时文件', 'Environments, builds and temporary files'),
      };
    }
    if (ui.activeView === 'ports') {
      return {
        icon: icons.ports(14), tone: 't-teal', title: tr('监听端口', 'Ports'),
        summary: portSummary(st),
      };
    }
    if (ui.activeView === 'worktrees') {
      return {
        icon: icons.worktree(14), tone: 't-blue', title: tr('Git Worktrees', 'Git Worktrees'),
        summary: worktreeSummary(),
      };
    }
    if (ui.activeView === 'storage') {
      return {
        icon: icons.heavyStorage(14), tone: 't-amber', title: tr('重型资产透视', 'Heavy Storage'),
        summary: storageSummary(),
      };
    }
    if (ui.activeView === 'vault') {
      const rows = filteredVaultItems(st);
      const total = ui.filterMode === 'all' && !ui.searchQuery.trim() ? st.quarantine_bytes : sumBytes(rows);
      return {
        icon: icons.vault(14),
        tone: 't-rose',
        title: tr(`${rh}h 隔离仓`, `${rh}h Quarantine`),
        summary: tr(
          `${rows.length} 项 · 占用 <strong>${fmtBytes(total)}</strong> · ${guardOn ? '到期自动清理' : '手动清理'}`,
          `${rows.length} items · <strong>${fmtBytes(total)}</strong> on disk · ${guardOn ? 'Auto cleanup' : 'Manual cleanup'}`,
        ),
      };
    }
    if (ui.activeView === 'allowlist') {
      const userCnt = st.allowlist_user_count ?? (st.allowlist ?? []).filter((a) => !a.builtin).length;
      const builtin = st.allowlist?.filter(a => a.builtin).length ?? 0;
      return {
        icon: icons.shieldCheck(14),
        tone: 't-ok',
        title: tr('保护白名单', 'Allowlist'),
        summary: tr(
          `自定义 <strong>${userCnt}</strong> 条 · 系统默认 <strong>${builtin}</strong> 条`,
          `<strong>${userCnt}</strong> custom · <strong>${builtin}</strong> built-in`,
        ),
      };
    }
    if (ui.activeView === 'settings') {
      return {
        icon: icons.settings(14),
        tone: 't-accent',
        title: tr('设置', 'Settings'),
        summary: '',
      };
    }
    const archives = filteredArchives(st);
    const files = archives.reduce((n, a) => n + a.preserved_count, 0);
    const saved = fmtBytes(archives.reduce((n, a) => n + a.total_preserved_bytes, 0));
    return {
      icon: icons.archive(14),
      tone: 't-blue',
      title: tr('实验归档', 'Archives'),
      summary: tr(
        `${archives.length} 份归档${files ? ` · 已保存 ${files} 个文件 · <strong>${saved}</strong>` : ''}`,
        `${archives.length} archives${files ? ` · ${files} files · <strong>${saved}</strong>` : ''}`,
      ),
    };
  })();

  if (disk.all.length > 1 && (scope !== 'all' || ui.activeView === 'vault' || ui.activeView === 'sessions')) {
    viewHeader.summary = esc(disk.name) + (viewHeader.summary ? ' · ' + viewHeader.summary : '');
  }
  const viewContent =
    ui.activeView === 'overview'
      ? renderOverviewView(st)
      : ui.activeView === 'ports' ? renderPortsView(st)
      : ui.activeView === 'worktrees' ? renderWorktreesView()
      : ui.activeView === 'storage' ? renderStorageView()
      : ui.activeView === 'tmp'
        ? renderTmpView()
        : ui.activeView === 'envs'
          ? renderEnvsView()
          : ui.activeView === 'caches'
            ? renderCachesView()
            : ui.activeView === 'sessions'
              ? renderSessionsView(st, ui.sessionList!)
              : ui.activeView === 'vault'
                ? renderVaultView(st)
                : ui.activeView === 'allowlist'
                  ? renderAllowlistView(st)
                  : ui.activeView === 'settings'
                    ? renderSettingsView(st)
                    : renderArchivesView(st);

  const selectedProjectFiles = ui.usageGroup && ui.usageGroup.key !== 'shared' && ui.projectTab === 'files' && ui.usageGroup.cleanPaths.size
    ? projectSuggestions(ui.usageGroup) : undefined;
  const projectCount = selectedProjectFiles ? selectedProjectFiles.tmp.length + selectedProjectFiles.envs.length : 0;
  const previewButton = projectCount
    ? `<button class="btn btn-ok" ${ui.busyKey ? 'disabled' : ''} data-action="project-preview">
        ${icons.clean(13)}${tr(`预览清理 ${projectCount} 项`, `Review ${projectCount} items`)}
      </button>`
    : pageCount > 0 && !viewContent.batch
    ? `<button class="btn btn-ok cleanup-preview" ${ui.busyKey !== null ? 'disabled' : ''} data-action="open-smart-clean" data-scope="${scope}" title="${esc(tr('预览当前筛选范围内的可清理项，确认后执行 (C)', 'Review the current cleanup list before confirming (C)'))}">
        ${icons.clean(13)}<span>${tr(`一键清理 ${pageCount} 项`, `Smart Clean (${pageCount})`)}</span>
      </button>`
    : '';
  const toastHtml = ui.toast
    ? `<div class="toast-float ${ui.toast.isErr ? 'err' : ''}" role="status">
        <span class="toast-text">${esc(ui.toast.text)}</span>
        ${ui.toast.undoId ? `<button class="btn btn-xs btn-ok" data-action="restore" data-id="${esc(ui.toast.undoId)}">${icons.undo(11)}${esc(tr('撤回', 'Undo'))}</button>` : ''}
        <button class="icon-btn" data-action="dismiss-toast" title="${esc(tr('关闭', 'Close'))}">${icons.x(12)}</button>
      </div>`
    : '';

  const shortcutsHtml = ui.showShortcuts
    ? `<div class="kbd-modal-backdrop" data-action="close-shortcuts">
        <div class="kbd-modal" role="dialog" tabindex="-1" aria-modal="true" aria-label="${esc(tr('键盘快捷键', 'Keyboard Shortcuts'))}" data-stop="1">
          <div class="kbd-modal-head">
            <span>${esc(tr('键盘快捷键', 'Keyboard Shortcuts'))}</span>
            <button class="icon-btn" data-action="close-shortcuts">${icons.x(13)}</button>
          </div>
          <div class="kbd-list">
            <div class="kbd-row"><span>${tr('概况 / 项目 / 环境 / 临时 / 缓存 / 隔离仓', 'Overview / Projects / Envs / Temp / Caches / Vault')}</span><span><kbd>1</kbd> – <kbd>6</kbd></span></div>
            <div class="kbd-row"><span>${tr('查看监听端口 / Worktrees / 重型资产', 'Ports / Worktrees / Heavy Storage')}</span><span><kbd>p</kbd> / <kbd>w</kbd> / <kbd>s</kbd></span></div>
            <div class="kbd-row"><span>${tr('保护白名单 / 实验归档', 'Allowlist / Archives')}</span><span><kbd>7</kbd> / <kbd>8</kbd></span></div>
            <div class="kbd-row"><span>${tr('设置', 'Settings')}</span><span><kbd>9</kbd> / <kbd>,</kbd></span></div>
            <div class="kbd-row"><span>${esc(tr('预览当前分类的清理项', 'Preview cleanup in the current category'))}</span><span><kbd>c</kbd></span></div>
            <div class="kbd-row"><span>${esc(tr('切换监控磁盘卷', 'Cycle mounted volumes'))}</span><span><kbd>d</kbd></span></div>
            <div class="kbd-row"><span>${esc(tr('上下选择列表条目', 'Navigate rows'))}</span><span><kbd>j</kbd> / <kbd>k</kbd></span></div>
            <div class="kbd-row"><span>${esc(tr('聚焦搜索框', 'Focus search'))}</span><span><kbd>/</kbd></span></div>
            <div class="kbd-row"><span>${esc(tr('刷新 / 重新扫描', 'Refresh / Rescan'))}</span><span><kbd>r</kbd></span></div>
            <div class="kbd-row"><span>${esc(tr('取消确认 / 清空搜索', 'Cancel / Clear'))}</span><span><kbd>Esc</kbd></span></div>
            <div class="kbd-row"><span>${esc(tr('显示或隐藏快捷键', 'Toggle shortcuts'))}</span><span><kbd>?</kbd></span></div>
          </div>
        </div>
      </div>`
    : '';

  const modalOpen = Boolean(ui.smartClean || ui.pendingAction || ui.showShortcuts);
  if (modalOpen && !root.querySelector('[role="dialog"]') && document.activeElement instanceof HTMLElement) {
    dialogOpener = document.activeElement;
  }
  const behindDialog = modalOpen ? 'inert' : '';
  const nav = navigation(st, displayedScan, suggestions.total);
  const nested = Boolean(ui.usageGroup) || inSettingsDetail();
  const hideInspector = ui.activeView === 'settings' || ui.activeView === 'overview'
    || ui.activeView === 'ports' || ui.activeView === 'worktrees' || ui.activeView === 'storage'
    || (!keys.length && ['vault', 'allowlist', 'archives'].includes(ui.activeView))
    || (ui.activeView === 'sessions' && (!ui.usageGroup || ui.projectTab !== 'files' || (!keys.length && !ui.searchQuery.trim())));
  patchScreen(root, `<div class="shell ${hideInspector ? 'no-inspector' : ''}">
    <aside class="rail" ${behindDialog}>
      <div class="rail-head">
        <div class="wordmark">
          <span class="wordmark-mark">${icons.logo('rail')}</span>
          <span class="wordmark-name">DevReaper</span>
        </div>
        <button class="poll-btn" aria-pressed="${ui.autoRefresh}" data-action="toggle-poll" title="${esc(ui.autoRefresh ? tr('每 3 秒自动刷新，点击暂停', 'Live 3s refresh — click to pause') : tr('自动刷新已暂停，点击恢复', 'Paused — click to resume'))}">
          <span class="dot ${ui.autoRefresh ? 'ok' : ''}"></span>
          <span>${esc(ui.autoRefresh ? tr('实时', 'Live') : tr('暂停', 'Off'))}</span>
        </button>
      </div>

      ${renderRailDisk(st, disk, displayedScan)}
      <nav class="rail-nav-wrap" aria-label="${tr('主菜单', 'Main navigation')}">${nav.rail}</nav>

      <div class="rail-bottom">
        ${railItem('settings', icons.settings(14), tr('设置', 'Settings'))}
        ${
          st.guard
            ? `<button class="rail-guard-pill ${guardOn ? 'on' : ''}" aria-pressed="${guardOn}" ${ui.busyKey === 'guard' ? 'disabled' : ''} data-action="${guardOn || st.guard.installed ? 'ask-guard-uninstall' : 'guard-install'}" data-manager="${esc(st.guard.manager)}" title="${esc(
                guardOn
                  ? tr(`后台守卫运行中 (${st.guard.manager})，点击停用`, `Background Guard active (${st.guard.manager}) — click to disable`)
                  : tr(`后台守卫未开启，点击立即开启 (${st.guard.manager})`, `Background Guard off — click to enable (${st.guard.manager})`),
              )}">
                ${guardOn ? icons.shieldCheck(12) : icons.shield(12)}
                <span>${esc(guardOn ? tr('守卫中', 'Guarded') : tr('守卫', 'Guard'))}</span>
              </button>`
            : ''
        }
      </div>
    </aside>

    <header class="mobile-bar" ${behindDialog}>
      <div class="m-top">
        <div class="wordmark">
          <span class="wordmark-mark">${icons.logo('mob')}</span>
          <span class="wordmark-name">DevReaper</span>
          <span class="m-disk-chip ${disk.pressure || disk.lowOtherDisks.length > 0 ? 'warn' : ''}" title="${esc(disk.name)}">${esc(freeSpaceLabel(disk.availBytes))}</span>
        </div>
        <div class="m-right">
          ${previewButton || renderLangBtn()}
          ${
            transport.shell !== 'mcp'
              ? `<button class="icon-btn" data-action="toggle-theme" title="${esc(tr('切换主题', 'Theme'))}">${isDarkNow ? icons.sun(13) : icons.moon(13)}</button>`
              : ''
          }
          <button class="icon-btn" data-action="refresh" title="${esc(tr('刷新', 'Refresh'))}">${scanningHere ? icons.refresh(13).replace('class="ic"', 'class="ic spin"') : icons.refresh(13)}</button>
        </div>
      </div>
      <nav class="m-tabs" aria-label="${tr('主菜单', 'Main navigation')}">${nav.mobile}</nav>
    </header>

    <main class="workspace" ${behindDialog}>
      <div class="ws-header${nested ? ' detail-header' : ''}">
        <div class="ws-title-group">
          ${nested ? breadcrumb(viewHeader.title, viewHeader.icon, ui.usageGroup)
            : `<span class="ws-icon ${viewHeader.tone}">${viewHeader.icon}</span>
               <h1 class="ws-title">${esc(viewHeader.title)}</h1>`}
          <div class="ws-summary num">${viewHeader.summary}</div>
        </div>
        <div class="ws-actions">
          ${previewButton}
          ${
            ui.hostScan && isHostView(ui.activeView)
              ? `<span class="mono" style="font-size:11px;color:var(--ink-3)" title="${esc(tr('扫描耗时', 'Scan duration'))} ${ui.hostScan.duration_ms} ms">${esc(tr('扫描于', 'Scanned'))} ${esc(shortTime(ui.hostScan.scanned_at))}</span>`
              : ''
          }
          ${
            ui.activeView !== 'settings'
              ? `<button class="btn" ${scanningHere ? 'disabled' : ''} data-action="refresh">
                  ${scanningHere ? icons.refresh(13).replace('class="ic"', 'class="ic spin"') : icons.refresh(13)}
                  <span>${esc(scanningHere ? tr('扫描中…', 'Scanning…') : isHostView(ui.activeView) ? tr('重新扫描', 'Rescan') : tr('刷新', 'Refresh'))}</span>
                </button>
                <span class="toolbar-sep" aria-hidden="true"></span>`
              : ''
          }
          ${renderLangBtn()}
          ${
            transport.shell !== 'mcp'
              ? `<button class="icon-btn" data-action="toggle-theme" title="${esc(tr('切换明暗外观', 'Toggle theme'))}">${isDarkNow ? icons.sun(14) : icons.moon(14)}</button>`
              : ''
          }
          <button class="icon-btn" data-action="open-shortcuts" title="${esc(tr('键盘快捷键 (?)', 'Keyboard shortcuts (?)'))}">${icons.keyboard(13)}</button>
        </div>
      </div>

      <div class="ws-body">
        <div class="ws-main">
          ${(scope !== 'all' && ui.hostScan) || ui.activeView === 'vault'
            ? `<div class="cleanup-mobile-summary">${viewHeader.summary}</div>` : ''}
          ${viewContent.subbar}
          ${viewContent.batch}

          <div data-ui-key="table-scroll" class="table-scroll ${ui.activeView === 'overview' ? 'ov-canvas' : ''}">
            ${viewContent.body}
          </div>
        </div>

        <aside class="inspector">
          ${renderRightInspector(st)}
        </aside>
      </div>

      <footer class="ws-footer">
        <span class="mono">${esc(ui.activeView === 'ports'
          ? tr('同一端口按进程分行显示', 'One row per process and port')
          : tr(
            `${volumeCountLabel(st.disks ?? [])} · 项目 ${usageProjectCount(st)}`,
            `${volumeCountLabel(st.disks ?? [])} · ${usageProjectCount(st)} project(s)`,
          ),
        )}</span>
        <span id="ws-updated" class="mono">${esc(updatedLabel(st))}</span>
      </footer>
    </main>

    ${toastHtml}
    ${renderConfirmModal()}
    ${renderSmartCleanModal()}
    ${shortcutsHtml}
  </div>`);

  syncDialogFocus(root);
  root.querySelectorAll<HTMLInputElement>('input[data-indeterminate]').forEach((el) => {
    el.indeterminate = el.dataset.indeterminate === '1';
  });

  bindFormControls(root);
}
