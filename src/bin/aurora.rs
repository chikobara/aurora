#[path = "aurora/policy.rs"]
mod policy;
use anyhow::{Result, bail};
use aurora::{
    cleanup,
    preferences::{self, Rule},
    transaction,
};
use aurora::{client, commands, human, packages, state, storage};
use clap::{Parser, Subcommand};
use std::{
    ffi::OsString,
    io::{self, IsTerminal, Write},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    version,
    about = "Review Linux packages and storage. Changes require interactive confirmation."
)]
struct Cli {
    #[arg(long, global = true, help = "Print a machine-readable report")]
    json: bool,
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Tracking {
    /// Enable periodic observations for the current user
    On,
    /// Stop process observation (history sync has a separate switch)
    Off,
    /// Show sampling coverage and history synchronization settings
    Status,
    /// Explicitly synchronize a timestamped history file
    Sync { file: PathBuf },
    /// Stop history synchronization
    Unsync,
}
#[derive(Subcommand)]
enum Trash {
    /// List Aurora sessions, or list entries for a session
    List { session: Option<String> },
    /// Restore selected entries without overwriting existing files
    Restore {
        session: String,
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Permanently delete only selected Aurora Trash entries
    Purge {
        session: String,
        #[arg(required = true)]
        ids: Vec<String>,
    },
}
#[derive(Subcommand)]
enum Action {
    /// Review available versions in existing offline package indexes
    Updates,
    /// Inspect logs, installers, local models, backups and development data
    Resources,
    /// Review selected personal files under Downloads, Documents or Backups
    Personal {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        #[arg(long)]
        apply: bool,
    },
    /// Review or change observation settings, thresholds and exceptions
    Policy {
        #[command(subcommand)]
        command: policy::PolicyCommand,
    },
    /// List thumbnail candidates, or preview specific files before moving them to Trash
    Thumbnails {
        directory: PathBuf,
        paths: Vec<PathBuf>,
        #[arg(long, requires = "paths")]
        apply: bool,
        /// Permanently clear only verified thumbnail files after typing DELETE
        #[arg(long, requires = "apply")]
        permanent: bool,
    },
    /// Inventory packages through the shared session service
    Scan {
        #[arg(long,conflicts_with_all=["direct","latest"])]
        demo: bool,
        /// Run without D-Bus or saving a snapshot
        #[arg(long, conflicts_with = "latest")]
        direct: bool,
        /// Retrieve the last complete report, including rules at scan time
        #[arg(long)]
        latest: bool,
        #[arg(long)]
        orphans: bool,
        /// Only show candidates with evidence of inactivity. Use --orphans for dependencies
        #[arg(long)]
        suggested: bool,
        /// Filter package names, ignoring case
        #[arg(short, long)]
        search: Option<String>,
    },
    /// Preview Pacman removals. Only --apply can request authorization
    Review {
        #[arg(required = true)]
        packages: Vec<String>,
        #[arg(long)]
        apply: bool,
        #[arg(long)]
        include: Vec<String>,
    },
    /// Review rebuildable caches and downloaded system packages
    Cache,
    /// Compare similar JPEG and PNG photos for manual review
    Photos { directory: PathBuf },
    /// Review duplicate paths under a directory. Only --apply moves to Trash
    Duplicates {
        directory: PathBuf,
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        #[arg(long)]
        apply: bool,
    },
    /// Review or recover an Aurora Trash session
    Trash {
        #[command(subcommand)]
        action: Trash,
    },
    /// Manage opt-in usage observations or shell history synchronization
    Tracking {
        #[command(subcommand)]
        action: Tracking,
    },
    /// Set a review rule. Snooze accepts 30, 60 or 90 days
    Rule {
        action: Rule,
        package: String,
        #[arg(long, default_value_t = 30)]
        days: u64,
    },
    /// Current user processes, network totals, battery and desktop startup entries
    Activity,
    /// Get current session service activity
    Status,
    /// Find duplicates and inspect space usage under a chosen directory
    Storage { directory: PathBuf },
    /// Show which executable wins in the current PATH
    Which { command: String },
    /// Import timestamped commands once, without saving arguments or raw lines
    ImportHistory { file: PathBuf },
    /// Record one local process observation for Pacman packages (opt-in)
    Observe,
    /// Run a command explicitly and record its package after a successful spawn
    Launch {
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<OsString>,
    },
    /// Check a curated list of application settings under your home folder
    Leftovers,
    /// Read load and memory from Linux procfs
    Metrics,
}
fn print_json(value: &impl serde::Serialize) -> Result<()> {
    serde_json::to_writer_pretty(std::io::stdout().lock(), value)?;
    println!();
    Ok(())
}
fn confirm(expected: &str) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!("An interactive terminal is required. No changes made.")
    }
    print!("Type {expected} to proceed, or press Enter to cancel: ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    if line.trim() != expected {
        bail!("Cancelled. No changes made.")
    }
    Ok(())
}
fn review(names: Vec<String>, include: Vec<String>, apply: bool, json: bool) -> Result<()> {
    let mut plan = transaction::preview(&names)?;
    if !include.is_empty() {
        for n in &include {
            if !plan.optional.iter().any(|p| p.name == *n) {
                bail!("Unverified optional dependency: {n}")
            }
        }
        let mut combined: Vec<_> = plan.selected.iter().map(|p| p.name.clone()).collect();
        combined.extend(include);
        let mut revised = transaction::preview(&combined)?;
        revised.excluded.extend(plan.excluded);
        plan = revised;
    }
    if json {
        if apply {
            bail!("Use interactive review without --json")
        };
        return print_json(&plan);
    }
    for item in &plan.excluded {
        println!("Excluded · {item}");
    }
    for item in &plan.selected {
        println!(
            "Remove · {} {} · {} · {}",
            item.name,
            item.version,
            human(item.size),
            item.evidence
        );
    }
    for item in &plan.optional {
        println!(
            "Keep · {} · {} · optional, select with --include {} · {}",
            item.name,
            human(item.size),
            item.name,
            item.evidence
        );
    }
    for note in &plan.notes {
        println!("{note}");
    }
    if apply {
        if plan.selected.is_empty() {
            bail!("No safe packages selected")
        }
        println!(
            "Only the {} listed removals will be requested. This can affect services or scripts.",
            plan.selected.len()
        );
        confirm("REMOVE")?;
        transaction::execute(&plan, true)?;
        println!("Pacman completed. Run a fresh inventory to check the result.");
    } else {
        println!("Preview only. No packages changed.")
    }
    Ok(())
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.action {
        Action::Scan {
            demo,
            direct,
            latest,
            orphans,
            suggested,
            search,
        } => {
            let mut r = if demo {
                packages::demo()
            } else if direct {
                state::live_scan()?
            } else if latest {
                client::latest()?
            } else {
                client::scan()?
            };
            let term = search.unwrap_or_default().to_lowercase();
            r.packages.retain(|p| {
                (!orphans || p.orphan)
                    && (!suggested || p.suggested)
                    && p.name.to_lowercase().contains(&term)
            });
            if cli.json {
                return print_json(&r);
            }
            for warning in r.warnings {
                eprintln!("Warning: {warning}");
            }
            println!(
                "{} packages · {} orphans · scan time {} (Unix)",
                r.packages.len(),
                r.packages.iter().filter(|p| p.orphan).count(),
                r.scanned_at
            );
            for p in r.packages {
                let evidence = if p.last_seen.is_some() {
                    "Observed"
                } else {
                    "Usage unknown"
                };
                println!(
                    "{:<10} {:<28} {:<20} {:>12}  {}{}{} · {} · {}",
                    p.source,
                    p.name,
                    p.version,
                    human(p.size),
                    if p.protected { "Protected · " } else { "" },
                    if p.orphan { "Orphan · " } else { "" },
                    evidence,
                    p.category,
                    p.reason
                );
            }
        }
        Action::Review {
            packages,
            include,
            apply,
        } => review(packages, include, apply, cli.json)?,
        Action::Policy { command } => policy::run(&command, cli.json)?,
        Action::Updates => {
            let r = aurora::updates::review();
            if cli.json {
                return print_json(&r);
            }
            for warning in r.warnings {
                eprintln!("Warning: {warning}");
            }
            println!(
                "{} updates from cached indexes. Check the package manager before upgrading.",
                r.entries.len()
            );
            for e in r.entries {
                println!(
                    "{} · {} · {} → {}",
                    e.source, e.name, e.current, e.available
                );
            }
        }
        Action::Resources => {
            let r = aurora::cache::resources()?;
            if cli.json {
                return print_json(&r);
            }
            for warning in r.warnings {
                eprintln!("Warning: {warning}");
            }
            for e in r.entries {
                println!("{} · {:?} · {}", human(e.bytes), e.path, e.reason);
            }
        }
        Action::Personal { paths, apply } => {
            let paths = paths
                .into_iter()
                .map(std::path::absolute)
                .collect::<std::io::Result<Vec<_>>>()?;
            let plan = cleanup::prepare_personal(&paths)?;
            if cli.json {
                if apply {
                    bail!("Use interactive review without --json");
                }
                return print_json(&plan);
            }
            println!(
                "Personal files may have no other copy. Moving them to Trash frees no immediate space."
            );
            for item in &plan.items {
                println!("Move to Trash · {:?} · {}", item.path, human(item.bytes));
            }
            if apply {
                confirm("TRASH")?;
                let result = cleanup::commit_personal(&plan)?;
                println!(
                    "Moved {} files to Trash. Session {}",
                    result.moved.len(),
                    result.session
                );
                for warning in result.skipped.iter().chain(result.warnings.iter()) {
                    eprintln!("{warning:?}");
                }
            }
        }
        Action::Thumbnails {
            permanent,
            directory,
            paths,
            apply,
        } => {
            let root = std::path::absolute(directory)?;
            let files = aurora::cache::cleanup_thumbnails(&root)?;
            if paths.is_empty() {
                if cli.json {
                    return print_json(&files);
                }
                for f in files {
                    println!("{} · {:?}", human(f.bytes), f.path);
                }
                return Ok(());
            }
            let paths: Vec<_> = paths.into_iter().map(|p| root.join(p)).collect();
            if !paths.iter().all(|p| files.iter().any(|f| f.path == *p)) {
                bail!("Select files from this thumbnail inventory");
            }
            let plan = cleanup::prepare_cache(&paths)?;
            if cli.json {
                if apply {
                    bail!("Use interactive review without --json");
                }
                return print_json(&plan);
            }
            let action = if permanent {
                "Permanently delete"
            } else {
                "Move to Trash"
            };
            for item in &plan.items {
                println!("{action} · {:?} · {}", item.path, human(item.bytes));
            }
            if permanent {
                println!("Delete these thumbnails permanently. This cannot be undone.");
                confirm("DELETE")?;
                println!(
                    "Deleted {} verified thumbnails.",
                    cleanup::purge_cache(&plan)?
                );
            } else if apply {
                confirm("TRASH")?;
                let result = cleanup::commit_cache(&plan)?;
                println!(
                    "Moved {} thumbnails to Trash. Session {}",
                    result.moved.len(),
                    result.session
                );
                for warning in result.skipped.iter().chain(result.warnings.iter()) {
                    eprintln!("{warning:?}");
                }
            }
        }
        Action::Cache => {
            let r = aurora::cache::review()?;
            if cli.json {
                return print_json(&r);
            }
            for w in r.warnings {
                eprintln!("Warning: {w}");
            }
            for entry in r.entries {
                println!(
                    "{:>12} · {:?} · {}",
                    human(entry.bytes),
                    entry.path,
                    entry.reason
                );
            }
            println!("Review only. Cache sizes include files still in use.");
        }
        Action::Photos { directory } => {
            let r = aurora::photos::review(&directory)?;
            if cli.json {
                return print_json(&r);
            }
            println!(
                "{} images · {} skipped · {} possible matches",
                r.scanned,
                r.skipped,
                r.pairs.len()
            );
            if r.limited {
                eprintln!("Scan limit reached. Try a smaller directory.");
            }
            for pair in r.pairs {
                println!(
                    "{:?} ↔ {:?} · distance {}",
                    pair.left, pair.right, pair.distance
                );
            }
            println!("Review visually. Similar photos may be different images.");
        }
        Action::Duplicates {
            directory,
            paths,
            apply,
        } => {
            let selected = paths
                .into_iter()
                .map(|p| {
                    std::path::absolute(if p.is_absolute() {
                        p
                    } else {
                        directory.join(p)
                    })
                })
                .collect::<std::io::Result<Vec<_>>>()?;
            let plan = cleanup::prepare(&directory, &selected)?;
            if cli.json {
                if apply {
                    bail!("Use interactive review without --json")
                };
                return print_json(&plan);
            }
            for item in &plan.items {
                println!(
                    "Move to Trash · {:?} · {}\nKeep · {:?}",
                    item.path,
                    human(item.bytes),
                    item.keep
                );
            }
            println!("Moving to Trash frees no immediate space.");
            if apply {
                confirm("TRASH")?;
                let out = cleanup::commit(&plan)?;
                println!("Moved {} files · Session {}", out.moved.len(), out.session);
                for error in &out.skipped {
                    eprintln!("Skipped: {error:?}");
                }
                for warning in &out.warnings {
                    eprintln!("Warning: {warning:?}");
                }
                if !out.skipped.is_empty() || !out.warnings.is_empty() {
                    bail!("Some items were skipped. Check the session.")
                }
            } else {
                println!("Preview only. Use --apply to review and confirm.");
            }
        }
        Action::Trash { action } => {
            let permanent = matches!(action, Trash::Purge { .. });
            match action {
                Trash::List { session: None } => {
                    let sessions = cleanup::sessions()?;
                    if cli.json {
                        return print_json(&sessions);
                    }
                    for id in sessions {
                        println!("{id}");
                    }
                }
                Trash::List { session: Some(s) } => {
                    let entries = cleanup::review_session(&s)?;
                    if cli.json {
                        return print_json(&entries);
                    }
                    for e in entries {
                        println!("{}  {}  {:?}", e.id, human(e.bytes), e.original);
                    }
                }
                Trash::Restore { session, ids } | Trash::Purge { session, ids } => {
                    let plan = cleanup::prepare_session(&session, &ids)?;
                    if cli.json {
                        return print_json(&plan);
                    }
                    for item in &plan.items {
                        println!("{} · {} · {:?}", item.id, human(item.bytes), item.original);
                    }
                    if permanent {
                        println!(
                            "Permanently delete only these Trash entries. This cannot be undone."
                        );
                        confirm("DELETE")?;
                        println!("Deleted {} selected entries.", cleanup::purge(&plan)?);
                    } else {
                        println!("Restore these entries to their original locations.");
                        confirm("RESTORE")?;
                        println!("Restored {} selected entries.", cleanup::restore(&plan)?);
                    }
                }
            }
        }
        Action::Rule {
            action,
            package,
            days,
        } => {
            preferences::set_rule(&package, action, days)?;
            if cli.json {
                return print_json(&serde_json::json!({"updated":package}));
            }
            println!("Rule saved for {package}. Refresh the inventory to see the result.");
        }
        Action::Tracking { action } => {
            match action {
                Tracking::On => preferences::set_tracking(true)?,
                Tracking::Off => preferences::set_tracking(false)?,
                Tracking::Sync { file } => preferences::set_history(Some(&file))?,
                Tracking::Unsync => preferences::set_history(None)?,
                Tracking::Status => {}
            }
            let settings = preferences::settings()?;
            let stats = aurora::usage::coverage()?;
            let status = client::monitoring().unwrap_or_else(|_| {
                "Session bus unavailable. Persistent preferences saved, service state unknown."
                    .into()
            });
            if cli.json {
                return print_json(
                    &serde_json::json!({"settings":settings,"coverage":stats,"service":status}),
                );
            }
            println!(
                "Tracking {} · History sync {} · Every {}s · Retention {} days",
                settings.tracking,
                settings.sync_history.is_some(),
                settings.interval_seconds,
                settings.retention_days
            );
            println!(
                "{status} · {} samples on {} days. Missed short launches and gaps remain possible.",
                stats.samples, stats.sampled_days
            );
        }
        Action::Activity => {
            let a = aurora::performance::snapshot()?;
            if cli.json {
                return print_json(&a);
            }
            let pct =
                |v: Option<f64>| v.map_or_else(|| "unavailable".into(), |n| format!("{n:.0}%"));
            println!(
                "CPU {} · Battery {}",
                pct(a.cpu_percent),
                pct(a.battery_percent.map(f64::from))
            );
            if let Some((used, total)) = a.memory_used_bytes.zip(a.memory_total_bytes) {
                println!("Memory {} of {}", human(used), human(total));
            } else {
                println!("Memory unavailable");
            }
            if a.network_available {
                println!(
                    "Received {} · Sent {}",
                    human(a.network_rx),
                    human(a.network_tx)
                );
            } else {
                println!("Network counters unavailable");
            }
            if let Some(services) = a.user_services {
                println!(
                    "User services · {} active · {} failed",
                    services.active, services.failed
                );
                for name in services.failed_names {
                    println!("Failed service · {name}");
                }
            } else {
                println!("User service status unavailable");
            }
            if !a.processes_available {
                println!("Process readings unavailable");
            }
            for p in a.processes {
                println!(
                    "{} · {} · {}{}",
                    p.pid,
                    p.name,
                    human(p.bytes),
                    if p.memory_heavy {
                        " · high memory"
                    } else {
                        ""
                    }
                );
            }
            for p in a.io_wait {
                println!("{} · {} · I/O wait in two readings", p.pid, p.name);
            }
            for entry in a.startup {
                println!("Startup entry · {entry}");
            }
        }
        Action::Status => {
            let s = client::status()?;
            if cli.json {
                return print_json(&s);
            }
            println!("{s}");
        }
        Action::Which { command } => {
            let paths = commands::inspect(&command)?;
            if cli.json {
                return print_json(&paths);
            }
            if paths.is_empty() {
                bail!("No match in PATH")
            }
            for item in paths {
                let status = if item.first {
                    "First"
                } else if item.executable {
                    "Shadowed"
                } else {
                    "Unavailable"
                };
                println!(
                    "{status:<12} {}  ({})",
                    item.path.display(),
                    item.owner.as_deref().unwrap_or("ownership unknown")
                );
            }
        }
        Action::Storage { directory } => {
            let r = storage::scan(&directory)?;
            if cli.json {
                return print_json(&r);
            }
            println!("{}", storage::summary(&r));
        }
        Action::ImportHistory { file } => {
            if !file.is_file() {
                bail!("Choose a regular file")
            }
            let inventory = packages::scan()?;
            let count = aurora::history::import(&file, &inventory.packages)?;
            if cli.json {
                return print_json(&count);
            }
            println!("Updated {count} package hints. History is unconfirmed evidence.");
        }
        Action::Observe => {
            let count = aurora::usage::sample()?;
            if cli.json {
                return print_json(&count);
            }
            println!("{count} packages observed. These observations cannot prove inactivity.");
        }
        Action::Launch { command } => {
            if cli.json {
                bail!("Launch inherits the command's output and cannot use --json");
            }
            let (program, args) = command
                .split_first()
                .ok_or_else(|| anyhow::anyhow!("Missing command"))?;
            let (mut child, recorded) = aurora::usage::launch(program, args)?;
            match recorded {
                Ok(true) => {
                    eprintln!("Package launch recorded. Arguments and paths were not saved.")
                }
                Ok(false) => eprintln!("Launch completed without a matching package owner."),
                Err(e) => eprintln!("Warning: launch observation could not be saved: {e:#}"),
            }
            let status = child.wait()?;
            use std::os::unix::process::ExitStatusExt;
            std::process::exit(
                status
                    .code()
                    .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)),
            );
        }
        Action::Leftovers => {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or_else(|| anyhow::anyhow!("HOME unavailable"))?;
            let report = state::live_scan()?;
            if !report.warnings.is_empty() {
                bail!("Incomplete inventory: {}", report.warnings.join(" "))
            }
            let items = aurora::leftovers::review(&home, &report.packages)?;
            if cli.json {
                return print_json(&items);
            }
            println!(
                "{} items for manual review. A missing package does not prove a file is unused.",
                items.len()
            );
            for item in items {
                println!(
                    "{}  {}  {}",
                    human(item.bytes),
                    item.path.display(),
                    item.reason
                );
            }
        }
        Action::Metrics => {
            let (load, used, total) = aurora::metrics();
            if cli.json {
                return print_json(
                    &serde_json::json!({"load_1m":load,"used_gib":used,"total_gib":total}),
                );
            }
            println!("1 min load {load:.2} · Memory {used:.1} / {total:.1} GiB");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_preserves_child_arguments() {
        let cli = Cli::try_parse_from([
            "aurora",
            "launch",
            "--",
            "example",
            "--flag",
            "two words",
            "--json",
        ])
        .unwrap();
        let Action::Launch { command } = cli.action else {
            panic!("Expected launch")
        };
        assert_eq!(
            command,
            ["example", "--flag", "two words", "--json"].map(OsString::from)
        );
    }
}
