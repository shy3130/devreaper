import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.window = { __DEVREAPER_WEB__: { mode: 'web', token: 'fixture' } };
globalThis.document = { createElement: () => ({}), getElementById: () => null };
const { ui, transport } = await import('../src/console/store.ts');
const { canRunSmartClean } = await import('../src/console/selectors.ts');
const { runQuarantineTemp, runSmartClean } = await import('../src/actions/cleanup.ts');
const { runPurgeQuarantine } = await import('../src/actions/management.ts');

test('busyKey blocks write actions and keeps confirm-smart-clean state consistent', async () => {
  const prev = { busyKey: ui.busyKey, smartClean: ui.smartClean, hostScan: ui.hostScan, pendingAction: ui.pendingAction };
  try {
    ui.hostScan = { tmp_entries: [], envs: [], caches: [] };
    ui.smartClean = {
      candidates: { tmp: [{ path: '/tmp/a' }], envs: [], caches: [] },
      selectedTmp: new Set(['/tmp/a']),
      selectedEnvs: new Set(),
      selectedCaches: new Set(),
      running: false,
    };
    ui.busyKey = null;
    assert.equal(canRunSmartClean(), true);
    ui.busyKey = 'q:other';
    assert.equal(canRunSmartClean(), false);
    const pending = { kind: 'purge-q' };
    ui.pendingAction = pending;
    let calls = 0;
    const origCall = transport.callTool;
    transport.callTool = async () => { calls++; return { ok: true }; };
    try {
      await runQuarantineTemp('/tmp/a');
      await runPurgeQuarantine('id1');
      await runSmartClean();
      assert.equal(calls, 0);
      assert.equal(ui.busyKey, 'q:other');
      assert.equal(ui.pendingAction, pending);
      assert.equal(ui.smartClean.running, false);
    } finally {
      transport.callTool = origCall;
    }
  } finally {
    Object.assign(ui, prev);
  }
});

test('WebTransport uses a 180s timeout for host scans and 30s for mutations', async (t) => {
  const calls = [];
  globalThis.fetch = (url, opts) => new Promise((resolve, reject) => {
    calls.push({ url, opts });
    opts.signal.addEventListener('abort', () => {
      reject(Object.assign(new Error('aborted'), { name: 'AbortError' }));
    });
  });
  t.mock.timers.enable({ apis: ['setTimeout'] });
  try {
    const scanPromise = transport.callTool('get_host_scan', { prefer_snapshot: false });
    const scanAssertion = assert.rejects(scanPromise, /请求超时/);
    t.mock.timers.tick(30_001);
    assert.equal(calls[0].opts.signal.aborted, false, 'host scan must still be pending at 30s');
    t.mock.timers.tick(150_001);
    await scanAssertion;
    assert.equal(calls[0].opts.signal.aborted, true, 'host scan must abort by 180s');

    const mutationPromise = transport.callTool('quarantine_temp', { path: '/tmp/a' });
    const mutAssertion = assert.rejects(mutationPromise, /请求超时/);
    t.mock.timers.tick(30_001);
    await mutAssertion;
    assert.equal(calls[1].opts.signal.aborted, true, 'mutation must abort at 30s');
  } finally {
    t.mock.timers.reset();
    delete globalThis.fetch;
  }
});
