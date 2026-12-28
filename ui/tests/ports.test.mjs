import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.window = { __DEVREAPER_WEB__: { mode: 'web', token: 'private-fixture' } };
const { ui, transport } = await import('../src/console/store.ts');
const { mainViews, shortcutViews } = await import('../src/console/types.ts');
const { askStopPort, confirmStopPort, openPort } = await import('../src/actions/ports.ts');
const { copyText } = await import('../src/actions/agents.ts');
const { renderConfirmModal } = await import('../src/views/confirmation.ts');
const { refreshNow } = await import('../src/console/refresh.ts');
const { visibleRowKeys } = await import('../src/console/selectors.ts');
const { portSummary, renderPortsView } = await import('../src/views/ports.ts');
globalThis.document = { getElementById: () => null };

const web = {
  port: 5173, pid: 1281, open_started_at: 150, addresses: ['0.0.0.0', '::'], process: 'node',
  project: '/src/atlas', cwd: '/src/atlas/frontend',
};
const api = { ...web, port: 8100, pid: 521, open_started_at: 610, process: 'Python', cwd: '/src/atlas/backend', addresses: ['::1'] };
const other = { ...web, project: null, cwd: null, pid: null, process: null, addresses: ['192.168.1.2'], port: 5001 };
const machine = { ports: [web, api, other], sessions: [], disks: [], quarantine_items: [] };

test.beforeEach(() => {
  Object.assign(ui, {
    activeView: 'ports', machine, live: machine, filterMode: 'all', searchQuery: '',
    configLangPref: 'en', manualTheme: null, selectedDiskKey: 'all', pendingAction: null, busyKey: null,
  });
});

