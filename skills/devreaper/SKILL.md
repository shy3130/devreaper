---
name: devreaper
description: >-
  Use proactively before long or scratch-heavy research, full backtests, parameter
  sweeps, training, simulations and batch processing, even if the user never
  mentions DevReaper or cleanup. 全量回测、批量实验、参数搜索、模型训练和大规模数据处理时主动判断是否托管。
  Manage temporary disk usage, reuse environments and archive reusable findings. Also use for
  disk budgets, developer caches, cleanup previews, quarantine, restore, agent setup
  and auditing Python, Node, Rust, Java, PHP, Ruby and other environments on macOS,
  Linux and Windows.
---

# devreaper — Safe Developer Disk, Environment & Experiment Archive Guard

`devreaper` is a fast, safety-first CLI tool for auditing disk usage, enforcing disk/temp/environment budgets, archiving experiment results before cleanup, and safely reclaiming temporary files or stale environments on macOS, Linux, and Windows.

## Prerequisites

Verify `devreaper` is available on `PATH` (typically `~/.local/bin/devreaper` or `~/.cargo/bin/devreaper`):

```bash
command -v devreaper
```

If missing, inform the user and offer to install it via the one-line installer (`curl -fsSL https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.sh | sh` on macOS/Linux, `irm https://raw.githubusercontent.com/shy3130/devreaper/main/scripts/install.ps1 | iex` on Windows) or `cargo install --git https://github.com/shy3130/devreaper --locked` before proceeding.

## Ironclad Safety Rules

1. **NEVER run bare `devreaper`** without a subcommand — bare `devreaper` opens a full-screen interactive TUI and will hang or fail in non-TTY agent shells.
2. **Prefer native MCP tools when connected (`devreaper mcp`)**, otherwise use read-only CLI commands directly without confirmation:
   - **MCP Tools (model-callable)**: `check_budget`, `scan_host`, `env_advise`, `list_ports`, `list_worktrees`, `inspect_storage`, `preview_clean`, `quarantine_apply` (requires `confirm_token` + user approval), `quarantine_vault`, `archive_search`, `archive_create`, `clean_cache_safe`, `open_monitor`.
   - **CLI Read-Only**:
     - `devreaper check --json` / `devreaper check --fast --json` / `devreaper check --with-envs --json`
     - `devreaper env advise --workspace . --json` (pre-flight existing env & sibling git worktree duplicate check)
     - `devreaper ports --workspace . --json` (check existing local TCP listeners before starting another dev server)
     - `devreaper worktree list --json` / `devreaper worktree list --workspace . --json` (audit linked Git worktrees, dirty/merged status, and embedded env sizes)
     - `devreaper storage --json` / `devreaper storage --docker --json` (read-only allocated-block footprint of AI models, browsers, and container VMs)
     - `devreaper scan --json --compact` (always prefer `--compact` to keep context tiny)
     - `devreaper archive list --json` / `devreaper archive search "<query>" --json` / `devreaper archive show <ID> --json`
     - `devreaper cache list --json`
     - `devreaper restore list --json`
     - `devreaper guard status --json` / `devreaper guard logs --json`
     - `devreaper session list --json` / `devreaper session show --json`
     - `devreaper config show`
3. **For cleanup of existing files, preview the plan, obtain confirmation and use Quarantine.**
   - Run `devreaper clean ...` or `devreaper archive create ... --reap` **without `--apply`** first.
   - Present the exact archive path (if archiving), item count, total bytes, and top items to the user and wait for explicit confirmation before passing `--apply`.
   - Check `quarantine.retention_hours` (default 24). Use `devreaper restore apply <ID>` before expiry. The optional guard can release ordinary items earlier under disk pressure.
4. **NEVER run irreversible commands unless the user explicitly asks**:
   - Do NOT pass `--permanent` to `devreaper clean`.
   - Do NOT run `devreaper restore purge <ID>` or `devreaper restore purge --all`.
   - Do NOT run `devreaper guard uninstall` or `devreaper process freeze` without explicit user intent.
5. **NEVER touch official base runtimes or bypass `devreaper` with `rm -rf`**:
   - Official runtimes (`official_runtimes`) are strictly protected.
   - For package caches, always use `devreaper cache clean <name>` (built-in `uv` `.lock` conflict pre-check and 45s timeout), never raw `uv cache prune`.

