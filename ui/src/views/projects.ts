import { sumBytes } from '../cleanup.ts';
import { icons } from '../icons.ts';
import { loadingLine } from '../loading.ts';
import { latestActivity } from '../resources.ts';
import {
  agentName, conversationUsage, isBuildOutput, sessionAgentSources, summarizeAgents,
  type LinkedEnv, type SessionListing, type UsageGroup,
} from '../sessions.ts';
import {
  currentLang, esc, fmtBytes, relativeTime, shortDateTime, sizeSharePct, sizeTier, tr,
} from '../console/format.ts';
import { ui, visit } from '../console/store.ts';
import type { LiveState, ProjectTab } from '../console/types.ts';
import { agentStatsOf, renderProjectAI } from './agent-status.ts';
import { kindChipClass, renderSearchBox } from './controls.ts';
import {
  linkedState, renderLinkedInspector, renderSessionOwner, sessionAgent, stateBadge,
  usageProjectCount,
} from './session-details.ts';

function renderPickerSearch(id: string, placeholder: string) {
  return `<label class="picker-search">
    ${icons.search(14)}
    <input type="search" id="${id}" aria-label="${esc(placeholder)}" placeholder="${esc(placeholder)}"
      autocomplete="off" spellcheck="false">
  </label>`;
}

function renderProjectPicker(list: SessionListing) {
  const selected = [...list.projects].filter(([path]) => ui.selectedProjects.has(path));
  const all = selected.length === 0;
  const label = all ? tr('全部项目', 'All projects') : selected[0][1].name;
  const count = all ? list.projects.size : selected.length > 1 ? `+${selected.length - 1}` : '';
  const title = selected.map(([path]) => path).join(', ') || label;
  const options = [...list.projects].map(([path, project]) => {
    const name = path.split(/[\\/]/).filter(Boolean).pop() || project.name;
    return `<button class="picker-row project-option" data-action="session-project" data-project="${esc(path)}"
        data-match="${esc(path.toLowerCase())}" role="checkbox" aria-checked="${ui.selectedProjects.has(path)}" title="${esc(path)}">
      <span class="project-check">${icons.check(12)}</span>
      <span class="project-info"><strong>${esc(name)}</strong><small dir="auto">${esc(path)}</small></span>
      <span class="picker-total">${project.count} ${tr('条会话', project.count === 1 ? 'session' : 'sessions')}</span>
    </button>`;
  }).join('');
  return `<details class="session-picker project-picker" id="project-picker">
    <summary class="btn" title="${esc(title)}" aria-label="${tr('筛选项目', 'Filter projects')} · ${esc(label)} ${count}">
      ${icons.folder(15)}<span class="picker-title">${esc(label)}</span>
      ${count ? `<span class="picker-count">${count}</span>` : ''}${icons.chevronDown(13)}
    </summary>
    <div class="session-menu project-menu">
      ${renderPickerSearch('project-search', tr('搜索项目名称或路径', 'Search projects or paths'))}
      <button class="picker-row project-all" data-action="session-project" data-project="" aria-pressed="${all}">
        ${icons.layers(15)}<strong>${tr('全部项目', 'All projects')}</strong>
        <span class="picker-total">${list.projects.size} ${tr('个项目', list.projects.size === 1 ? 'project' : 'projects')}</span>
        ${all ? icons.check(14) : ''}
      </button>
      <div class="session-options" role="group" aria-label="${tr('选择项目，可多选', 'Select one or more projects')}">
        ${options}
        <div class="session-no-results" hidden>${tr('没有匹配的项目', 'No matching projects')}</div>
      </div>
      <div class="picker-footer">
        <span aria-live="polite">${all ? tr('可多选，勾选后立即生效', 'Select multiple projects to filter instantly')
          : tr(`已选 ${selected.length} 个项目`, `${selected.length} selected`)}</span>
        <button class="btn btn-xs btn-primary" data-action="finish-projects">${tr('完成', 'Done')}</button>
      </div>
    </div>
  </details>`;
}

