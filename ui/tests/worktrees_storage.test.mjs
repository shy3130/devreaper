import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.window = { __DEVREAPER_WEB__: { mode: 'web', token: 'fixture' } };
globalThis.document = { getElementById: () => null };

const { ui } = await import('../src/console/store.ts');
const { shortcutViews } = await import('../src/console/types.ts');
const { renderStorageView, renderWorktreesView } = await import('../src/views/worktrees.ts');

test.beforeEach(() => {
  Object.assign(ui, {
    activeView: 'worktrees',
    filterMode: 'all',
    searchQuery: '',
    worktrees: null,
    worktreesLoading: false,
    worktreesError: null,
    heavyStorage: null,
    heavyStorageLoading: false,
    heavyStorageError: null,
    heavyStorageDocker: false,
    busyKey: null,
    pendingAction: null,
  });
});

test('worktrees and storage views preserve existing 1-9 numbered shortcuts', () => {
  assert.deepEqual(shortcutViews, [
    'overview', 'sessions', 'envs', 'tmp', 'caches', 'vault', 'allowlist', 'archives', 'settings',
  ]);
});

test('worktrees view separates cleanable and protected items and filters by status', () => {
  ui.worktrees = {
    duration_ms: 42,
    stale_days: 14,
    repo_count: 1,
    worktree_count: 2,
    total_bytes: 50 * 1024 * 1024,
    env_bytes: 20 * 1024 * 1024,
    cleanable_count: 1,
    cleanable_bytes: 30 * 1024 * 1024,
    prunable_count: 0,
    merged_count: 1,
    protected_count: 1,
    worktrees: [
      {
        main_repo: '/src/app', main_repo_short: '~/app', repo_name: 'app', name: 'wt-merged',
        path: '/src/wt-merged', short_path: '~/wt-merged', branch: 'feat/done', detached: false,
        head_sha: 'abc1234', exists: true, prunable: false, locked: false, lock_reason: null,
        dirty: false, modified_count: 0, untracked_count: 0, local_env_files: [], ahead_count: 0,
        merged: true, in_use: false, active_pids: [], protected: false, idle_days: 2,
        total_bytes: 30 * 1024 * 1024, env_bytes: 20 * 1024 * 1024, envs: [],
        status: 'merged', cleanable: true, reason: 'Clean and merged',
      },
      {
        main_repo: '/src/app', main_repo_short: '~/app', repo_name: 'app', name: 'wt-dirty',
        path: '/src/wt-dirty', short_path: '~/wt-dirty', branch: 'feat/wip', detached: false,
        head_sha: 'def5678', exists: true, prunable: false, locked: false, lock_reason: null,
        dirty: true, modified_count: 3, untracked_count: 1, local_env_files: ['.env'], ahead_count: 2,
        merged: false, in_use: false, active_pids: [], protected: true, idle_days: 0,
        total_bytes: 20 * 1024 * 1024, env_bytes: 0, envs: [],
        status: 'protected', cleanable: false, reason: 'Dirty working tree',
      },
    ],
  };

  const all = renderWorktreesView();
  assert.ok(all.subbar.includes('data-action="ask-clean-worktrees"'));
  assert.ok(all.body.includes('wt-merged'));
  assert.ok(all.body.includes('wt-dirty'));
  assert.ok(all.body.includes('data-only="/src/wt-merged"'));
  assert.ok(!all.body.includes('data-only="/src/wt-dirty"'));

  ui.filterMode = 'protected';
  const prot = renderWorktreesView();
  assert.ok(prot.body.includes('wt-dirty'));
  assert.ok(!prot.body.includes('wt-merged'));
});

test('heavy storage view stays strictly read-only and exposes explicit Docker opt-in', () => {
  ui.activeView = 'storage';
  ui.heavyStorage = {
    duration_ms: 19,
    read_only: true,
    total_bytes: 5 * 1024 ** 3,
    ai_models_bytes: 3 * 1024 ** 3,
    containers_bytes: 2 * 1024 ** 3,
    browser_runtimes_bytes: 0,
    entries: [
      {
        id: 'hf', category: 'ai_models', name: 'HuggingFace Hub cache',
        path: '/home/.cache/huggingface/hub', short_path: '~/.cache/huggingface/hub',
        dev_id: 1, size_bytes: 3 * 1024 ** 3, file_count: 12, read_only: true,
        manage_hint: 'hf cache ls / huggingface-cli delete-cache',
        top_items: [{ name: 'Qwen/Qwen2.5-7B', path: '/p', short_path: '~/p', size_bytes: 3 * 1024 ** 3 }],
      },
    ],
  };

  const view = renderStorageView();
  assert.ok(view.subbar.includes('data-action="probe-docker-storage"'));
  assert.ok(view.body.includes('Qwen/Qwen2.5-7B'));
  assert.ok(!view.body.includes('ask-purge'));
  assert.ok(!view.body.includes('quarantine'));
});
