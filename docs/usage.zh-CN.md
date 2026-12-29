[DevReaper](../README.zh-CN.md) / **命令指南** · [English](usage.md) · [Agent 接入](agents.zh-CN.md)

# 扫描、清理与还原

先用只读命令了解占用。只想看当前仓库时，在仓库根目录执行第一条命令，环境扫描范围会限定到当前目录。

```sh
devreaper scan --envs --path .
devreaper scan --tmp
devreaper scan --runtimes
devreaper scan --json --compact
```

## 选择使用方式

| 目的 | 命令 |
| --- | --- |
| 打开本机控制台 | `devreaper ui` |
| 只打印登录地址，不打开浏览器 | `devreaper ui --no-open` |
| 首次启动时指定端口 | `devreaper ui --port 8765` |
| 查看本机 TCP 监听端口和进程 | `devreaper ports` |
| 审计关联 Git Worktree 及内嵌构建体积 | `devreaper worktree list` |
| 只读透视本地 AI 模型、浏览器与容器虚拟盘占用 | `devreaper storage` |
| 打开中文终端交互界面 | `devreaper --lang zh` |
| 快速检查磁盘余量与隔离仓 | `devreaper check --fast --json` |
| 同时检查临时目录与开发环境预算 | `devreaper check --with-envs --json` |
| 查找不同 Git 工作树之间可复用的环境 | `devreaper env advise --workspace . --json` |

控制台只监听 `127.0.0.1`。再次执行启动命令时，即使指定其他端口，也会复用正在运行的服务。浏览器可能新开标签页。切换端口前，请在首次启动的终端按 `Ctrl+C`。登录链接含有访问凭据，请勿分享。

网页控制台和终端启动时默认显示「全部磁盘」。只有一个卷时直接显示卷名。可以在概览点击盘名，或按 `d` 循环切换。手动选盘后，自动刷新会保留选择。若所选磁盘断开，会切回系统盘。切换会清空勾选。排行、环境、临时目录、开发缓存、隔离仓和清理预览都会跟随所选范围。守卫策略和审计记录仍适用于整机。

「全部磁盘」汇总已扫描路径中的匹配项。共用一个 APFS 容器的卷只计算一次容量和可用空间。清理预览会标出每项所在的卷，隔离文件仍留在各自原卷。

终端支持鼠标点击和滚动。按 `L` 切换语言，`4` 进入开发缓存，`o` 在文件管理器中定位选中项。可以用 `--lang zh`、`--lang en` 或环境变量 `DEVREAPER_LANG` 覆盖自动语言检测。

**按 `c` 前先看当前页签。** 在概览按 `c` 可预览当前范围的可清项，已有勾选时只预览勾选项。仅有缓存可清时会打开缓存页。

- **`2` 环境和 `3` 临时盘**　按 `Space` 勾选，`c` 预览，`x` 清空勾选。`i` 切换保护，macOS 或 Linux 上可按 `z` 暂停或恢复进程。
- **`4` 开发缓存**　`Enter`、`c` 或 `y` 直接清理当前可清缓存，不经过隔离仓。
- **`5` 守卫**　用方向键选中隔离项，按小写 `u` 原路还原。大写 `U` 会先确认是否还原当前范围的全部隔离项。`c` 和大写 `P` 分别要求确认永久删除选中项或当前范围的全部隔离项。小写 `p` 在单卷下直接永久删除到期项，选「全部磁盘」时会先要求确认。`e` 修改守卫阈值。

## 查看项目端口

在网页控制台按 `P` 进入「监听端口」，或从「项目空间」打开一个项目，点「端口」只看该项目。在终端界面按 `6`。两处都支持 `/` 搜索项目路径、进程名、进程号（PID）或端口，默认每 3 秒刷新，也可按 `r` 手动刷新。

```sh
devreaper ports                    # 列出本机可见的 TCP 监听端口
devreaper ports --workspace .      # 只看工作目录在当前目录及其子目录中的进程
devreaper ports --port 5173        # 查看谁在监听 5173
devreaper ports --workspace . --json
```

项目按进程工作目录向上查找 Git 仓库或项目清单来识别，无需接入 Agent。结果覆盖本机各卷，无法据此确定是谁启动了服务。多个进程共用一个端口时按 PID 分行，同一进程在同一端口的多个地址会合并。系统权限可能限制进程名或目录的可见性。

网页和 Codex 面板的「监听端口」在「隔离仓」下方。可以复制地址，监听本机回环或全部网卡的服务还可直接点击端口号或「HTTP」尝试用浏览器打开。打开前会再次核对进程和监听地址。无法确认进程或同一端口指向多个服务时，请核对监听地址后手动复制。刷新列表时只读取本机监听表和进程信息，不主动连接服务。数据库和仅支持 HTTPS 的服务请使用对应协议。

