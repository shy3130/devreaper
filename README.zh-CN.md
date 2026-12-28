<p align="center">
  <img src="assets/logo.svg" width="64" height="64" alt="DevReaper">
</p>

<h1 align="center">DevReaper</h1>

<p align="center">
  多 AI 编程 Agent 的本机运行时与磁盘管家——跨 9+ 主流工具管好重复环境、废弃 Git Worktree、监听端口、重型临时盘与实验成果归档。
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-27272a?style=flat&labelColor=18181b" alt="支持 macOS、Linux、Windows">
  <img src="https://img.shields.io/badge/Rust-single%20binary-ea580c?style=flat&labelColor=18181b" alt="Rust 单文件">
  <a href="#ai-接入"><img src="https://img.shields.io/badge/AI%20Agents-MCP%20%C2%B7%20Hooks%20%C2%B7%20Skill-0969da?style=flat&labelColor=18181b" alt="支持 AI Agent 与 Harness（MCP、Hooks、Skill）"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0%20%2F%20Commercial-2da44e?style=flat&labelColor=18181b" alt="AGPL-3.0 与商业双授权"></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong><br>
  <a href="#为什么做-devreaper">为什么做</a> ·
  <a href="#核心亮点">核心亮点</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#系统架构">系统架构</a> ·
  <a href="#终端界面tui">终端 TUI</a> ·
  <a href="#ai-接入">AI 接入</a> ·
  <a href="docs/usage.zh-CN.md">完整文档</a>
</p>

## 为什么做 DevReaper

同时开着 **Codex、Claude Code、Cursor、OpenCode、Antigravity** 等多个 AI 编程工具并行干活，开发机很快就会失控：重复建出的 `.venv` / `node_modules` / `target` 越堆越多，分支合完的 **Git Worktree** 带着几 GB 构建产物留在盘里，忘了关的开发服务占着一堆端口，长任务塞满临时盘，本地 **AI 模型权重** 和 **容器虚拟盘** 也悄悄吃掉几十上百 GB。普通清盘工具只列大目录，既不懂活环境与 Worktree 安全边界，也不知道该先留住哪些小成果。

**DevReaper 是面向多 Agent 开发场景的单文件离线 Rust 本机管家**：通过一键安装的 Skill、MCP（13 个工具 + 4 个提示词）与会话 Hook，让 Agent 主动复用已有环境、起服务前先查端口、审计 Git Worktree 与重型模型/容器占用、先把报告与指标归档，再把临时大文件安全移进可还原隔离仓。不接 AI，也能用自带 TUI 或网页控制台单独使用。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-zh-dark.png">
  <img src="docs/images/overview-zh-light.png" width="100%" alt="DevReaper 网页概况已选中全部磁盘。Main 与 Work SSD 合计可用 796.25 GiB，7 项预计可清理 12.50 GiB。状态栏显示 5 个项目，已接入 4 个 AI 工具。">
</picture>

<p align="center">
  <sub>内置网页控制台「概况」：多卷自动汇总并去重 APFS 共享容器，点「预览清理」逐项核对后再移入可还原隔离仓。</sub>
</p>

### 和普通磁盘清理工具的区别

| 对比点 | 普通磁盘清理工具（如 CleanMyMac / WinDirStat / `ncdu`） | DevReaper |
| --- | --- | --- |
| **什么时候介入** | 硬盘快满后手动扫一遍、手动挑目录删 | 直接融进多 Agent 工作流：复用环境、查端口与 Worktree、先归档再隔离 |
| **看不看得懂开发环境** | 只按目录体积和路径展示，不管谁在用 | 识别 12+ 开发栈、Git Worktree 与本机监听端口，执行前实时重查进程、打开文件和定时任务 |
| **小成果归档与多 Agent** | 不分大块临时文件和有价值的产出，也不知道是哪个 Agent 建的 | 先把报告、指标等小成果核对归档（默认单文件 ≤ 5 MiB，后续可检索复用），再隔离临时目录；多 Agent 共用目录只算一次 |
| **删错了怎么办** | 多数直接删除或简单清缓存，不好恢复 | 默认移进同卷隔离仓（保留期可调）；删 Python 环境前自动备份依赖，不可还原缓存默认不勾选 |

