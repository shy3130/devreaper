[DevReaper](../README.md) / **CLI guide** · [简体中文](usage.zh-CN.md) · [Agent setup](agents.md)

# Inspect, clean and restore

Start with a read-only command. For a single repository, run the first command from its root. It limits environment discovery to that directory.

```sh
devreaper scan --envs --path .
devreaper scan --tmp
devreaper scan --runtimes
devreaper scan --json --compact
```

## Pick an interface

| Goal | Command |
| --- | --- |
| Open the local console | `devreaper ui` |
| Print the private login URL without opening a browser | `devreaper ui --no-open` |
| Choose a port on first launch | `devreaper ui --port 8765` |
| List local TCP listeners and processes | `devreaper ports` |
| Audit linked Git worktrees and embedded env sizes | `devreaper worktree list` |
| Inspect AI models, browsers and VM disks (read-only) | `devreaper storage` |
| Use the interactive terminal in English | `devreaper --lang en` |
| Check free disk space and quarantine quickly | `devreaper check --fast --json` |
| Include temp and environment budgets | `devreaper check --with-envs --json` |
| Look for reusable environments across Git worktrees | `devreaper env advise --workspace . --json` |

The web console binds to `127.0.0.1`. A second launch reuses the active port, even if you request a different one. Your browser may open another tab. Stop the first process with `Ctrl+C` to change ports. Keep the login URL private.

The web console and terminal open on **All volumes** when multiple volumes are mounted. With a single volume, both show its name. Click a volume in Overview or press `d` to cycle through the choices. Automatic refresh keeps your selection. Disconnecting the selected volume switches the view back to the system volume. Switching clears checked items. Rankings, environments, temp groups, caches, quarantine and cleanup previews follow the selected scope. Guard policies and audit history apply to the whole machine.

**All volumes** includes matches from configured scan paths. Volumes sharing an APFS container contribute capacity and free space only once. The cleanup preview labels each item by volume. Quarantined files stay on their original volumes.

The terminal view accepts mouse clicks and scrolling. Press `L` for language, `4` for caches and `o` to reveal the selection. Use `--lang en`, `--lang zh` or `DEVREAPER_LANG` to override automatic language detection.

**Check the active tab before pressing `c`.** On Overview, `c` previews the selection or, if nothing is selected, eligible items in the current scope. If only caches are eligible, it opens Caches.

- **`2` Envs and `3` Temp** — Press `Space` to select items, `c` to preview and `x` to clear the selection. Use `i` to toggle protection and `z` to pause or resume a process on macOS or Linux.
- **`4` Caches** — `Enter`, `c` or `y` immediately runs cleanup for the highlighted eligible cache, bypassing quarantine.
- **`5` Guard** — Select a vault item with the arrow keys and press lowercase `u` to restore it. Uppercase `U` asks to restore all items in the current scope. Press `c` or uppercase `P` to confirm permanent deletion of one item or all items in the current scope, respectively. Lowercase `p` purges expired items immediately on a single volume and asks for confirmation under **All volumes**. Use `e` to edit guard thresholds.

## Find project ports

Press `P` in the web console to open **Ports**, or choose **Ports** inside a project to filter by that project. Press `6` in the terminal UI. In either interface, press `/` to search by path, process name, process ID (PID) or port. The list refreshes every three seconds by default. Press `r` to refresh manually.

```sh
devreaper ports                    # List visible local TCP listeners
devreaper ports --workspace .      # Processes working here or in subdirectories
devreaper ports --port 5173        # Find the process listening on 5173
devreaper ports --workspace . --json
```

DevReaper looks for a Git checkout or project manifest above the working directory, across all volumes. This works without agent setup. It cannot determine who launched a service. Processes sharing a port appear on separate rows. Multiple addresses for the same process and port share a row. System permissions can hide process details.

In the web console and Codex panel, open **Ports** below **Quarantine**. Copy the address, or click the port number or **HTTP** to try opening a loopback or wildcard listener in a browser. DevReaper checks the listener again before opening it. If the process cannot be identified or the address is ambiguous, check the bind address and copy it manually. Refreshing reads the local socket table and process information without probing services. Use the appropriate client for databases and HTTPS-only services.

