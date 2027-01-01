# Aurora

A local Linux maintenance app built with Rust and GTK4. Review package dependencies, see which executable wins in your shell’s search path, and explore disk usage before deciding what to keep.

**Early development build.** Scans and review are available. This version cannot uninstall packages, delete files or empty Trash. Package scans save a local snapshot. Process observation and shell history import are separate, explicit CLI commands.

![Aurora’s native GTK4 dashboard with simulated data](docs/overview.png)

## Run from source

Use Rust 1.91 or later, Cargo, a C toolchain, pkg-config and SQLite development files. The desktop app needs GTK 4.8 or later and a graphical session. Shared scans use the user session bus. Build all binaries together so the clients can locate the service.

```sh
cargo build --locked --features gui --bins
./target/debug/aurora-gtk
```

For a simulated package inventory and dashboard, run `./target/debug/aurora-gtk --demo`. For terminal use without GTK, run `cargo build --locked --bins`.

## Review a machine

```sh
./target/debug/aurora scan --orphans
./target/debug/aurora scan --latest --search firefox
./target/debug/aurora scan --direct --json
./target/debug/aurora which uv
./target/debug/aurora storage "$HOME/Downloads"
./target/debug/aurora leftovers
./target/debug/aurora metrics
```

- **Packages.** The GUI and CLI use the same Rust service. Expand Evidence in the GUI to inspect a finding. The orphan filter uses Pacman’s dependency query. A package can be an orphan and still be used. Installed size is an estimate of package contents, not a promise of disk savings.
- **Other sources.** Inventory parsers for dpkg, RPM/DNF and Flatpak apps have fixture tests. Orphan detection is currently Pacman only. Other managers, flags and ambiguous cases need validation. A false orphan flag on an unsupported source means no orphan finding is available.
- **Storage.** Choose a directory to review its largest subfolders and files. Open a subfolder to scan deeper. Duplicate candidates are grouped by size, hashed locally, then compared byte by byte. The scan skips symlinks, hard-link repeats and nested mounts. Limits on traversal and reads are reported. Logical bytes can differ from disk blocks.
- **Leftovers.** The CLI checks known application directories under the home folder against the inventory. Missing packages can have other installation sources. Review every item manually.
- **Command lookup.** The CLI checks PATH entries in order without executing candidate binaries. Shell aliases and functions can override this order.

## Privacy and state

The service starts on demand and normally exits after 60 idle seconds. `scan --direct` runs without D-Bus or saving a snapshot. `scan --latest` returns the last complete report, including the rules in effect at that time. The GUI’s storage scan and system readings run locally in the client.

On Arch, `aurora observe` samples the current user’s running executables once. It records Pacman package names, last observations and daily counts. Daily counts are pruned on sampling after 365 days. `aurora import-history FILE` reads a chosen timestamped Bash or Zsh history file once. It records only the last unconfirmed command timestamp for each matched package. Raw commands, arguments and executable paths are excluded from the usage databases. Short commands can be missed. History alone cannot identify which copy ran.

Local databases live in `$XDG_STATE_HOME/aurora` (default `~/.local/state/aurora`). Every fresh inventory reads `$XDG_CONFIG_HOME/aurora/rules.toml` (default `~/.config/aurora/rules.toml`). All settings are optional. Example rules:

```toml
protect = ["virtualbox"]
ignore = ["sample-tool"]

[category_days]
Browsers = 90

[package_days]
firefox = 120
```

Protection disables selection. Ignore and `snooze_until` (a table of package names and Unix expiration times) annotate review evidence. They do not hide factual inventory entries. Thresholds indicate when to review evidence. Gaps in observation cannot establish inactivity.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked --all-features
```

After building the binaries on Arch, run `dbus-run-session -- python3 tests/arch.py` to compare live versions, installed sizes and orphan flags against Pacman in a temporary state directory.

Follow the [project board](https://github.com/users/chikobara/projects/2) or [public milestone issues](https://github.com/chikobara/aurora/issues). Continuous usage tracking, complete source coverage, confirmed package transactions, Smart cleanup, similar-photo review, additional monitoring and distribution packages are still in development.
