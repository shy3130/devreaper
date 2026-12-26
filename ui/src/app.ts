import type { HostContextUpdate } from './transport.ts';
import { syncLangFromState } from './console/format.ts';
import { acceptLive, onVisibilityChange, refreshNow, runHostScan, setupPolling } from './console/refresh.ts';
import { isHostView, pageScope } from './console/selectors.ts';
import { transport, ui } from './console/store.ts';
import { views, type LiveState, type ViewId } from './console/types.ts';
import { onClick } from './events/click.ts';
import { bindFormControls } from './events/forms.ts';
import { onKeyDown, onResize } from './events/keyboard.ts';
import { onFocusIn } from './events/pickers.ts';
import { mountWorkspace, render } from './views/workspace.ts';

function handleHostContext(ctx: HostContextUpdate | undefined) {
  if (!ctx) return;
  if (typeof ctx.locale === 'string' && ctx.locale.trim() !== '') {
    const changed = ctx.locale !== ui.hostLocale;
    ui.hostLocale = ctx.locale;
    if (changed) render();
  }
}

function setupDevAutoReload() {
  const boot = typeof window !== 'undefined' ? window.__DEVREAPER_WEB__ : undefined;
  if (transport.shell !== 'web' || !boot?.devReload) return;
  const apiBase = (boot.apiBase ?? '/api').replace(/\/$/, '');
  let lastMtime: string | null = null;
  let reloading = false;

  window.setInterval(async () => {
    if (reloading) return;
    try {
      const resp = await fetch(`${apiBase}/dev-version`, {
        credentials: 'same-origin',
        headers: { 'X-DevReaper-Token': boot.token },
      });
      if (!resp.ok) return;
      const data = (await resp.json()) as { dev?: boolean; mtime_ms?: string | null };
      if (!data?.dev || !data.mtime_ms) return;
      if (lastMtime === null) {
        lastMtime = data.mtime_ms;
        return;
      }
      if (data.mtime_ms !== lastMtime) {
        reloading = true;
        try {
          sessionStorage.setItem(
            'devreaper_dev_state',
            JSON.stringify({ activeView: ui.activeView, filterMode: ui.filterMode, manualTheme: ui.manualTheme }),
          );
        } catch {
          // ignore storage restriction
        }
        window.location.reload();
      }
    } catch {
      // ignore transient restarts
    }
  }, 700);
}

async function init() {
  if (transport.shell === 'web' && window.__DEVREAPER_WEB__?.devReload) {
    try {
      const saved = sessionStorage.getItem('devreaper_dev_state');
      if (saved) {
        sessionStorage.removeItem('devreaper_dev_state');
        const parsed = JSON.parse(saved) as {
          activeView?: ViewId;
          filterMode?: string;
          manualTheme?: 'light' | 'dark' | null;
        };
        if (parsed.activeView && views.includes(parsed.activeView)) {
          ui.activeView = parsed.activeView;
        }
        if (typeof parsed.filterMode === 'string') {
          ui.filterMode = parsed.filterMode === 'reclaimable' ? 'cleanable' : parsed.filterMode;
        }
        if (ui.activeView === 'archives') {
          ui.sortField = 'time';
          ui.sortDir = 'desc';
        } else if (pageScope() !== 'all') {
          ui.sortField = 'status';
          ui.sortDir = 'asc';
        }
        if (parsed.manualTheme === 'light' || parsed.manualTheme === 'dark' || parsed.manualTheme === null) {
          ui.manualTheme = parsed.manualTheme;
        }
      }
    } catch {
      // ignore malformed dev state
    }
  }

  document.addEventListener('focusin', onFocusIn);
  document.addEventListener('click', onClick);
  document.addEventListener('keydown', onKeyDown);
  window.addEventListener('resize', onResize);
  document.addEventListener('visibilitychange', onVisibilityChange);
  mountWorkspace(bindFormControls);
  const conn = await transport.connect({
    onToolInput: () => render(),
    onToolResult: (sc) => {
      if (!sc || typeof sc !== 'object' || !('sessions' in sc) || !Array.isArray(sc.sessions)) return;
      acceptLive(sc as LiveState);
      syncLangFromState(sc as LiveState);
      render();
    },
    onHostContext: (ctx) => handleHostContext(ctx),
  });
  ui.canSendMessage = conn.canSendMessage;
  handleHostContext(conn.initialContext);

  if (!ui.live) {
    await refreshNow(false);
  } else {
    render();
  }
  if ((isHostView(ui.activeView) || ui.activeView === 'sessions') && !ui.hostScan) {
    void runHostScan(false, true);
  }
  setupPolling();
  setupDevAutoReload();
}

void init();
