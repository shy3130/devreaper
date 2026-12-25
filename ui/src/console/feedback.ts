import { ui } from './store.ts';
import { render } from '../views/workspace.ts';

let toastTimer: number | null = null;

export function showToast(text: string, opts?: { isErr?: boolean; undoId?: string; duration?: number; conflictRestoreId?: string }) {
  ui.toast = { text, isErr: opts?.isErr, undoId: opts?.undoId, conflictRestoreId: opts?.conflictRestoreId };
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
    toastTimer = null;
  }
  if (!ui.live && opts?.isErr) return;
  const ms = opts?.duration ?? (opts?.isErr ? 7000 : opts?.undoId ? 9000 : 4000);
  toastTimer = window.setTimeout(() => {
    ui.toast = null;
    toastTimer = null;
    render();
  }, ms);
}

export function dismissToast() {
  ui.toast = null;
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
    toastTimer = null;
  }
}