function renderAgentPicker(st: LiveState, list: SessionListing) {
  const integrations = agentStatsOf(st).real;
  const { other, mcpOnly } = sessionAgentSources(integrations, st.sessions, list.agents, st.recorded_agents);
  const waitingForCodex = st.settings?.session_enabled !== false &&
    integrations.some(a => a.id === 'codex' && a.hook_configured) &&
    !st.recorded_agents?.includes('codex') && !st.sessions.some(s => s.agent === 'codex');
  const unknown = tr('来源未记录', 'Unknown agent');
  const summary = ui.selectedAgent ? agentName(ui.selectedAgent, unknown) : tr('全部 Agent', 'All agents');
  const option = (id: string, name: string, count: number) => `<button class="picker-row" data-action="session-agent"
      data-agent="${esc(id)}" aria-pressed="${ui.selectedAgent === id}">
    <span>${esc(name)}</span><span class="picker-total">${count} ${tr('条会话', count === 1 ? 'session' : 'sessions')}</span>
    ${ui.selectedAgent === id ? icons.check(13) : ''}
  </button>`;
  const rows = [...list.agents].map(([id, count]) => option(id, agentName(id, unknown), count)).join('');
  const statusRows = other.map(({name, status}) => {
    const text = status === 'outside' ? tr('当前范围暂无占用或新增', 'No usage or growth here')
      : status === 'off' ? tr('未配置会话追踪', 'Tracking not configured') : tr('已配置，暂无记录', 'Configured, no records');
    return `<div class="picker-row"><span>${esc(name)}</span><small>${text}</small></div>`;
  }).join('');
  const names = mcpOnly.join(tr('、', ', '));
  return `<details class="session-picker agent-picker" id="agent-picker">
    <summary class="btn" aria-label="${tr('按 Agent 筛选', 'Filter by agent')} · ${esc(summary)}">
      ${icons.agent(15)}<span class="picker-title">${esc(summary)}</span>${icons.chevronDown(13)}
    </summary>
    <div class="session-menu agent-menu">
      <div class="picker-caption">${tr('会话来源', 'Session sources')}</div>
      ${option('', tr('全部 Agent', 'All agents'), [...list.agents.values()].reduce((total, n) => total + n, 0))}
      ${rows}
      ${statusRows ? `<div class="agent-unavailable">${statusRows}</div>` : ''}
      ${st.settings?.session_enabled === false ? `<div class="agent-note">${tr('会话追踪已关闭，当前仅显示历史记录。', 'Tracking is off. Only saved sessions are shown.')}</div>` : ''}
      ${waitingForCodex ? `<div class="agent-note">${tr('首次使用请在 Codex 的 Hooks 设置或命令行 /hooks 中信任 DevReaper，再新建会话。', 'Trust DevReaper in Codex Hooks or /hooks in the CLI, then start a new session.')}</div>` : ''}
      ${names ? `<div class="agent-note">${esc(tr(`${names} 已接入 MCP，当前版本暂不自动记录它们的会话。`, `${names} connected via MCP. Automatic session tracking is unavailable for these agents.`))}</div>` : ''}
    </div>
  </details>`;
}

export function usageTitle(row: UsageGroup) {
  if (row.key === 'shared') return tr('跨项目共用', 'Shared across projects');
  const title = row.project.split(/[\\/]/).filter(Boolean).pop() || row.project;
  if (!ui.selectedAgent) return title;
  const name = agentName(ui.selectedAgent, tr('来源未记录', 'Unknown agent'));
  return tr(`${title} · 仅看 ${name}`, `${title} · ${name} only`);
}

export function usageTotals() {
  const usage = ui.usageGroup ?? ui.usageSummary!;
  const clean = ui.usageSummary!.clean == null ? tr('正在检查…', 'Checking…')
    : usage.clean ? `${tr('可清理', 'Cleanable')} <strong class="usage-total">${fmtBytes(usage.clean)}</strong>`
    : tr('暂无可清理项', 'Nothing to clean');
  const totals = [
    `${tr('当前占用', 'On disk')} <strong>${fmtBytes(usage.current)}</strong>`,
    clean,
  ];
  if (ui.usageGroup && ui.selectedConvId && ui.usageGroup.key !== 'shared') {
    const added = ui.usageGroup.added == null ? tr('未记录', 'No data') : fmtBytes(ui.usageGroup.added);
    const partial = ui.usageGroup.added != null && ui.usageGroup.partial ? tr('（部分）', ' (partial)') : '';
    totals.unshift(`${tr('累计新增', 'Total added')} <strong>${added}</strong>${partial}`);
  }
  return totals.map(t => `<span>${t}</span>`).join(' ');
}

function agentBadge(agent: string) {
  return `<span class="usage-agent-name">${esc(agentName(agent, tr('未知来源', 'Unknown agent')))}</span>`;
}

function usageLabel(label: string, value: string, cls = '') {
  return `<span class="usage-bytes ${cls}"><small>${esc(label)}</small>${value}</span>`;
}

