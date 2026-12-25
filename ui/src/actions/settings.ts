import { alreadyAdded, rootKey } from '../scan-roots.ts';
import { showToast } from '../console/feedback.ts';
import { currentLang, parseLangPref, parseLocale, tr } from '../console/format.ts';
import { acceptLive, refreshNow, runHostScan } from '../console/refresh.ts';
import { transport, ui } from '../console/store.ts';
import type { LangPref, LiveState } from '../console/types.ts';
import { render } from '../views/workspace.ts';

export async function runSetLanguage(pref: LangPref) {
  if (ui.busyKey || pref === ui.configLangPref) return;
  const previous = ui.configLangPref;
  ui.configLangPref = pref;
  ui.busyKey = 'lang';
  render();
  try {
    const sc = await transport.callTool<{
      ok?: boolean;
      config_language?: string;
      detected_language?: string;
      message?: string;
    }>('set_language', {
      language: pref,
      locale: pref === 'auto' ? ui.hostLocale || currentLang() : pref,
    });
    if (sc?.config_language) ui.configLangPref = parseLangPref(sc.config_language);
    if (sc?.detected_language) ui.detectedBackendLang = parseLocale(sc.detected_language);
    showToast(sc?.message || tr('语言设置已更新', 'Language updated'), {
      isErr: sc?.ok === false,
    });
  } catch (err) {
    ui.configLangPref = previous;
    showToast(tr(`切换语言失败: ${String(err)}`, `Failed to update language: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runToggleGuard(action: 'install' | 'uninstall') {
  if (ui.busyKey) return;
  ui.busyKey = 'guard';
  render();
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>('toggle_guard', {
      action,
      locale: currentLang(),
    });
    showToast(sc?.message || tr('后台守卫状态已更新', 'Background Guard updated'), {
      isErr: sc?.ok === false,
    });
    await refreshNow(false);
  } catch (err) {
    showToast(tr(`操作失败: ${String(err)}`, `Guard update failed: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runUpdateConfig(key: string, value: string | number | boolean): Promise<boolean> {
  if (ui.busyKey) return false;
  ui.busyKey = `cfg:${key}`;
  render();
  try {
    const sc = await transport.callTool<{ ok?: boolean; message?: string }>('update_config', {
      key,
      value,
      locale: currentLang(),
    });
    const ok = sc?.ok !== false;
    showToast(sc?.message || tr('设置已保存', 'Setting saved'), { isErr: !ok });
    await refreshNow(false);
    if (ok && (ui.hostScan || ui.hostScanning) && (key.startsWith('scan.') || key.startsWith('tmp.'))) {
      void runHostScan(false);
    }
    return ok;
  } catch (err) {
    if (key === 'theme' && ui.live) {
      const theme = ui.live.settings?.theme;
      ui.manualTheme = theme === 'light' || theme === 'dark' ? theme : null;
    }
    showToast(tr(`保存失败: ${String(err)}`, `Save failed: ${String(err)}`), { isErr: true });
    return false;
  } finally {
    ui.busyKey = null;
    render();
  }
}

export function setRootDraft(path: string, fromFile = false) {
  ui.projectRootDraft = path;
  ui.projectRootFromFile = fromFile;
  ui.projectRootError = '';
}

export function syncRootDraft(input: HTMLInputElement) {
  const path = ui.projectRootDraft.trim();
  const duplicate = !!path && alreadyAdded(path, ui.live?.settings?.scan_project_roots ?? []);
  const drive = ui.live?.disks?.find(d => path && !d.is_primary && rootKey(path) === rootKey(d.mount_point));
  const note = document.getElementById('root-feedback')!;
  const add = document.querySelector<HTMLButtonElement>('[data-action="add-project-root"]')!;
  const invalid = !!ui.projectRootError || duplicate;
  add.disabled = ui.busyKey !== null || !!ui.pickingRoot || !path || duplicate;
  input.setAttribute('aria-invalid', String(invalid));
  note.classList.toggle('is-error', invalid);
  note.textContent = ui.projectRootError || (duplicate ? tr('这个目录已经添加过了。', 'This folder is already listed.')
    : drive ? tr('将扫描整个磁盘。要缩小范围，请选择盘内的文件夹。', 'This scans the whole drive. Choose a folder to narrow the scan.')
    : ui.projectRootFromFile ? tr('将扫描所选文件所在的整个文件夹。', 'This scans the entire folder containing the file.')
    : '');
  document.querySelectorAll<HTMLElement>('.root-ext-chip').forEach(el => {
    el.setAttribute('aria-pressed', String(!!drive && el.dataset.path === drive.mount_point));
  });
}

export async function pickProjectRoot(kind: 'folder' | 'file') {
  if (ui.pickingRoot || ui.busyKey) return;
  ui.pickingRoot = kind;
  render();
  let selected = false;
  try {
    const result = await transport.callTool<{ path: string | null }>('pick_project_root', {
      kind, locale: currentLang(),
    });
    if (result?.path) {
      setRootDraft(result.path, kind === 'file');
      selected = true;
    }
  } catch (err) {
    showToast(err instanceof Error ? err.message : String(err), { isErr: true });
  } finally {
    ui.pickingRoot = null;
    render();
    const target = selected ? '#project-root-input' : `[data-action="pick-project-root"][data-kind="${kind}"]`;
    document.querySelector<HTMLElement>(target)?.focus({ preventScroll: true });
  }
}

export async function runManageProjectRoot(action: 'add' | 'remove', path: string, fromDraft = false) {
  const trimmed = path.trim();
  if (!trimmed || ui.busyKey || ui.pickingRoot) return;
  ui.busyKey = `root:${action}:${trimmed}`;
  render();
  try {
    const sc = await transport.callTool<{
      ok?: boolean;
      added?: boolean;
      removed?: boolean;
      message?: string;
      state?: LiveState;
    }>('manage_project_root', {
      action,
      path: trimmed,
      locale: currentLang(),
    });
    if (!sc?.ok) throw new Error(sc?.message || tr('未能保存扫描目录', 'Could not save the scan folder'));
    if (fromDraft) setRootDraft('');
    if (sc.state) {
      acceptLive(sc.state);
    } else {
      await refreshNow(false);
    }
    showToast(
      sc?.message ||
        (action === 'add'
          ? tr('已添加额外扫描目录', 'Added extra scan root')
          : tr('已移除扫描目录', 'Removed extra scan root')),
    );
    if ((sc.added || sc.removed) && (ui.hostScan || ui.hostScanning)) {
      void runHostScan(false);
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    if (fromDraft) ui.projectRootError = message;
    else showToast(message, { isErr: true });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function submitProjectRootDraft() {
  const target = ui.projectRootDraft.trim();
  if (!target || alreadyAdded(target, ui.live?.settings?.scan_project_roots ?? [])) return;
  await runManageProjectRoot('add', target, true);
}
