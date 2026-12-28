import { showToast } from '../console/feedback.ts';
import { currentLang, retentionHours, tr } from '../console/format.ts';
import { acceptLive, refreshNow } from '../console/refresh.ts';
import { transport, ui } from '../console/store.ts';
import type { LiveState } from '../console/types.ts';
import { render } from '../views/workspace.ts';

let copyTimer: number | null = null;

export async function runSetupAgent(target: string, action: 'install' | 'uninstall' = 'install') {
  ui.busyKey = `setup:${target}`;
  render();
  try {
    const sc = await transport.callTool<{
      ok?: boolean;
      message?: string;
      state?: LiveState;
    }>('setup_agent', {
      target,
      action,
      skill: true,
      mcp: true,
      hooks: true,
      locale: currentLang(),
    });
    const ok = sc?.ok !== false;
    if (sc?.state) {
      acceptLive(sc.state);
    } else {
      await refreshNow(false);
    }
    showToast(
      sc?.message ||
        (ok
          ? tr('Agent 接入配置已更新', 'Agent integration updated')
          : tr('配置 Agent 接入失败', 'Failed to configure agent integration')),
      { isErr: !ok },
    );
  } catch (err) {
    showToast(tr(`配置失败: ${String(err)}`, `Setup failed: ${String(err)}`), { isErr: true });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function runInstallAgentSkill(target: string) {
  ui.busyKey = `skill:${target}`;
  render();
  try {
    const sc = await transport.callTool<{
      ok?: boolean;
      message?: string;
      state?: LiveState;
    }>('install_agent_skill', {
      target,
      locale: currentLang(),
    });
    const ok = sc?.ok !== false;
    if (sc?.state) {
      acceptLive(sc.state);
    } else {
      await refreshNow(false);
    }
    showToast(
      sc?.message ||
        (ok
          ? tr('Agent Skill 已同步', 'Agent skill synced')
          : tr('安装 Agent Skill 失败', 'Failed to install agent skill')),
      { isErr: !ok },
    );
  } catch (err) {
    showToast(tr(`安装 Skill 失败: ${String(err)}`, `Skill install failed: ${String(err)}`), {
      isErr: true,
    });
  } finally {
    ui.busyKey = null;
    render();
  }
}

export async function askAgentArchive(path: string) {
  if (!ui.canSendMessage || !transport.sendMessage) return;
  try {
    const promptText =
      currentLang() === 'zh'
        ? `请用 devreaper 为临时目录 \`${path}\` 写好完整实验总结后执行 \`devreaper archive create --from "${path}" --reap\` 预览归档与 ${retentionHours(ui.live)}h 隔离计划（不要直接 --apply，先给我确认）。`
        : `Please write a concise experiment summary for \`${path}\` and run \`devreaper archive create --from "${path}" --reap\` to preview the archive and ${retentionHours(ui.live)}h quarantine plan (do not pass --apply yet; wait for my confirmation).`;
    await transport.sendMessage(promptText);
    showToast(tr('已发送归档请求到当前对话', 'Sent archive request to conversation'));
    render();
  } catch (err) {
    showToast(tr(`发送失败: ${String(err)}`, `Failed to send: ${String(err)}`), { isErr: true });
    render();
  }
}

export async function runCopyUniversalSkill() {
  if (ui.busyKey !== null) return;
  try {
    let md = ui.cachedSkillMarkdown;
    if (!md) {
      ui.busyKey = 'copy:skill';
      render();
      const sc = await transport.callTool<{ ok?: boolean; markdown?: string }>(
        'get_skill_markdown',
        {},
      );
      if (sc?.markdown) {
        md = sc.markdown;
        ui.cachedSkillMarkdown = md;
      }
    }
    if (!md) {
      showToast(tr('未能读取内置规则内容，请升级或重启服务', 'Could not load built-in skill markdown'), {
        isErr: true,
      });
      return;
    }
    await writeClipboard(md);
    ui.copiedPath = '__skill_md__';
    if (copyTimer !== null) window.clearTimeout(copyTimer);
    copyTimer = window.setTimeout(() => {
      ui.copiedPath = null;
      copyTimer = null;
      render();
    }, 1800);
    showToast(
      tr(
        '已复制通用规则（SKILL.md），粘贴到任意 AI 的规则或提示词即可生效',
        'Copied universal SKILL.md — paste into any AI client rules or system prompt',
      ),
    );
  } catch (err) {
    showToast(tr(`复制失败: ${String(err)}`, `Copy failed: ${String(err)}`), { isErr: true });
  } finally {
    if (ui.busyKey === 'copy:skill') ui.busyKey = null;
    render();
  }
}

export async function sendOrCopyAgentPrompt(promptText: string) {
  if (ui.canSendMessage && transport.sendMessage) {
    try {
      await transport.sendMessage(promptText);
      ui.promptWasSent = true;
      ui.copiedPath = promptText;
      if (copyTimer !== null) window.clearTimeout(copyTimer);
      copyTimer = window.setTimeout(() => {
        ui.copiedPath = null;
        copyTimer = null;
        render();
      }, 1600);
      showToast(tr('已发送到当前对话', 'Sent to the current chat'));
      render();
      return;
    } catch {
      // Fallback to clipboard when host refuses direct message delivery
    }
  }
  await copyText(promptText, 'prompt');
}

async function writeClipboard(text: string): Promise<void> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return;
    } catch {
      // Sandboxed MCP iframes reject the Async Clipboard API when the host
      // omits allow="clipboard-write"; fall back to execCommand during click.
    }
  }
  if (typeof document === 'undefined' || typeof document.createElement !== 'function') {
    throw new Error('Copy failed');
  }
  const active =
    typeof HTMLElement !== 'undefined' && document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null;
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.setAttribute?.('readonly', '');
  ta.style.position = 'fixed';
  ta.style.top = '0';
  ta.style.left = '0';
  ta.style.width = '1px';
  ta.style.height = '1px';
  ta.style.padding = '0';
  ta.style.border = '0';
  ta.style.opacity = '0';
  document.body.appendChild(ta);
  ta.focus?.({ preventScroll: true });
  ta.select();
  ta.setSelectionRange?.(0, text.length);
  try {
    if (!document.execCommand?.('copy')) throw new Error('Copy failed');
  } finally {
    if (typeof ta.remove === 'function') ta.remove();
    else document.body.removeChild(ta);
    active?.focus?.({ preventScroll: true });
  }
}

export async function copyText(text: string, kind: 'path' | 'prompt' | 'address') {
  try {
    await writeClipboard(text);
    ui.copiedPath = text;
    ui.promptWasSent = false;
    if (copyTimer !== null) window.clearTimeout(copyTimer);
    copyTimer = window.setTimeout(() => {
      ui.copiedPath = null;
      copyTimer = null;
      render();
    }, 1500);
    if (kind === 'address') {
      showToast(tr('地址已复制', 'Address copied'));
    } else if (kind === 'prompt') {
      showToast(tr('已复制提问，粘贴到 AI 对话即可', 'Prompt copied. Paste it into your AI chat.'));
    }
    render();
  } catch {
    const message = kind === 'prompt'
      ? tr('复制提问失败', 'Could not copy prompt')
      : kind === 'address' ? tr('复制地址失败', 'Could not copy address')
      : tr('复制路径失败', 'Could not copy path');
    showToast(message, { isErr: true });
    render();
  }
}