只有能确认属于当前用户和已识别项目的进程才会显示「停止」。点击后请核对项目路径、进程号（PID）和该进程监听的全部端口，再点「确认停止」。按 Esc 可取消。在终端界面，按 `s` 查看影响，按 `y` 确认。确认在 60 秒后失效，进程或监听端口变化后也需重新确认。

DevReaper 只请求选中的进程退出，不强制结束，也不连带停止子进程。共用端口的其他进程可能仍在监听，进程管理器也可能重启服务。Windows 上部分服务需要回到原终端停止。

## 审计 Git Worktree

多 Agent 并行开发经常在分支合并后留下大量关联 Git Worktree，每个目录里还拖着几 GB 的 `target`、`node_modules` 或 `.venv`。DevReaper 只审计关联工作树，绝不触碰主仓库目录：

```sh
devreaper worktree list                          # 审计默认扫描范围内的所有关联 Git Worktree
devreaper worktree list --workspace . --json     # 仅审计当前仓库的关联 Worktree
devreaper worktree clean                         # 预览可安全修剪或已合并干净的 Worktree（Dry-Run）
devreaper worktree clean --min-idle-days 3       # 要求已合并 Worktree 至少闲置 3 天再列入预览
devreaper worktree clean --only feature-x --apply
```

- **严格保护项**：主仓库目录、被 `git worktree lock` 锁定的目录、存在未提交或未跟踪改动的工作区、存在未合并提交（`ahead_count > 0`）的分支、包含本地 `.env` / `.env.*` 配置文件的工作树、白名单路径、活跃进程/打开文件占用目录，以及当前终端所在目录。
- 预览和移除前都会检查 Git 忽略的文件，包括子目录里的 `backend/.env` 和 `backend/data/` 中的文件。发现无法确认可重建的文件，或检查不完整时，会跳过整个工作树。`worktree list` 会显示保护原因。可在工作树内运行 `git ls-files --others --ignored --exclude-standard` 核对完整列表。
- 已识别的依赖和构建产物（如 `.venv`、`node_modules`、`target/debug`）仍可随工作树一起移除。请将个人数据保存在产物目录之外。
- `worktree clean --apply` 在复核后调用不带 `--force` 的 `git worktree remove` **直接删除工作树，不经过隔离仓**。对目录已缺失的残留元数据则调用 `git worktree prune`。

## 重型资产只读透视

本地 AI 模型权重、Playwright 浏览器运行时和容器虚拟磁盘为了避免误删，刻意不放入 `devreaper cache list`。如需一键看清这些重型资产实际占了多少空间，可运行只读命令：

```sh
devreaper storage                 # 只读透视 AI 模型、浏览器运行时与 OrbStack/Docker/Colima 实际分配空间
devreaper storage --docker        # 显式追加 `docker system df` 只读明细（3 秒超时）
devreaper storage --min-mb 0 --json
```

Unix 上按实际分配磁盘块统计，稀疏虚拟盘不会虚报占用。结果全部为只读展示，并附带各工具官方管理命令提示（如 `ollama rm`、`huggingface-cli delete-cache`、`docker builder prune`）。

## 预览与还原

在「概况」中选择一个分类查看明细。列表筛选会同时限制批量选择的范围。确认前请核对完整路径和项目名称。

| 界面标记 | 含义 |
| --- | --- |
| 可清理 | 可以进入当前预览。移动前会复查路径和占用情况。 |
| 需确认 | 近期使用过，或默认策略建议保留。请逐项查看。 |
| 暂时保留、使用中、已保护 | 不进入批量清理。可以在详情中查看原因。 |
| 单独清理、仅统计 | 前者需要单独执行工具命令，后者只显示占用。 |

以下命令**只会预览**。清理环境时，如果没有指定状态或名称，默认选择孤立或损坏的环境。

```sh
devreaper clean --target envs --status rebuildable
devreaper clean --target envs --status orphan,stale
devreaper clean --target tmp --keep-latest 3 --min-idle-minutes 30
devreaper clean --target tmp --only render-041
```

`--only` 按子串匹配，可能选中多个路径。核对后，在原命令上追加 `--apply` 才会将符合条件的项目移入隔离仓。执行时会重新扫描，清单可能发生变化。`--trash` 改用系统回收站，`--permanent` 会跳过这两种还原方式。

