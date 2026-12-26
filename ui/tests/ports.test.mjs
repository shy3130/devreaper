import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.window = { __DEVREAPER_WEB__: { mode: 'web', token: 'private-fixture' } };
const { ui, transport } = await import('../src/console/store.ts');
const { mainViews, shortcutViews } = await import('../src/console/types.ts');
const { askStopPort, confirmStopPort } = await import('../src/actions/ports.ts');
const { renderConfirmModal } = await import('../src/views/confirmation.ts');
const { refreshNow } = await import('../src/console/refresh.ts');
const { visibleRowKeys } = await import('../src/console/selectors.ts');
const { portSummary, renderPortsView } = await import('../src/views/ports.ts');
globalThis.document = { getElementById: () => null };

const web = {
  port: 5173, pid: 1281, addresses: ['0.0.0.0', '::'], process: 'node',
  project: '/src/atlas', cwd: '/src/atlas/frontend',
};
const api = { ...web, port: 8100, pid: 521, process: 'Python', cwd: '/src/atlas/backend', addresses: ['::1'] };
const other = { ...web, project: null, cwd: null, pid: null, process: null, addresses: ['192.168.1.2'], port: 5001 };
const machine = { ports: [web, api, other], sessions: [], disks: [], quarantine_items: [] };

test.beforeEach(() => {
  Object.assign(ui, {
    activeView: 'ports', machine, live: machine, filterMode: 'all', searchQuery: '',
    configLangPref: 'en', manualTheme: null, selectedDiskKey: 'all', pendingAction: null, busyKey: null,
  });
});

test('ports preserve the numbered shortcuts and never inherit archive or cleanup rows', () => {
  assert.deepEqual(mainViews.slice(-2), ['vault', 'ports']);
  assert.deepEqual(shortcutViews, ['overview', 'sessions', 'envs', 'tmp', 'caches', 'vault', 'allowlist', 'archives', 'settings']);
  ui.live = { ...machine, archives: [{ id: 'old' }] };
  assert.deepEqual(visibleRowKeys(), []);
  const { body, batch } = renderPortsView(ui.live);
  assert.equal(batch, '');
  assert.doesNotMatch(body, /purge|quarantine|freeze|kill/);
});

test('only eligible project processes have a stop button', () => {
  const valid = { ...web, stop_started_at: 100 };
  const { body } = renderPortsView({ ports: [valid, api, { ...other, pid: 888, stop_started_at: 200 }] });
  assert.equal((body.match(/data-action="ask-stop-port"/g) ?? []).length, 1);
  assert.match(body, /data-pid="1281" data-port="5173" data-started="100"/);
  assert.doesNotMatch(body, /confirm-stop-port/);
});

test('stop icon keeps a localized tooltip and accessible name, and disables while busy', () => {
  const state = { ports: [{ ...web, stop_started_at: 100 }] };
  const button = () => renderPortsView(state).body.match(/<button[^>]*data-action="ask-stop-port"[^>]*>[\s\S]*?<\/button>/)?.[0];
  for (const [lang, label] of [
    ['zh', '停止监听 5173 的进程（PID 1281）'],
    ['en', 'Stop the process listening on 5173 (PID 1281)'],
  ]) {
    ui.configLangPref = lang;
    const markup = button();
    assert.ok(markup.includes(`title="${label}"`));
    assert.ok(markup.includes(`aria-label="${label}"`));
    assert.match(markup, /aria-haspopup="dialog"/);
    assert.match(markup, /\s*<svg[^>]*aria-hidden="true"[^>]*>.*<rect .*<\/svg>\s*<\/button>$/);
    assert.equal(markup.replace(/<[^>]+>/g, '').trim(), '');
  }
  ui.busyKey = 'port-preview:1281';
  assert.match(button(), /aria-busy="true"[^>]*disabled/);
});