## 核心亮点

- **对话里直接用，成果归档可复用**：接入后在聊天里直接查盘、查项目端口（`list_ports`）、审计 Git Worktree（`list_worktrees`）、只读透视本地模型与容器占用（`inspect_storage`）、托管长任务或预览清理，不用切出去手敲 `du` / `lsof` / `rm`。发起任何清理都必须经过 `confirm_token` 人工确认，永久删除只能在本地界面操作；不接 AI 也能直接用 TUI 或网页单独操作。
- **主流 AI Agent / Harness 一键适配**：一条 `devreaper setup` 写好 Skill、MCP（13 工具 + 4 提示词）和会话钩子/插件，改配置前自动留一份 `.devreaper.bak` 备份。已支持 **Codex、Claude Code、Cursor、OpenCode、Antigravity、Grok Build、Muse Code、Pi、DeepSeek Harness** 并持续扩展；本机账本只记路径与体积变化，不存对话和命令原文。
- **Git Worktree 安全回收 & 重型资产只读透视**：`devreaper worktree list` / `clean` 识别已合并或已缺失的关联工作树及其内嵌 `target`/`node_modules`/`.venv` 体积，严格保护有未提交改动、未合并提交、已锁定、含 `.env` 或活跃进程占用的工作树（不使用 `--force`）。`devreaper storage` 按真实分配磁盘块只读透视 HuggingFace、Ollama、LM Studio、Playwright、OrbStack、Docker、Colima 占用，绝不误删。
- **五层防误删，不乱动活目录**：清理前先挡掉系统禁区和软链接，执行前实时重查活跃进程、打开文件和定时任务，跳过 60 秒内刚写入的目录；跨多块磁盘自动汇总，并去重 macOS 的 APFS 共享容器。
- **单文件离线运行，覆盖 12+ 开发栈**：纯 Rust 编译，覆盖 Python、Node.js、Rust、Go、C/C++、Java、.NET、Flutter/Dart、Swift/Xcode、PHP、Ruby、CocoaPods 的环境、构建产物和临时目录，无需 Node.js 或 Rust 环境，不联网、不上传任何数据。

## 快速开始

单文件 Rust 程序，原生支持 **macOS、Linux 和 Windows**，无需 Node.js 或 Rust 环境，纯本机离线运行。