**Stop** is available only for eligible processes running under your account in a recognized project. Check the project path, process ID (PID), and all ports the process listens on, then select **Confirm stop**. Press Esc to cancel. In the terminal interface, press `s` to review and `y` to confirm. Review again if 60 seconds pass or the process or listeners change.

DevReaper requests that only the selected process exit. It never forces termination or signals the whole process tree. Other processes may keep a shared port open, and a supervisor may restart the service. On Windows you may need to stop a service from the terminal that started it.

## Audit Git worktrees

Multi-agent workflows frequently leave behind linked Git worktrees carrying gigabytes of `target`, `node_modules`, or `.venv` directories. DevReaper inspects linked worktrees across your workspaces (never targeting the main checkout):

```sh
devreaper worktree list                          # Audit all linked Git worktrees across configured roots
devreaper worktree list --workspace . --json     # Audit only this repository's linked worktrees
devreaper worktree clean                         # Dry-run preview of prunable & clean merged worktrees
devreaper worktree clean --min-idle-days 3       # Require merged worktrees to be idle at least 3 days
devreaper worktree clean --only feature-x --apply
```

- **Always protected**: main checkouts, `git worktree lock` entries, dirty or untracked worktrees, worktrees with unmerged commits ahead of the main checkout (`ahead_count > 0`), worktrees containing local `.env` / `.env.*` files, whitelisted paths, active processes, open file handles, and the current working directory.
- Both preview and removal check Git-ignored files, including nested files such as `backend/.env` and files in `backend/data/`. An incomplete scan or an ignored file that cannot be identified as rebuildable protects the entire worktree. See `worktree list` for the reason. Run `git ls-files --others --ignored --exclude-standard` inside the worktree to review the full list.
- Recognized dependencies and build outputs such as `.venv`, `node_modules`, and `target/debug` can still be removed with the worktree. Keep personal data outside generated directories.
- After rechecking, `worktree clean --apply` runs `git worktree remove` without `--force`. **This deletes the worktree directly and bypasses quarantine.** Missing directories only need a metadata cleanup with `git worktree prune`.

## Heavy local storage (read-only)

Local AI model weights, Playwright browsers, and container VM disks are intentionally excluded from `devreaper cache list` so they are never mixed into automated cleanup. To see where gigabytes are allocated without modifying anything, run:

```sh
devreaper storage                 # Read-only allocated-block footprint (AI models, browsers, OrbStack/Docker/Colima)
devreaper storage --docker        # Also include a read-only `docker system df` breakdown (3s timeout)
devreaper storage --min-mb 0 --json
```

Measurements use allocated filesystem blocks on Unix so sparse VM disk images never inflate totals. Each entry lists the official CLI command (`ollama rm`, `huggingface-cli delete-cache`, `docker builder prune`, etc.) for manual management.

## Preview and restore

In **Overview**, select a category to review its items. On a detail page, filters also restrict bulk selection. Check the full path and project name before confirming.

| Label | Meaning |
| --- | --- |
| Cleanable | Eligible for the current preview. DevReaper rechecks paths and use before moving files. |
| Review | Recently used or otherwise retained by the default policy. Inspect the item individually. |
| Keep / In use / Protected | Excluded from bulk cleanup. Check the reason in the details pane. |
| Individual / View only | A cache needs a separate tool command, or DevReaper can only report its size. |

These commands **preview** the proposed changes. Without a status or name filter, environment cleanup defaults to orphaned or broken environments.

```sh
devreaper clean --target envs --status rebuildable
devreaper clean --target envs --status orphan,stale
devreaper clean --target tmp --keep-latest 3 --min-idle-minutes 30
devreaper clean --target tmp --only render-041
```

`--only` matches substrings and can select several paths. After reviewing the list, repeat the same command with `--apply` to move eligible items to quarantine. The command scans again, so the list can change. `--trash` uses the system trash and `--permanent` skips both recovery options.

