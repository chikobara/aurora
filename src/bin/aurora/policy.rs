//! Commands for inspecting and changing per-user review policy.
use anyhow::Result;
use aurora::{
    preferences::{self, ThresholdKind},
    state::CATEGORY_DEFAULTS,
};
use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum PolicyCommand {
    /// Show tracking settings and category defaults
    Show,
    /// Change tracking, sampling and retention settings
    Settings {
        /// Explicitly enable or disable process tracking
        #[arg(long)]
        tracking: Option<bool>,
        /// Sampling interval in seconds (15–3600)
        #[arg(long)]
        interval_seconds: Option<u64>,
        /// Observation retention in days (1–3650)
        #[arg(long)]
        retention_days: Option<u64>,
    },
    /// Set or reset a category review period
    Category {
        /// Category name, such as "Browsers"
        name: String,
        /// Review period in days (1–3650)
        #[arg(long, required_unless_present = "reset", conflicts_with = "reset")]
        days: Option<u64>,
        /// Restore the category default
        #[arg(long)]
        reset: bool,
    },
    /// Set or reset a package review period
    Package {
        /// Package name
        name: String,
        /// Review period in days (1–3650)
        #[arg(long, required_unless_present = "reset", conflicts_with = "reset")]
        days: Option<u64>,
        /// Restore the category review period
        #[arg(long)]
        reset: bool,
    },
    /// List saved protection, ignore, snooze and period exceptions
    Rules,
}

pub fn run(command: &PolicyCommand, json: bool) -> Result<()> {
    match command {
        PolicyCommand::Show => {
            let settings = preferences::settings()?;
            let rules = preferences::rules()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "settings": settings,
                        "category_defaults": CATEGORY_DEFAULTS,
                        "category_overrides": rules.category_days,
                    }))?
                );
            } else {
                println!(
                    "Tracking: {}\nSampling interval: {} seconds\nRetention: {} days",
                    settings.tracking, settings.interval_seconds, settings.retention_days
                );
                for (category, default) in CATEGORY_DEFAULTS {
                    let days = rules
                        .category_days
                        .get(*category)
                        .map(|d| u64::from(d.get()))
                        .unwrap_or(*default);
                    println!("{category}: {days} days");
                }
            }
        }
        PolicyCommand::Settings {
            tracking,
            interval_seconds,
            retention_days,
        } => {
            if tracking.is_none() && interval_seconds.is_none() && retention_days.is_none() {
                anyhow::bail!("Supply at least one setting to change, or use policy show");
            }
            let current = preferences::settings()?;
            preferences::set_tracking_settings(
                tracking.unwrap_or(current.tracking),
                interval_seconds.unwrap_or(current.interval_seconds),
                retention_days.unwrap_or(current.retention_days),
            )?;
            println!("Tracking settings saved.");
        }
        PolicyCommand::Category { name, days, reset } => {
            preferences::set_threshold(
                ThresholdKind::Category,
                name,
                if *reset { None } else { *days },
            )?;
            println!("Category review period saved.");
        }
        PolicyCommand::Package { name, days, reset } => {
            preferences::set_threshold(
                ThresholdKind::Package,
                name,
                if *reset { None } else { *days },
            )?;
            println!("Package review period saved.");
        }
        PolicyCommand::Rules => {
            let rules = preferences::rules()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rules)?);
            } else {
                for name in &rules.protect {
                    println!("Protected: {name}");
                }
                for name in &rules.ignore {
                    println!("Ignored: {name}");
                }
                for (name, until) in &rules.snooze_until {
                    println!("Snoozed: {name} until Unix time {until}");
                }
                for (name, days) in &rules.category_days {
                    println!("Category: {name}, {days} days");
                }
                for (name, days) in &rules.package_days {
                    println!("Package: {name}, {days} days");
                }
            }
        }
    }
    Ok(())
}
