<p align="center">
  <img src="assets/logo.svg" width="64" height="64" alt="DevReaper">
</p>

<h1 align="center">DevReaper</h1>

<p align="center">
  One local runtime &amp; disk guard for AI coding agents — tame duplicate envs, stale Git worktrees, stray ports, and heavy scratch across 9+ tools.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-27272a?style=flat&labelColor=18181b" alt="macOS, Linux and Windows">
  <img src="https://img.shields.io/badge/Rust-single%20binary-ea580c?style=flat&labelColor=18181b" alt="Rust single binary">
  <a href="#ai-agents"><img src="https://img.shields.io/badge/AI%20Agents-MCP%20%C2%B7%20Hooks%20%C2%B7%20Skill-0969da?style=flat&labelColor=18181b" alt="AI Agents and Harnesses (MCP, Hooks, Skill)"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0%20%2F%20Commercial-2da44e?style=flat&labelColor=18181b" alt="AGPL-3.0 and Commercial licensing"></a>
</p>

<p align="center">
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a><br>
  <a href="#why-devreaper">Why DevReaper</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#terminal-ui-tui">TUI</a> ·
  <a href="#ai-agents">AI agents</a> ·
  <a href="docs/usage.md">Docs</a>
</p>

## Why DevReaper

Running multiple AI coding agents and harnesses in parallel — **Codex, Claude Code, Cursor, OpenCode, Antigravity**, and more — quickly turns a dev machine messy: duplicate `.venv` / `node_modules` / `target` folders pile up, merged **Git worktrees** stay behind with gigabytes of build artifacts, stray dev servers keep old ports busy, and long experiments fill your drive while hiding where local **AI models** and **container VMs** consume space. General disk cleaners only list big folders; they do not understand live dev stacks, worktree safety, or which small findings to preserve.

**DevReaper is a single offline Rust control plane for multi-agent development**: via one-command Skill, MCP (13 tools + 4 prompts), and session hooks, agents reuse environments, check active project ports before spawning servers, inspect Git worktrees and heavy model/container footprints, archive small experiment findings first, and move bulky scratch into a reversible quarantine vault. Without AI, the built-in TUI and web console work standalone too.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-en-dark.png">
  <img src="docs/images/overview-en-light.png" width="100%" alt="DevReaper Overview with All volumes selected. Main and Work SSD have 796.25 GiB free. Seven cleanup candidates total 12.50 GiB. The status bar shows five projects and four connected AI tools.">
</picture>

<p align="center">
  <sub>Built-in web console <strong>Overview</strong>: combines multiple volumes (deduplicating APFS shared containers) and reviews every item before moving it to a reversible quarantine vault.</sub>
</p>

### How it differs from general disk cleaners

| | General disk cleaners (CleanMyMac / WinDirStat / `ncdu`) | DevReaper |
| --- | --- | --- |
| **When it helps** | After the disk fills up, via manual scanning and deleting | Built into your agent workflow: reuses envs, audits Git worktrees and ports, archives findings, then quarantines scratch |
| **Dev stack awareness** | Shows paths and sizes without knowing what is actively running | Understands 12+ dev stacks, Git worktrees, local TCP listeners, and re-checks live processes, open files, and scheduled tasks right before moving |
| **Small outputs & multi-agent** | Cannot separate bulky temp files from useful findings or track which agent created them | Verifies and archives small outputs first (default ≤ 5 MiB/file, searchable in later chats), then quarantines scratch; counts shared folders once |
| **Safety net** | Often deletes directly or clears caches permanently | Moves items to a same-volume quarantine vault (configurable TTL), backs up Python deps, and leaves irreversible caches unchecked by default |

## Highlights

