import { icons } from '../icons.ts';
import {
  archiveFields, canEmptyVault, matchesArchive, matchesRule, matchesVault, skippedFiles,
  vaultLabels, vaultPeriod, type AllowlistEntryView, type ArchiveView, type EntryMode,
  type QuarantineView,
} from '../management.ts';
import { esc, fmtBytes, shortDateTime, sizeSharePct, tr, vaultTime } from '../console/format.ts';
import {
  allowlistKey, filteredAllowlist, filteredArchives, filteredVaultItems, matchesSearch,
  ruleSearch, vaultSearch,
} from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import type { LiveState } from '../console/types.ts';
import { activeDiskInfo } from '../console/volume.ts';
import { infoRow, renderInlinePathBar, renderPathBlock, renderSearchBox, renderSortCol } from './controls.ts';

function vaultClock(q: QuarantineView, now: number) {
  const period = vaultPeriod(q, now);
  return `<span class="decision vault-clock ${period}">${icons.clock(13)}${esc(vaultTime(q, now))}</span>`;
}

function restoreButton(q: QuarantineView, small = false) {
  if (q.original_occupied) return `<span style="display:inline-flex;align-items:center;gap:6px;"><span class="decision review" title="${tr('原路径已被占用', 'Original path occupied')}">${icons.lock(12)}${tr('路径占用', 'Conflict')}</span><button class="btn btn-xs" ${ui.busyKey ? 'disabled' : ''} data-action="restore-renamed" data-id="${esc(q.id)}" title="${tr('自动改名还原为 .restored，不覆盖已有文件', 'Restore as .restored without overwriting existing files')}">${tr('改名还原', 'Rename restore')}</button></span>`;
  const label = small ? tr('还原', 'Restore') : tr('还原到原位置', 'Restore to original path');
  return `<button class="btn btn-ok ${small ? 'btn-xs' : ''}" ${ui.busyKey ? 'disabled' : ''} data-action="restore" data-id="${esc(q.id)}"
    title="${esc(q.original_path)}">${icons.undo(13)}${ui.busyKey === 'r:' + q.id ? tr('还原中…', 'Restoring…') : label}</button>`;
}

export function renderVaultInspectorBody(q: QuarantineView, inline = false): string {
  const now = Date.now();
  const time = vaultPeriod(q, now);
  const warning = q.original_occupied ? tr('原路径已有文件或目录。请先移走或改名，再刷新后还原。', 'The original path is occupied. Move or rename the new item, then refresh before restoring.')
    : time === 'expired' && ui.live?.guard?.running ? tr('已到期，守卫可能随时清理。需要保留请尽快还原。', 'Expired. Restore now if needed, before Guard removes it.')
    : tr('还原会把文件放回原路径。已有的文件不会被覆盖。', 'Restores to the original path without overwriting existing files.');
  const main = `<div class="decision-help ${q.original_occupied ? 'attention' : ''}">${warning}</div>
    ${q.original_occupied ? `<button class="btn" data-action="reveal" data-path="${esc(q.original_path)}">${icons.folderOpen(13)}${tr('查看占用原路径的文件', 'Show conflicting item')}</button>` : restoreButton(q)}`;
  const timeline = `<div class="kv-list">
    ${infoRow(tr('移入时间', 'Quarantined'), shortDateTime(q.quarantined_at))}
    ${infoRow(tr('到期时间', 'Expires'), q.expires_at ? shortDateTime(q.expires_at) : '—')}
    ${infoRow(tr('隔离编号', 'Item ID'), q.id)}
  </div>`;
  const purge = `<button class="btn-danger-link" ${ui.busyKey ? 'disabled' : ''} data-action="ask-purge-q"
    data-id="${esc(q.id)}" data-name="${esc(q.name)}" data-size="${q.size_bytes}" data-path="${esc(q.original_path)}">
    ${icons.trash(13)}${tr('永久删除此项…', 'Delete permanently…')}</button>`;
  if (inline) return `<div class="inline-detail-inner">${main}${renderInlinePathBar(q.original_path, false)}${timeline}<div class="insp-danger-zone">${purge}</div></div>`;
  return `<div class="insp-head">
    <div class="insp-eyebrow">${tr('隔离项', 'Quarantined')}${vaultClock(q, now)}</div>
    <div class="insp-title">${esc(q.name)}</div>
    <div class="insp-size-big">${fmtBytes(q.size_bytes)}</div>${main}
  </div>
  ${renderPathBlock(q.original_path, false, tr('还原位置', 'Restore destination'))}
  <div class="insp-block">${timeline}</div>
  <div class="insp-actions">${purge}</div>`;
}

