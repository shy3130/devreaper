import { esc, fmtBytes, tr } from '../console/format.ts';
import { matchesSearch } from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import type {
  StorageCategory, StorageEntryView, WorktreeEntryView, WorktreeStatus,
} from '../console/types.ts';
import { icons } from '../icons.ts';
import { renderSearchBox } from './controls.ts';

function statusBadge(status: WorktreeStatus) {
  switch (status) {
    case 'merged':
      return `<span class="wt-badge ok">${esc(tr('已合并·可回收', 'Merged'))}</span>`;
    case 'prunable':
      return `<span class="wt-badge warn">${esc(tr('已失效·可修剪', 'Prunable'))}</span>`;
    case 'protected':
      return `<span class="wt-badge err">${esc(tr('受保护', 'Protected'))}</span>`;
    case 'stale_unmerged':
      return `<span class="wt-badge warn">${esc(tr('闲置未合并', 'Stale unmerged'))}</span>`;
    default:
      return `<span class="wt-badge neutral">${esc(tr('活跃', 'Active'))}</span>`;
  }
}

export function worktreeSummary() {
  const rep = ui.worktrees;
  if (!rep) return tr('跨仓库关联 Git Worktree 安全审计', 'Cross-repo linked Git worktree safety audit');
  return tr(
    `${rep.repo_count} 个仓库 · <strong>${rep.worktree_count}</strong> 个 Worktree · 共 <strong>${fmtBytes(rep.total_bytes)}</strong> · 可安全回收 <strong>${rep.cleanable_count}</strong> 项 (${fmtBytes(rep.cleanable_bytes)})`,
    `${rep.repo_count} repo(s) · <strong>${rep.worktree_count}</strong> worktree(s) · <strong>${fmtBytes(rep.total_bytes)}</strong> · <strong>${rep.cleanable_count}</strong> cleanable (${fmtBytes(rep.cleanable_bytes)})`,
  );
}

function worktreeRow(w: WorktreeEntryView) {
  const branch = w.branch || w.head_sha || 'detached';
  const copyTip = tr(`复制路径 ${w.short_path}`, `Copy path ${w.short_path}`);
  const revealTip = tr('在文件管理器中显示', 'Reveal in file manager');
  const cleanTip = w.prunable
    ? tr('预览修剪该失效 Worktree 元数据', 'Preview pruning missing worktree metadata')
    : tr('预览安全移除该已合并 Worktree（不使用 --force）', 'Preview safe removal (without --force)');
  const envNote = w.env_bytes > 0
    ? `<span class="wt-env-chip">${esc(tr(`内含构建/环境 ${fmtBytes(w.env_bytes)}`, `Envs/builds ${fmtBytes(w.env_bytes)}`))}</span>`
    : '';
  return `<div class="grid-row wt-line" data-ui-key="wt:${esc(w.main_repo)}:${esc(w.name)}">
    <div class="wt-size mono num">
      <strong>${w.prunable ? '0 B' : fmtBytes(w.total_bytes)}</strong>
      ${w.idle_days > 0 ? `<span class="wt-idle">${w.idle_days}d</span>` : ''}
    </div>
    <div class="wt-main cell-primary">
      <div class="cell-name-row">
        ${statusBadge(w.status)}
        <bdi class="cell-name" title="${esc(w.main_repo_short)}">${esc(w.repo_name)} / ${esc(w.name)}</bdi>
        <span class="wt-branch mono">${esc(branch)}</span>
        ${envNote}
      </div>
      <bdi class="wt-path mono" title="${esc(w.path)}">${esc(w.short_path)}</bdi>
      <div class="wt-reason">${esc(w.reason)}</div>
    </div>
    <div class="wt-actions">
      <button type="button" class="icon-btn" data-action="copy-address" data-address="${esc(w.path)}"
        title="${esc(copyTip)}" aria-label="${esc(copyTip)}">
        ${ui.copiedPath === w.path ? icons.check(14) : icons.copy(14)}
      </button>
      ${w.exists ? `<button type="button" class="icon-btn" data-action="reveal" data-path="${esc(w.path)}"
        title="${esc(revealTip)}" aria-label="${esc(revealTip)}">${icons.external(13)}</button>` : ''}
      ${w.cleanable ? `<button type="button" class="btn btn-xs btn-ok" data-action="ask-clean-worktrees" data-only="${esc(w.path)}"
        ${ui.busyKey ? 'disabled' : ''} title="${esc(cleanTip)}">${w.prunable ? esc(tr('修剪', 'Prune')) : esc(tr('移除', 'Remove'))}</button>` : ''}
    </div>
  </div>`;
}