**To undo a move**, run `devreaper restore list`, then `devreaper restore apply ID` with the item's actual ID. Use `devreaper restore apply --all` for every item. If the original path is occupied, move the replacement elsewhere first.

In the web console, **Batch restore** preselects restorable items that match your volume, search and filters. Uncheck any items you want to keep in quarantine, then review the paths, count and size before confirming. Matching project names on different volumes include the volume name. When multiple versions share a path, you can switch from the newest version to an older one. If a destination is occupied, the quarantined copy stays in the vault.

**To release space permanently**, review the vault first. `devreaper restore purge` removes expired items, `devreaper restore purge ID` removes one, and `devreaper restore purge --all` empties the entire vault immediately. The web console hides the empty-all control during search or filtering.

## Scan coverage

The default scan looks for projects under your home directory. Repeat `--path` to scan specific roots. Use `--no-node-modules` or `--no-build-artifacts` to skip those categories. The scanner inspects files and project markers without running the project's build scripts.

For a workspace on an external drive, open **Settings → Policy & Scan → Extra scan folders**. Enter the path, click **Browse** or select a drive. **Locate folder by file** fills in the file’s parent directory. Check the path and click **Add**. Choose the workspace folder to limit how much of the drive DevReaper scans.

With multiple drives connected, hover over or click the volume name in the sidebar or at the top of **Overview** to see free space on each drive. Scan results and the cleanup preview change only when you select a volume. Choose **All volumes** to see results across drives without changing your scan folders.

On macOS, several APFS volumes can share one container. **All volumes** counts its capacity and free space once. A quota limits how much a volume can use without adding capacity. Selecting a single volume shows its own available space and limits the cleanup preview to that volume.

| Project or tool | Typical paths and checks |
| --- | --- |
| Python, Node.js, PHP, Ruby, CocoaPods | `.venv`, Conda and Poetry environments, `node_modules`, `vendor`, `vendor/bundle` and `Pods`. Recent activity affects eligibility. Base runtimes stay protected. |
| Rust, Maven, Gradle, Next.js, Nuxt, SvelteKit | `target`, `build`, `.next`, `.nuxt` and `.svelte-kit`. Checks include the project manifest and a 1 MiB size threshold. |
| C and C++ | `build`, `out`, `obj` and `cmake-build-*` with matching CMake or Make evidence. |
| .NET, Flutter, Dart and Swift | Selected build or restore artifacts in `bin`, `obj`, `.dart_tool`, `build` and `.build`. |
| Xcode | Selected DerivedData indexes, module caches and intermediates. Products, SourcePackages and logs are retained. |
| Vite and Vue | `.vite` and `.vite-temp` can be selected independently. Nested caches count once. `dist` may be deployed, so it stays in place. |
| Python tool caches | `__pycache__` with matching sources, plus recognized pytest, Ruff and mypy caches. |

Temporary files are grouped by name prefix. The default policy keeps recent batches and checks for active processes and open files. Add a project path or temp name pattern to the allowlist to protect it across scans. Removing a rule under **My rules** leaves the files in place.

### Developer caches

```sh
devreaper cache list --json
devreaper cache list --filter cleanable
devreaper cache list --filter read-only
```

The inventory starts at **10 MiB per entry**. The sidebar reports occupied space. The estimate includes only measurable cleanup targets. The disk chart follows the selected volume.