**macOS · Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.ps1 | iex
```

<details>
<summary>其他方式：Homebrew Formula / 指定版本 / 卸载 / 从源码编译</summary>

- **Homebrew（macOS / Linux）**：每次 GitHub Release 会自动基于 `SHA256SUMS.txt` 生成并附带带校验的 `devreaper.rb`（由 `scripts/generate_homebrew_formula.py` 生成），下载后可直接 `brew install --formula ./devreaper.rb`（配置 `HOMEBREW_TAP_TOKEN` 后也可在发版时自动同步至 Homebrew tap）。
- **指定版本安装（macOS / Linux）**：`curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh -s -- --version v0.2.0`
- **卸载二进制（保留配置与数据）**：`curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh -s -- --uninstall`
- **从源码编译安装**（需要稳定版 [Rust 与 Cargo](https://rustup.rs/)）：

```sh
cargo install --git https://github.com/shy3130/devreaper --locked
```

</details>

安装后一步接入你的 AI Agent，或直接打开本机界面：

```sh
devreaper setup --dry-run                                # 预览本机已检测到的 AI Agent / Harness 适配方案
devreaper setup                                          # 一键接入（或用 --target codex/claude/cursor 指定客户端）
devreaper                                                # 打开全屏终端界面（TUI）
devreaper ui                                             # 打开内置网页控制台（GUI，监听 127.0.0.1）
devreaper ports                                          # 查看本机 TCP 监听端口、进程和工作目录
devreaper worktree list                                  # 审计关联 Git Worktree 状态、安全锁与内嵌构建体积
devreaper storage                                        # 只读透视本地 AI 模型、浏览器运行时与容器虚拟盘占用
devreaper task run --name trial -- python3 experiment.py # 手动托管长任务：自动归档小成果，隔离临时文件
```

> 接入后重启/新建 Agent 会话即可直接在对话里使用 DevReaper。网页控制台登录链接含本机访问凭据，请勿分享；再次执行 `devreaper ui` 自动复用已有实例，按 `Ctrl+C` 停止。

**不知道 Agent 把服务开在哪个端口？** 网页按 `P` 打开「监听端口」，在终端界面按 `6`。按 `/` 搜索项目名、目录、进程或端口。也可以在仓库根目录运行 [`devreaper ports --workspace .`](docs/usage.zh-CN.md#查看项目端口)。

## 系统架构

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-zh-dark.svg">
  <img src="docs/images/architecture-zh-light.svg" width="100%" alt="DevReaper 三层系统架构：交互与接入层（含 AI Agent / Harness）、本地核心引擎、五道防误删安全锁与同卷隔离仓。">
</picture>

<p align="center">
  <sub>终端 TUI、网页控制台（GUI）、JSON CLI 与 MCP Server 共用同一套本地 Rust 引擎，按「先查复用 → 隔离追踪 → 归档再清理」运转。</sub>
</p>

## 终端界面（TUI）

运行 `devreaper` 打开全屏终端界面，支持鼠标与键盘操作：按 `d` 切换磁盘，`1`–`8` 切换概览、环境、临时目录、缓存、隔离仓、端口、Worktree 与重型资产，`?` 查看帮助，`L` 切换语言，`q` 退出。

<img src="docs/images/tui-overview-zh.png" width="100%" alt="终端概览已选中最左侧的全部磁盘，右侧依次是 Main 和 Work SSD。合计可用 796.25 GiB，预计可释放 12.50 GiB。">

<details>
<summary>展开查看：活跃进程自动锁定 & 跨双卷隔离确认</summary>

选中目录即可查看占用进程，正被 Python 使用的 `spectrum/.venv` 自动锁定无法误勾；按 `空格` 勾选，`c` 预览确认，`i` 加保护，`z` 暂停/恢复进程（macOS / Linux）。

<img src="docs/images/tui-zh.png" width="100%" alt="DevReaper 终端已勾选两个构建目录。光标所在的 spectrum/.venv 正被 Python 进程占用，已锁定。">

<img src="docs/images/tui-review-zh.png" width="100%" alt="终端清理确认框标明涉及两个卷。Main 的 atlas/target 占 6.00 GiB，Work SSD 的 notes/.next 占 2.00 GiB，回收方式为隔离仓。">

</details>

## 安全清理

偏好图形界面时运行 `devreaper ui` 打开内置网页控制台（GUI）。概况预计可清理 **12.50 GiB**，预览默认只勾选 **10.50 GiB**：构建产物（`target`、`.next` 等）与临时运行目录默认移入**隔离仓**（保留期可配置、默认 24 小时，随时原路还原，彻底清除后才释放空间）；剩下的 **2.00 GiB** 为不可还原的 Go / npm 缓存，留给你手动确认。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/preview-zh-dark.png">
    <img src="docs/images/preview-zh-light.png" width="560" alt="全部磁盘的清理预览。已选 5 项，共 10.50 GiB，将移入隔离仓。展开的构建目录包括 Main 上的 atlas/target 和 Work SSD 上的 notes/.next。两项开发缓存均未勾选。">
  </picture>
</p>

> [!WARNING]
> **后台守卫默认关闭。** 开启后会自动清除已到期隔离项：某盘可用空间低于 **30 GiB** 时发出预警；低于 **15 GiB** 时可能提前清除该盘隔离项；若临时目录总占用同时超过 **20 GiB** 全局预算，还可能永久删除该盘符合条件的临时文件。[启用前请阅读守卫规则。](docs/usage.zh-CN.md#后台守卫)

## AI 接入

接入客户端后，直接用自然语言交代重型任务。Agent 会先调用 `env_advise` 和 `check_budget` 检查已有环境与历史结果，再按产出价值自动选择托管模式（`--archive` 归档小成果后隔离、`--scratch-only` 仅隔离纯临时文件、拿不准时原样保留现场）；普通编译与测试照常运行。

```text
用过去十年的数据跑全量回测，比较 200 组参数，
保存每组的收益和最大回撤，最后总结哪几组最稳。
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/projects-zh-dark.png">
  <img src="docs/images/projects-zh-light.png" width="100%" alt="项目空间按根目录列出五个示例项目，显示最近活动、使用过的 Agent、磁盘占用和清理建议。atlas 占用 9.00 GiB，可预览清理 7.75 GiB。">
