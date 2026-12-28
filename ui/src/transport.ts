import { toolResult } from './result.ts';
import {
  App,
  type McpUiHostContext,
  applyDocumentTheme,
  applyHostStyleVariables,
} from '@modelcontextprotocol/ext-apps';

export type HostShell = 'mcp' | 'web' | 'tauri';

export type HostContextUpdate = Pick<McpUiHostContext, 'theme' | 'styles' | 'locale'>;

export interface TransportHandlers {
  onToolInput?: () => void;
  onToolResult?: (structuredContent: unknown) => void;
  onHostContext?: (ctx: HostContextUpdate) => void;
}

export interface DevReaperTransport {
  readonly shell: HostShell;
  connect(handlers: TransportHandlers): Promise<{
    canSendMessage: boolean;
    initialContext?: HostContextUpdate;
  }>;
  callTool<T = unknown>(
    name: string,
    args: Record<string, unknown>,
  ): Promise<T | undefined>;
  sendMessage?(text: string): Promise<void>;
}

interface WebBootstrap {
  mode: 'web';
  apiBase?: string;
  token: string;
  version?: string;
  devReload?: boolean;
}

interface TauriInternals {
  invoke<T = unknown>(cmd: string, args?: Record<string, unknown>): Promise<T>;
}

declare global {
  interface Window {
    __DEVREAPER_WEB__?: WebBootstrap;
    __TAURI_INTERNALS__?: TauriInternals;
  }
}

class WebTransport implements DevReaperTransport {
  readonly shell: HostShell = 'web';
  private readonly apiBase: string;
  private readonly token: string;

  constructor(boot: WebBootstrap) {
    this.apiBase = (boot.apiBase ?? '/api').replace(/\/$/, '');
    this.token = boot.token;
    // Strip ?token=... from the browser address bar immediately after bootstrap
    try {
      const url = new URL(window.location.href);
      if (url.searchParams.has('token')) {
        url.searchParams.delete('token');
        window.history.replaceState({}, '', url.pathname + url.search + url.hash);
      }
    } catch {
      // ignore if history API is restricted
    }
  }

  async connect(): Promise<{
    canSendMessage: boolean;
    initialContext?: HostContextUpdate;
  }> {
    const prefersDark =
      typeof window !== 'undefined' &&
      window.matchMedia?.('(prefers-color-scheme: dark)').matches;
    return {
      canSendMessage: false,
      initialContext: {
        theme: prefersDark ? 'dark' : 'light',
        locale: typeof navigator !== 'undefined' ? navigator.language : undefined,
      },
    };
  }

  async callTool<T = unknown>(
    name: string,
    args: Record<string, unknown>,
  ): Promise<T | undefined> {
    const controller = new AbortController();
    // Host-wide scans and clean previews walk many directories on a cold cache and can
    // exceed 30s on slower disks. Mutations keep a tighter bound.
    const timeoutMs = name === 'get_host_scan' || name === 'scan_host' || name === 'preview_clean'
      ? 180_000
      : 30_000;
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    let resp: Response;
    try {
      resp = await fetch(`${this.apiBase}/tool`, {
        method: 'POST',
        credentials: 'same-origin',
        signal: controller.signal,
        headers: {
          'Content-Type': 'application/json',
          'X-DevReaper-Token': this.token,
        },
        body: JSON.stringify({ name, arguments: args }),
      });
    } catch (err) {
      if (controller.signal.aborted || (err instanceof Error && err.name === 'TimeoutError')) {
        throw new Error('请求超时，后台可能仍在执行，请稍后刷新核对');
      }
      throw err;
    } finally {
      clearTimeout(timer);
    }
    if (!resp.ok) {
      let msg = `HTTP ${resp.status}`;
      try {
        const errJson = (await resp.json()) as {
          structuredContent?: { message?: string };
        };
        if (errJson?.structuredContent?.message) {
          msg = errJson.structuredContent.message;
        }
      } catch {
        // fallback to HTTP status
      }
      throw new Error(msg);
    }
    return toolResult<T>(await resp.json());
  }
}

class TauriTransport implements DevReaperTransport {
  readonly shell: HostShell = 'tauri';
  private readonly internals: TauriInternals;

  constructor(internals: TauriInternals) {
    this.internals = internals;
  }

  async connect(): Promise<{
    canSendMessage: boolean;
    initialContext?: HostContextUpdate;
  }> {
    const prefersDark =
      typeof window !== 'undefined' &&
      window.matchMedia?.('(prefers-color-scheme: dark)').matches;
    return {
      canSendMessage: false,
      initialContext: {
        theme: prefersDark ? 'dark' : 'light',
        locale: typeof navigator !== 'undefined' ? navigator.language : undefined,
      },
    };
  }

  async callTool<T = unknown>(
    name: string,
    args: Record<string, unknown>,
  ): Promise<T | undefined> {
    const data = (await this.internals.invoke('devreaper_tool', {
      name,
      arguments: args,
    })) as { structuredContent?: T } | undefined;
    return toolResult<T>(data);
  }
}

class McpTransport implements DevReaperTransport {
  readonly shell: HostShell = 'mcp';
  private readonly app = new App({ name: 'DevReaper Monitor', version: '0.2.0' }, {});

  async connect(handlers: TransportHandlers): Promise<{
    canSendMessage: boolean;
    initialContext?: HostContextUpdate;
  }> {
    this.app.ontoolinput = () => {
      handlers.onToolInput?.();
    };
    this.app.ontoolresult = (result) => {
      const sc = (result as { structuredContent?: unknown }).structuredContent;
      if (sc !== undefined) {
        handlers.onToolResult?.(sc);
      }
    };
    this.app.onhostcontextchanged = (rawCtx) => {
      const ctx = rawCtx;
      if (ctx.theme) applyDocumentTheme(ctx.theme);
      if (ctx.styles?.variables) applyHostStyleVariables(ctx.styles.variables);
      handlers.onHostContext?.(ctx);
    };

    await this.app.connect();
    const initial = this.app.getHostContext();
    if (initial?.theme) applyDocumentTheme(initial.theme);
    if (initial?.styles?.variables) applyHostStyleVariables(initial.styles.variables);
    const caps = this.app.getHostCapabilities();
    const canSendMessage = Boolean(
      caps && (caps as Record<string, unknown>).message,
    );
    return { canSendMessage, initialContext: initial };
  }

  async callTool<T = unknown>(
    name: string,
    args: Record<string, unknown>,
  ): Promise<T | undefined> {
    const res = await this.app.callServerTool({ name, arguments: args });
    return toolResult<T>(res);
  }

  async sendMessage(text: string): Promise<void> {
    await this.app.sendMessage({
      role: 'user',
      content: [{ type: 'text', text }],
    });
  }
}

export function createTransport(): DevReaperTransport {
  if (typeof window !== 'undefined') {
    if (window.__DEVREAPER_WEB__?.mode === 'web' && window.__DEVREAPER_WEB__.token) {
      return new WebTransport(window.__DEVREAPER_WEB__);
    }
    if (window.__TAURI_INTERNALS__?.invoke) {
      return new TauriTransport(window.__TAURI_INTERNALS__);
    }
  }
  return new McpTransport();
}