test('ports preserve the numbered shortcuts and never inherit archive or cleanup rows', () => {
  assert.deepEqual(mainViews.slice(-4), ['vault', 'ports', 'worktrees', 'storage']);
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
  assert.match(body, /<a class="port-number port-link mono" href="\/api\/open-port\?port=5173&amp;pid=1281&amp;address=0\.0\.0\.0&amp;started_at=150&amp;locale=en" target="_blank" rel="noopener noreferrer"/);
  assert.match(body, /<a class="port-open" href="\/api\/open-port\?port=5173&amp;pid=1281&amp;address=0\.0\.0\.0&amp;started_at=150&amp;locale=en" target="_blank" rel="noopener noreferrer"/);
  assert.match(body, /<a class="port-number port-link mono" href="\/api\/open-port\?port=8100&amp;pid=521&amp;address=::1&amp;started_at=610&amp;locale=en"/);
  assert.match(body, /<strong class="port-number mono">:5001<\/strong>/);
  assert.match(body, /data-address="192\.168\.1\.2:5001"/);
  assert.doesNotMatch(body, /href="http:\/\/192|0\.0\.0\.0:5173|<img|<script>|private-fixture/);
  assert.match(body, /&lt;img/);
});

test('unidentified listeners keep the copy button without an unverified link', () => {
  for (const row of [{ ...web, pid: null }, { ...web, open_started_at: undefined }]) {
    const { body } = renderPortsView({ ports: [row] });
    assert.match(body, /data-action="copy-address" data-address="http:\/\/localhost:5173"/);
    assert.doesNotMatch(body, /port-link|port-open|open-port/);
  }
});

test('a web console on localhost never redirects to another localhost port', () => {
  const original = window.location;
  window.location = { hostname: 'localhost' };
  try {
    const { body } = renderPortsView({ ports: [web, { ...web, port: 5174, addresses: ['127.0.0.1'] }] });
    assert.match(body, /port=5173&amp;pid=1281&amp;address=::&amp;started_at=150/);
    assert.match(body, /data-address="http:\/\/\[::1\]:5173"/);
    assert.match(body, /data-address="127.0.0.1:5174"/);
    assert.doesNotMatch(body, /localhost:|open-port\?port=5174/);
  } finally {
    window.location = original;
  }
});

test('non-web shells expose clickable ports and HTTP buttons even when hosted on localhost', () => {
  const originalShell = Object.getOwnPropertyDescriptor(transport, 'shell');
  const originalLocation = window.location;
  Object.defineProperty(transport, 'shell', { value: 'mcp', configurable: true });
  window.location = { hostname: 'localhost' };
  try {
    const { body } = renderPortsView({ ports: [web, api, other] });
    assert.match(body, /<button type="button" class="port-number port-link mono" data-action="open-port"\s+data-port="5173" data-pid="1281" data-address="0\.0\.0\.0" data-started="150"/);
    assert.match(body, /<button type="button" class="port-open" data-action="open-port"\s+data-port="5173" data-pid="1281" data-address="0\.0\.0\.0" data-started="150"/);
    assert.match(body, /data-port="8100" data-pid="521" data-address="::1" data-started="610"/);
    assert.match(body, /<strong class="port-number mono">:5001<\/strong>/);
    assert.doesNotMatch(body, /data-port="5001"/);
  } finally {
    if (originalShell) Object.defineProperty(transport, 'shell', originalShell);
    window.location = originalLocation;
  }
});

test('openPort calls open_local_port and falls back to host openLink only when requested', async () => {
  const originalCall = transport.callTool;
  const originalOpenLink = transport.openLink;
  window.setTimeout = () => 1;
  window.clearTimeout = () => {};
  const calls = [];
  const hostLinks = [];
  try {
    transport.openLink = async (url) => {
      hostLinks.push(url);
      return true;
    };
    transport.callTool = async (name, args) => {
      calls.push([name, args]);
      if (args.port === 5173) return { ok: true, url: 'http://localhost:5173', message: 'Opened http://localhost:5173 in browser' };
      if (args.port === 8100) return { ok: false, url: 'http://[::1]:8100', fallback_host: true, message: 'No display' };
      assert.fail('Unexpected port');
    };

    await openPort(1281, 5173, 150, '0.0.0.0');
    assert.deepEqual(calls[0], ['open_local_port', { port: 5173, pid: 1281, address: '0.0.0.0', started_at: 150, locale: 'en' }]);
    assert.deepEqual(hostLinks, []);
    assert.equal(Boolean(ui.toast?.isErr), false);

    await openPort(521, 8100, 610, '::1');
    assert.deepEqual(calls[1], ['open_local_port', { port: 8100, pid: 521, address: '::1', started_at: 610, locale: 'en' }]);
    assert.deepEqual(hostLinks, ['http://[::1]:8100']);
    assert.equal(Boolean(ui.toast?.isErr), false);

    await openPort(521, 8100, 611, '::1');
    await openPort(521, 8100, 610, '0.0.0.0');
    assert.equal(calls.length, 2);
    transport.callTool = async () => { throw new Error('Port :8100 is not listening locally.'); };
    await openPort(521, 8100, 610, '::1');
    assert.match(ui.toast?.text ?? '', /not listening/);
    transport.callTool = async () => { throw new Error('Unknown tool'); };
    await openPort(521, 8100, 610, '::1');
    assert.match(ui.toast?.text ?? '', /Unknown tool/);
    transport.callTool = async () => ({ ok: false, url: 'http://[::1]:8100' });
    await openPort(521, 8100, 610, '::1');
    transport.callTool = async () => ({ ok: false, fallback_host: true, url: 'http://localhost:8100' });
    await openPort(521, 8100, 610, '::1');
    transport.callTool = async () => {
      ui.live = { ...machine, ports: [{ ...api, open_started_at: 611 }] };
      return { ok: false, fallback_host: true, url: 'http://[::1]:8100', message: 'No display' };
    };
    await openPort(521, 8100, 610, '::1');
    assert.deepEqual(hostLinks, ['http://[::1]:8100']);
    assert.equal(ui.toast?.isErr, true);
    assert.match(ui.toast?.text ?? '', /No display/);
  } finally {
    transport.callTool = originalCall;
    transport.openLink = originalOpenLink;
  }
});

test('copyText falls back to execCommand when navigator.clipboard.writeText rejects', async () => {
  const originalNavigator = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  const originalDocument = globalThis.document;
  window.setTimeout = () => 1;
  window.clearTimeout = () => {};
  let copiedValue = '';
  let removed = false;
  try {
    Object.defineProperty(globalThis, 'navigator', {
      value: {
        clipboard: {
          writeText: async () => {
            throw new Error('Permissions policy blocked clipboard-write');
          },
        },
      },
      configurable: true,
    });
    globalThis.document = {
      getElementById: () => null,
      activeElement: null,
      createElement: () => ({
        value: '',
        style: {},
        setAttribute: () => {},
        focus: () => {},
        select() { copiedValue = this.value; },
        setSelectionRange: () => {},
        remove: () => { removed = true; },
      }),
      body: { appendChild: () => {}, removeChild: () => { removed = true; } },
      execCommand: (cmd) => cmd === 'copy',
    };

    await copyText('http://localhost:3011', 'address');
    assert.equal(copiedValue, 'http://localhost:3011');
    assert.equal(removed, true);
    assert.equal(ui.copiedPath, 'http://localhost:3011');
    assert.equal(Boolean(ui.toast?.isErr), false);
    assert.equal(ui.toast?.text, 'Address copied');
  } finally {
    if (originalNavigator) Object.defineProperty(globalThis, 'navigator', originalNavigator);
    globalThis.document = originalDocument;
  }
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