</picture>

**多个 Agent 共用同一目录只算一次。** 图中 Claude Code 与 Codex 共用 `atlas/target`（**6.00 GiB**），项目合计占用为 **9.00 GiB**；单项目预览自动排除全局缓存与跨项目共用文件。如果 Agent 可读当前仓库，可让它先读 [llms.txt](llms.txt)。

<details>
<summary>展开查看：AI 客户端一键配置界面 & atlas 独占/共用统计明细</summary>

在网页控制台「AI 接入」可直接开关已支持的 AI Agent / Harness 客户端并复制提问卡片；展开项目「Agent 统计」可核对独占空间（各 1.50 GiB）、共用构建目录（6.00 GiB）及清理后仍保留的历史累计新增。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/agents-zh-dark.png">
    <img src="docs/images/agents-zh-light.png" width="710" alt="AI 接入示例。Claude Code、Codex、Cursor 和 Pi 已接入。展开 Codex 可查看 Skill 规则、MCP 工具和会话 Hook 的状态。">
  </picture>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/stats-zh-dark.png">
  <img src="docs/images/stats-zh-light.png" width="100%" alt="atlas 的 Agent 统计。Codex 累计新增 5.50 GiB，Claude Code 累计新增 3.50 GiB。两者各独占 1.50 GiB，共用同一份 6.00 GiB 的构建目录。">
</picture>

</details>

### 支持的 AI Agent / Harness、Hook 与通用 Skill

运行 `devreaper setup --dry-run` 预览本机适配方案，修改已有配置前自动留一份 `.devreaper.bak` 备份；也可按需单独传 `--skill`、`--mcp` 或 `--hooks`。

| AI Agent / Harness | `--target` | 支持组件 | Hook / 插件追踪事件 |
| --- | --- | --- | --- |
| **Codex** | `codex` | Skill · MCP · Hooks | `SessionStart`、`PreToolUse`（Bash）、`PostToolUse`（Bash / `apply_patch`） |
| **Claude Code** | `claude` | Skill · MCP · Hooks | `SessionStart`、`PreToolUse`、`PostToolUse`（Bash / Write / Edit） |
| **Cursor** | `cursor` | Skill · MCP · Hooks | `sessionStart`、`beforeShellExecution`、`afterShellExecution`、`afterFileEdit` |
| **Antigravity** | `antigravity` | Skill · MCP · 客户端插件 | 插件托管 `hooks.json`（会话启动与工具前后事件） |
| **Grok Build** | `grok` | Skill · MCP · Hooks | `SessionStart`、`PreToolUse`、`PostToolUse`、`PostToolUseFailure` |
| **Muse Code** | `muse` | Skill · MCP · Hooks | `SessionStart`、`PreToolUse`、`PostToolUse`、`PostToolUseFailure` |
| **OpenCode** | `opencode` | Skill · MCP · 服务端插件 | `plugins/devreaper.js`（`tool.execute.before` / `after`） |
| **Pi（桌面 / CLI）** | `pi` | Skill · 插件/扩展 · CLI | Pi Roam / 桌面插件或 CLI 扩展（`tool_call` 与工具前后事件） |
| **DeepSeek Harness** | `dsh` | Skill · Cordis 插件 · CLI | `tracking.mjs` + `cordis.patch.yml`（工具前后事件） |
| **其他兼容客户端** | `agents` | 通用 Skill（`SKILL.md`） | 不含自动追踪；任意支持 MCP 的客户端可手动接入 `devreaper mcp` |

