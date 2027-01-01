# Aurora Glass

A read-only Linux desktop preview built with [rust-glass 0.5.1](https://github.com/MasterKPG/rust-glass). It shares the Aurora inventory, cache and leftover checks with the GTK app. Its separate Cargo manifest keeps the graphics dependencies out of the CLI, service and GTK packages.

![Aurora Glass with sample data](../docs/glass-overview.png)

[Watch a nine-second demo](../docs/glass-checkup.mp4)

## Run

Use Rust 1.91 or later, SQLite development files, pkg-config, a Linux graphical session and a Vulkan driver. From the repository root, start with sample data.

```sh
cargo run --locked --manifest-path glass/Cargo.toml -- --demo
```

Omit `--demo` to review your own computer. Choose **Start scan** or select the circular lens. You can also go straight to a category. The first visit starts a scan. Search within the category, toggle **Orphans** in Packages, and select any row to inspect the evidence. Use the motion control to reduce animations.

![Package review with synthetic data](../docs/glass-packages.png)

## Scope

The preview reads the inventory directly and keeps its report in memory. It does not import history, change preferences, uninstall packages or move files. Cache sizes are observations, not estimates of guaranteed savings. If a source is incomplete, check the scan notes in the review pane. App data review is skipped for an incomplete package inventory. Continue using the GTK client for storage maps, duplicate review, photos, activity and confirmed changes.

## Test

Run these commands from the repository root. The Vulkan test drives the UI with synthetic clicks and text input. It writes screenshots under `glass/target`.

```sh
cargo test --locked --manifest-path glass/Cargo.toml
cargo test --locked --manifest-path glass/Cargo.toml render_demo -- --ignored
```

The optional `record_demo` test also requires FFmpeg with libx264. It creates a silent demo recording using synthetic data. The separate `live_inventory` test reads the local inventory and only prints counts.