export function renderWorktreesView() {
  const rep = ui.worktrees;
  const all = rep?.worktrees ?? [];
  const cleanable = all.filter(w => w.cleanable);
  const protectedRows = all.filter(w => w.status === 'protected');
  const unmerged = all.filter(w => w.status === 'active' || w.status === 'stale_unmerged');

  const scoped = ui.filterMode === 'cleanable' ? cleanable
    : ui.filterMode === 'protected' ? protectedRows
    : ui.filterMode === 'unmerged' ? unmerged
    : all;
  const rows = !ui.searchQuery.trim() ? scoped : scoped.filter(w => matchesSearch([
    w.repo_name, w.name, w.branch ?? '', w.path, w.short_path, w.reason,
  ]));

  const tab = (filter: string, label: string, count: number) => {
    const active = ui.filterMode === filter;
    return `<button class="filter-btn${active ? ' active' : ''}" data-action="set-filter" data-filter="${esc(filter)}"
      aria-pressed="${active}"><span>${esc(label)}</span><span class="filter-count">${count}</span></button>`;
  };
  const cleanBtn = cleanable.length > 0
    ? `<button type="button" class="btn btn-ok" data-action="ask-clean-worktrees" ${ui.busyKey ? 'disabled' : ''}>
        ${icons.clean(13)}<span>${esc(tr(`安全清理 ${cleanable.length} 项 (${fmtBytes(rep?.cleanable_bytes ?? 0)})`, `Clean ${cleanable.length} safe (${fmtBytes(rep?.cleanable_bytes ?? 0)})`))}</span>
      </button>`
    : '';
  const subbar = `<div class="subbar wt-tools">
    <div class="filter-group" role="group" aria-label="${esc(tr('按状态筛选 Worktree', 'Filter worktrees'))}">
      ${tab('all', tr('全部', 'All'), all.length)}
      ${tab('cleanable', tr('可回收', 'Cleanable'), cleanable.length)}
      ${tab('protected', tr('受保护', 'Protected'), protectedRows.length)}
      ${tab('unmerged', tr('未合并', 'Unmerged'), unmerged.length)}
    </div>
    <div class="wt-tools-right">
      ${cleanBtn}
      ${renderSearchBox(tr('搜索仓库、分支、路径或保护原因', 'Repo, branch, path or reason'))}
    </div>
  </div>`;

  let body: string;
  if (ui.worktreesError) {
    body = `<div class="empty" role="alert"><div class="empty-title">${esc(tr('无法审计 Git Worktree', 'Cannot audit Git worktrees'))}</div>
      <div class="empty-desc">${esc(ui.worktreesError)}</div>
      <button class="btn" data-action="refresh">${esc(tr('重试', 'Retry'))}</button></div>`;
  } else if (!rep && ui.worktreesLoading) {
    body = `<div class="empty" role="status">${esc(tr('正在扫描关联 Git Worktree 与安全状态…', 'Auditing linked Git worktrees and safety locks…'))}</div>`;
  } else if (!rows.length) {
    const filtered = Boolean(ui.searchQuery.trim() || ui.filterMode !== 'all');
    body = `<div class="empty" role="status"><div class="empty-badge t-blue">${icons.worktree(18)}</div>
      <div class="empty-title">${esc(filtered ? tr('没有匹配的 Git Worktree', 'No matching worktrees') : tr('未发现关联的 Git Worktree', 'No linked Git worktrees found'))}</div>
      ${filtered ? `<button class="btn" data-action="set-filter" data-filter="all">${esc(tr('查看全部', 'Show all'))}</button>`
        : `<div class="empty-desc">${esc(tr('DevReaper 会扫描配置工作区下的所有关联工作树，并自动保护未提交改动、未合并提交、锁定项和 .env 文件。', 'DevReaper audits linked worktrees across your scan roots while protecting dirty, unmerged, locked and .env-bearing directories.'))}</div>`}</div>`;
  } else {
    body = `<div class="grid-head wt-line">
      <div>${esc(tr('占用', 'Size'))}</div>
      <div>${esc(tr('仓库 / Worktree / 分支与保护原因', 'Repo / Worktree / Branch & status'))}</div>
      <div class="wt-action-label">${esc(tr('操作', 'Actions'))}</div>
    </div>${rows.map(worktreeRow).join('')}`;
  }
  return { subbar, batch: '', body };
}

