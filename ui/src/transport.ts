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
  openLink?(url: string): Promise<boolean>;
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
    const resp = await fetch(`${this.apiBase}/tool`, {
      method: 'POST',
      credentials: 'same-origin',
      headers: {
        'Content-Type': 'application/json',
        'X-DevReaper-Token': this.token,
      },
      body: JSON.stringify({ name, arguments: args }),
    });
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
  private canOpenLink = false;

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
    this.canOpenLink = Boolean(
      caps && (caps as Record<string, unknown>).openLinks,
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

  async openLink(url: string): Promise<boolean> {
    if (!this.canOpenLink) return false;
    const res = await this.app.openLink({ url });
    return !res?.isError;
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