## Core Resource Disciplines (Follow During Heavy Tasks)

### Managed experiments and long-running tasks

**Make two independent decisions before starting an authorized job in a trusted project.** The user need not mention DevReaper. Respect opt-outs, the requested output locations and all normal execution approvals.

1. **Does this job need managed storage?** Skip routine builds, tests, lint, dependency installs, quick samples, interactive commands, services, detached workers and jobs with `DEVREAPER_TASK_ID` already set. For a long or scratch-heavy foreground job such as a full backtest, training run, large build or batch transformation, check that scratch can be separated from durable outputs. If not, leave it unmanaged. Never restart a job for tracking.
2. Check `env_advise` and `check_budget` or run `devreaper env advise --workspace . --json` and `devreaper check --fast --json`. Reuse compatible environments and check `managed_run.recent_archives`. Use agent-managed runs only if `managed_run.auto_manage` is true. If disabled, manage only on explicit user request. Never change the switches yourself.
3. **Would a future decision benefit from these results?** Apply `managed_run.archive_policy`. Choose by purpose and intended deliverables, independently of runtime, size or filename. Run the authorized foreground program once. Put the selected flag before `--`.

| Decision | Command |
| --- | --- |
| Reusable findings, e.g. backtest comparisons, parameter rankings, evaluation metrics, research conclusions or a requested report | `devreaper task run --auto --archive -- <program> [args...]` |
| Only disposable scratch, e.g. a large build with the deliverable and shared cache outside the task | `devreaper task run --auto --scratch-only -- <program> [args...]` |
| Unclear value or ownership, or `managed_run.auto_archive` is false | `devreaper task run --auto -- <program> [args...]`. Keep the whole folder. Do not archive or clean it without a separate request. |

- Put disposable intermediates under `TMPDIR` (also `TMP` and `TEMP`). Put only intended small final outputs such as `metrics.json`, comparisons, plots or a reproducible summary under `DEVREAPER_RESULTS_DIR`. Never create a placeholder or copy routine build/test logs to trigger archiving. Keep inputs, secrets, large outputs and checkpoints outside the task. A batch job producing only rebuildable intermediates differs from one delivering a reusable analysis.
- The switch must be on at launch and completion. With `--archive` a successful run needs nonempty results, up to 5 MiB each and 50 MiB total, verified before quarantine. With `--scratch-only` results must be entirely absent. An unexpected result, failure, active workers or unverifiable layout retains the folder. Never treat a timeout, a chat turn ending or an empty results folder alone as permission to clean.
- For an explicit manual run, `devreaper task run` without `--auto` preserves the existing convention of archiving nonempty selected results. Never use manual mode to bypass a switch. `--keep` prevents quarantine. `--dry-run` previews the decision. Bare `python` and `python3` can reuse `.venv` or `venv`. Use `--reuse-from PATH` only for explicitly selected trusted worktrees with compatible inputs.
- `--max-temp-mib N` sets a sampled budget with warnings. Only use `--stop-on-limit` if the user authorized stopping the job. Keep multi-stage work in a single foreground job or save durable stage outputs outside scratch.
- Report the actual archive if any, restore ID or retained folder, peak usage and actual space freed. Quarantined bytes still occupy disk. Use `devreaper task list --json` to find retained folders. All cleanup outside this managed lifecycle requires confirmation.

### A. Virtual Environment Reuse & Git Worktree Discipline
- Before creating any new Python `.venv`, installing `node_modules`, or building Rust `target/` in a workspace or git worktree, call MCP `env_advise(workspace=".")` or run `devreaper env advise --workspace . --json`.
- **Reuse existing project environments** (or `uv` / `pnpm` shared hardlink cache) whenever dependencies are compatible. Never spin up a throwaway `.venv` per trial.
- In multi-agent **Git Worktree** setups, consider `--reuse-from PATH` for Cargo builds in trusted worktrees with matching inputs. Keep incompatible builds separate. Use `list_worktrees` or `devreaper worktree list --json` to spot clean merged or missing worktrees; always preview with `devreaper worktree clean --json` and obtain user confirmation before adding `--apply`.
- Before launching a local dev server, call `list_ports` or `devreaper ports --workspace . --json` to see whether a service for this workspace is already listening.
- If `devreaper check --with-envs --json` warns that `total_envs` or `cleanable_envs` exceeded the soft limit, alert the user and propose cleaning stale/orphan environments before creating new ones.