function growthLabel(usage: UsageGroup) {
  if (usage.added == null) return `<span class="usage-unknown">${tr('未记录', 'No data')}</span>`;
  return fmtBytes(usage.added) + (usage.partial ? `<em>${tr('部分记录', 'Partial')}</em>` : '');
}

function usageHead(headings: string[]) {
  return `<div class="usage-line usage-head">${headings.map(h => `<span>${esc(h)}</span>`).join('')}</div>`;
}

function lastSessionTime(row: UsageGroup, times?: Record<string, string>) {
  const last = times ? times[row.project] : latestActivity(row.sessions);
  if (!last) return '';
  const date = shortDateTime(last);
  const title = tr(`最近会话活动 ${date}`, `Last session activity ${date}`);
  return `<time datetime="${esc(last)}" title="${esc(title)}">${esc(relativeTime(last))}</time>`;
}

function renderUsageSummary(st: LiveState, list: SessionListing) {
  const { rows, clean } = ui.usageSummary!;
  const projects = rows.filter(r => r.key !== 'shared');
  const shared = rows.find(r => r.key === 'shared');
  const peak = Math.max(1, ...projects.map(r => r.current));
  const headings = [tr('项目', 'Project'), tr('使用过的 Agent', 'Agents'), tr('磁盘占用', 'On disk'),
    tr('清理建议', 'Cleanup')];
  const waitingForCodex = st.settings?.session_enabled !== false &&
    agentStatsOf(st).real.some(a => a.id === 'codex' && a.hook_configured) &&
    !st.recorded_agents?.includes('codex') && !st.sessions.some(s => s.agent === 'codex');
  const items = projects.map(row => {
    const name = list.projects.get(row.project)?.name || row.project;
    const group = esc(row.key);
    const agents = [...row.agents].sort().map(agent => {
      const label = agentName(agent, tr('未知来源', 'Unknown agent'));
      const title = tr(`查看 ${name} 的 ${label} 会话`, `View ${label} sessions in ${name}`);
      return `<button class="usage-agent-name" data-action="usage-open" data-group="${group}" data-agent="${esc(agent)}"
        title="${esc(title)}" aria-label="${esc(title)}">${esc(label)}</button>`;
    }).join('');
    const width = row.current ? Math.max(2, row.current / peak * 100) : 0;
    const reasons = new Set([...row.exclusivePaths, ...row.sharedPaths].map(path => ui.fileState(row, path)));
    const reason = !row.current ? 'removed' : clean == null ? 'checking'
      : reasons.size === 1 ? [...reasons][0] : reasons.has('running') ? 'running' : 'unverified';
    const review = tr(`预览 ${name} 的 ${row.cleanPaths.size} 个清理项`, `Review ${row.cleanPaths.size} items in ${name}`);
    const n = row.sessions.length;
    const last = lastSessionTime(row, st.last_session_at);
    return `<div class="usage-line usage-item project-entry" data-ui-key="usage:${group}">
      <button class="usage-project" data-action="usage-open" data-group="${group}" title="${esc(row.project)}">
        ${icons.folder(19)}<span><strong dir="auto">${esc(name)}</strong>
        <small>${tr(`${n} 条会话`, `${n} session${n === 1 ? '' : 's'}`)}${last ? tr(' · 最近活动 ', ' · Active ') + last : ''}</small></span>
      </button>
      <span class="usage-agent">${agents}</span>
      <span class="usage-bytes usage-current"><small>${headings[2]}</small>
        <span class="usage-meter" aria-hidden="true"><i style="width:${width}%"></i></span>
        <span>${fmtBytes(row.current)}</span>
      </span>
      <span class="project-advice">${row.clean && clean != null
        ? `<button class="btn btn-ok btn-xs" data-action="project-preview" data-group="${group}" ${ui.busyKey ? 'disabled' : ''}
            aria-label="${esc(review)}" title="${esc(review)}">${tr('预览', 'Review')} ${fmtBytes(row.clean)}</button>`
        : stateBadge(reason)}</span>
      ${icons.chevronRight(15)}
    </div>`;
  }).join('');
  const subbar = `<div class="session-filters usage-filters">
    ${renderProjectPicker(list)}${renderAgentPicker(st, list)}
    ${ui.selectedProjects.size || ui.selectedAgent ? `<button class="btn btn-xs btn-ghost" data-action="reset-sessions">${icons.x(12)}${tr('清除筛选', 'Clear filters')}</button>` : ''}
    ${renderProjectAI()}
  </div>`;
  const body = `<div class="usage-table project-space">
    ${usageHead(headings)}
    ${items || `<div class="empty"><div class="empty-title">${tr('没有匹配的项目', 'No matching projects')}</div>
      <button class="btn" data-action="reset-sessions">${tr('重置筛选', 'Reset filters')}</button></div>`}
    ${shared ? `<button class="usage-cross" data-action="usage-open" data-group="shared">
      ${icons.layers(16)}<strong>${tr('跨项目共用', 'Shared across projects')}</strong>
      <span>${fmtBytes(shared.shared)}</span>
      <span class="usage-cross-clean">${clean != null && shared.clean ? tr('可清理 ', 'Cleanable ') + fmtBytes(shared.clean) : ''}</span>${icons.chevronRight(14)}
    </button>` : ''}
    <div class="usage-note">
      ${st.settings?.session_enabled === false
        ? `<p class="tracking-status">${tr('会话追踪已关闭，目前只显示历史记录。', 'Tracking is off. Only saved sessions are shown.')}</p>`
        : waitingForCodex ? `<p class="tracking-status">${tr('Codex 已配置，尚未收到会话。请在 Codex 的 Hooks 中确认信任，再开一个新对话。', 'Codex is configured, but no session has been recorded. Trust DevReaper in Codex Hooks and start a new chat.')}</p>` : ''}
      <p>${tr('点击项目看文件，点击 Agent 看会话。同一目录只统计一次。', 'Select a project for files or an agent for sessions. Each folder counts once.')}</p>
      ${shared ? `<p>${tr('跨项目共用的文件在各项目中展示，顶部合计只算一次。请在「跨项目共用」中统一清理。', 'Files shared across projects count once in the total. Manage their cleanup under Shared across projects.')}</p>` : ''}
    </div>
  </div>`;
  return { subbar, batch: `<div class="usage-mobile-totals">${usageTotals()}</div>`, body };
}