**想撤回清理**，先运行 `devreaper restore list`，再将 `devreaper restore apply ID` 中的 ID 替换为实际隔离项编号。`devreaper restore apply --all` 会全部还原。如果原路径已有新文件，请先把新文件移到别处。

网页隔离仓里的**批量还原**会预选当前磁盘范围和筛选结果中的可还原项。可以取消勾选，核对原路径、数量和大小后再确认。跨盘同名项目会显示盘名。同一路径有多个版本时，默认选中最新版本，也可以改选旧版。原路径被占用时，旧文件留在隔离仓。

**想彻底释放空间**，请先核对隔离仓。`devreaper restore purge` 永久清除到期项，`devreaper restore purge ID` 清除指定项，`devreaper restore purge --all` 立即清空整个隔离仓。网页在搜索或筛选时会隐藏清空按钮。

## 扫描范围

默认在用户主目录中查找项目。可以重复使用 `--path` 指定多个根目录。加上 `--no-node-modules` 或 `--no-build-artifacts` 可跳过对应类别。扫描会检查文件和项目标记，不会执行项目的构建脚本。

工作区在外接盘时，打开「设置 → 清理与扫描 → 额外扫描目录」。可以输入路径，点「选择」浏览文件夹，或直接选磁盘。「通过文件定位目录」会填入文件所在的文件夹。核对路径后点「添加」。只想扫描一个工作区时，选它所在的文件夹即可。

连接多块磁盘时，悬停或点击侧栏、概况页顶部的盘名即可查看各盘剩余空间。选中磁盘后，扫描结果和清理预览才会切换。选「全部磁盘」可以跨盘查看结果，已配置的扫描目录保持不变。

在 macOS 上，多个 APFS 卷可以共享同一容器的空间。「全部磁盘」只计算一次共享容量和可用空间。卷配额是这个卷的使用上限，不会增加总容量。单独选中一个卷时，仍按该卷的限制显示可用空间，清理预览也只列出该卷上的项目。

| 项目或工具 | 常见路径和判断依据 |
| --- | --- |
| Python、Node.js、PHP、Ruby、CocoaPods | `.venv`、Conda 和 Poetry 环境、`node_modules`、`vendor`、`vendor/bundle` 和 `Pods`。近期使用情况会影响清理建议，基础运行时受保护。 |
| Rust、Maven、Gradle、Next.js、Nuxt、SvelteKit | `target`、`build`、`.next`、`.nuxt` 和 `.svelte-kit`。检查项目清单和 1 MiB 大小门槛。 |
| C 和 C++ | `build`、`out`、`obj` 和 `cmake-build-*`。核对 CMake 的源码位置或 Make 的构建依据。 |
| .NET、Flutter、Dart、Swift | 识别 `bin`、`obj`、`.dart_tool`、`build`、`.build` 中符合条件的编译产物或还原缓存。 |
| Xcode | 识别 DerivedData 中的索引、模块缓存与中间文件。保留 Products、SourcePackages 和日志。 |
| Vite、Vue | `.vite` 和 `.vite-temp` 可单独选择。嵌套缓存只统计一次。`dist` 可能正在部署，默认保留。 |
| Python 工具缓存 | 有对应源文件的 `__pycache__`，以及能确认结构的 pytest、Ruff、mypy 缓存。 |

临时文件按名称前缀分组。默认策略保留最近几批，同时检查活跃进程和打开的文件。可以把项目路径或临时文件名模式加入保护白名单，后续扫描会继续应用。在「我的规则」中解除保护不会删除文件。

### 开发缓存

```sh
devreaper cache list --json
devreaper cache list --filter cleanable
devreaper cache list --filter read-only
```

单项达到 **10 MiB** 才会进入清单。侧栏显示实际占用，预计可释放空间仅汇总能确定清理范围的项目。磁盘图只计算选中卷上的占用。

