# Aurora

Aurora is a local Linux maintenance app built with Rust and [rust-glass](https://github.com/MasterKPG/rust-glass). Review unused dependencies, package activity, disk usage and duplicate files before deciding what to keep.

![Aurora Glass system checkup with sample data](docs/glass-overview.png)

[Watch the 13-second walkthrough](docs/glass-checkup.mp4) · [Desktop guide](glass/README.md) · [Native packages](packaging/README.md)

**Early development build.** Scans never uninstall software or move files. Arch package removal requires an installed helper, confirmation and administrator authorization. Personal files move to Trash. Permanent deletion requires a separate review of selected Aurora-managed entries or explicit confirmation for verified thumbnail files.

## Build and run

Use Rust 1.91 or later, a C toolchain, pkg-config and SQLite development files. The desktop needs a graphical Linux session and a Vulkan driver. Build both binaries into the same directory for shared scans over the user session bus.

```sh
cargo build --locked --bins
cargo build --locked --manifest-path glass/Cargo.toml --target-dir target
./target/debug/aurora-glass --demo
```

Use `./target/debug/aurora-glass --scan` to open the desktop and start a local inventory immediately. Omit both flags to start on the welcome screen. The first build command alone produces the headless tools. The previous GTK4 client remains an optional source build with `cargo build --locked --features gui --bin aurora-gtk`.

## Desktop navigation

Press Ctrl+1 through Ctrl+7 for Overview, Packages, Caches, App data, Files, Activity and Settings. Press Ctrl+Enter on Overview to scan. Ctrl+R refreshes the inventory in the first four views. Open **Settings → Appearance** to change Glass or Motion. Aurora saves each choice immediately. Demo changes last for one session.

**Orphans** lists the package manager’s dependency findings, including protected packages. An orphan may be a tool you use directly. When there are no inactivity suggestions, **View orphans** opens this list without selecting any packages for removal.

**Suggested** requires a previous observation older than or equal to the review period, samples on at least half the calendar days in that period and a sample within the last seven days. A recent imported command can suppress a suggestion. It never counts as proof of execution. Protect, Ignore and Snooze override suggestions. With no usage evidence, the suggested list stays empty.

## System tray

On Linux desktops with a StatusNotifier host, Aurora opens with a tray icon. Closing the window releases its graphics resources and leaves the tray running. Click the icon to open Aurora or use the menu to scan, open Packages, Files or Activity, or quit. A second launch reuses the running tray. No cleanup actions are exposed in the menu.

Use `aurora-glass --tray` to start with just the icon, or `aurora-glass --no-tray` for a standalone window. Without a tray host Aurora opens a standalone window. Demo mode skips the tray. Starting the tray does not enable autostart, usage tracking or scheduled scans.

![Package review with synthetic evidence](docs/glass-packages.png)

## Review a machine

The examples below use the binaries built in `target/debug`.

```sh
./target/debug/aurora scan --orphans
./target/debug/aurora scan --suggested
./target/debug/aurora scan --latest --search firefox
./target/debug/aurora scan --direct --json
./target/debug/aurora scan --demo --json
./target/debug/aurora which uv
./target/debug/aurora storage "$HOME/Downloads"
./target/debug/aurora photos "$HOME/Pictures"
./target/debug/aurora cache
./target/debug/aurora updates
./target/debug/aurora resources
./target/debug/aurora leftovers
./target/debug/aurora activity
./target/debug/aurora metrics
```

- **Packages.** Aurora checks Pacman, dpkg, RPM/DNF, Flatpak and Snap, plus common AppImage locations. Orphan evidence comes from Pacman, APT simulations and cached DNF queries where available. A package can be an orphan and still be used. Installed size is an estimate and may differ from reclaimable space.
- **Evidence.** The GUI and CLI share inventory and review rules. Select a row to inspect the evidence on the right. Usage observations can be incomplete, especially for short launches.
- **Storage.** Choose a directory to review its largest folders and files. Duplicate candidates are grouped by size, hashed locally, then compared byte by byte. Scans skip symlinks, repeated hard links and nested mounts. Size counting continues beyond 200,000 entries. Duplicate analysis has separate limits of 300,000 nonempty candidates, 2 GiB of hashing and 4 GiB of verification. Reaching those limits does not truncate folder totals. Sizes are logical file bytes and can differ from allocated disk space.
- **Photos.** JPEG and PNG files are compared locally using perceptual hashes. Results are suggestions for visual review. Similar images can depict different content, and scan limits may omit images. Photo review never deletes files.
- **Caches.** Review known user caches separately from downloaded system package archives. Cache and storage-location scans count all entries up to 16 directory levels and identify partial results by location. Thumbnail cleanup has its own separate safety limit. Rebuilding caches may use bandwidth or cost startup time.
- **Leftovers.** Aurora compares curated application data locations against the installed inventory. Manual installations, alternate profiles and personal data can remain in these locations. Review each item yourself.
- **Command lookup.** PATH entries are checked in order without executing candidate binaries. Shell aliases and functions can override this order.
- **Updates.** Use the Updates filter to compare installed versions against local Pacman, APT and DNF indexes. Cached information may be stale. Refreshes and upgrades remain with your package manager.
- **Storage locations.** The App data view separates possible leftovers from common locations for models, downloads, logs, backups, Trash and developer tools. Counts include files you may need. Overlapping views should never be added up as potential savings.
- **Activity.** CPU readings, memory pressure hints, network counters, battery, startup entries and user services appear when available. Two observations of I/O wait do not establish that a process is frozen.

## Review package changes on Arch

```sh
./target/debug/aurora review firefox
# After inspecting a preview, request an interactive change
./target/debug/aurora review firefox --apply
```

Use `--include PACKAGE` to explicitly add a verified optional dependency shown in the preview. Protected or unverified targets are excluded. The preview checks Pacman’s proposed removals and installed versions. An interactive confirmation and authorization are required for changes. A matching installed Arch Core package provides the privileged helper. Package removal can affect services, scripts and other applications. Review the full transaction before confirming.

The Arch transaction helper is experimental. Version checks and the pre-transaction hook are intended to reject stale transactions. Review rules are user preferences in the frontend and are not an independent privilege boundary. Other package managers currently provide inventory review only.

## Smart cleanup and Trash

Select the user thumbnail cache under **Caches** to review individual PNG files. Only standard thumbnail paths below the home directory are eligible. Other caches and app settings are review-only. For the CLI, list candidates with `aurora thumbnails "$HOME/.cache/thumbnails"`. Add one or more listed paths for a preview. Adding `--apply` requires typing `TRASH` in an interactive terminal. For permanent cleanup of verified thumbnails, `--apply --permanent` requires typing `DELETE`. Aurora journals the move first and revalidates only the entries created by that selection. Inspect the reported session if interrupted.

The Files view lists large files and files unchanged for at least 365 days. Age alone never proves disuse. Preview ordinary supported files with `aurora personal "$HOME/Downloads/example.zip"`. An interactive `--apply` moves selected files to managed Trash. This accepts only supported file types in Downloads, Documents or Backups under the home directory. Hidden paths, credentials, linked files and unsafe permissions are excluded.

Under **Files**, select verified duplicate copies to move or open **Trash** to restore selected entries. The permanent deletion prompt requires typing `PURGE` in the desktop app or `DELETE` in the CLI.

```sh
# Preview a specific copy relative to the selected directory
./target/debug/aurora duplicates "$HOME/Downloads" "copy.pdf"
# Review again and type TRASH to move the selected copy
./target/debug/aurora duplicates "$HOME/Downloads" "copy.pdf" --apply

./target/debug/aurora trash list
./target/debug/aurora trash list SESSION
# Preview selected IDs with --json
./target/debug/aurora trash restore SESSION ID --json
# Restore without overwriting an existing file
./target/debug/aurora trash restore SESSION ID
# Permanent deletion requires typing DELETE
./target/debug/aurora trash purge SESSION ID
```

Replace `SESSION` and `ID` with values from `trash list`. Multiple IDs can be selected. Duplicate cleanup requires an independent retained copy, rechecks identities and contents, and refuses linked files and sensitive paths. Selected files must be inside the home directory. Trash moves use the freedesktop Trash format and a private Aurora session journal. Moving files to Trash does not immediately free space. Restore refuses to overwrite an existing destination. Purge permanently deletes only the selected, validated Aurora entries. Changed entries and incomplete sessions may require manual recovery using the journal under `$XDG_DATA_HOME/Trash/aurora-sessions` (default `~/.local/share/Trash/aurora-sessions`).

## Privacy and state

The service starts on demand and normally exits after 60 idle seconds. `scan --direct` runs without D-Bus or saving a snapshot. `scan --latest` returns the last complete report, including rules in effect at that time. Storage, photos and system readings run locally.

Usage tracking is opt-in. Enable it explicitly and inspect coverage with the following commands.

```sh
./target/debug/aurora tracking on
./target/debug/aurora tracking status
./target/debug/aurora tracking off
./target/debug/aurora tracking sync "$HOME/.zsh_history"
./target/debug/aurora tracking unsync
```

The login hook checks saved preferences and exits immediately unless observation or history synchronization is enabled. Sampling associates current-user executables with Pacman, dpkg or RPM owners and flags identifiable background services separately. Other launches can have unknown origins.

For short-lived commands, `aurora launch -- git --version` explicitly starts the named program and records its package identity and time if the launch succeeds and an owner is found. This is per-command consent. It works independently of periodic sampling. Only run commands you trust.

`tracking off` stops process observation. History synchronization has its own switch. `aurora observe` samples once, and `aurora import-history FILE` imports a chosen timestamped Bash or Zsh history file once. History provides unconfirmed hints and cannot identify which executable copy ran. Raw commands and arguments are excluded from the usage databases.

Local state lives in `$XDG_STATE_HOME/aurora` (default `~/.local/state/aurora`). Preferences live under `$XDG_CONFIG_HOME/aurora` (default `~/.config/aurora`). Tracking defaults to a 60-second interval and 365-day retention. Gaps and missed launches cannot establish inactivity.

Manage rules in Settings or CLI, or edit `rules.toml` directly.

```sh
./target/debug/aurora policy show --json
./target/debug/aurora policy category Browsers --days 90
./target/debug/aurora policy package firefox --days 120
./target/debug/aurora policy rules
./target/debug/aurora rule protect virtualbox
./target/debug/aurora rule snooze firefox --days 60
./target/debug/aurora rule wake firefox
```

A sample rules file follows.

```toml
protect = ["virtualbox"]
ignore = ["sample-tool"]

[category_days]
Browsers = 90

[package_days]
firefox = 120
```

Protection disables selection in the frontend. Ignore and `snooze_until` annotate review evidence without hiding inventory entries. Thresholds indicate when to review evidence.

## Packaging and development

See [native packaging instructions](packaging/README.md) for Arch, Debian/Ubuntu and Fedora build procedures and requirements. Tracking is off by default. Licensing remains undeclared, so resolve licensing before public distribution.

```sh
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked --all-features
```

After building the binaries on Arch, run `dbus-run-session -- python3 tests/arch.py` to compare live versions, installed sizes and orphan flags against Pacman in a temporary state directory.

Follow progress on the [project board](https://github.com/users/chikobara/projects/2) and in [public milestone issues](https://github.com/chikobara/aurora/issues).