export function breadcrumb(title: string, icon: string, row?: UsageGroup) {
  const parent = row ? title : tr('设置', 'Settings');
  const current = row ? usageTitle(row) : title;
  const back = row ? tr('返回项目列表', 'Back to projects') : tr('返回设置', 'Back to settings');
  const action = row ? 'data-action="usage-back"' : 'data-action="switch-view" data-view="settings"';
  return `<nav class="ws-breadcrumb" aria-label="${tr('面包屑', 'Breadcrumb')}">
    <button class="crumb-back" ${action} title="${back}">
      <span class="ws-icon t-accent">${row ? icon : icons.settings(14)}</span>${esc(parent)}
    </button>
    ${icons.chevronRight(14)}
    <h1 class="ws-title crumb-title" aria-current="page" title="${esc(row?.project || current)}" dir="auto">${esc(current)}</h1>
  </nav>`;
}

function projectNavigation(row: UsageGroup) {
  if (row.key === 'shared') return `<div class="project-nav">${renderProjectAI()}</div>`;
  const tab = (id: ProjectTab, label: string, count?: number) =>
    `<button class="project-tab" data-action="project-tab" data-tab="${id}" aria-pressed="${ui.projectTab === id}">
      ${esc(label)}${count == null ? '' : `<span>${count}</span>`}
    </button>`;
  return `<div class="project-nav">
    <div class="project-tabs" role="group" aria-label="${tr('项目详情', 'Project details')}">
      ${tab('files', tr('空间明细', 'Files'))}
      ${tab('agents', tr('Agent 统计', 'Agents'), new Set(row.sessions.map(s => s.agent || 'unknown')).size)}
      ${tab('history', tr('会话记录', 'Sessions'), row.sessions.length)}
      <button class="project-tab" data-action="switch-view" data-view="ports" data-filter="${esc(row.key)}"
        title="${tr('查看这个项目的监听端口', 'View listening ports in this project')}">${icons.ports(13)}${tr('端口', 'Ports')}</button>
    </div>
    ${renderProjectAI()}
  </div>`;
}

