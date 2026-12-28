import { sumBytes } from '../cleanup.ts';
import { icons } from '../icons.ts';
import { esc, fmtBytes, retentionHours, shortDateTime, tr } from '../console/format.ts';
import { ui } from '../console/store.ts';
import { selectedRestores, type EntryForm, type PendingAction } from '../console/types.ts';
import { scopeLabel } from '../console/volume.ts';
import { cachePolicy } from './inspectors.ts';

export function quarantineHint() {
  return ui.live?.guard?.running
    ? tr('隔离不立即释放空间。守卫到期清理，磁盘空间紧张时可能提前清理。', 'Quarantine keeps files on disk. Guard purges them on expiry or earlier if space is critical.')
    : tr('隔离不立即释放空间。守卫未开启，需手动清空或开启守卫。', 'Quarantined files stay on disk. Empty them manually or enable Guard for automatic cleanup.');
}

function renderEntryForm(form: EntryForm) {
  const archive = form.mode === 'archive';
  const env = form.mode === 'env';
  const title = archive ? tr('新建归档', 'New archive') : tr('添加保护', 'Add protection');
  const submitting = ui.busyKey === 'entry';
  const disabled = submitting ? 'disabled' : '';
  const label = archive ? tr('实验文件或目录', 'Experiment file or folder') : env
    ? tr('要保护的环境或项目路径', 'Environment or project path') : tr('临时文件或目录名', 'Temporary file or folder name');
  const hint = archive
    ? tr('复制报告、数据表和代码等支持的文件，单个最多 5 MiB，合计最多 50 MiB。超出范围的文件不会复制，原文件保持不动。', 'Copies supported reports, data and code up to 5 MiB per file and 50 MiB total. Other files are skipped. Originals stay in place.')
    : env ? tr('清理时会跳过这个路径以及下属的环境和构建目录。', 'Cleanup skips this path and all environments and builds below it.')
      : tr('只填名称，无需路径。* 代表任意长度的文字，? 代表一个字符。规则对所有临时目录生效。', 'Enter a name without a path. Use * for any number of characters or ? for one. Applies across temporary folders.');
  const placeholder = archive ? '~/Project/demo/results' : env ? '~/Project/demo/.venv' : 'my-job-*';
  return `<div class="modal-backdrop" data-ui-key="entry" data-action="cancel-pending">
    <form class="confirm-modal entry-modal" role="dialog" aria-modal="true" aria-label="${title}" data-stop="1" tabindex="-1" autocomplete="off">
      <div class="confirm-modal-head">
        <span class="confirm-modal-title">${archive ? icons.archive(16) : icons.shieldCheck(16)}${title}</span>
        <button type="button" class="icon-btn" ${disabled} data-action="cancel-pending" aria-label="${tr('关闭', 'Close')}">${icons.x(14)}</button>
      </div>
      <div class="confirm-modal-body">
        ${archive ? '' : `<div class="entry-modes" role="group" aria-label="${tr('保护范围', 'Rule type')}">
          <button type="button" data-action="rule-mode" data-mode="env" aria-pressed="${env}" ${disabled}>${icons.box(14)}${tr('环境与构建', 'Environments')}</button>
          <button type="button" data-action="rule-mode" data-mode="tmp" aria-pressed="${!env}" ${disabled}>${icons.folder(14)}${tr('临时目录', 'Temp files')}</button>
        </div>`}
        <label>${label}<input id="entry-target" name="target" spellcheck="false" aria-describedby="entry-hint entry-error"
          value="${esc(form.target)}" placeholder="${placeholder}" ${disabled}></label>
        ${archive ? `<label>${tr('归档名称（选填）', 'Name (optional)')}<input name="name" placeholder="${tr('默认使用文件或目录名', 'Defaults to the file or folder name')}" value="${esc(form.name)}" ${disabled}></label>
          <label>${tr('实验备注（选填）', 'Note (optional)')}<input name="note" placeholder="${tr('记录参数或结论，方便以后搜索', 'Add parameters or a conclusion to search later')}" value="${esc(form.note)}" ${disabled}></label>` : ''}
        <div class="entry-hint" id="entry-hint">${hint}</div>
        <div class="entry-error" id="entry-error" role="alert">${esc(form.error)}</div>
      </div>
      <div class="confirm-modal-foot">
        <button type="button" class="btn" data-action="cancel-pending" ${disabled}>${tr('取消', 'Cancel')}</button>
        <button class="btn btn-primary" type="submit" ${submitting || !form.target.trim() ? 'disabled' : ''}>
          ${submitting ? tr('正在保存…', 'Saving…') : archive ? tr('创建归档', 'Create archive') : tr('加入白名单', 'Add protection')}
        </button>
      </div>
    </form>
  </div>`;
}

