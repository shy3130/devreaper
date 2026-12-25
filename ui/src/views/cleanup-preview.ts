import { icons } from '../icons.ts';
import { esc, fmtBytes, retentionHours, tr } from '../console/format.ts';
import { canRunSmartClean } from '../console/selectors.ts';
import { ui } from '../console/store.ts';
import { scopeLabel } from '../console/volume.ts';
import { quarantineHint } from './confirmation.ts';
import { envReason, formatEnvDisplayName } from './controls.ts';

export function renderSmartCleanModal(): string {
  if (!ui.smartClean || !ui.hostScan) return '';
  const sc = ui.smartClean;
  const rh = retentionHours(ui.live);
  const cands = sc.candidates;

  const selTmpItems = cands.tmp.filter((t) => sc.selectedTmp.has(t.path));
  const selEnvItems = cands.envs.filter((e) => sc.selectedEnvs.has(e.path));
  const selCacheItems = cands.caches.filter((c) => sc.selectedCaches.has(c.id));

  const selectedBuilds = selEnvItems.filter(e => e.status === 'rebuildable');
  const buildBytes = selectedBuilds.reduce((sum, e) => sum + e.size_bytes, 0);
  const qCount = selTmpItems.length + selEnvItems.length;
  const qBytes =
    selTmpItems.reduce((s, x) => s + x.size_bytes, 0) +
    selEnvItems.reduce((s, x) => s + x.size_bytes, 0);
  const cCount = selCacheItems.length;
  const cBytes = selCacheItems.reduce((s, x) => s + x.size_bytes, 0);
  const totalSelCount = qCount + cCount;
  const totalSelBytes = qBytes + cBytes;

  const renderCategory = <T extends { size_bytes: number }>(opts: {
    cat: 'tmp' | 'envs' | 'caches';
    title: string;
    sub: string;
    tag: string;
    tagWarn?: boolean;
    items: T[];
    selectedSet: Set<string>;
    getKey: (x: T) => string;
    getName: (x: T) => string;
    getSub: (x: T) => string;
  }) => {
    const { cat, title, sub, tag, tagWarn, items, selectedSet, getKey, getName, getSub } = opts;
    const selList = items.filter((x) => selectedSet.has(getKey(x)));
    const allSel = items.length > 0 && selList.length === items.length;
    const someSel = selList.length > 0 && selList.length < items.length;
    const selBytes = selList.reduce((s, x) => s + x.size_bytes, 0);
    const totalBytes = items.reduce((s, x) => s + x.size_bytes, 0);
    const expanded = sc.expandedCat === cat;

    const listHtml =
      expanded && items.length > 0
        ? `<div class="smart-cat-list">
            ${items
              .map((item) => {
                const k = getKey(item);
                const checked = selectedSet.has(k);
                return `<div class="smart-item-row" data-action="smart-toggle-item" data-cat="${cat}" data-key="${esc(k)}">
                  <input type="checkbox" class="row-check" aria-label="${esc(getName(item))}" ${checked ? 'checked' : ''} ${sc.running ? 'disabled' : ''}  />
                  <div class="smart-item-name">
                    <span class="smart-item-main">${esc(getName(item))}</span>
                    <span class="smart-item-path">${esc(getSub(item))}</span>
                  </div>
                  <span class="smart-item-size">${fmtBytes(item.size_bytes)}</span>
                </div>`;
              })
              .join('')}
          </div>`
        : '';

    return `<div class="smart-cat ${items.length === 0 ? 'disabled' : ''}">
      <div class="smart-cat-head">
        <div class="smart-cat-left" ${items.length > 0 && !sc.running ? `data-action="smart-toggle-cat" data-cat="${cat}"` : ''}>
          <input type="checkbox" class="row-check" aria-label="${esc(title)}" data-indeterminate="${someSel ? '1' : '0'}" ${allSel ? 'checked' : ''} ${items.length === 0 || sc.running ? 'disabled' : ''}  />
          <div class="smart-cat-info">
            <div class="smart-cat-title">
              <span>${esc(title)}</span>
              <span class="smart-cat-tag ${tagWarn ? 'warn' : ''}">${esc(tag)}</span>
            </div>
            <div class="smart-cat-sub">${esc(
              items.length === 0
                ? tr('当前没有待清理项', 'Nothing to clean')
                : `${selList.length} / ${items.length} ${tr('项已选', 'selected')} · ${sub}`,
            )}</div>
          </div>
        </div>
        <div class="smart-cat-right">
          <span class="smart-cat-size">${fmtBytes(selList.length > 0 ? selBytes : totalBytes)}</span>
          ${
            items.length > 0
              ? `<button class="btn btn-xs" ${sc.running ? 'disabled' : ''} data-action="smart-expand-cat" data-cat="${cat}">
                  ${expanded ? icons.chevronUp(11) : icons.chevronDown(11)}
                  <span>${esc(expanded ? tr('收起', 'Hide') : tr('明细', 'List'))}</span>
                </button>`
              : ''
          }
        </div>
      </div>
      ${listHtml}
    </div>`;
  };

  const pct = sc.totalSteps > 0 ? Math.min(100, Math.round((sc.doneSteps / sc.totalSteps) * 100)) : 0;
  const cleanupTitle =
    sc.project ? tr(`清理预览 · ${sc.project.title}`, `Review cleanup · ${sc.project.title}`)
    : sc.scope === 'tmp'
      ? tr('预览清理 · 临时目录', 'Quick Clean · Temp Directories')
      : sc.scope === 'envs'
        ? tr('预览清理 · 环境与构建', 'Quick Clean · Environments & Builds')
        : sc.scope === 'caches'
          ? tr('预览清理 · 开发缓存', 'Quick Clean · Official Caches')
          : tr('清理预览', 'Smart Clean Preview');

  const modalTitle = cleanupTitle + scopeLabel();
  const summaryDetail = [
    qCount ? tr(`隔离 ${qCount} 项（${fmtBytes(qBytes)}）`, `Quarantine ${qCount} (${fmtBytes(qBytes)})`) : '',
    cCount ? tr(`直接清理 ${cCount} 项缓存（预计 ${fmtBytes(cBytes)}）`, `Clear ${cCount} caches (est. ${fmtBytes(cBytes)})`) : '',
  ].filter(Boolean).join(' · ') || tr('尚未选择清理项', 'No items selected');

  const footHint = sc.running
    ? tr('每项都先检查，再动手。', 'Checking each item before cleanup.')
    : cCount && qCount
      ? tr('缓存会直接删除。隔离的文件在清空隔离仓后释放空间。', 'Caches are deleted immediately. Quarantined files take up space until the vault is emptied.')
    : sc.scope === 'caches' || cCount
      ? tr('缓存会直接删除，无法从隔离仓还原。', 'Caches are deleted permanently, without quarantine.')
      : quarantineHint();

  return `<div class="modal-backdrop" data-ui-key="smart-clean" ${sc.running ? '' : 'data-action="close-smart-clean"'}>
    <div class="smart-modal" role="dialog" tabindex="-1" aria-modal="true" aria-label="${esc(modalTitle)}" data-stop="1">
      <div class="confirm-modal-head">
        <span class="confirm-modal-title">${icons.clean(14)}<span>${esc(modalTitle)}</span></span>
        ${sc.running ? '' : `<button class="icon-btn" data-action="close-smart-clean" title="${esc(tr('关闭', 'Close'))}">${icons.x(13)}</button>`}
      </div>
      <div class="smart-modal-body">
        ${
          sc.running
            ? `<div class="smart-progress">
                <div class="smart-progress-row">
                  <span style="display:inline-flex;align-items:center;gap:7px;">${icons.refresh(13).replace('class="ic"', 'class="ic spin"')}<strong>${esc(sc.progressText || tr('从清单第一项开始…', 'Starting with the first item…'))}</strong></span>
                  <span class="mono" style="color:var(--ink-3)">${sc.doneSteps} / ${sc.totalSteps}</span>
                </div>
                <div class="smart-progress-track"><div class="smart-progress-fill" style="width:${pct}%"></div></div>
                <div style="font-size:11.5px;color:var(--ink-3)">${esc(tr('清理过程中仍会逐项执行进程占用与白名单复检，请勿关闭页面。', 'Each item is still re-checked for live process locks and allowlist rules before action.'))}</div>
              </div>`
            : `<div class="smart-summary">
                <div class="smart-summary-meta">
                  <span style="font-weight:600;color:var(--ink)">${esc(qCount ? tr('所选项目合计', 'Selected size') : tr('预计可清', 'Estimated reclaim'))}</span>
                  <span>${esc(summaryDetail)}</span>
                </div>
                <div class="smart-summary-val ${totalSelBytes === 0 ? 'muted' : ''}">${fmtBytes(totalSelBytes)}</div>
              </div>
              <div style="font-size:11.5px;color:var(--ink-3);line-height:1.45;">
                ${esc(
                  sc.project
                    ? tr('只处理这个项目中选中的文件。跨项目共用文件和全局缓存会保留。', 'Only selected project files will move. Shared files and global caches stay in place.')
                    : sc.scope === 'caches'
                    ? tr(
                        '用各工具的官方命令清理。取消勾选即可保留。',
                        'Runs official prune commands with lock pre-checks and 45s timeout. Uncheck any cache you want to keep.',
                      )
                    : tr(
                        '已跳过正在使用和受保护的项目。展开明细可取消勾选。',
                        'Active processes, cooling-down dirs, base runtimes, and allowlisted paths are automatically excluded.',
                      ),
                )}
              </div>
              ${
                cands.tmp.length > 0
                  ? renderCategory({
                      cat: 'tmp',
                      title: tr('临时目录', 'Reclaimable Temp Dirs'),
                      sub: tr('近期未使用的临时文件', 'Temporary files no longer in use'),
                      tag: tr(`移入 ${rh}h 隔离仓`, `${rh}h Quarantine`),
                      items: cands.tmp,
                      selectedSet: sc.selectedTmp,
                      getKey: (t) => t.path,
                      getName: (t) => t.name,
                      getSub: (t) => t.path,
                    })
                  : ''
              }
              ${
                cands.envs.length > 0
                  ? renderCategory({
                      cat: 'envs',
                      title: tr('环境与构建', 'Environments & Builds'),
                      sub: selectedBuilds.length
                        ? tr(
                            `含 ${selectedBuilds.length} 项构建产物，下次构建可能变慢`,
                            `Includes ${selectedBuilds.length} rebuildable outputs (${fmtBytes(buildBytes)}). The next build may be slower.`,
                          )
                        : tr('无清单 Python 环境将自动导出包备份', 'Manifest-less Python envs auto-backed up'),
                      tag: tr(`移入 ${rh}h 隔离仓`, `${rh}h Quarantine`),
                      items: cands.envs,
                      selectedSet: sc.selectedEnvs,
                      getKey: (e) => e.path,
                      getName: (e) => formatEnvDisplayName(e),
                      getSub: (e) => `${envReason(e)} · ${e.kind} · ${e.short_path}`,
                    })
                  : ''
              }
              ${
                cands.caches.length > 0
                  ? renderCategory({
                      cat: 'caches',
                      title: tr('开发缓存', 'Official Developer Caches'),
                      sub:
                        sc.scope === 'caches'
                          ? tr('调用官方安全命令即时清理', 'Official prune CLI')
                          : tr('默认不选，清理后无法还原', 'Official prune CLI · opt-in'),
                      tag: tr('不进隔离仓', 'No Quarantine'),
                      tagWarn: true,
                      items: cands.caches,
                      selectedSet: sc.selectedCaches,
                      getKey: (c) => c.id,
                      getName: (c) => c.name,
                      getSub: (c) => c.clean_hint || c.short_path,
                    })
                  : ''
              }`
        }
      </div>
      <div class="confirm-modal-foot">
        <div style="font-size:11px;color:var(--ink-3)">${esc(footHint)}</div>
        <div class="confirm-foot-right">
          ${sc.running ? '' : `<button class="btn" data-action="close-smart-clean">${esc(tr('取消', 'Cancel'))}</button>`}
          <button class="btn btn-primary" ${canRunSmartClean() ? '' : 'disabled'} data-action="confirm-smart-clean">
            ${icons.clean(13)}
            <span>${esc(
              totalSelCount === 0
                ? tr('请至少勾选 1 项', 'Select items')
                : qCount && !cCount
                  ? tr(`确认隔离 ${qCount} 项`, `Quarantine ${qCount}`)
                  : tr(`确认清理 ${totalSelCount} 项`, `Clean ${totalSelCount}`),
            )}</span>
          </button>
        </div>
      </div>
    </div>
  </div>`;
}
