[DevReaper](../README.zh-CN.md) / **Agent 接入** · [English](agents.md) · [命令指南](usage.zh-CN.md)

# 接入 AI 编程助手

**想在「项目空间」看到项目，先开启自动追踪，再在新会话里执行一次本机构建。** 想直接问 AI 哪些目录占空间，可以给它安装命令使用说明，或连接工具服务。两种功能可以独立使用。

| 想做什么 | 接入选项 | 安装内容 |
| --- | --- | --- |
| 让 Agent 学会使用命令行 | `--skill` | 本机的 [SKILL.md](../skills/devreaper/SKILL.md)，包含命令示例和清理建议 |
| 让 Agent 按需调用工具 | `--mcp` | 由客户端启动的 [MCP 工具服务](#让-agent-调用工具)，使用模型上下文协议 |
| 自动记录项目活动 | `--hooks` | 由客户端触发的事件钩子或插件，报告本机文件和命令活动 |

## 先接入一个客户端

先启动一次客户端，让它创建配置。可以在「设置 → AI 接入」操作，也可以使用命令行。以 Codex 为例，先预览配置路径和变更内容。

```sh
devreaper setup --target codex --dry-run
```

- **对话调用和自动追踪都需要**，运行 `devreaper setup --target codex`，安装 Skill、MCP 配置和会话钩子。[试试让 Agent 托管一次回测](../README.zh-CN.md#ai-接入)。
- **只需要自动追踪**，在预览命令后加上 `--hooks`，核对后运行 `devreaper setup --target codex --hooks`。只装钩子时，即使客户端显示「待补齐」，仍然可以记录会话。

1. 打开 [Codex Hooks](https://learn.chatgpt.com/docs/hooks) 设置，或在 Codex CLI 中运行 `/hooks`。核对可执行文件路径，只信任确认过的三条 DevReaper 事件。命令变更后可能需要重新确认。
2. 在项目里**新建会话**，让 Codex 在本机执行一次常规构建。例如在可信的 Rust 项目里执行 `cargo build`。
3. 在「AI 接入」查看是否显示「有会话记录」。打开「项目空间」，点进项目查看「Agent 统计」和「会话记录」。也可以在 `devreaper session show` 后加上会话 ID 或唯一前缀，核对指定会话。

```sh
devreaper session list --json
devreaper session show --json
```

**已配置，暂无记录**表示已写入配置，但尚未收到匹配的会话。请核对客户端当前使用的配置、钩子信任状态，以及是否已重新加载。**有会话记录**表示该客户端曾上报过事件。核对当前会话时，还要比对 ID。没有实际占用也没测到新增的会话不会出现在「项目空间」。

Codex 的 `SessionStart` 提供工作目录。DevReaper 按调用 ID 配对 Bash 命令的 `PreToolUse` 和 `PostToolUse`。只在写入后收到的 `apply_patch` 事件可以关联临时文件，但无法据此测出新增量。

## 在 Codex 侧栏打开 DevReaper

安装本地插件后，点击桌面端左侧的 **DevReaper** 即可打开全屏面板，也能从会话侧面板进入。点「监听端口」或按 `P` 查看本机服务。无需启动网页控制台。

在仓库根目录执行以下命令。需要 Rust、Node.js 和支持 `codex plugin` 的 Codex CLI。打包目录必须是新目录，请保留它作为本地插件来源。

```sh
cargo build --release --locked
node scripts/package-codex-panel.mjs "$HOME/.local/share/devreaper/codex-panel"
codex plugin marketplace add "$HOME/.local/share/devreaper/codex-panel"
codex plugin add devreaper@devreaper-local
```

如果入口尚未出现，完全退出再打开桌面端。可以用 `codex plugin list --marketplace devreaper-local --json` 核对安装状态。插件自带打包时的程序副本，使用 `mcp --panel` 提供[侧栏和会话入口](https://developers.openai.com/plugins/build/extensions)。面板可操作现有的清理、隔离和设置功能。它不会重复注册给模型的工具或安装跟踪钩子。

移除面板用 `codex plugin remove devreaper@devreaper-local`，再运行 `codex plugin marketplace remove devreaper-local`。原有的 `devreaper setup --target codex` 接入保持不变。

## 支持的客户端

把第二列的值用于 `--target`。运行 `devreaper setup --dry-run --json` 查看本机实际选中的配置路径和可执行文件。

| 客户端 | 目标 | 追踪方式与工具 |
| --- | --- | --- |
| Codex | `codex` | 钩子 · MCP |
| Claude Code | `claude` | 钩子 · MCP |
| Cursor | `cursor` | 钩子 · MCP |
| Antigravity | `antigravity` | 客户端插件 · MCP |
| [Grok Build](https://github.com/xai-org/grok-build/blob/main/crates/codegen/xai-grok-pager/docs/user-guide/10-hooks.md) | `grok` | 钩子 · MCP |
| [Muse Code](https://meta-models.github.io/muse-code-sdk/1.4/guides/extend/hooks/) | `muse` | 钩子 · MCP |
| [OpenCode](https://opencode.ai/docs/build/plugins/server) | `opencode` | 服务端插件 · MCP |
| [Pi 桌面版](https://github.com/earendil-works/pi/blob/main/apps/p4/README.md) / [命令行版](https://docs.pi.dev/latest/extensions) | `pi` | 插件或扩展 · 命令行 |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/subsystems/tools.md) | `dsh` | Cordis 插件 · 命令行 |

<details>
<summary>查看默认配置路径</summary>

- **Codex** `~/.codex/hooks.json` · MCP 配置在 `~/.codex/config.toml`
- **Claude Code** `~/.claude/settings.json` · MCP 配置在 `~/.claude.json`
- **Cursor** `~/.cursor/hooks.json` · MCP 配置在 `~/.cursor/mcp.json`
- **Antigravity** `~/.gemini/config/plugins/devreaper/` 下的插件 · 插件或 `~/.gemini/antigravity/mcp_config.json`
- **Grok Build** `~/.grok/hooks/devreaper.json` · MCP 配置在 `~/.grok/config.toml`
- **Muse Code** `~/.config/muse/settings.json` · MCP 配置在同一文件
- **OpenCode** `~/.config/opencode/plugins/devreaper.js` · MCP 配置在 `~/.config/opencode/opencode.json`
- **Pi** 命令行扩展 `~/.pi/agent/extensions/devreaper.js` · Pi Roam 插件 `~/.config/pi/plugins/devreaper/` · Pi Roam 技能 `~/.config/pi/skills/devreaper/` · 旧版桌面插件 `~/.config/pi/pis/<profile>/plugins/devreaper/`
- **DeepSeek Harness** `~/.dsh/devreaper/tracking.mjs` · `~/.dsh/profiles/<profile>/cordis.patch.yml`

</details>

- **Antigravity** 显示「在插件中管理」时，DevReaper 插件负责管理 `hooks.json` 和自动追踪。没有该插件时，接入命令只能添加 Skill 和 MCP 配置。
- **Cursor** 追踪会话开始、命令执行和文件编辑。旧版接入可以重新同步，补上 `sessionStart`。**Grok Build** 会过滤来自 Claude Code 和 Cursor 兼容钩子的重复事件。
- **OpenCode** 使用服务端插件，支持 V2 和提供 `server()` 入口的 V1。V2 在首次提问或调用工具时关联工作目录。
- **Pi 桌面版** 为本机会话加载插件。Pi Roam 的多个配置共享同一份插件。从旧版升级后，运行 `devreaper setup --target pi` 并重新打开 Pi。命令行版重启或执行 `/reload` 即可。
- **DeepSeek Harness** 通过各配置的 `cordis.patch.yml` 加载插件。请先启动一次客户端，确认 `~/.dsh/profiles/` 下对应配置目录里已有 `cordis.yml` 或 `cordis.patch.yml`，再同步并重启。新增配置后请重新同步。即使 DSH 把其他独立设置追加到 DevReaper 的结束注释之前，同步和卸载也会保留这些设置。若注册项重复或脚本路径、标记被改动，可用 `devreaper setup --target dsh --hooks --dry-run` 查看受影响的文件。

如果 `CODEX_HOME` 是绝对路径，Codex 的**钩子**会写入该目录。Skill 和 MCP 请分别核对路径。Grok Build 和 DeepSeek Harness 支持 `GROK_HOME` 和 `DSH_HOME`。Muse Code 和 OpenCode 会使用已设置的 `XDG_CONFIG_HOME`。

要接入所有检测到的客户端，先用 `devreaper setup --dry-run` 预览，再运行 `devreaper setup`。不指定组件时，会接入各客户端支持的全部组件。首次修改已有的共享配置文件时会生成一份 `.devreaper.bak` 备份。

其他能读取通用技能目录的客户端可用 `devreaper skill install --target agents` 安装到 `~/.agents/skills/devreaper/SKILL.md`。用 `devreaper skill print` 查看内容，或用 `devreaper skill install --dir /path/to/skills/devreaper` 在自定义目录下写入 `SKILL.md`。单独安装 Skill 无法自动采集会话事件。

## 统计口径

**「项目空间」统计磁盘占用。** 同一 Git 仓库下的子目录合并到最近的仓库根目录。嵌套仓库、子模块和独立工作树各自统计。没有 Git 仓库时，依次查找 pnpm 或 Go 工作区、最近的项目清单，最后使用原工作目录。

| 指标 | 怎么看 |
| --- | --- |
| 累计新增 | 保留期内，按路径累加命令执行前后测得的正增长。删除文件不会扣减历史新增，重新生成还会再计入。 |
| 独占空间 | 当前只有本项目的这个 Agent 用过的空间，可能包含会话开始前就存在的文件。 |
| 共用空间 | 其他 Agent 或项目也用过的空间。多行可能包含同一份文件，请看去重后的项目或顶部合计。 |
| 可清理 | 当前通过清理检查的路径。多个项目共用的文件在「跨项目共用」中统一处理。 |

例如，Codex 新建一个 **10 MiB** 的临时文件，清理后这份文件的「累计新增」仍是 **10 MiB**，「独占空间」和「共用空间」都回到 **0 B**。如果两个 Agent 用过同一个 **6 GiB** 构建目录，两行都可能显示 **6 GiB 共用空间**，合计只增加 **6 GiB**。

- 在「空间明细」中查看会话使用过或新建的路径。「全部关联」还会列出证据较弱的关联。按 `C` 预览当前项目筛选范围内的可清理项。全局缓存和跨项目共用文件不进入该预览。
- **未记录**表示没有可靠的前后测量，**部分记录**表示只测到部分活动。超时、已知命令重叠、只有写入后通知的编辑和后台写入都可能导致缺失。其他程序同时写入同一路径也会影响测量。
- 当前有占用或曾测到新增的项目才会显示。顶部汇总按路径和会话分别去重。移入隔离仓后原路径占用归零，[彻底清除](usage.zh-CN.md#预览与还原)后才会释放空间。

## 托管长任务

**接入后，直接描述要做的事即可。** 比如「跑十年数据的全量回测，比较 200 组参数，保存指标」。Agent 结合任务规模、临时文件量和结果保存方式做判断。在可信项目里，能分开存放成果和临时文件的前台任务适合托管。解释代码、只改脚本、快速验证、交互程序、后台服务和输出去向不明的任务照常执行。也可直接说「这次不要托管」。

在 **设置 → AI 接入 → 自动防护** 中，「自动托管长任务」默认开启，依赖会话记录。关闭它可以保留追踪，手动托管也仍可使用。命令行可用 `devreaper config set session.auto_manage_tasks false`，将 `false` 换为 `true` 可恢复。开关只影响新任务。

**智能归档任务成果** 默认开启。Agent 先判断是否需要托管，再看结果对后续工作有没有用。普通编译、单元测试、代码检查和安装依赖通常直接执行。批量处理要看最终交付的是可复用的分析结果，还是可重建的中间文件。

| Agent 的判断 | 放在 `--` 前的选项 | 成功结束后 |
| --- | --- | --- |
| 值得复用的指标、对比或研究结论 | `--auto --archive` | 归档非空成果，核对副本后隔离本次目录。普通构建日志无需归档。 |
| 明确只有临时文件，例如将交付物放在外部的大型构建 | `--auto --scratch-only` | 校验通过后只隔离私有任务目录，不生成实验归档。结果目录中有任何内容或任务目录出现未知条目时保留现场。 |
| 价值或归属不确定，或旧版客户端没有选择 | `--auto` | 保留整个目录，不归档、不隔离。 |

运行 `devreaper config set session.auto_archive_tasks false` 可关闭智能归档，改为 `true` 可恢复。启动和结束时开关都开启，才允许自动归档或隔离。关闭时所有托管任务都保留现场，仍可使用 `devreaper archive create` 手动归档。已有归档和隔离仓记录沿用原有策略。

Codex、Claude Code、Cursor 和 Antigravity 在会话启动时向模型提供判断规则。Pi 桌面版在本地工作区的系统提示中加入规则，命令行版在 Agent 开始工作前加入规则。其他客户端可通过支持的 MCP 初始化说明或 Skill 获取规则。更新后建议新开会话。实际采用取决于客户端和模型，需要本机命令权限。Hook 不改写命令，不替用户批准执行。Codex 的临时占用提醒会发给模型，推测关联的文件可能属于其他进程。

自动托管会拦截重复托管，禁止自动使用超限中止或跨工作树复用。任务失败、仍有进程使用、目录无法核验或成果未完整归档时保留现场。会话停顿、结束或切换项目都不会触发清理。

### 手动托管

可以复制「AI 接入 → 托管长任务」的提问，使用 MCP 提示词 `managed_experiment`，或直接执行下方命令。

先让 Agent 运行 `devreaper env advise --workspace . --json`，查看 `managed_run` 中的项目 Python 环境、临时空间预算和这个工作目录最近 3 次托管归档的 ID。用 `devreaper archive show ID` 核对已有结果，再决定是否重跑。

例如，在项目的 `experiment.py` 中用标准临时目录存放可重建的中间文件，把需要保存的指标写进结果目录。

```python
import os
import tempfile
from pathlib import Path

scratch = Path(tempfile.gettempdir())
results = Path(os.environ["DEVREAPER_RESULTS_DIR"])
(scratch / "sample.bin").write_bytes(b"x" * 1024 * 1024)
(results / "metrics.json").write_text('{"score": 42}', encoding="utf-8")
```

```sh
devreaper task run --dry-run --name trial -- python3 experiment.py
devreaper task run --name trial -- python3 experiment.py
```

| 阶段 | DevReaper 的行为 |
| --- | --- |
| 选环境 | 保留已激活的 Python 或 Conda 环境。直接调用 `python` 或 `python3` 时，未激活环境则检查当前目录的 `.venv` 和 `venv`，并核对 `.python-version`。`--python off` 沿用原命令，`--python temporary` 创建本次专用的虚拟环境。 |
| 复用其他工作树 | 仅当指定 `--reuse-from 路径`，才会尝试复用同一 Git 仓库其他工作树的 Python 环境或 Cargo 的 `target`。识别到的依赖文件须匹配。请先确认来源可信、所需依赖已安装，避免修改共享依赖。 |
| 监测占用 | `TMPDIR`、`TMP`、`TEMP` 都指向本次任务的临时目录。对整个任务目录采样，包含结果和专用环境。默认沿用 `guard.tmp_max_gb`（初始为 20 GiB），可用 `--max-temp-mib 2048` 改为 2 GiB。超出预算默认提醒，显式加 `--stop-on-limit` 才会尝试中止。采样有延迟，短时峰值可能漏记。 |
| 保存结果 | 开启智能归档后，手动托管默认归档非空成果。只保存 `DEVREAPER_RESULTS_DIR` 中支持的文件，如 JSON、CSV、Markdown 和 PNG，单个最多 5 MiB，合计最多 50 MiB。逐文件核对内容后，将本次目录移入隔离仓。原有环境、共用目录和任务目录外的文件都不在自动回收范围内。 |
| 保留现场 | 程序失败、检测到后台进程仍在使用，或结果无法完整归档时保留目录。`--keep` 可主动保留。运行 `devreaper task list --json` 查看仍在原位的目录。 |
| 还原或释放 | 按输出的隔离 ID 运行 `devreaper restore apply ID`。保留期由 `quarantine.retention_hours` 决定，默认 24 小时。移入隔离仓时仍占空间。到期后，运行中的网页控制台每 2 分钟检查一次，后续成功隔离的任务或已启用的守卫也会检查。到期时再次核对目录身份和占用情况。已归档任务比对成果副本，纯临时任务核对空结果目录和临时文件统计，核验通过才释放。 |

将命令选项放在 `--` 前。`--json` 在标准错误的最后一行输出任务报告，程序的标准输出原样保留。把原始数据、模型权重和检查点放在任务目录之外。写死到其他目录的文件不会自动纳入预算或归档。请让所有子任务在前台命令结束前完成，需交互、常驻或自行脱离进程组的程序请独立运行。

## 让 Agent 调用工具

支持 MCP 的客户端通过标准输入输出运行 `devreaper mcp`。接入后可以这样问。

> 这个项目里哪些构建目录最占空间？列出路径、大小和仍在使用的项目。只做清理预览，等我确认后再改动文件。

| 目标 | 工具 |
| --- | --- |
| 检查磁盘预算、占用和可复用环境 | `check_budget`、`scan_host`、`env_advise` |
| 只读查看监听端口、Git Worktree 与重型模型/容器占用 | `list_ports`、`list_worktrees`、`inspect_storage` |
| 预览清单，确认后移入隔离仓 | `preview_clean` 返回 `confirm_token`，交给 `quarantine_apply` |
| 查看或还原隔离项 | `quarantine_vault` |
| 保存和查找实验结果 | `archive_create`、`archive_search` |
| 直接执行缓存清理命令 | `clean_cache_safe` |
| 打开监控面板 | `open_monitor` |

请在使用确认令牌前征得用户同意。缓存清理会跳过隔离仓。永久清除等操作在 [MCP Apps 中标为仅应用可见](https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx#L365-L375)，可见性取决于客户端。请按能访问本机文件的工具管理这项服务。

查询缓存时，给 `scan_host` 传入 `scope="caches"`，需要时加上 `cache_filter="cleanable"`。`cache_occupied_bytes` 是实际占用，`cache_cleanable_bytes` 和兼容旧版的 `cache_total_bytes` 是预计可释放量。返回条数受限时，合计仍覆盖所有匹配项。`on_demand=true` 时，`cleanable_bytes=0` 表示工具无法提前估算。

内置提示词包括 `managed_experiment`、`audit_and_clean`、`archive_before_reap` 和 `preflight_env_check`。

## 本机数据

钩子可能在本机将命令或补丁正文传给 DevReaper，用于识别路径。会话账本保存在 `~/.local/share/devreaper/sessions/`，记录 Agent、会话 ID、路径、时间和大小等元数据。路径可能透露项目名称。账本不保存对话、命令正文、补丁正文或工具输出。

`session.retention_days` 默认值为 **7 天**。运行 `devreaper session prune --days 7` 可以删除更早的会话记录，项目文件会保留。分享日志或将工具结果发送给模型前，请检查其中的路径。

## 断开接入

先预览将要移除的 Codex 接入组件。如果只想移除追踪钩子，在命令后加上 `--hooks`。

```sh
devreaper setup --target codex --uninstall --dry-run
```

核对后去掉 `--dry-run`，按预览范围移除组件，再重启客户端。已有会话记录会保留。Antigravity 托管的插件请在该客户端中管理。