function storageCategoryLabel(cat: StorageCategory) {
  switch (cat) {
    case 'ai_models': return tr('AI 模型', 'AI Models');
    case 'containers': return tr('容器 / 虚拟盘', 'Containers & VMs');
    case 'browser_runtimes': return tr('浏览器运行时', 'Browsers');
  }
}

export function storageSummary() {
  const rep = ui.heavyStorage;
  if (!rep) return tr('只读透视本地 AI 模型、浏览器与容器虚拟盘（按真实分配块计，绝不自动删除）', 'Read-only footprint of AI models, browsers and VM disks (allocated blocks, never auto-deleted)');
  return tr(
    `只读合计 <strong>${fmtBytes(rep.total_bytes)}</strong> · AI 模型 ${fmtBytes(rep.ai_models_bytes)} · 容器/虚拟盘 ${fmtBytes(rep.containers_bytes)} · 浏览器 ${fmtBytes(rep.browser_runtimes_bytes)}`,
    `Read-only total <strong>${fmtBytes(rep.total_bytes)}</strong> · AI models ${fmtBytes(rep.ai_models_bytes)} · Containers/VMs ${fmtBytes(rep.containers_bytes)} · Browsers ${fmtBytes(rep.browser_runtimes_bytes)}`,
  );
}

function storageRow(e: StorageEntryView) {
  const copyCmdTip = tr(`复制官方管理命令: ${e.manage_hint}`, `Copy official command: ${e.manage_hint}`);
  const revealTip = tr('在文件管理器中显示', 'Reveal in file manager');
  const children = (e.top_items ?? []).length > 0
    ? `<div class="st-children">${e.top_items!.map(c => `<div class="st-child">
        <span class="mono num">${fmtBytes(c.size_bytes)}</span>
        <bdi title="${esc(c.short_path)}">${esc(c.name)}</bdi>
      </div>`).join('')}</div>`
    : '';
  return `<div class="grid-row st-line" data-ui-key="st:${esc(e.id)}">
    <div class="wt-size mono num"><strong>${fmtBytes(e.size_bytes)}</strong></div>
    <div class="wt-main cell-primary">
      <div class="cell-name-row">
        <span class="wt-badge neutral">${esc(storageCategoryLabel(e.category))}</span>
        <bdi class="cell-name">${esc(e.name)}</bdi>
        <span class="st-readonly">${esc(tr('只读', 'Read-only'))}</span>
      </div>
      <bdi class="wt-path mono" title="${esc(e.path)}">${esc(e.short_path)}</bdi>
      <div class="wt-reason mono">${esc(tr('官方管理', 'Manage with'))}: ${esc(e.manage_hint)}</div>
      ${children}
    </div>
    <div class="wt-actions">
      <button type="button" class="icon-btn" data-action="copy-address" data-address="${esc(e.manage_hint)}"
        title="${esc(copyCmdTip)}" aria-label="${esc(copyCmdTip)}">
        ${ui.copiedPath === e.manage_hint ? icons.check(14) : icons.copy(14)}
      </button>
      <button type="button" class="icon-btn" data-action="reveal" data-path="${esc(e.path)}"
        title="${esc(revealTip)}" aria-label="${esc(revealTip)}">${icons.external(13)}</button>
    </div>
  </div>`;
}