function renderAgentStats(row: UsageGroup) {
  const labels = ['Agent', tr('会话', 'Sessions'), tr('累计新增', 'Total added'), tr('独占空间', 'Exclusive'), tr('共用空间', 'Shared')];
  const stats = summarizeAgents(row, ui.usageSummary!.owners);
  const items = stats.map(({agent, usage}) => `<button class="usage-line usage-item" data-action="agent-history"
      data-agent="${esc(agent)}" data-ui-key="agent-usage:${esc(agent)}">
    <span class="usage-agent">${agentBadge(agent)}</span>
    ${usageLabel(labels[1], String(usage.sessions.length), 'usage-count')}
    ${usageLabel(labels[2], growthLabel(usage))}
    ${usageLabel(labels[3], fmtBytes(usage.exclusive))}
    ${usageLabel(labels[4], fmtBytes(usage.shared), 'usage-shared')}
    ${icons.chevronRight(15)}
  </button>`).join('');
  return `<div class="usage-table agent-space">
    ${usageHead(labels)}${items}
    <div class="usage-note">
      <p>${tr('累计新增包含已清理的文件。多个 Agent 或项目用过的文件计入共用空间，合计只算一次。', 'Total added includes removed files. Files used by multiple agents or projects count once in the total.')}</p>
    </div>
  </div>`;
}

function renderProjectHistory(row: UsageGroup) {
  const labels = [tr('最近活动', 'Last activity'), 'Agent', tr('会话 ID', 'Session ID'),
    tr('累计新增', 'Total added'), tr('当前占用', 'On disk')];
  const query = ui.searchQuery.trim().toLowerCase();
  const sessions = row.sessions.filter(s => (!ui.historyAgent || ui.historyAgent === (s.agent || 'unknown'))
    && (!query || [s.conversation_id, sessionAgent(s), ...s.envs.map(e => e.path), ...s.temps.map(t => t.path)]
      .some(value => value.toLowerCase().includes(query))))
    .sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at));
  const items = sessions.map(s => {
    const usage = conversationUsage(row, s);
    return `<button class="usage-line usage-item" data-action="choose-session" data-conversation="${esc(s.conversation_id)}"
        data-ui-key="project-session:${esc(s.conversation_id)}" title="${esc(s.conversation_id)}">
      <span class="usage-date">${icons.clock(14)}${esc(shortDateTime(s.updated_at))}</span>
      <span class="usage-agent">${agentBadge(s.agent || 'unknown')}</span>
      <span class="usage-id" dir="ltr">${esc(s.conversation_id.slice(0, 12))}</span>
      ${usageLabel(labels[3], growthLabel(usage))}
      ${usageLabel(labels[4], fmtBytes(usage.current))}
      ${icons.chevronRight(15)}
    </button>`;
  }).join('');
  return `<div class="usage-table project-history">
    ${usageHead(labels)}
    ${items || `<div class="empty"><div class="empty-title">${tr('没有匹配的会话', 'No matching sessions')}</div></div>`}
    <div class="usage-note">${tr('点击会话查看关联文件和已清理的记录。当前占用包含会话用过的完整目录，多个会话可能使用同一目录。', 'Select a session to view its files, including removed items. On-disk usage includes whole directories that may appear in several sessions.')}</div>
  </div>`;
}

function renderSessionFilters(list: SessionListing) {
  const row = ui.usageGroup!;
  const nav = projectNavigation(row);
  if (ui.projectTab === 'agents') return nav;
  if (ui.projectTab === 'history') {
    const choice = (agent: string, label: string) => `<button class="filter-btn ${ui.historyAgent === agent ? 'active' : ''}"
      data-action="agent-history" data-agent="${esc(agent)}" aria-pressed="${ui.historyAgent === agent}">${esc(label)}</button>`;
    return nav + `<div class="subbar session-tools">
      <div class="filter-group">${choice('', tr('全部会话', 'All sessions'))}
        ${[...row.agents].sort().map(a => choice(a, agentName(a, tr('未知来源', 'Unknown agent')))).join('')}
      </div>${renderSearchBox(tr('搜索会话 ID、Agent 或路径', 'Find session, agent or path'))}
    </div>`;
  }
  const selected = list.current;
  const kind = (id: string, label: string, count?: number) =>
    `<button class="filter-btn ${ui.filterMode === id ? 'active' : ''}" data-action="set-filter" data-filter="${id}" aria-pressed="${ui.filterMode === id}">
      ${esc(label)}${count == null ? '' : `<span class="filter-count">${count}</span>`}</button>`;
  const shared = row.key === 'shared';
  const selection = selected ? `<div class="session-scope">
    ${agentBadge(selected.agent || 'unknown')}<span>${esc(shortDateTime(selected.updated_at))}</span>
    <code title="${esc(selected.conversation_id)}">${esc(selected.conversation_id.slice(0, 12))}</code>
    <button class="btn btn-xs" data-action="project-tab" data-tab="files">${tr('查看全部', 'View all')}${icons.x(12)}</button>
  </div>` : '';
  return nav + selection + `<div class="subbar session-tools">
    <div class="filter-group">
      ${selected ? kind('recorded', tr('会话文件', 'Session files')) : ''}
      ${kind('current', tr('当前占用', 'On disk'), row.exclusivePaths.size + row.sharedPaths.size)}
      ${row.cleanPaths.size || ui.filterMode === 'clean' ? kind('clean', tr('可清理', 'Cleanable'), row.cleanPaths.size) : ''}
      ${!shared && row.sharedPaths.size ? kind('shared', tr('跨项目共用', 'Shared'), row.sharedPaths.size) : ''}
      ${!shared ? kind('all', tr('全部关联', 'All linked')) : ''}
      ${ui.filterMode === 'all' ? `<button class="btn btn-xs" data-action="toggle-hide-cleaned" aria-pressed="${!ui.hideCleaned}">
        ${ui.hideCleaned ? icons.eye(12) : icons.eyeOff(12)}
        ${ui.hideCleaned ? tr('显示已清理', 'Show removed') : tr('隐藏已清理', 'Hide removed')}
      </button>` : ''}
    </div>
    ${renderSearchBox(tr('搜索文件或路径', 'Find file or path'))}
  </div>`;
}

