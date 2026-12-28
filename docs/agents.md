[DevReaper](../README.md) / **Agent setup** · [简体中文](agents.zh-CN.md) · [CLI guide](usage.md)

# Connect an AI coding agent

**To see a project in Project space, enable tracking and run a local build in a new session.** To ask an agent about disk usage, give it the CLI instructions or connect the tool server. You can use either feature independently.

| What you want | Setup option | What it adds |
| --- | --- | --- |
| Teach an agent the CLI | `--skill` | A local [SKILL.md](../skills/devreaper/SKILL.md) with commands and cleanup guidance |
| Let an agent call tools on request | `--mcp` | A [Model Context Protocol (MCP) server](#tools-for-agents) started by the client |
| Record project activity automatically | `--hooks` | Event hooks or a client plugin that reports local file and command activity |

## Start with one client

Launch the client once so it can create its profile. Open **Settings → AI Setup** or use the CLI. For Codex, preview the configuration paths and changes first.

```sh
devreaper setup --target codex --dry-run
```

- **Chat tools and tracking** — Run `devreaper setup --target codex` to install the Skill, MCP configuration and hooks. [Ask your agent to manage a backtest](../README.md#ai-agents).
- **Tracking only** — Add `--hooks` to the preview command, then run `devreaper setup --target codex --hooks`. The client can show **Partial** while still recording sessions.

1. Check the executable path in [Codex Hooks](https://learn.chatgpt.com/docs/hooks) or run `/hooks` in Codex CLI. Trust the three DevReaper entries you reviewed. A changed command may require another review.
2. Start a **new session** in a project. Have Codex run a normal local build, such as `cargo build` in a trusted Rust project.
3. Look for **Sessions recorded** in **AI Setup**. Open **Project space**, select the project and check **Agents** or **Sessions**. For a specific session, pass its ID or a unique prefix to `devreaper session show`.

```sh
devreaper session list --json
devreaper session show --json
```

**Configured, no records** means the configuration exists but DevReaper has yet to receive a matching session. Check the active profile, hook trust and whether the client reloaded the configuration. **Sessions recorded** means at least one event arrived for that client. Check the ID to verify your current session. A session without measured growth or current usage can be absent from Project space.

Codex sends `SessionStart` with the working directory. DevReaper pairs `PreToolUse` and `PostToolUse` for Bash commands by call ID. A post-only `apply_patch` event can associate a temporary file with a session but cannot measure its growth.

## Open DevReaper from the Codex sidebar

Select **DevReaper** in the desktop sidebar to open the full dashboard, or open it as a tab beside a conversation. Select **Ports** or press `P` to see local services. The panel runs independently of the web console.

From the repository root, use Rust, Node.js and a Codex CLI with `codex plugin` support. Choose a new directory and keep it as the local marketplace source.

```sh
cargo build --release --locked
node scripts/package-codex-panel.mjs "$HOME/.local/share/devreaper/codex-panel"
codex plugin marketplace add "$HOME/.local/share/devreaper/codex-panel"
codex plugin add devreaper@devreaper-local
```

If the entry is missing, fully quit and reopen the desktop app. Check installation with `codex plugin list --marketplace devreaper-local --json`. The plugin bundles a copy of the binary and uses `mcp --panel` to register [sidebar and thread entrypoints](https://developers.openai.com/plugins/build/extensions). The panel includes the existing cleanup, quarantine and settings controls. It adds no duplicate model tools or tracking hooks.

To remove the panel, run `codex plugin remove devreaper@devreaper-local` followed by `codex plugin marketplace remove devreaper-local`. The existing `devreaper setup --target codex` integration stays in place.

## Supported clients

Use the second column with `--target`. Run `devreaper setup --dry-run --json` to inspect the configuration paths and executable selected on your machine.

| Client | Target | Tracking and tools |
| --- | --- | --- |
| Codex | `codex` | Hooks · MCP |
| Claude Code | `claude` | Hooks · MCP |
| Cursor | `cursor` | Hooks · MCP |
| Antigravity | `antigravity` | Client plugin · MCP |
| [Grok Build](https://github.com/xai-org/grok-build/blob/main/crates/codegen/xai-grok-pager/docs/user-guide/10-hooks.md) | `grok` | Hooks · MCP |
| [Muse Code](https://meta-models.github.io/muse-code-sdk/1.4/guides/extend/hooks/) | `muse` | Hooks · MCP |
| [OpenCode](https://opencode.ai/docs/build/plugins/server) | `opencode` | Server plugin · MCP |
| [Pi Desktop](https://github.com/earendil-works/pi/blob/main/apps/p4/README.md) / [CLI](https://docs.pi.dev/latest/extensions) | `pi` | Plugin or extension · CLI |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/subsystems/tools.md) | `dsh` | Cordis plugin · CLI |

<details>
<summary>Show default configuration paths</summary>

- **Codex** `~/.codex/hooks.json` · MCP in `~/.codex/config.toml`
- **Claude Code** `~/.claude/settings.json` · MCP in `~/.claude.json`
- **Cursor** `~/.cursor/hooks.json` · MCP in `~/.cursor/mcp.json`
- **Antigravity** Plugin in `~/.gemini/config/plugins/devreaper/` · Plugin or `~/.gemini/antigravity/mcp_config.json`
- **Grok Build** `~/.grok/hooks/devreaper.json` · MCP in `~/.grok/config.toml`
- **Muse Code** `~/.config/muse/settings.json` · MCP in the same file
- **OpenCode** `~/.config/opencode/plugins/devreaper.js` · MCP in `~/.config/opencode/opencode.json`
- **Pi** CLI extension `~/.pi/agent/extensions/devreaper.js` · Pi Roam plugin `~/.config/pi/plugins/devreaper/` · Pi Roam skill `~/.config/pi/skills/devreaper/` · Older desktop plugin `~/.config/pi/pis/<profile>/plugins/devreaper/`
- **DeepSeek Harness** `~/.dsh/devreaper/tracking.mjs` · `~/.dsh/profiles/<profile>/cordis.patch.yml`

</details>

- **Antigravity** shows **Manage in plugin** when its DevReaper plugin handles `hooks.json` and tracking. Without the plugin, setup can add the Skill and MCP configuration only.
- **Cursor** tracks session start, shell execution and file edits. Sync an older setup again to include `sessionStart`. **Grok Build** filters duplicate events from compatible Claude Code and Cursor hooks.
- **OpenCode** uses a server plugin for V2 or V1 with `server()`. V2 associates a workspace on the first prompt or tool call.
- **Pi Desktop** loads a worker for local sessions. Pi Roam shares the plugin across profiles. After an upgrade from an older desktop version, run `devreaper setup --target pi` and reopen Pi. In Pi CLI, restart or use `/reload`.
- **DeepSeek Harness** loads the plugin through each profile's `cordis.patch.yml`. Launch it once so a profile under `~/.dsh/profiles/` contains `cordis.yml` or `cordis.patch.yml`. Then sync and restart. Sync again after adding profiles. Sync and uninstall preserve separate settings that DSH appends before the DevReaper end comment. If a registration is duplicated or the script path or markers change, run `devreaper setup --target dsh --hooks --dry-run` to identify the affected file.

An absolute `CODEX_HOME` overrides the Codex **hooks** directory. Check the Skill and MCP paths separately. Grok Build and DeepSeek Harness support `GROK_HOME` and `DSH_HOME`. Muse Code and OpenCode use `XDG_CONFIG_HOME` when set.

To configure all detected clients, review `devreaper setup --dry-run` before running `devreaper setup`. Without component flags, setup selects all supported components. It makes a one-time `.devreaper.bak` backup when changing an existing shared configuration file.

For another client that reads shared skills, run `devreaper skill install --target agents`. This writes `~/.agents/skills/devreaper/SKILL.md`. Use `devreaper skill print` to inspect the instructions or `devreaper skill install --dir /path/to/skills/devreaper` to write `SKILL.md` in a custom directory. A Skill alone cannot collect session events.

## How usage is counted

**Project space tracks disk usage.** It groups subdirectories by the nearest Git root. Nested repositories, submodules and separate worktrees have their own rows. Outside Git, DevReaper looks for a pnpm or Go workspace, then a nearby project manifest, then falls back to the working directory.

| Metric | How to read it |
| --- | --- |
| Total added | Sum of positive size changes per tracked path across paired measurements in retained sessions. Removing a file leaves the history intact. Rebuilding it adds growth again. |
| Exclusive | Current space linked only to this agent in this project. It can include files that predate the session. |
| Shared | Current space also used by another agent or project. Several rows can include the same bytes. Use the deduplicated project or overall total. |
| Cleanable | Paths that pass current checks. Manage files used by several projects under **Shared across projects**. |

For example, if Codex creates a **10 MiB** temporary file and you remove it, **Total added** remains **10 MiB** while **Exclusive** and **Shared** return to **0 B** for that file. If two agents use the same **6 GiB** build directory, each can show **6 GiB shared** and the total increases by **6 GiB**.

- Open **Files** to inspect paths used or created in a session. **All linked** includes weaker associations. Press `C` to preview eligible items in the filtered project. Global caches and cross-project files stay out of that preview.
- **No data** means there was no reliable before-and-after measurement. **Partial** means only some activity could be measured. Timeouts, known overlapping commands, post-only edits and background writes can leave gaps. Other programs writing to the same path can affect measurements.
- A project needs current usage or recorded growth to appear. Top-level totals count each tracked path and session once. Moving a file to quarantine removes it from the original path. [Purging it](usage.md#preview-and-restore) releases the space.

## Managed experiments

**Describe the work directly.** For example, ask the agent to backtest 200 parameter combinations on ten years of data and save the metrics. It can judge the likely duration, scratch space and output locations before launch. Foreground jobs in trusted projects are good candidates when results can be separated from disposable data. Questions, edits, quick checks, interactive commands, services and jobs with unclear output locations run as usual. You can also say “Skip management for this run.”

Under **Settings → AI Setup → Automatic Safeguards**, **Automatically manage long jobs** defaults to on and requires session tracking. Switch it off to keep tracking and manual runs available. On the CLI use `devreaper config set session.auto_manage_tasks false`. Replace `false` with `true` to turn it back on. Changes affect future jobs.

**Smart archiving** defaults to on. The agent decides what is worth keeping separately from how long the job runs. Routine builds, unit tests, lint and installs normally run directly. A long batch transformation may produce reusable analysis or only disposable intermediates.

| Agent decision | Options before `--` | On successful completion |
| --- | --- | --- |
| Reusable metrics, a comparison or research findings | `--auto --archive` | Archive nonempty results and verify the copies before quarantine. Build logs alone do not warrant this choice. |
| Only disposable files, e.g. a large build saving its deliverable elsewhere | `--auto --scratch-only` | Quarantine the private run folder without an archive. Any entry in the results directory or unexpected top-level path keeps it in place. |
| Unclear value or ownership, including older clients without a decision | `--auto` | Retain the whole folder without archiving or quarantine. |

Turn smart archiving off with `devreaper config set session.auto_archive_tasks false`. Set it to `true` to restore it. Automatic archiving and quarantine require the switch to be on at launch and completion. When off, all managed jobs retain their folders. Manual `devreaper archive create` remains available. Existing archives and quarantine entries keep their original policy.

DevReaper provides planning guidance through session start hooks for Codex, Claude Code, Cursor and Antigravity. Pi Desktop adds a system prompt section for local workspaces. Pi CLI adds the guidance before the agent starts. Other clients can use MCP initialization instructions or the Skill. Start a fresh session after updating. Adoption depends on the client, model and local command permissions. Hooks leave shell commands and approval decisions alone. Codex directs temporary usage estimates to the model. Inferred items may belong to other processes.

The runner prevents nested automatic runs, cross-worktree reuse and automatic termination on budget overruns in agent mode. Failed runs, detected active workers, unverified directories and incomplete result copies retain the run folder. Pausing a chat or ending a turn never triggers cleanup.

### Run a job manually

Copy the **Run an experiment** prompt from **AI Setup**, use the `managed_experiment` MCP prompt or run the commands below.

Ask the agent to run `devreaper env advise --workspace . --json` first. Its `managed_run` section lists the local Python environment, the disk budget and up to three recent managed archive IDs for this working directory. Inspect earlier results with `devreaper archive show ID` before repeating work.

For example, an `experiment.py` in your project can write disposable data to the standard temporary directory and save metrics in the results directory.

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

| Stage | What happens |
| --- | --- |
| Choose an environment | Active Python or Conda environments take priority. Otherwise bare `python` and `python3` commands check the local `.venv` and `venv` and honor `.python-version`. Use `--python off` to keep the original command or `--python temporary` to create a disposable virtual environment. |
| Reuse a worktree | Explicitly pass `--reuse-from PATH` to use a sibling Git worktree’s Python environment or Cargo `target`. Recognized dependency files must match. Verify that you trust the workspace and that the required packages are installed. Avoid modifying shared dependencies. |
| Monitor space | `TMPDIR`, `TMP` and `TEMP` point to private scratch space. Sampling covers the whole run folder, including results and any temporary environment. The budget comes from `guard.tmp_max_gb` (initially 20 GiB). Set `--max-temp-mib 2048` for 2 GiB. Crossing the budget warns by default. Add `--stop-on-limit` to request termination. Sampling can lag and miss short spikes. |
| Save results | With smart archiving on, manual runs archive nonempty results by default. Supported files include such as JSON, CSV, Markdown and PNG from `DEVREAPER_RESULTS_DIR`, up to 5 MiB each and 50 MiB total. It compares the copies byte for byte before quarantining the run folder. Existing environments, shared directories and external files stay in place. |
| Retain a run | A failed program, detected active workers or an incomplete archive leaves the folder in place. Use `--keep` to retain it intentionally. Run `devreaper task list --json` to find folders still in place. |
| Restore or release | Run `devreaper restore apply ID` with the reported quarantine ID before `quarantine.retention_hours` expires (default 24 hours). Quarantined data still uses disk space. The running web console checks every two minutes. Later successful quarantines by managed tasks and an enabled guard also check. Release requires matching directory identities and no detected active use. Archived runs recheck their copies. Scratch-only runs recheck the empty results folder and scratch inventory. |

Place options before `--`. With `--json` the last line on stderr contains the run report, leaving program stdout intact. Keep raw data, weights and checkpoints outside the private run. Files written elsewhere bypass the budget and automatic archive. Wait for all workers before the foreground command exits. Run interactive programs, persistent services and detached workers separately.

## Tools for agents

A compatible client launches `devreaper mcp` over standard input and output. Try this request after connecting.

> Which build directories in this project take the most space? Show paths, sizes and anything still in use. Preview the cleanup and wait for my approval before changing files.

| Task | Tools |
| --- | --- |
| Inspect disk budgets, paths and reusable environments | `check_budget`, `scan_host`, `env_advise` |
| Inspect local ports, Git worktrees and heavy storage (read-only) | `list_ports`, `list_worktrees`, `inspect_storage` |
| Review a plan, then quarantine the approved items | `preview_clean` returns a `confirm_token` for `quarantine_apply` |
| List or restore quarantined items | `quarantine_vault` |
| Save selected experiment results and find them later | `archive_create`, `archive_search` |
| Run a cache cleanup command directly | `clean_cache_safe` |
| Open the monitor | `open_monitor` |

Ask for confirmation before using the token. Cache cleanup bypasses quarantine. Some controls, including permanent purge, are marked [app-only in MCP Apps](https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx#L365-L375). Visibility depends on the host. Treat the server as a local tool with access to your files.

For caches, call `scan_host` with `scope="caches"` and optionally `cache_filter="cleanable"`. `cache_occupied_bytes` measures disk usage. `cache_cleanable_bytes` and the legacy `cache_total_bytes` report the estimate. Totals cover the matching set even when results are truncated. For `on_demand=true`, `cleanable_bytes=0` means the tool cannot predict the result.

Available prompts include `managed_experiment`, `audit_and_clean`, `archive_before_reap` and `preflight_env_check`.

## Local data

Hooks can pass command or patch text to DevReaper locally to identify paths. The session ledger in `~/.local/share/devreaper/sessions/` stores metadata including agent and session IDs, paths, timestamps and sizes. Paths can reveal project names. The ledger omits conversation text, command bodies, patches and tool output.

The default `session.retention_days` is **7**. Run `devreaper session prune --days 7` to remove older session records. This leaves project files in place. Review paths before sharing logs or sending tool results to a model.

## Disconnect

Preview removal of the Codex components managed by DevReaper. For a tracking-only setup, add `--hooks`.

```sh
devreaper setup --target codex --uninstall --dry-run
```

After review, remove `--dry-run` to apply the same changes and restart the client. Previous session records remain. Manage Antigravity's plugin through Antigravity.