export function renderStorageView() {
  const rep = ui.heavyStorage;
  const all = rep?.entries ?? [];
  const models = all.filter(e => e.category === 'ai_models');
  const containers = all.filter(e => e.category === 'containers');
  const browsers = all.filter(e => e.category === 'browser_runtimes');

  const scoped = ui.filterMode === 'ai_models' ? models
    : ui.filterMode === 'containers' ? containers
    : ui.filterMode === 'browser_runtimes' ? browsers
    : all;
  const rows = !ui.searchQuery.trim() ? scoped : scoped.filter(e => matchesSearch([
    e.name, e.path, e.short_path, e.manage_hint, ...(e.top_items ?? []).map(i => i.name),
  ]));

  const tab = (filter: string, label: string, count: number) => {
    const active = ui.filterMode === filter;
    return `<button class="filter-btn${active ? ' active' : ''}" data-action="set-filter" data-filter="${esc(filter)}"
      aria-pressed="${active}"><span>${esc(label)}</span><span class="filter-count">${count}</span></button>`;
  };

  const dockerBtn = `<button type="button" class="btn" data-action="probe-docker-storage" ${ui.heavyStorageLoading ? 'disabled' : ''}>
    ${icons.heavyStorage(13)}<span>${esc(ui.heavyStorageDocker ? tr('刷新 Docker 明细', 'Refresh Docker df') : tr('查看 Docker 明细', 'Query Docker df'))}</span>
  </button>`;

  const subbar = `<div class="subbar wt-tools">
    <div class="filter-group" role="group" aria-label="${esc(tr('按重型资产分类筛选', 'Filter storage category'))}">
      ${tab('all', tr('全部', 'All'), all.length)}
      ${tab('ai_models', tr('AI 模型', 'AI Models'), models.length)}
      ${tab('containers', tr('容器 / 虚拟盘', 'Containers & VMs'), containers.length)}
      ${tab('browser_runtimes', tr('浏览器', 'Browsers'), browsers.length)}
    </div>
    <div class="wt-tools-right">
      ${dockerBtn}
      ${renderSearchBox(tr('搜索模型名、路径或管理命令', 'Model, path or command'))}
    </div>
  </div>`;

  const dockerSection = rep?.docker
    ? `<div class="st-docker-card">
        <div class="st-docker-head">
          <strong>${esc(tr('Docker 实时明细 (docker system df)', 'Docker Live Breakdown (docker system df)'))}</strong>
          ${rep.docker.available
            ? `<span class="mono num">${esc(tr(`总占 ${fmtBytes(rep.docker.total_bytes)} · 可回收 ${fmtBytes(rep.docker.reclaimable_bytes)}`, `${fmtBytes(rep.docker.total_bytes)} total · ${fmtBytes(rep.docker.reclaimable_bytes)} reclaimable`))}</span>`
            : `<span class="wt-badge warn">${esc(rep.docker.error ?? tr('不可用', 'Unavailable'))}</span>`}
        </div>
        ${rep.docker.available ? rep.docker.items.map(item => `<div class="st-docker-row">
          <strong>${esc(item.kind)}</strong>
          <span class="mono num">${esc(item.size_raw)}</span>
          <span class="mono num st-docker-reclaim">${esc(tr('可回收', 'reclaimable'))}: ${esc(item.reclaimable_raw)}</span>
          <span class="mono st-docker-hint">${esc(item.manage_hint)}</span>
          <button type="button" class="icon-btn" data-action="copy-address" data-address="${esc(item.manage_hint)}"
            title="${esc(tr('复制命令', 'Copy command'))}">${ui.copiedPath === item.manage_hint ? icons.check(13) : icons.copy(13)}</button>
        </div>`).join('') : ''}
      </div>`
    : '';

  let body: string;
  if (ui.heavyStorageError) {
    body = `<div class="empty" role="alert"><div class="empty-title">${esc(tr('无法读取重型资产占用', 'Cannot inspect heavy storage'))}</div>
      <div class="empty-desc">${esc(ui.heavyStorageError)}</div>
      <button class="btn" data-action="refresh">${esc(tr('重试', 'Retry'))}</button></div>`;
  } else if (!rep && ui.heavyStorageLoading) {
    body = `<div class="empty" role="status">${esc(tr('正在按实际分配块扫描重型资产占用…', 'Measuring allocated blocks for AI models and VM disks…'))}</div>`;
  } else if (!rows.length && !dockerSection) {
    body = `<div class="empty" role="status"><div class="empty-badge t-amber">${icons.heavyStorage(18)}</div>
      <div class="empty-title">${esc(tr('未发现超过 10 MiB 的本地模型或容器虚拟盘', 'No AI model stores or container VM disks above 10 MiB'))}</div>
      <div class="empty-desc">${esc(tr('此视图严格只读，覆盖 HuggingFace、Ollama、LM Studio、ModelScope、PyTorch、Playwright、OrbStack、Docker 和 Colima。', 'Strictly read-only visibility across HuggingFace, Ollama, LM Studio, ModelScope, PyTorch, Playwright, OrbStack, Docker and Colima.'))}</div></div>`;
  } else {
    body = `${rows.length ? `<div class="grid-head st-line">
      <div>${esc(tr('实际占用', 'Allocated'))}</div>
      <div>${esc(tr('资产存储位置与管理提示（严格只读）', 'Asset store & management hint (read-only)'))}</div>
      <div class="wt-action-label">${esc(tr('操作', 'Actions'))}</div>
    </div>${rows.map(storageRow).join('')}` : ''}${dockerSection}`;
  }
  return { subbar, batch: '', body };
}
