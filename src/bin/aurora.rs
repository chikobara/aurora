use anyhow::{Result, bail};
use aurora::{client, commands, human, packages, state, storage};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "Review Linux packages and storage. No removal actions in this build."
)]
struct Cli {
    #[arg(long, global = true, help = "Print a machine-readable report")]
    json: bool,
    #[command(subcommand)]
    action: Action,
}
#[derive(Subcommand)]
enum Action {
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
        /// Filter package names, ignoring case
        #[arg(short, long)]
        search: Option<String>,
    },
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
fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.action {
        Action::Scan {
            demo,
            direct,
            latest,
            orphans,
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
            r.packages
                .retain(|p| (!orphans || p.orphan) && p.name.to_lowercase().contains(&term));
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
