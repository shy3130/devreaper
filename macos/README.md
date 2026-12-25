# DevReaper macOS 本地安装包

把 DevReaper 打包成一个可双击运行的 `DevReaper.app`，以及可用于拖拽安装的 `.dmg`。

形态与本机 `ssd-health`（SSD 状态）一致：

- **菜单栏常驻应用**（`LSUIElement=1`，无 Dock 图标，只保留托盘图标）。
- 主窗口内嵌 DevReaper 现有 Web 控制台（`WKWebView`），**不使用系统浏览器**。
- 点击窗口红色关闭按钮只会**隐藏窗口**，App 与本地服务继续在托盘驻留；
  点托盘图标 →「显示主窗口」可重新打开。
- 托盘菜单「退出 DevReaper」或 `⌘Q` 才会真正结束，并停止内置的本地服务进程。

本地控制台只监听 `127.0.0.1`，带随机 Token 鉴权。

## 构建

在仓库根目录执行：

```bash
bash scripts/build-macos-app.sh
```

脚本会自动编译 Rust release 二进制（`cargo build --release --locked`）、用 `swiftc`
编译 Swift 菜单栏启动器、生成图标，然后产出：

- `dist/macos/DevReaper.app`
- `dist/DevReaper-<版本>-macos-<架构>.dmg`

如果已经有编译好的二进制，可以跳过 cargo：

```bash
# 使用现有 target/release/devreaper
bash scripts/build-macos-app.sh --skip-build

# 或指定任意二进制
bash scripts/build-macos-app.sh --binary /path/to/devreaper
```

可选参数：`--version X` 覆盖版本号；`-h` 查看帮助。

## 安装

1. 双击打开 `dist/DevReaper-<版本>-macos-<架构>.dmg`。
2. 把 `DevReaper.app` 拖到 `Applications` 文件夹。
3. 首次打开如被系统拦截（未签名），可在「访达」里右键 App →「打开」，或到「系统设置 → 隐私与安全性」中点「仍要打开」。

## 用法

- 双击 `DevReaper.app`：打开主窗口，窗口内直接显示控制台；同时菜单栏出现磁盘图标。
  内置服务以 `--dedicated` 独立启动，与终端里已运行的 `devreaper ui` 互不抢占或复用。
- 点击窗口关闭按钮：窗口隐藏，App 继续在菜单栏驻留，本地服务不中断。
- 点击菜单栏图标：
  - **显示主窗口**：重新打开控制台窗口。
  - **重新加载页面**：刷新内嵌的控制台。
  - **退出 DevReaper**：结束 App 并停止本地服务。

## 首次权限提示（macOS TCC）

内置控制台会扫描 `~/Desktop`、`~/Documents` 等工作区，首次打开时 macOS 可能弹出
“DevReaper 想访问“桌面”文件夹/“文稿”文件夹中的文件”，点 **允许** 即可。

构建脚本默认使用本机长期签名证书 **DevReaper Local Signing**（不是 ad-hoc），
所以 TCC 授权记录跨重新编译保持不变，**不会每次重编都重新弹窗**。
如果本机还没有该证书，先运行一次：

```bash
bash scripts/setup-local-signing.sh
```

（证书只保存在本机登录钥匙串 `~/.config/devreaper-signing`，仅用于本地个人签名。）

## 说明

- 该安装包仅供个人本地使用，**未做 Apple 开发者签名/公证**，只做了本地自签名证书签名，
  因此首次打开可能触发 Gatekeeper 提示；若没有本地证书则会退回 ad-hoc 签名
  （此时每次重编后 TCC 权限会重新询问）。
- 控制台仅绑定 `127.0.0.1`，不会暴露到局域网。
- 构建产物位于 `dist/`，已被 `.gitignore` 忽略，不会被提交。
