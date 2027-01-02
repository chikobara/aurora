//! Per-user scan snapshots and read-through configuration.
use crate::Report;
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{env, fs, os::unix::fs::DirBuilderExt, path::PathBuf};

pub(crate) fn directory(key: &str, default: &str) -> Result<PathBuf> {
    let base = env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(default)))
        .context("No home directory")?;
    Ok(base.join("aurora"))
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub protect: Vec<String>,
    pub category_days: std::collections::BTreeMap<String, std::num::NonZeroU32>,
    pub package_days: std::collections::BTreeMap<String, std::num::NonZeroU32>,
    pub ignore: Vec<String>,
    pub snooze_until: std::collections::BTreeMap<String, u64>,
}

pub(crate) fn validate_rules(s: &str) -> Result<()> {
    toml::from_str::<Rules>(s)?;
    Ok(())
}
/// Default review periods in days. Libraries and system components are excluded.
pub const CATEGORY_DEFAULTS: &[(&str, u64)] = &[
    ("Browsers", 90),
    ("Communication", 90),
    ("General applications", 90),
    ("Creative software", 120),
    ("Gaming", 180),
    ("Development tools", 180),
    ("Command-line utilities", 180),
    ("AI and machine learning", 180),
];

fn threshold(p: &crate::Package, rules: &Rules) -> Option<u64> {
    if p.protected || matches!(p.category.as_str(), "Libraries" | "System components") {
        return None;
    }
    if let Some(days) = rules
        .package_days
        .get(&p.name)
        .or_else(|| rules.category_days.get(&p.category))
    {
        return Some(u64::from(days.get()));
    }
    CATEGORY_DEFAULTS
        .iter()
        .find(|(category, _)| *category == p.category)
        .map(|(_, days)| *days)
}

fn apply(report: &mut Report, rules: &Rules) {
    for p in &mut report.packages {
        if rules.protect.contains(&p.name) {
            p.protected = true;
            p.reason.push_str(" · Protected by user");
        }
        let ignored = rules.ignore.contains(&p.name);
        let snoozed = rules
            .snooze_until
            .get(&p.name)
            .is_some_and(|t| *t > report.scanned_at);
        p.suggested = p.orphan && !p.protected && !ignored && !snoozed;
        if p.suggested {
            p.reason
                .push_str(" · Review dependency status separately from usage");
        }
        if let Some(days) = threshold(p, rules) {
            match p.last_seen {
                Some(at)
                    if report.scanned_at.saturating_sub(at) >= days * 86400
                        && !ignored
                        && !snoozed =>
                {
                    p.suggested = true;
                    let elapsed = report.scanned_at.saturating_sub(at) / 86400;
                    p.reason.push_str(&format!(" · Last observed {elapsed} days ago. Beyond {days}-day threshold, observation gaps prevent confirming inactivity"));
                }
                Some(_) => {}
                None => p.reason.push_str(&format!(
                    " · {days}-day review period, insufficient usage evidence"
                )),
            }
        }
        if ignored {
            p.reason.push_str(" · Ignored");
        }
        if let Some(end) = rules
            .snooze_until
            .get(&p.name)
            .filter(|end| **end > report.scanned_at)
        {
            p.reason
                .push_str(&format!(" · Snoozed until Unix time {end}"));
        }
    }
}

pub fn live_scan() -> Result<Report> {
    let rules = crate::preferences::rules()?;
    let mut report = crate::packages::scan()?;
    crate::usage::enrich(&mut report)?;
    crate::history::enrich(&mut report)?;
    apply(&mut report, &rules);
    Ok(report)
}

fn db() -> Result<Connection> {
    let dir = directory("XDG_STATE_HOME", ".local/state")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let conn = Connection::open(dir.join("scans.sqlite3"))?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS snapshot (id INTEGER PRIMARY KEY CHECK(id=1), report TEXT NOT NULL)")?;
    Ok(conn)
}

pub fn save(report: &Report) -> Result<String> {
    let data = serde_json::to_string(report)?;
    if report.packages.is_empty() {
        bail!(
            "No packages found. Previous report preserved. {}",
            report.warnings.join(" ")
        )
    }
    if report.warnings.is_empty() {
        db()?.execute(
            "INSERT OR REPLACE INTO snapshot(id,report) VALUES (1,?1)",
            [&data],
        )?;
    }
    Ok(data)
}
pub fn latest() -> Result<String> {
    db()?
        .query_row("SELECT report FROM snapshot WHERE id=1", [], |row| {
            row.get(0)
        })
        .optional()?
        .context("No complete scan saved yet")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_without_changing_orphan_status() {
        let mut r = Report {
            packages: vec![crate::Package {
                name: "demo".into(),
                orphan: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        apply(&mut r, &toml::from_str("protect = ['demo']").unwrap());
        assert!(r.packages[0].protected && r.packages[0].orphan);
    }
    #[test]
    fn thresholds_do_not_treat_missing_observations_as_inactivity() {
        let mut r = Report {
            scanned_at: 200 * 86400,
            packages: vec![crate::Package {
                name: "test".into(),
                category: "Browsers".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let rules: Rules =
            toml::from_str("[category_days]\nBrowsers=60\n[package_days]\ntest=100").unwrap();
        assert_eq!(threshold(&r.packages[0], &rules), Some(100));
        apply(&mut r, &rules);
        assert!(!r.packages[0].suggested);
        assert!(r.packages[0].reason.contains("insufficient"));
        r.packages[0].last_seen = Some(100 * 86400);
        apply(&mut r, &rules);
        assert!(r.packages[0].reason.contains("observation gaps"));
        assert!(r.packages[0].suggested);
        for text in [
            "ignore=['test']",
            "protect=['test']",
            "[snooze_until]\ntest=99999999",
        ] {
            apply(&mut r, &toml::from_str(text).unwrap());
            assert!(!r.packages[0].suggested);
        }
    }
    #[test]
    fn malformed_config_is_an_error() {
        assert!(toml::from_str::<Rules>("protec = ['demo']").is_err());
    }
}