function archiveBadge(a: ArchiveView) {
  if (a.preserved_count && skippedFiles(a)) {
    return `<span class="decision review">${icons.archive(12)}${a.preserved_count} / ${a.source_file_count} ${tr('个文件', 'files')}</span>`;
  }
  return a.preserved_count
    ? `<span class="decision cleanable">${icons.check(13)}${tr(`${a.preserved_count} 个文件`, `${a.preserved_count} files`)}</span>`
    : `<span class="decision">${icons.archive(12)}${tr('仅记录', 'Record only')}</span>`;
}

function archiveOpenButton(a: ArchiveView, small = false) {
  return `<button class="btn ${small ? 'btn-xs' : 'btn-primary'}" data-action="reveal" data-path="${esc(a.archive_dir)}">
    ${icons.folderOpen(13)}${small ? tr('定位', 'Show') : tr('在文件管理器中查看', 'Show in file manager')}</button>`;
}

export function renderArchiveInspectorBody(a: ArchiveView, inline = false): string {
  const skipped = skippedFiles(a);
  const partial = skipped && a.preserved_count
    ? `<div class="decision-help attention">${tr(`有 ${skipped} 个文件未复制，可能超出大小限制或格式不支持。`,
      `${skipped} files were not copied. The size or file type may be outside the limits.`)}</div>` : '';
  const actions = `${partial}${a.preserved_count
    ? `<button class="btn" data-action="archive-files" data-id="${esc(a.id)}">${icons.eye(14)}${tr('查看已保存文件', 'View saved files')}</button>`
    : `<div class="decision-help">${tr('仅保存了实验记录，未复制源文件。', 'Saved an experiment record without copying source files.')}</div>`}
    ${archiveOpenButton(a)}`;
  const facts = `<div class="kv-list">
    ${infoRow(tr('归档时间', 'Created'), shortDateTime(a.created_at))}
    ${infoRow(tr('原文件大小', 'Source size'), fmtBytes(a.total_source_bytes))}
    ${infoRow(tr('保存的文件', 'Files saved'), tr(`${a.preserved_count} 个 · ${fmtBytes(a.total_preserved_bytes)}`, `${a.preserved_count} · ${fmtBytes(a.total_preserved_bytes)}`))}
    ${infoRow(tr('归档编号', 'Archive ID'), a.id)}
  </div>`;
  const note = a.note ? `<div class="decision-help">${esc(a.note)}</div>` : '';
  const sources = a.source_paths?.length ? `<div class="kv-list">
    <span class="insp-label">${tr('原始位置', 'Sources')}</span>
    ${a.source_paths.map(path => `<div class="path-box">${esc(path)}</div>`).join('')}
  </div>` : '';
  if (inline) return `<div class="inline-detail-inner">${note}${actions}${renderInlinePathBar(a.archive_dir, false)}${facts}${sources}</div>`;
  return `<div class="insp-head">
    <div class="insp-eyebrow">${tr('实验归档', 'Experiment archive')}${archiveBadge(a)}</div>
    <div class="insp-title">${esc(a.name)}</div>
    ${note}${actions}
  </div>
  ${renderPathBlock(a.archive_dir, false, tr('归档位置', 'Archive location'))}
  <div class="insp-block">${facts}</div>
  ${sources ? `<div class="insp-block">${sources}</div>` : ''}`;
}

function ruleBadge(a: AllowlistEntryView) {
  const env = a.kind === 'env';
  const matched = env ? a.exists : a.matched_count > 0;
  const label = env ? a.exists ? tr('路径存在', 'Present') : tr('路径不存在', 'Missing')
    : matched ? tr(`匹配 ${a.matched_count} 项`, `${a.matched_count} matches`) : tr('暂无匹配', 'No matches');
  return `<span class="decision ${matched ? 'cleanable' : ''}">${matched ? icons.shieldCheck(13) : icons.shield(13)}${label}</span>`;
}