### B. 3-Tier Data Placement Rule
- **Tier 1 (Permanent Archive, `< 50 MiB`)**: Structured conclusions, parameter/metric tables (`.csv`/`.json`), plots (`.png`), and reproduction commands — saved via `devreaper archive create`.
- **Tier 2 (Non-Reproducible Raw Assets)**: Expensive crawled/cleaned datasets or final trained model weights MUST live in a permanent data directory outside `/tmp` (and optionally protected with `devreaper config protect`). NEVER store irreplaceable raw data in `/tmp`.
- **Tier 3 (Disposables / Intermediate Runs)**: Intermediate slices, `.parquet` caches, and grid-search temp folders belong under `$TMPDIR` with a clear task prefix so `devreaper` can cluster, archive, and safely reap them.

### C. Mandatory Archive-Before-Reap Protocol
For **unmanaged** experiment directories, follow this procedure before cleanup. Leave managed runs to the runner, including runs that returned a restore ID without an archive. Never create a second archive to compensate for a retained folder.

1. **Write a detailed markdown summary file** (e.g. `/tmp/devreaper-summary.md`) covering ALL 5 required sections — do not omit edge cases or failed runs:
   ```markdown
   ## 1. Objective & Final Conclusion
   - What was tested, final decision, and why.

   ## 2. Parameters & Metrics Comparison
   | Run / Variant | Key Parameters | Core Metrics (Sharpe / Return / Drawdown / Win Rate / etc.) | Verdict |
   | :--- | :--- | :--- | :--- |

   ## 3. Rejected Approaches, Edge Cases & Pitfalls
   - Exact reasons discarded variants failed, data caveats (e.g. adjustment/filtering rules), error root causes.

   ## 4. Exact Reproduction Recipe
   - Script paths, exact CLI command, random seed, Python/Node env path, and input dataset paths/versions.

   ## 5. Protected Non-Reproducible Assets
   - Explicit paths of raw datasets or final checkpoints kept outside `/tmp` (not deleted).
   ```
2. **Run deterministic archiving** (preserves small artifacts `<= 5 MiB` such as `.csv`/`.json`/`.png`/`.py`/`.md`, records Git commit & Top-20 large file inventory in `manifest.json`, and builds `ARCHIVE.md`):
   ```bash
   # Preview archive + Dry-Run quarantine plan (does NOT delete anything yet)
   devreaper archive create \
     --name "<short-task-name>" \
     --from "<temp-dir-1>" [--from "<temp-dir-2>"] \
     --summary-file /tmp/devreaper-summary.md \
     --reap --json
   ```
   - Use `--out ./archives/<name>` if the user wants the archive inside the project repo (it is still globally indexed by `devreaper archive list`).
   - Use `--max-copy-mb 20` if a critical `.csv`/`.json` exceeds the default 5 MiB per-file copy cap.
3. **Present the archive directory, preserved artifacts, and Dry-Run reclaim size to the user**.
4. **Only after user confirmation**, move the archived source directories into **Quarantine** (either via `devreaper clean --target tmp --only <prefix> --apply --json` or re-running with `--reap --apply` if creating in one user-approved step).

## Command Reference

### 1. Budget Check (Pre-Flight & Hooks)
```bash
devreaper check --fast --json                          # < 5ms: disk free + quarantine
devreaper check --min-free-gb 25 --max-tmp-gb 20 --json # Disk + temp + total env count
devreaper check --with-envs --json                     # Also checks orphan/stale env soft limit
```
- Exit code `0`: healthy (`status: "ok"`).
- Exit code `2`: threshold exceeded (`status: "warn"`). Report warnings and run Archive-Before-Reap before starting new heavy work.

### 2. Machine Audit (Compact JSON)
```bash
devreaper scan --json --compact
devreaper scan --tmp --json --compact
devreaper scan --envs --json --compact
devreaper scan --runtimes --json --compact
devreaper scan --caches --json --compact
```

