import { icons } from '../icons.ts';
import type { HostScanView } from '../volumes.ts';
import { esc, fmtBytes, retentionHours, tr } from '../console/format.ts';
import { inSettingsDetail, isHostView } from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import { mainViews, type LiveState, type MainView, type ViewId } from '../console/types.ts';
import { diskCategoryBreakdown, type ActiveDiskInfo } from '../console/volume.ts';
import { diskRows, diskSelector, diskTotalLabel } from './overview.ts';
import { usageProjectCount } from './session-details.ts';

function railMeta(view: ViewId, value?: number) {
  if (value === undefined) {
    return isHostView(view) ? '<span class="rail-meta muted">—</span>' : '';
  }
  const tone = value === 0 ? ' muted' : view === 'overview' ? ' cleanup' : '';
  if (isHostView(view)) {
    const [amount, unit] = fmtBytes(value).split(' ');
    return `<span class="rail-meta${tone}">${amount} <span class="rail-unit">${unit}</span></span>`;
  }
  const dot = view === 'vault' && value > 0 ? '<span class="dot warn"></span>' : '';
  return `<span class="rail-meta${tone}">${dot}${value}</span>`;
}

function navSelected(view: ViewId) {
  return ui.activeView === view || (view === 'settings' && inSettingsDetail());
}

export function railItem(view: ViewId, icon: string, label: string, value?: number, title = label) {
  const selected = navSelected(view);
  return `<button type="button" class="rail-item${selected ? ' active' : ''}" data-action="switch-view" data-view="${view}"
    ${selected ? 'aria-current="page"' : ''} title="${esc(title)}">
    <span class="rail-item-left">${icon}<span>${esc(label)}</span></span>
    ${railMeta(view, value)}
  </button>`;
}

export function renderRailDisk(st: LiveState, disk: ActiveDiskInfo, scan: HostScanView | null) {
  const picker = diskSelector(st, disk, 'rail');
  const label = tr(`查看 ${disk.name} 的概况`, `View overview for ${disk.name}`);
  const detail = scan
    ? diskRows(disk, diskCategoryBreakdown(st, scan), retentionHours(st)).map(row =>
      `<span class="rail-tip-row"><span class="ov-cat-dot ${row.view}"></span>${esc(row.name)}
        <strong ${row.view === 'used' ? 'data-disk-other' : ''}>${fmtBytes(row.bytes)}</strong></span>`).join('')
    : `<span>${tr('分类占用统计中…', 'Calculating usage…')}</span>`;
  const limit = st.min_free_gb ?? 30;
  return `<div class="rail-disk ${disk.pressure}">
    ${disk.all.length > 1 ? picker : ''}
    <button type="button" class="rail-capacity" data-action="switch-view" data-view="overview"
      aria-label="${esc(label)}" aria-describedby="rail-free-space${disk.totalBytes ? ' rail-meter-text' : ''} disk-breakdown">
      ${disk.all.length > 1 ? '' : picker}
      <span class="rail-disk-free" id="rail-free-space"><strong data-disk-free>${fmtBytes(disk.availBytes)}</strong>
        ${tr('可用', 'free')}${icons.chevronRight(13)}</span>
      ${disk.totalBytes ? `<span class="rail-meter"><span style="width:${disk.usedPct}%"></span></span>
        <span class="rail-disk-caption" id="rail-meter-text">
          <span>${tr('已用', 'Used')} <span data-disk-pct>${Math.round(disk.usedPct)}%</span></span>
          <span>${tr('共', 'Total')} ${diskTotalLabel(disk)}</span>
        </span>` : ''}
    </button>
    <div class="rail-disk-tip" id="disk-breakdown" role="tooltip">
      <span class="rail-tip-title">${esc(disk.name)} · ${tr('空间占用', 'Storage')}</span>
      ${detail}
    </div>
    ${disk.pressure ? `<button class="rail-disk-alert" type="button" data-action="switch-view" data-view="settings" data-filter="guard"
      title="${tr('调整低空间预警', 'Change low disk alert')}">
      ${icons.alert(13)}${tr(`可用空间低于 ${limit} GiB`, `Below ${limit} GiB free`)}${icons.chevronRight(13)}
    </button>` : ''}
  </div>`;
}

export function navigation(st: LiveState, scan: HostScanView | null, estimate: number) {
  const items: Record<MainView, { icon: string; label: string; short: string; value?: number; title?: string }> = {
    overview: { icon: icons.overview(14), label: tr('概况', 'Overview'), short: tr('概况', 'Overview'),
      value: scan ? estimate : undefined, title: tr('预计可清理空间', 'Estimated reclaimable space') },
    sessions: { icon: icons.folderOpen(14), label: tr('项目空间', 'Project space'), short: tr('项目', 'Projects'),
      value: usageProjectCount(st), title: tr('已记录空间变化的项目数', 'Projects with disk usage or growth') },
    ports: { icon: icons.ports(14), label: tr('监听端口', 'Ports'), short: tr('端口', 'Ports'),
      title: tr('查看本机正在监听的 TCP 端口 (P)', 'View local TCP listeners (P)') },
    worktrees: { icon: icons.worktree(14), label: tr('Worktrees', 'Worktrees'), short: tr('工作树', 'Worktrees'),
      value: ui.worktrees?.worktree_count,
      title: tr('审计关联 Git Worktree 状态与安全回收 (W)', 'Audit linked Git worktrees (W)') },
    storage: { icon: icons.heavyStorage(14), label: tr('重型资产', 'Heavy Storage'), short: tr('模型/盘', 'Storage'),
      title: tr('只读透视本地 AI 模型、浏览器与容器虚拟盘 (S)', 'Read-only AI model & VM disk footprint (S)') },
    envs: { icon: icons.box(14), label: tr('环境与构建', 'Envs & Builds'), short: tr('环境', 'Envs'),
      value: scan?.env_total_bytes, title: tr('环境与构建实际占用', 'Environment and build size on disk') },
    tmp: { icon: icons.folder(14), label: tr('临时目录', 'Temp'), short: tr('临时', 'Temp'),
      value: scan?.tmp_total_bytes, title: tr('临时目录实际占用', 'Temp size on disk') },
    caches: { icon: icons.layers(14), label: tr('开发缓存', 'Caches'), short: tr('缓存', 'Caches'),
      value: scan?.cache_occupied_bytes, title: tr('开发缓存实际占用', 'Developer cache size on disk') },
    vault: { icon: icons.vault(14), label: tr('隔离仓', 'Quarantine'), short: tr('隔离', 'Vault'),
      value: st.quarantine_count, title: tr('隔离中的条目数', 'Quarantined items') },
  };
  const mobileTab = (view: ViewId, label: string) => {
    const selected = navSelected(view);
    return `<button class="m-tab${selected ? ' active' : ''}" data-action="switch-view" data-view="${view}"
      aria-label="${esc(label)}" ${selected ? 'aria-current="page"' : ''}>
      ${view === 'settings' ? icons.settings(15) : ''}<span>${esc(label)}</span></button>`;
  };
  return {
    rail: mainViews.map(view => {
      const item = items[view];
      return railItem(view, item.icon, item.label, item.value, item.title);
    }).join(''),
    mobile: mainViews.map(view => mobileTab(view, items[view].short)).join('') + mobileTab('settings', tr('设置', 'Settings')),
  };
}