function removeRuleButton(a: AllowlistEntryView, small = false) {
  if (a.builtin) return `<span class="system-rule">${icons.lock(12)}${tr('系统默认', 'Built-in')}</span>`;
  return `<button class="btn ${small ? 'btn-xs' : ''}" ${ui.busyKey ? 'disabled' : ''} data-action="ask-remove-rule"
    data-rule="${esc(allowlistKey(a))}">${tr('解除保护', 'Remove rule')}</button>`;
}

export function renderAllowlistInspectorBody(a: AllowlistEntryView, inline = false): string {
  const env = a.kind === 'env';
  const scope = env ? tr('此路径及其下的环境与构建目录都会跳过清理。', 'Cleanup skips environments and build outputs at or below this path.')
    : tr('临时目录中名称匹配的文件或文件夹都会跳过清理。', 'Cleanup skips matching files and folders in temporary locations.');
  const help = `<div class="decision-help">${scope}${a.exists ? '' : tr('以后出现匹配项时，规则仍会生效。', 'Future matches will still be protected.')}</div>`;
  const facts = `<div class="kv-list">
    ${infoRow(tr('保护方式', 'Match by'), env ? tr('环境路径', 'Environment path') : tr('临时文件名', 'Temp name'))}
    ${infoRow(tr('来源', 'Source'), a.builtin ? tr('系统默认', 'Built-in') : tr('我的规则', 'Custom'))}
  </div>`;
  const path = a.resolved_path || a.target;
  const reveal = Boolean(a.resolved_path && a.exists);
  const actions = removeRuleButton(a);
  if (inline) return `<div class="inline-detail-inner">${help}${renderInlinePathBar(path, reveal)}${facts}${actions}</div>`;
  return `<div class="insp-head">
    <div class="insp-eyebrow">${tr('保护规则', 'Protection rule')}${ruleBadge(a)}</div>
    <div class="insp-title mono">${esc(a.target)}</div>${help}
  </div>
  ${renderPathBlock(path, reveal, env ? tr('保护路径', 'Protected path') : a.resolved_path ? tr('匹配位置', 'Matched path') : tr('名称规则', 'Name pattern'))}
  <div class="insp-block">${facts}</div>
  <div class="insp-actions">${actions}</div>`;
}

type ManageFilter = [id: string, title: string, count: number];

function manageBar(filters: ManageFilter[], search: string, action = '') {
  const tabs = ui.activeView === 'vault' && filters.length === 1 && filters[0][2] > 0
    ? `<span class="vault-ready">${icons.undo(14)}${tr(`可还原 ${filters[0][2]} 项`, `${filters[0][2]} restorable`)}</span>`
    : `<div class="filter-group" role="group" aria-label="${tr('筛选列表', 'Filter items')}">
      ${filters.map(([id, title, count]) => `<button class="filter-btn ${ui.filterMode === id ? 'active' : ''}"
        aria-pressed="${ui.filterMode === id}" data-action="set-filter" data-filter="${id}">
        ${esc(title)}<span class="filter-count">${count}</span></button>`).join('')}
    </div>`;
  return `<div class="subbar manage-bar">
    ${tabs}
    <div class="manage-tools">${renderSearchBox(search)}${action}</div>
  </div>`;
}

function manageEmpty(icon: string, title: string, description: string, actions: string) {
  return `<div class="manage-empty">
    <div class="manage-empty-icon">${icon}</div>
    <h2>${esc(title)}</h2>
    <p>${esc(description)}</p>
    <div class="manage-starters">${actions}</div>
  </div>`;
}

function noMatches() {
  return manageEmpty(icons.search(20), tr('没有匹配项', 'No matches'),
    tr('换个关键词，或清除筛选后查看完整列表。', 'Try a different search or clear the filters.'),
    `<button class="btn" data-action="reset-list">${tr('清除筛选', 'Reset filters')}</button>`);
}

