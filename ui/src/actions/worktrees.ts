import { showToast } from '../console/feedback.ts';
import { currentLang, tr } from '../console/format.ts';
import { transport, ui } from '../console/store.ts';
import type {
  StorageReportView, WorktreeCleanPreview, WorktreeReportView,
} from '../console/types.ts';
import { render } from '../views/workspace.ts';

let worktreeSeq = 0;
export async function loadWorktrees(showFeedback = false) {
  const req = ++worktreeSeq;
  ui.worktreesLoading = true;
  ui.worktreesError = null;
  render();
  try {
    const report = await transport.callTool<WorktreeReportView>('get_worktrees', {
      locale: currentLang(),
    });
    if (req !== worktreeSeq) return;
    if (report) ui.worktrees = report;
    if (showFeedback && report) {
      showToast(tr(
        `Worktree 审计完成：${report.worktree_count} 项，${report.cleanable_count} 项可安全回收`,
        `Worktree audit complete: ${report.worktree_count} found, ${report.cleanable_count} cleanable`,
      ));
    }
  } catch (err) {
    if (req !== worktreeSeq) return;
    ui.worktreesError = String(err);
    if (showFeedback) showToast(String(err), { isErr: true });
  } finally {
    if (req === worktreeSeq) {
      ui.worktreesLoading = false;
      render();
    }
  }
}

export async function askCleanWorktrees(only?: string[]) {
  if (ui.busyKey) return;
  ui.busyKey = 'worktree-preview';
  render();
  try {
    const preview = await transport.callTool<WorktreeCleanPreview>('clean_worktrees', {
      action: 'preview',
      only: only && only.length ? only : undefined,
      locale: currentLang(),
    });
    if (!preview?.plan?.item_count) {
      showToast(tr(
        '没有可清理的 Git Worktree。列表中可查看保护原因，包括 Git 忽略的本地文件。',
        'No cleanable Git worktrees. Check the list for protection reasons, including Git-ignored local files.',
      ));
      return;
    }
    ui.pendingAction = { kind: 'clean-worktrees', preview };
  } catch (err) {
    showToast(String(err), { isErr: true });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function confirmCleanWorktrees() {
  if (ui.pendingAction?.kind !== 'clean-worktrees' || ui.busyKey) return;
  const { confirmation_id } = ui.pendingAction.preview;
  ui.busyKey = 'worktree-clean';
  render();
  try {
    const res = await transport.callTool<{ ok?: boolean; message?: string; errors?: string[] }>(
      'clean_worktrees',
      { action: 'confirm', confirmation_id, locale: currentLang() },
    );
    ui.pendingAction = null;
    if (res?.message) showToast(res.message, { isErr: res.ok === false });
    await loadWorktrees(false);
  } catch (err) {
    ui.pendingAction = null;
    showToast(String(err), { isErr: true });
  } finally {
    ui.busyKey = null;
    render();
  }
}

let storageSeq = 0;
export async function loadHeavyStorage(includeDocker = ui.heavyStorageDocker, showFeedback = false) {
  const req = ++storageSeq;
  ui.heavyStorageDocker = includeDocker;
  ui.heavyStorageLoading = true;
  ui.heavyStorageError = null;
  render();
  try {
    const report = await transport.callTool<StorageReportView>('get_heavy_storage', {
      include_docker: includeDocker,
      min_mb: 10,
      locale: currentLang(),
    });
    if (req !== storageSeq) return;
    if (report) ui.heavyStorage = report;
    if (showFeedback && report) {
      showToast(tr(
        `重型资产透视完成（${report.duration_ms} ms，只读）`,
        `Heavy storage footprint scanned (${report.duration_ms} ms, read-only)`,
      ));
    }
  } catch (err) {
    if (req !== storageSeq) return;
    ui.heavyStorageError = String(err);
    if (showFeedback) showToast(String(err), { isErr: true });
  } finally {
    if (req === storageSeq) {
      ui.heavyStorageLoading = false;
      render();
    }
  }
}