### 3. Historical Experiment Recall (Across Conversations)
When the user asks about a past backtest, experiment, or cleaned task, call MCP `archive_search` or run:
```bash
devreaper archive search "<keyword>" --json
devreaper archive list --json
devreaper archive show <ID-or-prefix> --json
```
Read the preserved `ARCHIVE.md` and inspect files under `<archive_dir>/artifacts/` rather than guessing.

### 4. Targeted Safe Cleanup & Quarantine Restore
```bash
# Dry-Run preview first (no --apply)
devreaper clean --target tmp --only my-backtest --json
devreaper clean --target envs --status orphan,stale --json
devreaper clean --target envs --only old-project --json

# Execute into Quarantine ONLY after user approval
devreaper clean --target tmp --only my-backtest --apply --json
devreaper clean --target envs --status orphan,stale --apply --json

# Quarantine inspection & undo
devreaper restore list --json
devreaper restore apply <ID>
devreaper restore apply --all
devreaper restore purge           # Expired items only
```

### 5. Cleanable Developer Caches

Use `scan_host` with `scope="caches"`. Only local developer caches with a supported cleanup tool are listed. Report `cache_occupied_bytes` as disk usage and `cache_cleanable_bytes` as estimated savings. For `on_demand=true` entries, savings are unknown until cleanup. Exclude these entries from estimated savings. Docker, VM disks, AI models and other read-only stores are excluded. After approval, use the exact ID from the list with `clean_cache_safe` or the CLI. Go build and module caches have separate commands. Conda cleanup covers downloaded archives only.

```bash
devreaper cache list --json
devreaper cache clean go-build --json
devreaper cache clean pnpm --json
```
If `uv` reports `~/.cache/uv/.lock` is held by a running `uv run` process, report that directly — do not kill the user's running service.

### 6. Process Control, Whitelist, Config & Guard Daemon
```bash
devreaper process freeze <PID>
devreaper process resume <PID>

devreaper config protect env ~/Project/important/.venv
devreaper config protect tmp "my-job-*"
devreaper config set guard.tmp_max_gb 25
devreaper config set scan.max_cleanable_envs 5
devreaper config set scan.max_total_envs 30

devreaper guard status --json
devreaper guard run --once --dry-run
devreaper guard logs --limit 20 --json
devreaper guard install
```

### 7. Multi-Agent Setup, Session Hooks & MCP Server
DevReaper supports session tracking for **Grok Build**, **Cursor**, **Muse Code**, **Codex**, **Claude Code**, **OpenCode** (server plugin), **Pi** (P4 desktop worker or CLI extension), **DeepSeek Harness** (Cordis profile plugin) and **Antigravity** (plugin). OpenCode also supports MCP. Pi and DeepSeek Harness use the CLI for on-demand work. Other clients may load `~/.agents/skills/devreaper/SKILL.md`.

When asked to connect or verify this client, check `devreaper setup --target <client> --dry-run --json` first. The tracking targets are `grok`, `cursor`, `muse`, `codex`, `claude`, `opencode`, `pi`, `dsh` and `antigravity`. Apply setup only to the requested targets. Leave trust decisions to the client and the user. Tool access alone does not establish tracking. Check for a record from that agent in a new session before claiming it works. Never fabricate a session, modify trust settings or install another client's hooks as a fallback.

```bash
devreaper setup --dry-run                 # Preview changes across detected agents
devreaper setup                           # One-click configure Skill + MCP + Hooks
devreaper setup --target grok             # Grok Build
devreaper setup --target cursor           # Cursor, including sessionStart
devreaper setup --target muse             # Meta Muse Code
devreaper setup --target opencode         # OpenCode server plugin, skill and MCP
devreaper setup --target pi               # Detected Pi desktop profiles and CLI
devreaper setup --target dsh              # Existing DeepSeek Harness profiles
devreaper setup --uninstall               # Cleanly remove DevReaper entries only

# Setup chooses explicit hook formats because multiple clients share event fields.
devreaper session list --json
devreaper session show --workspace . --json
devreaper session prune --days 7

devreaper config set session.enabled true
devreaper config set session.temp_delta_hint_mb 50
devreaper config set session.session_tmp_warn_gb 1.0
devreaper config set session.guard_duplicate_venv true
```
