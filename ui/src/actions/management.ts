import { archiveRequest, entryIssue, skippedFiles, type ArchiveView } from '../management.ts';
import { showToast } from '../console/feedback.ts';
import { currentLang, tr } from '../console/format.ts';
import { afterMutationRefresh, refreshNow, runHostScan } from '../console/refresh.ts';
import { allowlistKey } from '../console/selectors.ts';
import { transport, ui } from '../console/store.ts';
import { selectedRestores, type EntryForm, type PendingAction, type RestoreBatch } from '../console/types.ts';
import { volumeArgs } from '../console/volume.ts';
import { render } from '../views/workspace.ts';

export async function runRestore(target: string | RestoreBatch, renameOnConflict = false) {
  if (ui.busyKey) return;
  const items = typeof target === 'string' ? null : selectedRestores(target).map(({ id, volume_key }) => ({ id, volume_key }));
  if (items && !items.length) return;
  ui.busyKey = typeof target === 'string' ? `r:${target}` : 'r:batch';
  ui.pendingAction = null;
  render();
  ui.restoreConflictId = null;
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>('restore_quarantine', {
      ...(typeof target === 'string' ? { ...volumeArgs(target), id: target } : { items }),
      ...(renameOnConflict ? { rename_on_conflict: true } : {}),
      locale: currentLang(),
    });
    showToast(sc?.message || tr('已原路还原', 'Restored to original path'), {
      isErr: sc?.ok === false,
    });
    await afterMutationRefresh(Boolean(ui.hostScan));
  } catch (err) {
    const detail = String(err);
    const conflict = detail.includes('原路径已存在') || detail.includes('already exists');
    if (conflict && typeof target === 'string') {
      ui.restoreConflictId = target;
      showToast(
        tr(
          '原路径已被占用，可改名还原为 .restored（不覆盖已有文件）',
          'Original path is occupied. Restore as .restored without overwriting.',
        ),
        { isErr: true, duration: 12000, conflictRestoreId: target },
      );
    } else {
      showToast(tr(`还原失败: ${detail}`, `Restore failed: ${detail}`), { isErr: true });
    }
    if (items) await refreshNow(false);
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runPurgeQuarantine(id?: string, expectedIds?: string[]) {
  if (ui.busyKey) return;
  const purgeAll = Boolean(expectedIds?.length);
  ui.busyKey = purgeAll ? 'pq:all' : `pq:${id ?? ''}`;
  ui.pendingAction = null;
  render();
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>(
      'purge_quarantine',
      purgeAll
        ? { ...volumeArgs(), all: true, expected_ids: expectedIds, confirm_permanent: true, locale: currentLang() }
        : { ...volumeArgs(id), id, confirm_permanent: true, locale: currentLang() },
    );
    showToast(
      sc?.message ||
        (purgeAll
          ? tr('已永久清空隔离仓', 'Permanently purged Quarantine vault')
          : tr('已永久释放隔离项', 'Permanently purged quarantined item')),
      { isErr: sc?.ok === false },
    );
    await refreshNow(false);
  } catch (err) {
    showToast(tr(`释放失败: ${String(err)}`, `Purge failed: ${String(err)}`), { isErr: true });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runToggleProtect(kind: 'env' | 'tmp', target: string, action?: 'remove') {
  const cleanTarget = target.trim();
  if (ui.busyKey || !cleanTarget) return;
  ui.busyKey = `p:${cleanTarget}`;
  render();
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>('toggle_protect', {
      kind,
      action,
      target: cleanTarget,
      locale: currentLang(),
    });
    showToast(sc?.message || tr('已更新保护白名单', 'Protection allowlist updated'), {
      isErr: sc?.ok === false,
    });
    if (action === 'remove' && ui.activeView === 'allowlist' && ui.filterMode === kind &&
        !ui.live?.allowlist?.some(a => !a.builtin && a.kind === kind && a.target !== cleanTarget)) {
      ui.filterMode = 'user';
    }
    await afterMutationRefresh(Boolean(ui.hostScan));
  } catch (err) {
    if (action) await refreshNow(false);
    showToast(tr(`操作失败: ${String(err)}`, `Action failed: ${String(err)}`), { isErr: true });
  } finally {
    ui.busyKey = null;
    render();
  }
}

function entryValidation(form: EntryForm) {
  const issue = entryIssue(form.mode, form.target, ui.live?.allowlist ?? []);
  if (issue === 'missing') return tr('请先填写要添加的内容。', 'Enter a value first.');
  if (issue === 'duplicate') return tr('这条规则已在白名单中。', 'This rule is already on the allowlist.');
  if (issue === 'name') return tr('这里只需填写名称，例如 my-job-*。', 'Use a name such as my-job-* without the path.');
  if (issue === 'path') return tr('请输入完整路径，也可以用 ~/ 开头。', 'Enter an absolute path or start with ~/.');
  return '';
}

export async function submitEntry(form: EntryForm) {
  if (ui.busyKey || ui.pendingAction !== form) return;
  form.error = entryValidation(form);
  if (form.error) { render(); return; }
  const target = form.target.trim();
  const archive = form.mode === 'archive';
  ui.busyKey = 'entry';
  render();
  try {
    if (archive) {
      const result = await transport.callTool<{ ok: boolean; id: string; preserved_count: number; source_file_count?: number; message?: string }>(
        'archive_create', archiveRequest(target, form.name, form.note));
      if (!result?.ok || !result.id) throw Error(result?.message || tr('未收到归档结果。', 'No archive returned.'));
      ui.filterMode = 'all';
      ui.sortField = 'time';
      ui.sortDir = 'desc';
      ui.selectedKey = 'arch:' + result.id;
      const saved = skippedFiles(result) ? `${result.preserved_count} / ${result.source_file_count}` : result.preserved_count;
      showToast(result.preserved_count
        ? tr(`已创建归档，保存了 ${saved} 个文件。`, `Archived ${saved} files.`)
        : tr('已生成记录。没有符合条件的文件可复制，原文件保留。', 'Record saved. No files qualified for copying. Originals kept.'));
    } else {
      const result = await transport.callTool<{ ok: boolean; protected: boolean; message?: string }>('toggle_protect',
        { kind: form.mode, target, action: 'add', locale: currentLang() });
      if (!result?.ok || !result.protected) throw Error(result?.message || tr('未能添加规则。', 'Unable to add the rule.'));
      ui.filterMode = 'user';
      ui.selectedKey = null;
      showToast(tr('已加入白名单。清理时会跳过匹配项。', 'Rule added. Cleanup will skip matches.'));
    }
    ui.pendingAction = null;
    ui.searchQuery = '';
    await refreshNow(false);
    if (!archive) {
      const created = ui.live?.allowlist?.find(a => !a.builtin && a.kind === form.mode &&
        (a.target === target || a.resolved_path === target));
      if (created) ui.selectedKey = allowlistKey(created);
    }
    render();
    const row = ui.selectedKey && document.querySelector(`.grid-row[data-row-key="${CSS.escape(ui.selectedKey)}"]`);
    if (row) row.scrollIntoView({ block: 'nearest' });
    else document.querySelector('.table-scroll')?.scrollTo(0, 0);
    if (!archive && ui.hostScan) void runHostScan(false);
  } catch (error) {
    form.error = error instanceof Error ? error.message : String(error);
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function showArchiveFiles(archive: ArchiveView) {
  const dialog: Extract<PendingAction, {kind: 'archive-files'}> = { kind: 'archive-files', archive };
  ui.pendingAction = dialog;
  render();
  try {
    const result = await transport.callTool<{ manifest: { id: string; preserved_files: typeof dialog.files } }>(
      'archive_search', { id: archive.id });
    if (result?.manifest?.id !== archive.id || !Array.isArray(result.manifest.preserved_files)) {
      throw Error(tr('无法读取这份归档的文件清单。', 'Cannot read the file list for this archive.'));
    }
    dialog.files = result.manifest.preserved_files;
  } catch (error) {
    dialog.error = error instanceof Error ? error.message : String(error);
  }
  if (ui.pendingAction === dialog) render();
}

export async function runReveal(path: string) {
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>('reveal_path', {
      path,
      locale: currentLang(),
    });
    showToast(sc?.message || tr('已在文件管理器定位', 'Revealed in Finder'), {
      isErr: sc?.ok === false,
    });
    render();
  } catch (err) {
    showToast(tr(`打开失败: ${String(err)}`, `Reveal failed: ${String(err)}`), { isErr: true });
    render();
  }
}
