# Aurora

A local Linux maintenance app built with Rust and GTK4. Review packages, executable paths, storage, and activity before deciding what to keep.

**Early development build.** Inventory and review are available. Arch package removal is experimental and requires explicit confirmation and authorization. Duplicate cleanup moves selected copies to Trash. Permanent deletion is available only for individually selected, verified Aurora Trash entries. Back up important data before using change operations.

![Aurora’s native GTK4 dashboard with simulated data](docs/overview.png)

[Watch the eight-second checkup demo](docs/checkup.mp4)

Choose **Scan** or press **Ctrl+Enter** on Overview to check packages, dependencies, known caches and possible app leftovers. Open a card to review the evidence. A scan never removes anything. The cache card shows the size observed at scan time. Some of those files may still be in use.

![Aurora’s review cards showing sample results](docs/findings.png)

## Try the rust-glass preview

[Aurora Glass](glass/README.md) is a separate, read-only Vulkan frontend with a floating tab bar and side-by-side evidence review. [Watch the demo](docs/glass-checkup.mp4) or launch the sample inventory.

```sh
cargo run --locked --manifest-path glass/Cargo.toml -- --demo
```

## Build and run

Use Rust 1.91 or later, Cargo, a C toolchain, pkg-config and SQLite development files. The desktop app needs GTK 4.8 or later and a graphical session. Shared scans use the user session bus.

```sh
cargo build --locked --features gui --bins
./target/debug/aurora-gtk
```

For a simulated inventory and dashboard, run `./target/debug/aurora-gtk --demo`. For terminal use without GTK, run `cargo build --locked --bins`. Use `aurora --help` and `aurora COMMAND --help` for current options.

## Desktop navigation

Press Ctrl+1 through Ctrl+5 for Overview, Applications, Storage map, Activity and Photo review. Ctrl+F focuses package search. Ctrl+R refreshes applications or activity. Escape returns from a review. Use the top bar to switch to solid surfaces or reduce motion. On startup Aurora respects the GTK animation preference. Motion off stops the floating layers, scan sweep, pulse and card transitions.

![Storage map with simulated folders and a duplicate group](docs/storage.png)

## Review a machine

The examples below use the binaries built in `target/debug`.

```sh
./target/debug/aurora scan --orphans
./target/debug/aurora scan --latest --search firefox
./target/debug/aurora scan --direct --json
./target/debug/aurora scan --demo --json
./target/debug/aurora which uv
./target/debug/aurora storage "$HOME/Downloads"
./target/debug/aurora photos "$HOME/Pictures"
./target/debug/aurora cache
./target/debug/aurora leftovers
./target/debug/aurora activity
./target/debug/aurora metrics
```

- **Packages.** Aurora checks Pacman, dpkg, RPM/DNF, Flatpak and Snap, plus common AppImage locations. Orphan evidence comes from Pacman, APT simulations and cached DNF queries where available. A package can be an orphan and still be used. Installed size is an estimate and may differ from reclaimable space.
- **Evidence.** The GUI and CLI share inventory and review rules. Expand Evidence in the GUI to inspect a finding. Usage observations can be incomplete, especially for short launches.
- **Storage.** Choose a directory to review its largest folders and files. Duplicate candidates are grouped by size, hashed locally, then compared byte by byte. Scans skip symlinks, repeated hard links and nested mounts. Limits and access errors are reported. Sizes are logical bytes.
- **Photos.** JPEG and PNG files are compared locally using perceptual hashes. Results are suggestions for visual review. Similar images can depict different content, and scan limits may omit images. Photo review never deletes files.
- **Caches.** Review known user caches separately from downloaded system package archives. Scans are read-only and report traversal limits. Rebuilding caches may use bandwidth or cost startup time.
- **Leftovers.** Aurora compares curated application data locations against the installed inventory. Manual installations, alternate profiles and personal data can remain in these locations. Review each item yourself.
- **Command lookup.** PATH entries are checked in order without executing candidate binaries. Shell aliases and functions can override this order.
- **Activity.** The local view reports current processes, network totals, battery information when available, and desktop startup entries.

## Review package changes on Arch

```sh
./target/debug/aurora review firefox
# After inspecting a preview, request an interactive change
./target/debug/aurora review firefox --apply
```

Use `--include PACKAGE` to explicitly add a verified optional dependency shown in the preview. Protected or unverified targets are excluded. The preview checks Pacman’s proposed removals and installed versions. An interactive confirmation and authorization are required for changes. A matching installed Arch Core package provides the privileged helper. Package removal can affect services, scripts and other applications. Review the full transaction before confirming.

The Arch transaction helper is experimental. Version checks and the pre-transaction hook are intended to reject stale transactions. Review rules are user preferences in the frontend and are not an independent privilege boundary. Other package managers currently provide inventory review only.

## Duplicate cleanup and Trash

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

Replace `SESSION` and `ID` with values from `trash list`. Multiple IDs can be selected. Cleanup requires an independent retained copy, rechecks identities and contents, and refuses linked files and sensitive paths. Selected files must be inside the home directory. Trash moves use the freedesktop Trash format and a private Aurora session journal. Moving files to Trash does not immediately free space. Restore refuses to overwrite an existing destination. Purge permanently deletes only the selected, validated Aurora entries. Changed entries and incomplete sessions may require manual recovery using the journal under `$XDG_DATA_HOME/Trash/aurora-sessions` (default `~/.local/share/Trash/aurora-sessions`).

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

Process sampling currently associates running executables with Pacman packages. `tracking off` stops process observation. History synchronization has its own switch. `aurora observe` samples once, and `aurora import-history FILE` imports a chosen timestamped Bash or Zsh history file once. History provides unconfirmed hints and cannot identify which executable copy ran. Raw commands and arguments are excluded from the usage databases.

Local state lives in `$XDG_STATE_HOME/aurora` (default `~/.local/state/aurora`). Preferences live under `$XDG_CONFIG_HOME/aurora` (default `~/.config/aurora`). Tracking defaults to a 60-second interval and 365-day retention. Gaps and missed launches cannot establish inactivity.

Manage review rules from the CLI, or edit `rules.toml` directly.

```sh
./target/debug/aurora rule protect virtualbox
./target/debug/aurora rule snooze firefox --days 60
./target/debug/aurora rule wake firefox
```

Example rules:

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

See [native packaging instructions](packaging/README.md) for Arch, Debian/Ubuntu and Fedora build procedures and requirements. The service is not enabled by package installation. Licensing remains undeclared, so resolve licensing before public distribution.

```sh
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked --all-features
```

After building the binaries on Arch, run `dbus-run-session -- python3 tests/arch.py` to compare live versions, installed sizes and orphan flags against Pacman in a temporary state directory.

Follow progress on the [project board](https://github.com/users/chikobara/projects/2) and in [public milestone issues](https://github.com/chikobara/aurora/issues).