export function renderSessionsView(st: LiveState, list: SessionListing): { subbar: string; batch: string; body: string } {
  const count = usageProjectCount(st);
  const setup = `<div class="project-nav">${renderProjectAI()}</div>`;
  if ((count || (st.usage_project_count == null && st.session_count)) && !st.sessions.length) {
    return {
      subbar: setup,
      batch: '',
      body: `<div class="empty" role="status">
        <div class="empty-title">${esc(loadingLine('sessions', visit, currentLang()))}</div>
        <div class="boot-bar"><div class="boot-bar-fill"></div></div>
        <div class="empty-desc">${esc(tr(
          '正在核对各项目的开发环境、构建产物和临时文件。',
          'Checking environments, builds and temporary files by project.',
        ))}</div>
      </div>`,
    };
  }
  if (!st.sessions.length && !st.session_count) {
    return {
      subbar: setup, batch: '',
      body: `<div class="empty">
        <div class="empty-badge t-accent">${icons.terminal(18)}</div>
        <div class="empty-title">${tr('还没有追踪到项目', 'No projects tracked yet')}</div>
        <div class="empty-desc">${tr(
          '在「AI 接入」里开启会话追踪，再新建一次对话。执行构建或安装依赖后，就能在这里查看磁盘占用。',
          'Enable session tracking in AI setup and start a new chat. Build a project or install dependencies to see disk usage here.',
        )}</div>
      </div>`,
    };
  }

  if (!ui.usageSummary!.usageSessions.length) {
    return {
      subbar: setup, batch: '',
      body: `<div class="empty">
        <div class="empty-badge t-accent">${icons.terminal(18)}</div>
        <div class="empty-title">${tr('暂无磁盘占用或累计新增', 'No disk usage or growth yet')}</div>
        <div class="empty-desc">${tr('项目有实际占用或累计新增时，就会显示在这里。', 'Projects appear here when they have disk usage or recorded growth.')}</div>
      </div>`,
    };
  }
  if (!ui.usageGroup) return renderUsageSummary(st, list);
  const subbar = renderSessionFilters(list);
  const batch = '';
  if (ui.projectTab === 'agents') return { subbar, batch, body: renderAgentStats(ui.usageGroup) };
  if (ui.projectTab === 'history') return { subbar, batch, body: renderProjectHistory(ui.usageGroup) };
  const { envs, temps } = list;
  const maxEnv = envs.reduce((m, x) => Math.max(m, x.size_bytes), 0);
  const maxTmp = temps.reduce((m, x) => Math.max(m, x.size_bytes), 0);

  const envRows = (items: LinkedEnv[]) => items.map((e) => {
      const key = `senv:${e.path}`;
      const isSel = ui.selectedKey === key;
      const reason = linkedState(e);
      const isBusy =
        ui.busyKey === `p:${e.path}` || ui.busyKey === `qe:${e.path}` || ui.busyKey === `pe:${e.path}`;
      const tier = sizeTier(e.size_bytes);

      return `<div class="grid-row cols-4 ${e.exists ? '' : 'gone'} ${isSel ? 'selected' : ''}" data-row-key="${esc(key)}">
        <div>
          <div class="cell-primary">
            <div class="cell-name-row">
              <span class="cell-name">${esc(e.name)}</span>
              <span class="mobile-status">${stateBadge(reason)}</span>
              <span class="cell-kind ${kindChipClass(e.kind)}">${esc(e.kind)}</span>
              ${e.protected ? `<span class="shield-inline" title="${esc(tr('白名单保护', 'Protected'))}">${icons.shieldCheck(12)}</span>` : ''}
            </div>
            ${renderSessionOwner(e.links, e.path)}
            <div class="cell-sub" title="${esc(e.path)}">${esc(e.short_path)}</div>
          </div>
        </div>
        <div class="col-status">
          ${stateBadge(reason)}
        </div>
        <div class="col-num">
          <div class="size-cell">
            <span class="size-num ${tier}">${e.exists ? fmtBytes(e.size_bytes) : esc(tr('已移除', 'Removed'))}</span>
            ${e.exists ? `<div class="size-track"><div class="size-fill ${tier}" style="width:${sizeSharePct(e.size_bytes, maxEnv)}%"></div></div>` : ''}
          </div>
        </div>
        <div class="col-act">
          ${
            !e.exists
              ? ''
              : `<div class="row-acts">
                  <button class="icon-btn" title="${esc(tr('定位', 'Reveal'))}" data-action="reveal" data-path="${esc(e.path)}">${icons.folderOpen(13)}</button>
                  <button class="icon-btn ${e.protected ? 'active-ok' : ''}" ${isBusy ? 'disabled' : ''} title="${esc(e.protected ? tr('移出保护', 'Unprotect') : tr('加入保护', 'Protect'))}" data-action="protect-env" data-path="${esc(e.path)}">${e.protected ? icons.shieldCheck(13) : icons.shield(13)}</button>
                  ${reason === 'eligible' ? `<button class="btn btn-xs btn-ok" ${isBusy ? 'disabled' : ''} data-action="ask-q-env" data-row-key="${esc(key)}" data-path="${esc(e.path)}" data-name="${esc(e.name)}" data-size="${e.size_bytes}">${esc(tr('隔离', 'Vault'))}</button>` : ''}
                </div>`
          }
        </div>
      </div>${isSel ? `<div class="inline-detail">${renderLinkedInspector(e, true)}</div>` : ''}`;
    })
    .join('');

  const tmpRows = temps
    .map((t) => {
      const key = `stmp:${t.path}`;
      const isSel = ui.selectedKey === key;
      const reason = linkedState(t);
      const isBusy =
        ui.busyKey === `q:${t.path}` || ui.busyKey === `pt:${t.path}` || ui.busyKey === `p:${t.name}`;
      const tier = sizeTier(t.size_bytes);

      return `<div class="grid-row cols-4 ${t.exists ? '' : 'gone'} ${isSel ? 'selected' : ''}" data-row-key="${esc(key)}">
        <div>
          <div class="cell-primary">
            <div class="cell-name-row">
              <span class="cell-name">${esc(t.name)}</span>
              <span class="mobile-status">${stateBadge(reason)}</span>
              ${t.protected ? icons.shieldCheck(12) : ''}
            </div>
            ${renderSessionOwner(t.links, t.path)}
            <div class="cell-sub" title="${esc(t.path)}">${esc(t.path)}</div>
          </div>
        </div>
        <div class="col-status">
          ${stateBadge(reason)}
        </div>
        <div class="col-num">
          <div class="size-cell">
            <span class="size-num ${tier}">${t.exists ? fmtBytes(t.size_bytes) : esc(tr('已清理', 'Cleaned'))}</span>
            ${t.exists ? `<div class="size-track"><div class="size-fill ${tier}" style="width:${sizeSharePct(t.size_bytes, maxTmp)}%"></div></div>` : ''}
          </div>
        </div>
        <div class="col-act">
          ${
            !t.exists
              ? ''
              : `<div class="row-acts">
                  ${ui.canSendMessage ? `<button class="icon-btn" title="${esc(tr('让 Agent 归档', 'Archive via Agent'))}" data-action="archive" data-path="${esc(t.path)}">${icons.archive(13)}</button>` : ''}
                  <button class="icon-btn" title="${esc(tr('定位', 'Reveal'))}" data-action="reveal" data-path="${esc(t.path)}">${icons.folderOpen(13)}</button>
                  <button class="icon-btn ${t.protected ? 'active-ok' : ''}" ${isBusy ? 'disabled' : ''} title="${esc(t.protected ? tr('移出保护', 'Unprotect') : tr('加入保护', 'Protect'))}" data-action="protect-tmp" data-pattern="${esc(t.name)}">${t.protected ? icons.shieldCheck(13) : icons.shield(13)}</button>
                  ${reason === 'eligible' ? `<button class="btn btn-xs btn-ok" ${isBusy ? 'disabled' : ''} data-action="ask-q-tmp" data-row-key="${esc(key)}" data-path="${esc(t.path)}" data-name="${esc(t.name)}" data-size="${t.size_bytes}">${esc(tr('隔离', 'Vault'))}</button>` : ''}
                </div>`
          }
        </div>
      </div>${isSel ? `<div class="inline-detail">${renderLinkedInspector(t, true)}</div>` : ''}`;
    })
    .join('');

  const section = (title: string, icon: string, rows: string, count: number, bytes: number) =>
    !count ? '' : `<div class="section-subhead">
      <span class="sec-head-left">${icon}${esc(title)}</span>
      <span class="sec-head-meta">
        <span class="sec-head-count">${count} ${tr('项', 'items')}</span>
        <span class="sec-head-size">${fmtBytes(bytes)}</span>
      </span>
    </div><div class="grid-table">${rows}</div>`;
  const sharedRow = ui.usageGroup.key === 'shared';
  const sharedLink = !sharedRow && ui.usageGroup.sharedPaths.size && (ui.filterMode === 'shared' || ui.filterMode === 'clean' && !envs.length && !temps.length && !ui.searchQuery.trim())
    ? `<button class="btn btn-xs" data-action="usage-open" data-group="shared">${tr('管理跨项目共用文件', 'Manage shared files')}${icons.chevronRight(12)}</button>`
    : '';
  const hint = sharedRow
    ? tr('这些文件被多个项目使用。清理前请确认所有相关项目都已停用。', 'These files belong to multiple projects. Check all of them before cleaning.')
    : ui.filterMode === 'shared'
    ? tr('这些文件还被其他项目使用，需在「跨项目共用」中统一清理。', 'Other projects use these files. Manage them under Shared across projects.')
    : ui.filterMode === 'all'
    ? tr('这里也列出仅检测到或推测关联的文件，这些文件不计入项目占用。', 'Detected or inferred links are shown here and excluded from project totals.')
    : ui.filterMode === 'recorded'
    ? tr('列出这条会话确认用过或新建的文件，已移除的文件不占用空间。', 'Files used or created in this session. Removed files no longer count toward disk usage.')
    : ui.filterMode === 'clean'
    ? tr('只列出通过安全检查的项目文件。隔离会移走整个文件或目录。', 'Only eligible files are shown. Quarantine moves an entire file or directory.')
    : '';
  const builds = envs.filter(isBuildOutput);
  const environments = envs.filter(e => !isBuildOutput(e));
  const viewAll = `<button class="btn" data-action="project-tab" data-tab="files">${tr('查看全部明细', 'View all files')}</button>`;
  const noUsage = !ui.usageGroup.current && !ui.searchQuery.trim();
  const emptyTitle = ui.searchQuery.trim() ? tr('没有匹配的文件', 'No matching files')
    : ui.filterMode === 'clean' ? (ui.usageSummary!.clean == null ? tr('正在检查可清理空间…', 'Checking eligibility…') : tr('暂无可清理的文件', 'No cleanable files'))
    : noUsage ? tr('当前占用为 0 B', 'No space currently in use') : tr('没有符合条件的文件', 'No matching files');
  const body = envs.length || temps.length ? `
    ${hint || sharedLink ? `<div class="session-hint">${hint} ${sharedLink}</div>` : ''}
    ${section(tr('开发环境', 'Environments'), icons.box(13), envRows(environments), environments.length, sumBytes(environments.filter(e => e.exists)))}
    ${section(tr('构建产物', 'Build outputs'), icons.layers(13), envRows(builds), builds.length, sumBytes(builds.filter(e => e.exists)))}
    ${section(tr('临时文件', 'Temp files'), icons.folder(13), tmpRows, temps.length, list.tempBytes)}
  ` : `<div class="empty">
    <div class="empty-title">${emptyTitle}</div>
    ${noUsage && ui.usageGroup.added ? `<div class="empty-desc">${tr('清理后仍保留累计新增，可在会话记录中查看。', 'Total added is preserved after cleanup. See the session history.')}</div>` : ''}
    <div class="empty-acts">
      ${sharedLink}
      ${ui.filterMode !== 'current' || ui.searchQuery.trim() || ui.selectedConvId ? viewAll : ''}
      ${noUsage && !sharedRow ? `<button class="btn" data-action="project-tab" data-tab="history">${tr('查看会话记录', 'View sessions')}</button>` : ''}
    </div>
  </div>`;
  return { subbar, batch, body };
}