- **Use it right inside chat, and reuse archived findings**: Ask your agent to audit disk space, inspect local ports (`list_ports`), check linked Git worktrees (`list_worktrees`), inspect AI model/container footprints (`inspect_storage`), run managed long jobs, or preview cleanup instead of juggling `du`, `lsof`, and `rm` by hand. Every MCP cleanup requires a human `confirm_token`, permanent purge stays UI-only, and the TUI/web UI work standalone without AI.
- **One-command setup for major AI agents & harnesses**: `devreaper setup` installs the Skill, MCP server (13 tools + 4 prompts), and tracking hooks/plugins while backing up edited configs to `.devreaper.bak`. Supports **Codex, Claude Code, Cursor, OpenCode, Antigravity, Grok Build, Muse Code, Pi, and DeepSeek Harness** (and growing); the local ledger tracks paths and sizes only, never prompts or raw commands.
- **Safe Git worktree cleanup & heavy-storage visibility**: `devreaper worktree list` / `clean` finds merged or missing linked worktrees and their embedded `target`/`node_modules`/`.venv` footprint while strictly protecting dirty, locked, unmerged, `.env`-bearing, or active worktrees (runs `git worktree remove` without `--force`). `devreaper storage` gives read-only allocated-block visibility into HuggingFace, Ollama, LM Studio, Playwright, OrbStack, Docker, and Colima without touching them.
- **5-layer live safety checks**: Blocks OS paths and symlinks, re-checks active processes, open files, and scheduled tasks right before moving anything, and skips directories written in the last 60s. Multi-volume views automatically deduplicate macOS APFS shared containers.
- **Single offline binary across 12+ stacks**: Native Rust binary covering Python, Node.js, Rust, Go, C/C++, Java, .NET, Flutter/Dart, Swift/Xcode, PHP, Ruby, and CocoaPods environments, builds, and temp runs, with no Node.js or Rust toolchain required and zero telemetry.

## Quick start

Single Rust binary for **macOS, Linux, and Windows**, with no Node.js or Rust toolchain required, running 100% locally.

