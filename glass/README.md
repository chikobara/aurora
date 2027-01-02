# Aurora Glass

Aurora uses [rust-glass 0.5.1](https://github.com/MasterKPG/rust-glass) for its packaged Linux desktop. The separate Cargo manifest keeps graphics dependencies out of the CLI and service.

![Aurora Glass with sample data](../docs/glass-overview.png)

[Watch the walkthrough](../docs/glass-checkup.mp4) · [Build both components](../README.md#build-and-run)

For a quick demo with synthetic data, run this from the repository root with Rust 1.91 or later, SQLite development files, pkg-config and a Vulkan driver.

```sh
cargo run --locked --manifest-path glass/Cargo.toml -- --demo
```

Use `./target/debug/aurora-glass --scan` from the repository root after building both components to open a live checkup. A scan does not start cleanup or enable usage tracking.

The Files selector sits above the path field. Select a package row to inspect its evidence. A mint line marks the current row. A checkmark means the package was added to the separate removal selection. Turn off Motion in **Settings → Appearance** to skip the animated highlights, result transitions and chart interpolation. Glass controls panel transparency. Both preferences are saved outside demo mode.

On a desktop with a system tray, closing the window leaves the Aurora icon available. Click it to reopen the app. Choose **Quit Aurora** to exit completely. Use `--tray` to start in the tray or `--no-tray` for a standalone window.

## From a scan to a decision

1. **Overview** starts a package, cache and app data scan. A live scan tries the user service, then falls back to direct inventory if the service is unavailable. Check the notes when a source is incomplete.
2. **Packages** shows usage evidence, installed size and orphan status. Orphans shows dependency status. Suggested requires inactivity evidence and sampling coverage. Inspect cached Updates or sort by last observation. Choose Protect, Ignore or Snooze for exceptions. On Arch, preview the exact selection and choose optional dependencies individually. Preview again after changes. Confirmation and Polkit authorization are separate steps.
3. **Caches** reports observed sizes. Select the thumbnail cache to preview specific rebuildable PNGs for a Trash move. For permanent cleanup of those verified thumbnails, select Delete permanently and type `DELETE`. Other caches remain read-only.
4. **App data** lists possible leftovers for manual review. Settings and personal files may still be useful. Incomplete package inventory suppresses this check. Storage locations lists local models, logs, development data, Trash and downloads separately.
5. **Files** accepts an absolute folder path. Review large or older files, prepare a recoverable Trash move for selected personal files, inspect verified duplicate copies or compare similar photos side by side. Keep an independent copy of every duplicate group. In Trash, load an Aurora session and select exact entries to restore or permanently delete.
6. **Activity** displays CPU utilization, memory, battery, network totals, processes, startup items and user services. Tracking and history sync are independent opt-ins. PATH review identifies the first executable and shadowed copies without launching them.
7. **Settings** includes Appearance, observation intervals, daily retention, category review periods and individual exceptions. Missing evidence stays unknown.

![Comparing two synthetic photos](../docs/glass-photos.png)

![Appearance and tracking settings](../docs/glass-settings.png)

![Sample resource charts](../docs/glass-activity.png)

## Test

The Vulkan test drives the UI with synthetic clicks and text input. It writes screenshots under `glass/target`.

```sh
cargo test --locked --manifest-path glass/Cargo.toml
cargo test --locked --manifest-path glass/Cargo.toml -- --ignored --test-threads=1 render_demo files_header_at_minimum_size package_selection_motion
```

The optional `record_demo` test uses FFmpeg with libx264 to record the synthetic walkthrough. The separate `live_inventory` test reads the local inventory, prints counts and may save a scan snapshot through the service.
