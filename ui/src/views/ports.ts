import { currentLang, esc, tr } from '../console/format.ts';
import { matchesSearch } from '../console/selectors.ts';
import { transport, ui } from '../console/store.ts';
import type { LiveState, PortListener } from '../console/types.ts';
import { icons } from '../icons.ts';
import { localHttpTarget } from '../ports.ts';
import { rootKey } from '../scan-roots.ts';
import { renderSearchBox } from './controls.ts';

function leaf(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() || path;
}

function httpTarget(row: PortListener) {
  return localHttpTarget(row, transport.shell !== 'web' || window.location?.hostname !== 'localhost');
}

function endpoint(row: PortListener) {
  return row.addresses.map(ip => `${ip.includes(':') ? `[${ip}]` : ip}:${row.port}`).join(', ');
}

// A session can record /var or /tmp while macOS reports the /private path.
function projectKey(path: string) {
  const key = rootKey(path).replace(/\/{2,}/g, '/');
  return ui.machine?.guard?.manager === 'launchd' ? key.replace(/^\/private(?=\/(var|tmp)(\/|$))/, '') : key;
}

function belongsTo(row: PortListener, project: string) {
  const root = projectKey(project);
  if (row.project) return projectKey(row.project) === root;
  if (!row.cwd) return false;
  const cwd = projectKey(row.cwd);
  return cwd === root || cwd.startsWith(root + '/');
}

export function portSummary(st: LiveState) {
  if (!st.ports) return tr('本机 TCP', 'Local TCP');
  const ports = portCount(st.ports);
  const projects = new Set(st.ports.map(row => row.project).filter(Boolean)).size;
  return tr(
    `本机 TCP · <strong>${ports}</strong> 个端口 · <strong>${projects}</strong> 个项目`,
    `Local TCP · <strong>${ports}</strong> port${ports === 1 ? '' : 's'} · <strong>${projects}</strong> project${projects === 1 ? '' : 's'}`,
  );
}

function portCount(rows: PortListener[]) {
  return new Set(rows.map(row => row.port)).size;
}

function portLine(row: PortListener) {
  const { port, pid, process, project, cwd, addresses } = row;
  const target = httpTarget(row);
  const address = target?.url || endpoint(row);
  const copy = tr(`复制地址 ${address}`, `Copy address ${address}`);
  const open = tr(`尝试用 HTTP 打开 ${address}`, `Try opening ${address} over HTTP`);
  const stop = tr(`停止监听 ${port} 的进程（PID ${pid}）`, `Stop the process listening on ${port} (PID ${pid})`);
  const stopping = ui.busyKey === 'port-stop:' + pid || ui.busyKey === 'port-preview:' + pid;
  const subdir = project && cwd && rootKey(cwd).startsWith(rootKey(project) + '/')
    ? cwd.slice(project.length + 1) : '';
  const path = cwd || project || '';
  const start = row.open_started_at;
  function control(classes: string, content: string) {
    if (!target || !pid || !start || !Number.isSafeInteger(pid) || !Number.isSafeInteger(start)
        || pid < 1 || start < 1) return '';
    const label = `title="${esc(open)}" aria-label="${esc(open)}"`;
    if (transport.shell === 'web') {
      const href = `/api/open-port?port=${port}&pid=${pid}&address=${target.address}&started_at=${start}&locale=${currentLang()}`;
      return `<a class="${classes}" href="${esc(href)}" target="_blank" rel="noopener noreferrer" ${label}>${content}</a>`;
    }
    return `<button type="button" class="${classes}" data-action="open-port"
      data-port="${port}" data-pid="${pid}" data-address="${target.address}" data-started="${start}"
      ${label}>${content}</button>`;
  }
  const portControl = control('port-number port-link mono', `:${port}`) || `<strong class="port-number mono">:${port}</strong>`;
  const openControl = control('port-open', `HTTP ${icons.external(12)}`);
  return `<div class="grid-row port-line" data-ui-key="port:${pid}:${port}:${row.stop_started_at ?? ''}">
    ${portControl}
    <div class="port-project cell-primary">
      ${project ? `<div class="cell-name-row">${icons.folder(14)}
        <bdi class="cell-name" title="${esc(project)}">${esc(leaf(project))}${subdir ? `<span> / ${esc(subdir)}</span>` : ''}</bdi>
      </div>` : ''}
      <bdi class="port-path" title="${esc(path)}">${esc(path || '—')}</bdi>
    </div>
    <div class="port-process cell-primary">
      <bdi class="cell-name" title="${esc(process ?? '')}">${esc(process || tr('未知进程', 'Unknown process'))}</bdi>
      ${pid != null ? `<span class="mono">PID ${pid}</span>` : ''}
    </div>
    <div class="port-bind mono">${addresses.map(ip => `<span>${esc(ip)}</span>`).join('')}</div>
    <div class="port-actions">
      <button class="icon-btn" data-action="copy-address" data-address="${esc(address)}" aria-label="${esc(copy)}" title="${esc(copy)}">
        ${ui.copiedPath === address ? icons.check(14) : icons.copy(14)}
      </button>
      ${openControl}
      ${project && pid && row.stop_started_at ? `<button type="button" class="icon-btn danger port-stop"
        data-action="ask-stop-port" data-pid="${pid}" data-port="${port}" data-started="${row.stop_started_at}"
        aria-haspopup="dialog" aria-busy="${stopping}"
        title="${esc(stop)}" aria-label="${esc(stop)}" ${ui.busyKey ? 'disabled' : ''}>
        ${stopping ? icons.refresh(14) : icons.stopCircle()}</button>` : ''}
    </div>
  </div>`;
}

