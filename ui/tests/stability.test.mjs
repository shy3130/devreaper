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