**macOS · Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.ps1 | iex
```

<details>
<summary>More options: Homebrew formula / pin a version / uninstall / build from source</summary>

- **Homebrew (macOS / Linux)**: Each GitHub Release attaches a verified `devreaper.rb` formula (generated from `SHA256SUMS.txt` via `scripts/generate_homebrew_formula.py`). Download `devreaper.rb` from the release page and run `brew install --formula ./devreaper.rb` (or publish it to a Homebrew tap via the workflow's optional `HOMEBREW_TAP_TOKEN` hook).
- **Pin a release (macOS / Linux)**: `curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh -s -- --version v0.2.0`
- **Uninstall binary (keeps config & data)**: `curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh -s -- --uninstall`
- **Build from source** (requires stable [Rust and Cargo](https://rustup.rs/)):

```sh
cargo install --git https://github.com/shy3130/devreaper --locked
```

</details>

Connect your AI agent in one step, or launch the local interfaces directly:

```sh
devreaper setup --dry-run                                # Preview setup across detected AI agents & harnesses
devreaper setup                                          # One-click connect (or pass --target codex/claude/cursor)
devreaper                                                # Open full-screen terminal UI (TUI)
devreaper ui                                             # Open built-in web console (GUI, 127.0.0.1)
devreaper ports                                          # Show local TCP listeners, processes and working directories
devreaper worktree list                                  # Audit linked Git worktrees, safety locks and embedded envs
devreaper storage                                        # Read-only footprint of AI models, browsers and VM disks
devreaper task run --name trial -- python3 experiment.py # Run a managed job: archive results, isolate scratch
```

> Start a new agent session after setup to use DevReaper directly in chat. Keep the web console login URL private (`devreaper ui` reuses the active instance; press `Ctrl+C` in the original terminal to stop it).

**Which port did your agent start the server on?** Press `P` in the web console or `6` in the terminal UI. Press `/` to search by project, directory, process or port. You can also run [`devreaper ports --workspace .`](docs/usage.md#find-project-ports) from the repository root.

## Architecture

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-en-dark.svg">
  <img src="docs/images/architecture-en-light.svg" width="100%" alt="DevReaper 3-layer architecture: Interfaces & Clients (including AI Agents / Harnesses), Local Core Engine, and 5-Layer Safety Pipeline with Quarantine Vault.">
</picture>

<p align="center">
  <sub>Terminal TUI, Web Console (GUI), JSON CLI, and MCP Server share one offline Rust engine: check reuse first, track in isolation, archive before cleanup.</sub>
</p>

## Terminal UI (TUI)

Run `devreaper` for a keyboard- and mouse-friendly full-screen terminal UI: press `d` to switch volumes, `1`–`8` for Overview, Envs, Temp, Caches, Guard, Ports, Worktrees, and Heavy Storage, `?` for help, `L` for language, and `q` to quit.

<img src="docs/images/tui-overview-en.png" width="100%" alt="Terminal Overview with All volumes selected to the left of Main and Work SSD. Together they have 796.25 GiB free. The cleanup estimate is 12.50 GiB.">

<details>
<summary>Expand: live process locks & two-volume quarantine confirmation</summary>

Highlight any environment to inspect active processes below—`spectrum/.venv` stays locked while Python is running. Press `Space` to select, `c` to preview, `i` to protect, and `z` to pause/resume a process (macOS / Linux).

<img src="docs/images/tui-en.png" width="100%" alt="DevReaper terminal with two build directories selected. The highlighted spectrum/.venv is locked by a running Python process.">

<img src="docs/images/tui-review-en.png" width="100%" alt="The terminal confirmation covers two volumes. Quarantine is selected for atlas/target on Main at 6.00 GiB and notes/.next on Work SSD at 2.00 GiB.">

</details>

## Safe cleanup

Prefer a browser interface? Run `devreaper ui` to open the built-in web console (GUI). Overview estimates **12.50 GiB**, while the default preview selects **10.50 GiB**—builds (`target`, `.next`) and temporary run folders move into the **quarantine vault** (configurable retention, 24h default; restorable anytime, space frees on purge), while **2.00 GiB** of irreversible Go / npm caches stay unchecked for explicit opt-in.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/preview-en-dark.png">
    <img src="docs/images/preview-en-light.png" width="560" alt="Smart Clean Preview for all volumes. Five items totaling 10.50 GiB are selected for quarantine, including atlas/target on Main and notes/.next on Work SSD. Both caches are unchecked.">
  </picture>
</p>

> [!WARNING]
> **The background guard is off by default.** When enabled, it purges expired vault items automatically: warns below **30 GiB** free, may purge that volume’s vault early below **15 GiB** free, and if total temp usage also exceeds the **20 GiB** global budget it may permanently delete eligible temp files on that volume. [Review guard rules before enabling.](docs/usage.md#background-guard)

## AI agents

Once connected, describe heavy jobs naturally. The agent checks `env_advise` and `check_budget` first, then selects a management mode (`--archive` to verify & archive findings before quarantine, `--scratch-only` for verified disposable scratch, or keep intact when unsure); routine builds and tests run untouched.

```text
Backtest 200 parameter combinations over ten years of data.
Save returns and maximum drawdown for each combination
and summarize which ones performed most consistently.
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/projects-en-dark.png">
  <img src="docs/images/projects-en-light.png" width="100%" alt="Project space groups five sample projects by root and shows recent activity, agents, disk usage and cleanup suggestions. The atlas row shows 9.00 GiB on disk and 7.75 GiB to review.">
</picture>

**Shared directories count once.** Claude Code and Codex both used `atlas/target` (**6.00 GiB**), so the project total stays **9.00 GiB**; single-project previews exclude global and cross-project files. If your agent can read this repo, start with [llms.txt](llms.txt).

<details>
<summary>Expand: one-click AI client setup & exclusive vs. shared breakdown in atlas</summary>

Toggle supported AI agents/harnesses and copy prompt cards from **AI Setup** in the web console; open **atlas → Agents** to inspect exclusive usage (1.50 GiB each), shared build directories (6.00 GiB), and historical **Total added**.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/agents-en-dark.png">
    <img src="docs/images/agents-en-light.png" width="710" alt="AI Setup with Claude Code, Codex, Cursor and Pi connected. Codex shows a ready Skill, MCP tools and configured hooks.">
  </picture>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/stats-en-dark.png">
  <img src="docs/images/stats-en-light.png" width="100%" alt="Agents tab for atlas. Codex added 5.50 GiB and Claude Code added 3.50 GiB. Each has 1.50 GiB of exclusive files and uses the same 6.00 GiB build directory.">
</picture>

</details>

### Supported AI agents, hooks & universal Skill

Run `devreaper setup --dry-run` to preview changes on your machine. Existing shared configs are backed up to `.devreaper.bak` before editing, and you can install components individually with `--skill`, `--mcp`, or `--hooks`.