- **可预估**的项目包括 npm 的 `_cacache`、支持的 pip HTTP 和 wheel 缓存、[Conda 下载压缩包](https://docs.conda.io/projects/conda/en/stable/commands/clean.html)，以及分开计算的 Go 编译缓存与模块缓存。
- **单独清理**的项目包括 [pnpm](https://pnpm.io/cli/store)、[uv](https://docs.astral.sh/uv/concepts/cache/) 和 Homebrew。工具自行判断要移除的内容，清理后的大小可能不变。Homebrew 还有可能移除软件旧版本。
- **仅统计**的项目包括 Cargo 依赖源码和 Git 依赖、Maven 本地仓库、Gradle 共享缓存。容器镜像、OrbStack 虚拟磁盘和 AI 模型不在缓存清单里。

**缓存命令立即执行。** `devreaper cache clean go-build` 清理 Go 编译缓存，`go-mod` 单独针对模块缓存。其他示例包括 `devreaper cache clean conda` 和 `devreaper cache clean pnpm`。操作前请核对编号和路径。开发缓存页的批量预览会预先选中符合条件的缓存，从「概况」进入时则默认不勾选。

`freed_bytes` 表示目标在磁盘上的占用减少了多少。文件系统快照、共享数据块和同时发生的写入都可能导致磁盘可用空间的变化与该数值不同。

## 实验归档

新任务可以用 `devreaper task run --name trial -- python3 experiment.py` [托管运行](agents.zh-CN.md#托管长任务)，将小型结果写入 `DEVREAPER_RESULTS_DIR`。已有文件可以用下面的命令手动归档。

清理实验目录前，先保留报告和选定的产物。下面的示例假设 `./runs/demo` 和 `summary.md` 已存在。

```sh
devreaper archive create --name demo --from ./runs/demo --summary-file summary.md
devreaper archive list
devreaper archive search "demo" --json
```

用 `devreaper archive show ID` 核对实际保存的内容。归档包含文件清单和选中的小文件，默认**单个最多 5 MiB，合计最多 50 MiB**。「仅记录」表示没有复制任何源文件。其他重要文件请另行备份。

创建归档时加 `--reap` 会在归档成功后预览隔离源目录的计划，只有同时加上 `--apply` 才会移动源目录。

## 后台守卫

守卫是可选功能。决定是否安装前，可以查看状态并预演一次巡检。

```sh
devreaper guard status
devreaper guard run --once --dry-run
devreaper guard logs
```

> [!WARNING]
> 守卫首次巡检就可能永久清除已到期的隔离项。启用前请先检查隔离仓。

默认配置下，守卫分别判断以下条件。

| 触发条件 | 守卫的操作 |
| --- | --- |
| 某个受监控磁盘的可用空间低于 **30 GiB** | 发送低盘预警。单独触发这条预警不会删除文件。 |
| 所有受监控临时目录的总占用超过 **20 GiB** | 从最旧的文件开始，挑选符合条件的临时文件，目标是把总占用降到预算的 75%。默认移入隔离仓。 |
| 某个受监控磁盘的可用空间低于 **15 GiB** | 可能提前清除该盘未到期的隔离项。如果临时目录总占用也超出预算，守卫会永久删除该盘上被选中的临时文件。其他磁盘仍按各自的剩余空间和配置的清理策略处理。 |

`devreaper guard install` 通过 launchd、systemd 或 Windows 任务计划启动后台服务。`devreaper guard uninstall` 停止并移除服务。如果显示的状态与预期不符，请同时检查系统服务管理器。名称相似的命令行可能被误判为守卫。

## 配置与卸载

配置保存在 `~/.config/devreaper/config.toml`。以下示例创建缺失的默认配置、查看配置、修改临时目录预算并添加两条保护规则。请把示例路径换成自己的路径。

```sh
devreaper config init
devreaper config show
devreaper config set guard.tmp_max_gb 25
devreaper config protect env ~/code/atlas/.venv
devreaper config protect tmp "render-*"
```

使用 `config unprotect` 搭配原来的类型和目标即可移除规则。macOS 和 Linux 上可以用 `devreaper process freeze PID` 暂停进程，用 `devreaper process resume PID` 恢复。操作前请确认进程归属和编号。

卸载前，先停止并移除已安装的守卫，[断开接入过的客户端](agents.zh-CN.md#断开接入)，再还原需要的隔离文件。停止控制台后，通过 Cargo 安装的用户可以执行 `cargo uninstall devreaper`。`~/.config/devreaper` 和 `~/.local/share/devreaper` 下的配置、归档和会话记录会保留。

## 修改界面

Rust 程序内嵌 `src/mcp/monitor.html`。修改 `ui/src` 后，在仓库根目录使用 Node.js 24 和 npm 重新构建。

```sh
npm --prefix ui ci
npm --prefix ui run typecheck
npm --prefix ui test
npm --prefix ui run build
cargo build --release --locked
```

Windows 持续集成还会运行 `npm --prefix ui run test:browser`。本地复测需要安装 Chrome，供 Playwright 操作面板。成功用例会在系统默认浏览器中打开一个临时本机页面。其余用例用隔离的启动器模拟失败、服务关闭和超时，不修改系统默认浏览器。

macOS 或 Linux 可以运行 `./dev-ui.sh` 监听文件变化。脚本用 `DEVREAPER_APP_HTML` 启动独立预览。只预览时请省略 `--rebuild`，这个选项还会覆盖 `~/.local/bin/devreaper`。