function manageSize(bytes: number, max: number) {
  return `<div class="col-num">
    <div class="size-cell">
      <span class="size-num">${fmtBytes(bytes)}</span>
      <div class="size-track"><div class="size-fill" style="width:${sizeSharePct(bytes, max)}%"></div></div>
    </div>
  </div>`;
}

export function renderVaultView(st: LiveState) {
  const now = Date.now();
  const all = st.quarantine_items.filter(vaultSearch);
  const items = filteredVaultItems(st, now);
  const labels = vaultLabels(st.quarantine_items, st.disks);
  const max = items.reduce((m, q) => Math.max(m, q.size_bytes), 0);
  const guard = Boolean(st.guard?.running);
  const config = `<button class="btn btn-xs" data-action="switch-view" data-view="settings" data-filter="guard">
    ${icons.settings(13)}${tr('隔离设置', 'Settings')}</button>`;
  const filter = (id: string, title: string): ManageFilter => [id, title, all.filter(q => matchesVault(q, id, now)).length];
  const filters = [
    filter('all', tr('全部', 'All')), filter('restorable', tr('可还原', 'Restorable')),
    filter('conflict', tr('路径占用', 'Conflicts')), filter('soon', tr('1 小时内到期', 'Due in 1h')),
    filter('expired', tr('已到期', 'Expired')),
  ].filter(([id, , n]) => id === 'all' || id === ui.filterMode || (n > 0 && (id !== 'restorable' || n < all.length)));
  const restore = items.some(q => !q.original_occupied)
    ? `<button class="btn btn-xs btn-ok" ${ui.busyKey ? 'disabled' : ''} data-action="ask-restore-batch">
        ${icons.undo(12)}${tr('批量还原…', 'Batch restore…')}</button>` : '';
  const purge = canEmptyVault(st.quarantine_count, st.quarantine_items, ui.filterMode, ui.searchQuery)
    ? `<button class="btn btn-xs btn-danger-ghost" ${ui.busyKey ? 'disabled' : ''} data-action="ask-purge-q-all">
        ${icons.trash(12)}${ui.live && (ui.live.disks?.length ?? 0) > 1 && activeDiskInfo(ui.live).current ? tr('清空本盘隔离仓…', 'Empty this volume’s vault…') : tr('清空隔离仓…', 'Empty vault…')}</button>` : '';
  const info = guard
    ? tr('守卫会清理到期文件。磁盘空间紧张时可能提前清理。', 'Guard removes expired items, or earlier when disk space is critical.')
    : tr('守卫未开启，到期后仍需手动清理。', 'Guard is off. Expired items need manual cleanup.');
  const subbar = `<div class="vault-notice">
      <span>${icons.clock(15)}<span>${tr('隔离中的文件仍占用磁盘空间。', 'Quarantined files still use disk space. ')}${info}</span></span>
      <div>${config}${restore}${purge}</div>
    </div>${st.quarantine_items.length || ui.searchQuery ? manageBar(filters, tr('搜索名称或原路径', 'Search names or paths')) : ''}`;
  if (!items.length) {
    const body = st.quarantine_items.length || ui.searchQuery ? noMatches() : manageEmpty(
      icons.vault(24), tr('隔离仓是空的', 'Your vault is empty'),
      tr('从临时目录或环境与构建移入的文件会出现在这里。清空前，你可以把它们还原到原位置。',
        'Files quarantined from temporary folders or builds appear here. You can restore them before the vault is emptied.'),
      `<button class="btn" data-action="switch-view" data-view="overview">${tr('查看概况', 'Overview')}</button>`);
    return { subbar, batch: '', body };
  }

  const rows = items.map(q => {
    const key = 'vault:' + q.id;
    const selected = ui.selectedKey === key;
    const clock = vaultClock(q, now);
    return `<div class="grid-row cols-5 ${selected ? 'selected' : ''}" data-row-key="${esc(key)}">
      <div class="cell-primary">
        <div class="cell-name-row"><span class="cell-name" title="${esc(q.original_path)}">${esc(labels.get(q.id) ?? q.name)}</span></div>
        <div class="manage-mobile">${clock}${q.original_occupied ? restoreButton(q, true) : ''}</div>
        <div class="cell-sub" title="${esc(q.original_path)}">${esc(q.original_path)}</div>
      </div>
      <div class="col-status">${clock}</div>
      <div class="col-meta"><div class="meta-cell">${esc(shortDateTime(q.quarantined_at))}</div></div>
      ${manageSize(q.size_bytes, max)}
      <div class="col-act">${restoreButton(q, true)}</div>
    </div>${selected ? `<div class="inline-detail">${renderVaultInspectorBody(q, true)}</div>` : ''}`;
  }).join('');
  const body = `<div class="grid-table manage-table">
    <div class="grid-head cols-5">
      ${renderSortCol('name', tr('文件与原路径', 'Item and original path'))}
      ${renderSortCol('status', tr('剩余保留时间', 'Time left'), 'col-status')}
      ${renderSortCol('time', tr('移入时间', 'Moved'), 'col-meta')}
      ${renderSortCol('size', tr('占用空间', 'Size'), 'col-num')}
      <div class="col-act">${tr('操作', 'Actions')}</div>
    </div>${rows}</div>`;
  return { subbar, batch: '', body };
}