| AI Agent / Harness | `--target` | Components | Hook / plugin tracking events |
| --- | --- | --- | --- |
| **Codex** | `codex` | Skill · MCP · Hooks | `SessionStart`, `PreToolUse` (Bash), `PostToolUse` (Bash / `apply_patch`) |
| **Claude Code** | `claude` | Skill · MCP · Hooks | `SessionStart`, `PreToolUse`, `PostToolUse` (Bash / Write / Edit) |
| **Cursor** | `cursor` | Skill · MCP · Hooks | `sessionStart`, `beforeShellExecution`, `afterShellExecution`, `afterFileEdit` |
| **Antigravity** | `antigravity` | Skill · MCP · Client plugin | Plugin-managed `hooks.json` (session start & pre/post tool events) |
| **Grok Build** | `grok` | Skill · MCP · Hooks | `SessionStart`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure` |
| **Muse Code** | `muse` | Skill · MCP · Hooks | `SessionStart`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure` |
| **OpenCode** | `opencode` | Skill · MCP · Server plugin | `plugins/devreaper.js` (`tool.execute.before` / `after`) |
| **Pi (Desktop / CLI)** | `pi` | Skill · Plugin/ext · CLI | Pi Roam / desktop plugin or CLI extension (`tool_call` & pre/post tool events) |
| **DeepSeek Harness** | `dsh` | Skill · Cordis plugin · CLI | `tracking.mjs` + `cordis.patch.yml` (pre/post tool events) |
| **Other compatible clients** | `agents` | Universal Skill (`SKILL.md`) | No auto-tracking; works with any MCP client via `devreaper mcp` |

```sh
devreaper skill install --target agents                 # Install universal Skill to ~/.agents/skills/devreaper/SKILL.md
devreaper skill install --dir /path/to/skills/devreaper # Write SKILL.md to a custom directory for any compatible client
devreaper skill print                                   # Print built-in SKILL.md instructions
devreaper setup --target codex --hooks                  # Install hooks only (also supports --skill or --mcp alone)
```

> See [AI agent setup](docs/agents.md#supported-clients) for default config paths, environment overrides (`CODEX_HOME`, `GROK_HOME`, `DSH_HOME`, `XDG_CONFIG_HOME`), and all 13 MCP tools.

## Docs & development

| Guide | What's inside |
| --- | --- |
| [CLI guide](docs/usage.md) | [12+ stack scan rules](docs/usage.md#scan-coverage), [Git worktrees & heavy storage](docs/usage.md#audit-git-worktrees), [preview & restore](docs/usage.md#preview-and-restore), [experiment archives](docs/usage.md#experiment-archives), [background guard](docs/usage.md#background-guard), [config & uninstall](docs/usage.md#configuration-and-uninstall) |
| [AI agent setup](docs/agents.md) | [Supported AI clients](docs/agents.md#supported-clients), [13 MCP tools](docs/agents.md#tools-for-agents), [managed experiments](docs/agents.md#managed-experiments), [accounting rules](docs/agents.md#how-usage-is-counted), [local data](docs/agents.md#local-data) |
| [Contributing](CONTRIBUTING.md) | Local builds, [DCO 1.1](DCO) commit sign-offs, and [CLA v1.0](CLA.md) PR acceptance |
| [llms.txt](llms.txt) | Machine-friendly repository index & [SKILL.md](skills/devreaper/SKILL.md) for coding agents |

```sh
cargo build --release --locked && cargo test --locked
```

For UI changes, [rebuild the embedded web interface](docs/usage.md#working-on-the-ui). Pull requests require `git commit -s` (DCO) and one CLA comment per PR (you retain copyright while granting open-source and commercial rights).

## Licensing

Copyright © 2026 DevReaper contributors. Dual-licensed:

- **Open source ([AGPL-3.0-only](LICENSE))** — Free for individuals and businesses to run unmodified at work; distributing or hosting modified versions over a network triggers sections 4–6 and 13 source obligations.
- **Commercial ([COMMERCIAL.md](COMMERCIAL.md))** — Contact [shy3130@qq.com](mailto:shy3130@qq.com) for a separate written agreement if you need proprietary distribution or source exemptions.

## Community

This open-source project links to and recognizes the [LINUX DO](https://linux.do/) community.