export function renderPortsView(st: LiveState) {
  const all = st.ports ?? [];
  const project = ui.filterMode.startsWith('project:') ? ui.filterMode.slice(8) : '';
  const projects = all.filter(row => row.project);
  const scoped = project ? all.filter(row => belongsTo(row, project)) : ui.filterMode === 'projects' ? projects : all;
  const rows = !ui.searchQuery.trim() ? scoped : scoped.filter(row => matchesSearch([
    row.project ?? '', row.cwd ?? '', row.process ?? '', String(row.pid ?? ''), String(row.port),
    ...row.addresses, endpoint(row), httpTarget(row)?.url ?? '',
  ]));
  const tab = (filter: string, label: string, count: number) => {
    const active = ui.filterMode === filter;
    return `<button class="filter-btn${active ? ' active' : ''}" data-action="set-filter" data-filter="${esc(filter)}"
      aria-pressed="${active}"><span>${esc(label)}</span><span class="filter-count">${count}</span></button>`;
  };
  const subbar = `<div class="subbar port-tools">
    <div class="filter-group" role="group" aria-label="${tr('按项目筛选', 'Filter by project')}">
      ${tab('all', tr('全部端口', 'All ports'), portCount(all))}
      ${tab('projects', tr('仅项目', 'Projects only'), portCount(projects))}
      ${project ? tab(ui.filterMode, leaf(project), portCount(scoped)) : ''}
    </div>
    ${renderSearchBox(tr('搜索项目、端口、进程或 PID', 'Project, port, process or PID'))}
  </div>`;
  let body: string;
  if (st.ports_error) {
    body = `<div class="empty" role="alert"><div class="empty-title">${tr('无法读取监听端口', 'Cannot read listening ports')}</div>
      <div class="empty-desc">${esc(st.ports_error)}</div>
      <button class="btn" data-action="refresh">${tr('重试', 'Retry')}</button></div>`;
  } else if (!st.ports) {
    body = `<div class="empty" role="status">${tr('正在读取本机 TCP 监听端口…', 'Reading local TCP listeners…')}</div>`;
  } else if (!rows.length) {
    const filtered = ui.searchQuery.trim() || ui.filterMode !== 'all';
    body = `<div class="empty" role="status"><div class="empty-badge t-teal">${icons.ports(18)}</div>
      <div class="empty-title">${filtered ? tr('没有匹配的监听端口', 'No matching listeners') : tr('暂无可见的 TCP 监听端口', 'No visible TCP listeners')}</div>
      ${filtered ? `<button class="btn" data-action="switch-view" data-view="ports">${tr('查看全部监听', 'Show all listeners')}</button>`
        : `<div class="empty-desc">${tr('启动开发服务后刷新此页。', 'Start a development server and refresh.')}</div>`}</div>`;
  } else {
    body = `<div class="grid-head port-line">
      <div>${tr('端口', 'Port')}</div><div>${tr('项目与工作目录', 'Project & working directory')}</div>
      <div>${tr('进程', 'Process')}</div><div>${tr('监听地址', 'Bind address')}</div>
      <div class="port-action-label">${tr('操作', 'Actions')}</div>
    </div>${rows.map(portLine).join('')}`;
  }
  return { subbar, batch: '', body };
}