function renderArchiveFiles(act: Extract<PendingAction, {kind: 'archive-files'}>) {
  const title = tr('已保存的文件', 'Saved files');
  return `<div class="modal-backdrop" data-ui-key="archive-files" data-action="cancel-pending">
    <div class="confirm-modal archive-files" role="dialog" aria-label="${title}" aria-modal="true" tabindex="-1" data-stop="1">
      <div class="confirm-modal-head">
        <span class="confirm-modal-title">${icons.archive(15)}${title}</span>
        <button class="icon-btn" data-action="cancel-pending" aria-label="${tr('关闭', 'Close')}">${icons.x(14)}</button>
      </div>
      <div class="confirm-modal-body">
        <strong>${esc(act.archive.name)}</strong>
        ${act.error ? `<div role="alert" class="entry-error">${esc(act.error)}</div>`
          : !act.files ? `<span role="status">${tr('正在读取文件清单…', 'Reading file list…')}</span>`
          : act.files.map(f => `<div class="archive-file"><span>${esc(f.rel_path)}</span><strong>${fmtBytes(f.size_bytes)}</strong></div>`).join('')
            || tr('这份归档只保存了实验记录。', 'This archive only contains an experiment record.')}
      </div>
    </div>
  </div>`;
}

export function renderConfirmModal(): string {
  if (!ui.pendingAction) return '';
  const act = ui.pendingAction;
  if (act.kind === 'entry') return renderEntryForm(act);
  if (act.kind === 'archive-files') return renderArchiveFiles(act);
  const isBusy = ui.busyKey !== null;
  const rh = retentionHours(ui.live);

  let tone: 'warn' | 'danger' | 'restore' = 'warn';
  let iconHtml = icons.clock(14);
  let title = '';
  let stepBadge = '';
  let targetName = '';
  let targetSize = '';
  let targetPath = '';
  let descHtml = '';
  let leftFoot = '';
  let rightFoot = '';

  if (act.kind === 'stop-port') {
    const { listener, ports, shared_ports } = act.preview;
    const list = (items: number[]) => items.map(p => ':' + p).join(', ');
    tone = 'danger';
    iconHtml = icons.stopCircle();
    title = tr(`停止监听 :${listener.port} 的进程？`, `Stop the process listening on :${listener.port}?`);
    targetName = listener.process ?? '';
    targetSize = `PID ${listener.pid}`;
    targetPath = listener.cwd ?? '';
    descHtml = esc(tr(
      `将请求这个进程退出，正在处理的请求可能中断。受影响的端口有 ${list(ports)}。`,
      `This requests a process shutdown and may interrupt active requests on ${list(ports)}.`,
    ));
    if (shared_ports.length) descHtml += `<br><strong>${esc(tr(
      `${list(shared_ports)} 还有其他进程在监听，停止后可能仍被占用。`,
      `Other processes also listen on ${list(shared_ports)}. These ports may remain in use.`,
    ))}</strong>`;
    rightFoot = `
      <button type="button" class="btn" data-action="cancel-pending">${tr('取消', 'Cancel')}</button>
      <button type="button" class="btn btn-danger" ${isBusy ? 'disabled' : ''} data-action="confirm-stop-port">
        ${tr('确认停止', 'Confirm stop')}</button>`;
  } else if (act.kind === 'clean-worktrees') {
    const { plan } = act.preview;
    tone = 'warn';
    iconHtml = icons.worktree(14);
    title = tr(
      `安全清理 ${plan.item_count} 个 Git Worktree？`,
      `Safely clean ${plan.item_count} Git worktree(s)?`,
    );
    targetName = tr('仅移除已合并干净项 / 修剪缺失元数据', 'Clean merged worktrees & prune missing metadata only');
    targetSize = fmtBytes(plan.total_reclaim_bytes);
    const listHtml = plan.items.slice(0, 12).map(it => `<div class="wt-confirm-row">
      <span class="mono">${esc(it.action === 'git worktree prune' ? '[prune] ' : '')}${esc(it.short_path)}</span>
      <strong class="mono num">${fmtBytes(it.size_bytes)}</strong>
    </div>`).join('') + (plan.items.length > 12 ? `<div class="wt-reason">… +${plan.items.length - 12}</div>` : '');
    descHtml = `${esc(tr(
      '执行前将再次校验无未提交改动、无未合并提交、无锁定、无 .env 且无活跃进程占用，且不使用 --force。',
      'Re-verifies clean working tree, merged commits, unlocked, no .env files, and no active processes before running without --force.',
    ))}<div class="wt-confirm-list">${listHtml}</div>`;
    rightFoot = `
      <button type="button" class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
      <button type="button" class="btn btn-ok" ${isBusy ? 'disabled' : ''} data-action="confirm-clean-worktrees">
        ${icons.clean(13)}${esc(tr('确认清理', 'Confirm clean'))}</button>`;
  } else if (act.kind === 'quarantine-tmp') {
    title = tr(`移入 ${rh}h 隔离仓`, `Move to ${rh}h Quarantine`);
    targetName = act.name;
    targetSize = fmtBytes(act.sizeBytes);
    targetPath = act.path;
    descHtml = esc(tr('移入后可从隔离仓还原。', 'Restore this item from Quarantine.') + ' ' + quarantineHint());
    rightFoot = `
      <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
      <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="confirm-q-tmp" data-path="${esc(act.path)}">${icons.clock(13)}${esc(tr('确认移入隔离仓', 'Move to Quarantine'))}</button>`;
  } else if (act.kind === 'purge-tmp') {
    tone = 'danger';
    iconHtml = icons.alert(14);
    targetName = act.name;
    targetSize = fmtBytes(act.sizeBytes);
    targetPath = act.path;
    if (act.step === 1) {
      title = tr('永久删除确认', 'Permanent Delete');
      stepBadge = '1 / 2';
      descHtml = tr(
        `将<strong>跳过隔离仓直接彻底删除</strong>并立刻释放空间，删除后无法通过 DevReaper 还原。如果拿不准，建议改用 ${rh}h 隔离仓。`,
        `<strong>Bypasses Quarantine</strong> and permanently deletes this item immediately. Use ${rh}h Quarantine if unsure.`,
      );
      leftFoot = `<button class="btn btn-xs" ${isBusy ? 'disabled' : ''} data-action="confirm-q-tmp" data-path="${esc(act.path)}">${icons.clock(12)}${esc(tr(`改用 ${rh}h 隔离仓`, 'Quarantine Instead'))}</button>`;
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="step2-purge-tmp" data-path="${esc(act.path)}" data-name="${esc(act.name)}" data-size="${act.sizeBytes}">${esc(tr('下一步 (1/2)', 'Continue (1/2)'))}</button>`;
    } else {
      title = tr('最终删除确认', 'Final Confirmation');
      stepBadge = '2 / 2';
      descHtml = tr(
        '即将<strong>永久删除</strong>上述目录，操作<strong>不可逆</strong>。请确认路径无误后再执行。',
        'About to <strong>permanently delete</strong> this path. This action is <strong>irreversible</strong>.',
      );
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-danger" ${isBusy ? 'disabled' : ''} data-action="confirm-purge-tmp" data-path="${esc(act.path)}">${icons.trash(13)}${esc(tr('确认永久删除', 'Delete Permanently'))}</button>`;
    }
  } else if (act.kind === 'quarantine-env') {
    const build = ui.hostScan?.envs.some(e => e.path === act.path && e.status === 'rebuildable');
    title = build
      ? tr(`构建产物移入 ${rh}h 隔离仓`, 'Quarantine Build Output')
      : tr(`环境移入 ${rh}h 隔离仓`, 'Quarantine Environment');
    targetName = act.name;
    targetSize = fmtBytes(act.sizeBytes);
    targetPath = act.path;
    descHtml = esc((build
      ? tr('下次构建会重新生成这些文件，编译可能更慢。', 'Rebuilding these files may slow the next build.')
      : tr('没有依赖清单的 Python 环境会先备份包清单。', 'Python environments without a manifest get a package list backup.'))
      + ' ' + quarantineHint());
    rightFoot = `
      <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
      <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="confirm-q-env" data-path="${esc(act.path)}">${icons.clock(13)}${esc(tr('确认移入隔离仓', 'Move to Quarantine'))}</button>`;
  } else if (act.kind === 'purge-env') {
    tone = 'danger';
    iconHtml = icons.alert(14);
    targetName = act.name;
    targetSize = fmtBytes(act.sizeBytes);
    targetPath = act.path;
    if (act.step === 1) {
      title = tr('永久删除环境确认', 'Delete Environment Permanently');
      stepBadge = '1 / 2';
      descHtml = tr(
        `将<strong>跳过隔离仓彻底删除</strong>该环境/构建目录，操作不可撤回。建议优先选择可随时还原的 ${rh}h 隔离仓。`,
        '<strong>Bypasses Quarantine</strong> and permanently deletes this environment immediately. Irreversible.',
      );
      leftFoot = `<button class="btn btn-xs" ${isBusy ? 'disabled' : ''} data-action="confirm-q-env" data-path="${esc(act.path)}">${icons.clock(12)}${esc(tr(`改用 ${rh}h 隔离仓`, 'Quarantine Instead'))}</button>`;
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="step2-purge-env" data-path="${esc(act.path)}" data-name="${esc(act.name)}" data-size="${act.sizeBytes}">${esc(tr('下一步 (1/2)', 'Continue (1/2)'))}</button>`;
    } else {
      title = tr('最终删除确认', 'Final Confirmation');
      stepBadge = '2 / 2';
      descHtml = tr(
        '即将<strong>永久删除</strong>上述环境目录，无法恢复！请再次核对路径。',
        'About to <strong>permanently delete</strong> this environment directory. Cannot be undone!',
      );
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-danger" ${isBusy ? 'disabled' : ''} data-action="confirm-purge-env" data-path="${esc(act.path)}">${icons.trash(13)}${esc(tr('确认永久删除', 'Delete Permanently'))}</button>`;
    }
  } else if (act.kind === 'clean-cache') {
    iconHtml = icons.clean(14);
    title = tr('运行官方安全清理', 'Run Safe Cache Cleanup');
    targetName = act.name;
    targetSize = act.sizeBytes ? tr(`预计最多 ${fmtBytes(act.sizeBytes)}`, `Up to ${fmtBytes(act.sizeBytes)}`) : tr('清理后确定', 'Known after cleanup');
    targetPath = act.hint ?? '';
    const details = act.sizeBytes
      ? tr('执行后会显示缓存占用的实际变化。', 'Cache usage is measured before and after cleanup.')
      : tr('清理前无法预估，可能释放 0 B。', 'The amount cannot be estimated and may be 0 B.');
    descHtml = esc([cachePolicy(act.hint), details, tr('此操作无法从隔离仓恢复。', 'This action bypasses Quarantine.')].filter(Boolean).join(' '));
    rightFoot = `
      <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
      <button class="btn btn-primary" ${isBusy ? 'disabled' : ''} data-action="confirm-clean-cache" data-id="${esc(act.id)}">${icons.clean(13)}${esc(tr('确认清理', 'Run Cleanup'))}</button>`;
  } else if (act.kind === 'restore-batch') {
    tone = 'restore';
    iconHtml = icons.undo(14);
    title = tr('批量还原', 'Batch restore');
    const picked = selectedRestores(act);
    const total = act.defaults.size;
    targetName = act.scope;
    targetSize = tr(`已选 ${picked.length} 项`, `${picked.length} selected`) + ' · ' + fmtBytes(sumBytes(picked));
    const skip = act.skipped ? tr(`已排除 ${act.skipped} 项路径被占用或磁盘不可用的记录。`,
      `Excluded ${act.skipped} item(s) with occupied paths or unavailable volumes. `) : '';
    const versions = act.versions.size ? tr('同一路径只能还原一个版本，默认选中最新版本。', 'Choose one version per path. The newest is selected by default. ') : '';
    descHtml = `<div class="restore-picker">
      <label class="restore-all"><input class="cb" type="checkbox" data-action="toggle-restore-all"
        data-indeterminate="${picked.length && picked.length < total ? 1 : 0}" ${picked.length === total ? 'checked' : ''} />
        ${tr(`全选可还原项（${total}）`, `Select all restorable items (${total})`)}</label>
      <div class="smart-cat-list">${act.ready.map(q => `
        <label class="smart-item-row" data-ui-key="restore-${esc(q.id)}">
          <input class="cb" type="checkbox" data-action="toggle-restore" data-id="${esc(q.id)}" ${act.selected.get(q.original_path) === q.id ? 'checked' : ''} />
          <span class="smart-item-name" title="${esc(q.original_path)}">
            <span class="smart-item-main">${esc(q.label)}${act.versions.has(q.original_path)
              ? ' · ' + esc(shortDateTime(q.quarantined_at)) + (act.defaults.get(q.original_path) === q.id ? tr('（最新）', ' (newest)') : '') : ''}</span>
            <span class="smart-item-path">${esc(q.original_path)}</span>
          </span>
          <span class="smart-item-size">${fmtBytes(q.size_bytes)}</span>
        </label>`).join('')}</div>
    </div>${skip}${versions}${tr('文件将放回原位置，已有文件不会被覆盖。', 'Files return to their original paths. Existing files are never overwritten.')}`;
    rightFoot = `<button class="btn" data-action="cancel-pending">${tr('取消', 'Cancel')}</button>
      <button class="btn btn-primary" ${isBusy || !picked.length ? 'disabled' : ''} data-action="confirm-restore-batch">${icons.undo(13)}${tr('确认还原', 'Restore selected')}</button>`;
  } else if (act.kind === 'purge-q') {
    tone = 'danger';
    iconHtml = icons.alert(14);
    targetName = act.name;
    targetSize = fmtBytes(act.sizeBytes);
    targetPath = act.originalPath ?? '';
    if (act.step === 1) {
      title = tr('永久释放隔离项', 'Purge Quarantined Item');
      stepBadge = '1 / 2';
      descHtml = tr(
        `提前从 ${rh}h 隔离仓<strong>彻底清除</strong>该条目并立即释放磁盘空间，之后无法再原路还原。`,
        'Immediately and <strong>permanently deletes</strong> this quarantined item to free space. Cannot be restored.',
      );
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="step2-purge-q" data-id="${esc(act.id)}" data-name="${esc(act.name)}" data-size="${act.sizeBytes}" data-path="${esc(act.originalPath ?? '')}">${esc(tr('下一步 (1/2)', 'Continue (1/2)'))}</button>`;
    } else {
      title = tr('最终释放确认', 'Final Purge Confirmation');
      stepBadge = '2 / 2';
      descHtml = tr(
        '即将<strong>永久释放</strong>该隔离项，操作不可撤销！',
        'About to <strong>permanently purge</strong> this item. Irreversible!',
      );
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-danger" ${isBusy ? 'disabled' : ''} data-action="confirm-purge-q" data-id="${esc(act.id)}">${icons.trash(13)}${esc(tr('确认永久释放', 'Purge Permanently'))}</button>`;
    }
  } else if (act.kind === 'purge-q-all') {
    tone = 'danger';
    iconHtml = icons.alert(14);
    targetName = tr(`清空隔离仓 ${act.ids.length} 项`, `Purge ${act.ids.length} quarantined item(s)`) + scopeLabel();
    targetSize = fmtBytes(act.totalBytes);
    if (act.step === 1) {
      title = tr('清空隔离仓确认', 'Purge Quarantine Vault');
      stepBadge = '1 / 2';
      descHtml = tr(
        '将<strong>永久删除以上范围内的隔离项</strong>，删除后无法还原。',
        '<strong>Permanently delete the listed items.</strong> This cannot be undone.',
      );
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="step2-purge-q-all">${esc(tr('下一步 (1/2)', 'Continue (1/2)'))}</button>`;
    } else {
      title = tr('最终清空确认', 'Final Purge All Confirmation');
      stepBadge = '2 / 2';
      descHtml = tr(
        `即将<strong>永久清空全部 ${act.ids.length} 项</strong>（释放 ${fmtBytes(act.totalBytes)}），无法恢复！`,
        `About to <strong>permanently purge all ${act.ids.length} item(s)</strong> (${fmtBytes(act.totalBytes)}). Irreversible!`,
      );
      rightFoot = `
        <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
        <button class="btn btn-danger" ${isBusy ? 'disabled' : ''} data-action="confirm-purge-q-all">${icons.trash(13)}${esc(tr('确认永久清空', 'Purge All'))}</button>`;
    }
  } else if (act.kind === 'batch-quarantine') {
    title = tr(`批量移入 ${rh}h 隔离仓`, 'Batch Move to Quarantine');
    targetName = tr(`已勾选 ${act.paths.length} 项`, `${act.paths.length} Selected Item(s)`);
    targetSize = fmtBytes(act.totalBytes);
    targetPath =
      act.paths.slice(0, 4).join('\n') +
      (act.paths.length > 4 ? `\n… +${act.paths.length - 4}` : '');
    descHtml = esc(tr('选中项可从隔离仓逐条还原。', 'Restore individual items from Quarantine.') + ' ' + quarantineHint());
    rightFoot = `
      <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
      <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="confirm-batch-q">${icons.clock(13)}${esc(tr('确认批量隔离', 'Quarantine Selected'))}</button>`;
  } else if (act.kind === 'remove-rule') {
    title = tr('解除这条保护规则？', 'Remove this protection rule?');
    targetName = act.rule.kind === 'env' ? tr('环境与构建', 'Environments and builds') : tr('临时目录', 'Temporary files');
    targetPath = act.rule.target;
    iconHtml = icons.shield(15);
    descHtml = tr('解除保护不会删除文件。下次清理时，符合条件的项目可能会进入清理清单。',
      'Removing this rule leaves files intact. Eligible matches may appear in future cleanup lists.');
    rightFoot = `<button class="btn" data-action="cancel-pending">${tr('取消', 'Cancel')}</button>
      <button class="btn btn-warn" ${isBusy ? 'disabled' : ''} data-action="confirm-remove-rule">${tr('解除保护', 'Remove protection')}</button>`;
  } else if (act.kind === 'guard-uninstall') {
    iconHtml = icons.power(14);
    title = tr('停用后台防爆守卫', 'Disable Background Guard');
    targetName = tr(`后台守卫服务 (${act.manager})`, `Guard Daemon (${act.manager})`);
    descHtml = esc(
      tr(
        `停用并卸载后台守护后，${rh}h 隔离仓到期自动释放、低盘急救与桌面预警将暂停，需要手动释放空间或随时重新开启。`,
        `Disabling Guard stops ${rh}h Quarantine auto-expiry, low-disk emergency purge, and alerts until re-enabled.`,
      ),
    );
    rightFoot = `
      <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
      <button class="btn btn-danger-ghost" ${isBusy ? 'disabled' : ''} data-action="confirm-guard-uninstall">${icons.power(13)}${esc(tr('确认停用守卫', 'Disable Guard'))}</button>`;
  } else if (act.kind === 'agent-disconnect') {
    iconHtml = icons.power(14);
    title = tr('断开 AI 工具接入', 'Disconnect AI Tool');
    targetName = act.name;
    descHtml = esc(
      tr(
        '仅移除 DevReaper 写入的 Skill / MCP / Hook 节点，不会改动你原有的插件或规则（修改前已生成 .devreaper.bak 备份）。已打开的客户端窗口需重启后完全生效。',
        'Removes only DevReaper-managed Skill / MCP / Hook entries while keeping your existing configs and .devreaper.bak backup. Restart any open client window to fully apply.',
      ),
    );
    rightFoot = `
      <button class="btn" data-action="cancel-pending">${esc(tr('取消', 'Cancel'))}</button>
      <button class="btn btn-danger-ghost" ${isBusy ? 'disabled' : ''} data-action="confirm-agent-disconnect" data-target="${esc(act.target)}">${icons.power(13)}${esc(tr('确认断开', 'Disconnect'))}</button>`;
  }

  return `<div class="modal-backdrop" data-ui-key="confirm-${act.kind}-${'step' in act ? act.step : 0}" data-action="cancel-pending">
    <div class="confirm-modal ${tone}" role="dialog" tabindex="-1" aria-modal="true" aria-label="${esc(title)}" data-stop="1">
      <div class="confirm-modal-head">
        <span class="confirm-modal-title">${iconHtml}<span>${esc(title)}</span>${stepBadge ? `<span class="step-badge">${stepBadge}</span>` : ''}</span>
        <button class="icon-btn" data-action="cancel-pending" title="${esc(tr('关闭', 'Close'))}">${icons.x(13)}</button>
      </div>
      <div class="confirm-modal-body">
        ${
          targetName
            ? `<div class="confirm-target-row">
                <span class="confirm-target-name">${esc(targetName)}</span>
                ${targetSize ? `<span class="confirm-target-size">${esc(targetSize)}</span>` : ''}
              </div>`
            : ''
        }
        ${targetPath ? `<div class="path-box" style="white-space:pre-wrap">${esc(targetPath)}</div>` : ''}
        <div class="confirm-desc">${descHtml}</div>
      </div>
      <div class="confirm-modal-foot">
        <div>${leftFoot}</div>
        <div class="confirm-foot-right">${rightFoot}</div>
      </div>
    </div>
  </div>`;
}