```sh
devreaper skill install --target agents                 # 安装通用 Skill 到 ~/.agents/skills/devreaper/SKILL.md
devreaper skill install --dir /path/to/skills/devreaper # 写入自定义目录（适配任意支持 SKILL.md 的客户端）
devreaper skill print                                   # 打印内置 SKILL.md 内容
devreaper setup --target codex --hooks                  # 仅安装 Hook 自动追踪（也可单独传 --skill / --mcp）
```

> 默认配置路径、环境变量（`CODEX_HOME`、`GROK_HOME`、`DSH_HOME`、`XDG_CONFIG_HOME`）与 13 个 MCP 工具说明详见 [AI 接入指南](docs/agents.zh-CN.md#支持的客户端)。

## 文档与开发

| 文档 | 内容 |
| --- | --- |
| [命令指南](docs/usage.zh-CN.md) | [12+ 生态扫描规则](docs/usage.zh-CN.md#扫描范围)、[Git Worktree 与重型资产透视](docs/usage.zh-CN.md#审计-git-worktree)、[预览与还原](docs/usage.zh-CN.md#预览与还原)、[实验归档](docs/usage.zh-CN.md#实验归档)、[后台守卫](docs/usage.zh-CN.md#后台守卫)、[配置与卸载](docs/usage.zh-CN.md#配置与卸载) |
| [AI 接入指南](docs/agents.zh-CN.md) | [支持的 AI 客户端](docs/agents.zh-CN.md#支持的客户端)、[13 个 MCP 工具](docs/agents.zh-CN.md#让-agent-调用工具)、[托管长任务](docs/agents.zh-CN.md#托管长任务)、[统计口径](docs/agents.zh-CN.md#统计口径)、[本机数据](docs/agents.zh-CN.md#本机数据) |
| [贡献指南](CONTRIBUTING.zh-CN.md) | 本地编译测试、[DCO 1.1](DCO) 逐次签名与 [CLA v1.0](CLA.md#简体中文) PR 确认流程 |
| [llms.txt](llms.txt) | 供 AI 编程助手快速索引仓库文档与 [SKILL.md](skills/devreaper/SKILL.md) |

```sh
cargo build --release --locked && cargo test --locked
```

修改前端界面请[重新构建并更新内嵌网页](docs/usage.zh-CN.md#修改界面)。提交 PR 需使用 `git commit -s` 签署 DCO 并在 PR 评论区确认一次 CLA（保留你的著作权，并允许用于开源与商业版本）。

## 双授权

版权所有 © 2026 DevReaper 贡献者。本项目采用双授权：

- **开源授权（[AGPL-3.0-only](LICENSE)）** — 个人与企业在公司电脑上免费使用原版工具无需付费；分发修改版或对外提供修改版网络服务时，请遵守第 4–6 条与第 13 条源码提供义务。
- **商业授权（[COMMERCIAL.md](COMMERCIAL.md#商业授权)）** — 如需闭源分发修改版或豁免源码义务，请联系 [shy3130@qq.com](mailto:shy3130@qq.com) 另签书面协议。

## 社区

本开源项目已链接并认可 [LINUX DO 社区](https://linux.do/)。