- **Measured targets** include npm's `_cacache`, supported pip HTTP and wheel caches, [Conda download archives](https://docs.conda.io/projects/conda/en/stable/commands/clean.html) and separate Go build and module caches.
- **Individual cleanup** includes [pnpm](https://pnpm.io/cli/store), [uv](https://docs.astral.sh/uv/concepts/cache/) and Homebrew. The tool decides what to discard. A store can remain the same size after pruning. Homebrew may also remove old software versions.
- **View only** includes Cargo registry and Git dependencies, Maven's local repository and shared Gradle caches. Container images, OrbStack virtual disks and AI models are outside the cache inventory.

**Cache commands act immediately.** For example, `devreaper cache clean go-build` clears the Go build cache. `go-mod` targets the module cache separately. Other examples include `devreaper cache clean conda` and `devreaper cache clean pnpm`. Confirm the ID and path first. The cache page preselects eligible entries in its own preview, while Overview leaves caches unchecked.

`freed_bytes` measures the decrease in the target's on-disk size. Filesystem snapshots, shared blocks and concurrent writes can change the free space you actually see.

## Experiment archives

For a new foreground job, [run a managed experiment](agents.md#managed-experiments) with `devreaper task run --name trial -- python3 experiment.py`. Write small results to `DEVREAPER_RESULTS_DIR`. Use the commands below for files you already have.

Save a report and selected outputs before cleaning up a run. The example assumes that `./runs/demo` and `summary.md` exist.

```sh
devreaper archive create --name demo --from ./runs/demo --summary-file summary.md
devreaper archive list
devreaper archive search "demo" --json
```

Use `devreaper archive show ID` to check what was saved. An archive includes an inventory and selected small files, with defaults of **5 MiB per file** and **50 MiB total**. **Record only** means no source files were copied. Back up anything else you need.

Adding `--reap` previews moving the sources to quarantine after creating the archive. Adding both `--reap` and `--apply` performs that move.

## Background guard

The guard is optional. Inspect its status and preview one check before deciding whether to install it.

```sh
devreaper guard status
devreaper guard run --once --dry-run
devreaper guard logs
```

> [!WARNING]
> The guard can permanently purge expired vault items on its first check. Review the vault before enabling it.

With the default settings, the guard applies these rules independently.

| Condition | Action |
| --- | --- |
| A monitored volume has less than **30 GiB** free | Send a low disk alert. This warning alone does not delete files. |
| Temporary files exceed **20 GiB** across all monitored temp folders | Select eligible files, oldest first, aiming to reduce the total to 75% of the budget. The default action is quarantine. |
| A monitored volume has less than **15 GiB** free | The guard may purge unexpired vault items on that volume. If the temp budget is also exceeded, it permanently deletes selected temp files on that volume. Other volumes follow their own free-space checks and the configured cleanup policy. |

`devreaper guard install` starts a background service using launchd, systemd or Windows Task Scheduler. `devreaper guard uninstall` stops and removes it. If the reported status looks wrong, check the OS service manager too. A command line containing similar words can be mistaken for the guard.

## Configuration and uninstall

Settings live in `~/.config/devreaper/config.toml`. These examples create the default config if needed, show it, change the temporary storage budget and add two protections. Replace the sample path with your own.

```sh
devreaper config init
devreaper config show
devreaper config set guard.tmp_max_gb 25
devreaper config protect env ~/code/atlas/.venv
devreaper config protect tmp "render-*"
```

Use `config unprotect` with the same kind and target to remove a rule. On macOS and Linux, `devreaper process freeze PID` pauses a process and `devreaper process resume PID` resumes it. Verify the process owner and ID first.

To uninstall, stop the guard if installed, [disconnect the clients you configured](agents.md#disconnect), and restore any quarantined files you need. Stop the console, then run `cargo uninstall devreaper` for a Cargo installation. Your settings, archives and session records under `~/.config/devreaper` and `~/.local/share/devreaper` remain on disk.

## Working on the UI

The Rust binary embeds `src/mcp/monitor.html`. From the repository root, use Node.js 24 and npm to rebuild it after changing `ui/src`.

```sh
npm --prefix ui ci
npm --prefix ui run typecheck
npm --prefix ui test
npm --prefix ui run build
cargo build --release --locked
```

Windows CI also runs `npm --prefix ui run test:browser`. To run it locally, install Chrome for Playwright to drive the panel. The success case opens a temporary local page in your system's default browser. The other cases use an isolated launcher to test fallback, listener shutdown, and timeout without changing the default browser.

On macOS or Linux, `./dev-ui.sh` runs a watch build and a separate local preview using `DEVREAPER_APP_HTML`. Its `--rebuild` option also replaces `~/.local/bin/devreaper`. Omit that option for a preview.
