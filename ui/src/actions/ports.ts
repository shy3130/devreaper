import { showToast } from '../console/feedback.ts';
import { currentLang, tr } from '../console/format.ts';
import { refreshNow } from '../console/refresh.ts';
import { transport, ui } from '../console/store.ts';
import type { PortListener, StopPortPreview } from '../console/types.ts';
import { render } from '../views/workspace.ts';

function target(row: PortListener) {
  return { pid: row.pid, port: row.port, started_at: row.stop_started_at, locale: currentLang() };
}

export async function askStopPort(pid: number, port: number, start: number) {
  if (ui.busyKey || ui.pendingAction || ui.activeView !== 'ports') return;
  const row = ui.live?.ports?.find(r => r.pid === pid && r.port === port && r.stop_started_at === start);
  if (!row?.project || !row.stop_started_at) return;
  ui.busyKey = 'port-preview:' + pid;
  render();
  try {
    const preview = await transport.callTool<StopPortPreview>('stop_project_port', {
      action: 'preview', ...target(row),
    });
    if (ui.activeView !== 'ports' || ui.pendingAction) return;
    const current = preview?.listener;
    if (!preview?.confirmation_id || !current || current.pid !== pid || current.port !== port ||
        current.stop_started_at !== start || current.cwd !== row.cwd || current.project !== row.project ||
        current.process !== row.process || !preview.ports.includes(port)) {
      throw new Error(tr('进程已变化，请刷新后重试。', 'The process changed. Refresh and try again.'));
    }
    ui.pendingAction = { kind: 'stop-port', preview };
  } catch (err) {
    showToast(String(err), { isErr: true });
    await refreshNow();
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function confirmStopPort() {
  if (ui.busyKey || ui.activeView !== 'ports' || ui.pendingAction?.kind !== 'stop-port') return;
  const { listener, confirmation_id } = ui.pendingAction.preview;
  ui.pendingAction = null;
  ui.busyKey = 'port-stop:' + listener.pid;
  render();
  try {
    const result = await transport.callTool<{ ok: boolean; message: string }>('stop_project_port', {
      action: 'confirm', ...target(listener), confirmation_id,
    });
    if (!result?.ok) throw new Error(result?.message || tr('停止失败', 'Stop request failed'));
    showToast(result.message);
  } catch (err) {
    showToast(String(err), { isErr: true });
  } finally {
    await refreshNow();
    ui.busyKey = null;
    render();
  }
}