test('stop previews all affected ports, cancel sends nothing and confirm is one-shot', async () => {
  const listener = { ...web, stop_started_at: 400, process: 'node <fixture>' };
  ui.live = ui.machine = { ...machine, ports: [listener] };
  const calls = [];
  const original = transport.callTool;
  window.setTimeout = () => 1;
  window.clearTimeout = () => {};
  try {
    transport.callTool = async (name, args) => {
      if (name === 'get_live_state') return { ...machine, ports: [] };
      assert.equal(name, 'stop_project_port');
      calls.push(args);
      if (args.action === 'preview') return {
        listener, ports: [5173, 8123], shared_ports: [8123], confirmation_id: 'ticket',
      };
      return { ok: true, message: 'sent' };
    };
    await askStopPort(web.pid, web.port, 399);
    assert.equal(calls.length, 0);
    await askStopPort(web.pid, web.port, 400);
    const modal = renderConfirmModal();
    assert.match(modal, /node &lt;fixture&gt;/);
    assert.match(modal, /PID 1281/);
    assert.match(modal, /:5173, :8123/);
    assert.match(modal, /Other processes also listen on :8123/);
    assert.match(modal, /confirm-stop-port/);
    assert.match(modal, />\s*Confirm stop<\/button>/);
    ui.pendingAction = null;
    await confirmStopPort();
    assert.deepEqual(calls.map(c => c.action), ['preview']);
    await askStopPort(web.pid, web.port, 400);
    await Promise.all([confirmStopPort(), confirmStopPort()]);
    assert.deepEqual(calls.map(c => c.action), ['preview', 'preview', 'confirm']);
    assert.deepEqual(calls[2], { action: 'confirm', pid: 1281, port: 5173, started_at: 400, locale: 'en', confirmation_id: 'ticket' });
    assert.equal(ui.pendingAction, null);
    assert.deepEqual(ui.live.ports, []);
  } finally {
    transport.callTool = original;
  }
});

test('filters include the entire project, avoid sibling prefixes, and preserve untracked listeners', () => {
  const state = { ports: [...machine.ports,
    { ...web, port: 9101, pid: 54, cwd: '/src/atlas-other', project: '/src/atlas-other' },
  ] };
  for (const query of ['PYTHON', 'backend', '521', '8100', '[::1]:8100']) {
    ui.searchQuery = query;
    const { body } = renderPortsView(state);
    assert.match(body, /:8100/);
    assert.doesNotMatch(body, /:5173|:5001|:9101/);
  }
  ui.searchQuery = '';
  ui.filterMode = 'project:/src/atlas';
  assert.match(renderPortsView(state).body, /:5173/);
  assert.doesNotMatch(renderPortsView(state).body, /:9101|:5001/);
  ui.filterMode = 'projects';
  assert.doesNotMatch(renderPortsView(state).body, /:5001/);
  ui.filterMode = 'all';
  assert.match(renderPortsView(state).body, /:5001/);
});

test('project links handle macOS temp directory aliases and Windows drive paths', () => {
  ui.machine = { ...machine, guard: { manager: 'launchd' } };
  ui.filterMode = 'project:/var/tmp//demo';
  assert.match(renderPortsView({ ports: [{ ...web, project: '/private/var/tmp/demo' }] }).body, /:5173/);
  ui.machine = machine;
  ui.filterMode = 'project:C:/Code/App';
  assert.match(renderPortsView({ ports: [{ ...web, project: 'c:\\code\\app' }] }).body, /:5173/);
});

test('browser targets are restricted to local addresses and escape process metadata', () => {
  const { body } = renderPortsView({ ports: [
    { ...web, process: '"><img src=x>', cwd: '/src/atlas/<script>' }, api, other,
  ] });
  assert.match(body, /href="http:\/\/localhost:5173" target="_blank" rel="noopener noreferrer"/);
  assert.match(body, /href="http:\/\/\[::1\]:8100"/);
  assert.match(body, /data-address="192\.168\.1\.2:5001"/);
  assert.doesNotMatch(body, /href="http:\/\/192|0\.0\.0\.0:5173|<img|<script>|private-fixture/);
  assert.match(body, /&lt;img/);
});

test('shared ports count once with each PID available, errors and empty results are distinct', () => {
  const state = { ports: [web, { ...web, pid: 572 }] };
  const { subbar, body } = renderPortsView(state);
  assert.match(portSummary(state), /<strong>1<\/strong> port /);
  assert.match(subbar, /All ports<\/span><span class="filter-count">1/);
  assert.match(body, /PID 1281/);
  assert.match(body, /PID 572/);
  assert.match(renderPortsView({}).body, /Reading local/);
  assert.match(renderPortsView({ ports_error: '<failed>' }).body, /&lt;failed&gt;/);
  assert.match(renderPortsView({ ports: [] }).body, /No visible/);
  ui.searchQuery = 'not found';
  assert.match(renderPortsView(state).body, /Show all listeners/);
});

test('only the ports view requests listeners and a failed refresh clears stale URLs', async () => {
  const original = transport.callTool;
  const calls = [];
  try {
    transport.callTool = async (_, args) => {
      calls.push(args.include_ports);
      if (args.include_ports) throw new Error('offline');
      return { ...machine, ports: undefined };
    };
    await refreshNow();
    assert.match(ui.live.ports_error, /offline/);
    assert.doesNotMatch(renderPortsView(ui.live).body, /href=/);
    ui.activeView = 'overview';
    await refreshNow();
    assert.deepEqual(calls, [true, false]);
  } finally {
    transport.callTool = original;
  }
});