function newEntryButton(mode: EntryMode) {
  return `<button class="btn btn-primary" data-action="new-entry" data-mode="${mode}" ${ui.busyKey ? 'disabled' : ''}>
    ${mode === 'archive' ? icons.archive(14) + tr('新建归档', 'New archive') : icons.shieldCheck(14) + tr('添加保护', 'Add rule')}</button>`;
}

export function renderAllowlistView(st: LiveState) {
  const rules = st.allowlist ?? [];
  const all = rules.filter(ruleSearch);
  const items = filteredAllowlist(st);
  const mine = rules.some(a => !a.builtin);
  const filter = (id: string, title: string): ManageFilter => [id, title, all.filter(a => matchesRule(a, id)).length];
  const filters = [
    filter('user', tr('我的规则', 'My rules')),
    filter('env', tr('环境与构建', 'Environments')),
    filter('tmp', tr('临时目录', 'Temp files')),
    filter('builtin', tr('系统默认', 'Built-in')),
  ].filter(([id]) => mine || id === 'user' || id === 'builtin' || id === ui.filterMode);
  const first = !mine && ui.filterMode === 'user' && !ui.searchQuery;
  const subbar = manageBar(filters, tr('搜索规则或路径', 'Search rules or paths'),
    first ? '' : newEntryButton(ui.filterMode === 'tmp' ? 'tmp' : 'env'));

  if (!items.length) {
    const starter = (mode: EntryMode, icon: string, title: string, help: string) =>
      `<button class="manage-start" data-action="new-entry" data-mode="${mode}" ${ui.busyKey ? 'disabled' : ''}>
        <span class="ws-icon ${mode === 'env' ? 't-blue' : 't-teal'}">${icon}</span>
        <span><strong>${title}</strong><small>${help}</small></span>${icons.chevronRight(14)}
      </button>`;
    const body = first ? manageEmpty(icons.shieldCheck(25),
      tr('哪些目录要一直保留？', 'What should cleanup skip?'),
      tr('按路径保护常用环境，或按名称保护临时文件。也可以在扫描列表里点盾牌添加。', 'Protect an environment by path or temporary files by name. You can also click the shield on a scan result.'),
      starter('env', icons.box(16), tr('保护环境与构建', 'Protect an environment'), tr('按项目或环境路径', 'By project or environment path'))
      + starter('tmp', icons.folder(16), tr('保护临时目录', 'Protect temporary files'), tr('按名称或通配符', 'By name or wildcard')))
      : noMatches();
    return { subbar, batch: '', body };
  }

  const rows = items.map(a => {
    const key = allowlistKey(a);
    const selected = ui.selectedKey === key;
    const env = a.kind === 'env';
    const scope = env ? tr('此路径及下属环境与构建', 'This path and builds below it')
      : a.resolved_path || (/[?*]/.test(a.target) ? tr('按名称模式匹配', 'Matches a name pattern') : tr('按完整名称匹配', 'Matches an exact name'));
    const type = env ? tr('环境路径', 'Environment') : tr('临时文件名', 'Temp name');
    const badge = ruleBadge(a);
    return `<div class="grid-row cols-allow ${selected ? 'selected' : ''}" data-row-key="${esc(key)}">
      <div class="cell-primary">
        <div class="cell-name-row">
          <span class="cell-name mono" title="${esc(a.target)}">${esc(a.target)}</span>
          <span class="cell-kind ${env ? 'k-py' : 'k-tmp'}">${type}</span>
        </div>
        <div class="manage-mobile">${badge}</div>
        <div class="cell-sub" title="${esc(scope)}">${esc(scope)}</div>
      </div>
      <div class="col-status">${badge}</div>
      <div class="col-act">${removeRuleButton(a, true)}</div>
    </div>${selected ? `<div class="inline-detail">${renderAllowlistInspectorBody(a, true)}</div>` : ''}`;
  }).join('');
  const body = `<div class="grid-table manage-table">
    <div class="grid-head cols-allow">
      <div>${tr('保护范围', 'Protected paths and names')}</div>
      <div class="col-status">${tr('当前匹配', 'Current matches')}</div>
      <div class="col-act">${tr('操作', 'Actions')}</div>
    </div>${rows}</div>`;
  return { subbar, batch: '', body };
}

