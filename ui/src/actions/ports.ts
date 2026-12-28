import { showToast } from '../console/feedback.ts';
import { currentLang, tr } from '../console/format.ts';
import { refreshNow } from '../console/refresh.ts';
import { transport, ui } from '../console/store.ts';
import type { PortListener, StopPortPreview } from '../console/types.ts';
import { localHttpTarget } from '../ports.ts';
import { render } from '../views/workspace.ts';

function target(row: PortListener) {
  return { pid: row.pid, port: row.port, started_at: row.stop_started_at, locale: currentLang() };
}

export async function openPort(pid: number, port: number, start: number, address: string) {
  const selectedUrl = () => {
    if (ui.activeView !== 'ports') return;
    const row = ui.live?.ports?.find(r => r.pid === pid && r.port === port && r.open_started_at === start);
    const target = row && localHttpTarget(row);
    return target?.address === address ? target.url : undefined;
  };
  const url = selectedUrl();
  if (!url) return;
  try {
    const result = await transport.callTool<{
      ok?: boolean;
      url?: string;
      fallback_host?: boolean;
      message?: string;
    }>('open_local_port', { port, pid, address, started_at: start, locale: currentLang() });
    if (result?.ok) {
      showToast(result.message || tr(`已请求浏览器打开 ${url}`, `Requested browser launch for ${url}`));
    } else if (result?.ok === false && result.fallback_host === true && result.url === url &&
        selectedUrl() === url && transport.openLink && await transport.openLink(url)) {
      showToast(tr(`已请求浏览器打开 ${url}`, `Requested browser launch for ${url}`));
    } else {
      showToast(result?.message || tr('无法打开浏览器', 'Could not open browser'), { isErr: true });
    }
  } catch (err) {
    showToast(err instanceof Error ? err.message : String(err), { isErr: true });
  }
  render();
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