export function renderArchivesView(st: LiveState) {
  const archives = st.archives ?? [];
  const all = archives.filter(a => matchesSearch(archiveFields(a)));
  const items = filteredArchives(st);
  const max = items.reduce((m, a) => Math.max(m, a.total_preserved_bytes), 0);
  const filters: ManageFilter[] = [
    ['all', tr('全部', 'All'), all.length],
    ['files', tr('含文件', 'With files'), all.filter(a => matchesArchive(a, 'files')).length],
    ['record', tr('仅记录', 'Record only'), all.filter(a => matchesArchive(a, 'record')).length],
  ];
  const first = !archives.length && !ui.searchQuery;
  const subbar = first ? '' : manageBar(filters, tr('搜索名称、路径或备注', 'Search names, paths or notes'), newEntryButton('archive'));
  if (!items.length) {
    const body = first ? manageEmpty(icons.archive(25),
      tr('给实验留一份记录', 'Save an experiment record'),
      tr('填入文件或目录路径，保存实验备注和符合条件的小文件。原文件留在原处，随时可以核对已保存的内容。',
        'Enter a path to save notes and supported small files. Review the saved files here. Originals stay in place.'),
      newEntryButton('archive')) : noMatches();
    return { subbar, batch: '', body };
  }

  const rows = items.map(a => {
    const key = 'arch:' + a.id;
    const selected = ui.selectedKey === key;
    const detail = a.note || a.source_paths?.[0] || a.short_dir;
    const badge = archiveBadge(a);
    const created = esc(shortDateTime(a.created_at));
    return `<div class="grid-row cols-5 ${selected ? 'selected' : ''}" data-row-key="${esc(key)}">
      <div class="cell-primary">
        <div class="cell-name-row"><span class="cell-name" title="${esc(a.name)}">${esc(a.name)}</span></div>
        <div class="manage-mobile">${badge}<span>${created}</span></div>
        <div class="cell-sub ${a.note ? 'has-note' : ''}" title="${esc(detail)}">${esc(detail)}</div>
      </div>
      <div class="col-status">${badge}</div>
      <div class="col-meta"><div class="meta-cell">${created}</div></div>
      ${a.preserved_count ? manageSize(a.total_preserved_bytes, max)
        : `<div class="col-num" title="${tr('没有复制文件', 'No files copied')}">—</div>`}
      <div class="col-act">${archiveOpenButton(a, true)}</div>
    </div>${selected ? `<div class="inline-detail">${renderArchiveInspectorBody(a, true)}</div>` : ''}`;
  }).join('');
  const body = `<div class="grid-table manage-table">
    <div class="grid-head cols-5">
      ${renderSortCol('name', tr('归档名称与备注', 'Archive and note'))}
      ${renderSortCol('status', tr('已保存', 'Saved files'), 'col-status')}
      ${renderSortCol('time', tr('归档时间', 'Created'), 'col-meta')}
      ${renderSortCol('size', tr('文件大小', 'File size'), 'col-num')}
      <div class="col-act">${tr('操作', 'Actions')}</div>
    </div>${rows}</div>`;
  return { subbar, batch: '', body };
}
