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

fn apply(
    report: &mut Report,
    rules: &Rules,
    sampled: &[u64],
    hints: &std::collections::HashMap<String, u64>,
) {
    const DAY: u64 = 86400;
    let today = report.scanned_at / DAY;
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
        // A dependency graph describes other packages, not the user's intent.
        // Keep orphan metadata visible even when the item must never be suggested.
        p.suggested = false;
        if p.orphan {
            p.reason
                .push_str(" · Orphan status alone does not establish inactivity");
        }
        if !ignored
            && !snoozed
            && let Some(days) = threshold(p, rules)
        {
            let since = today.saturating_sub(days - 1);
            let count = (sampled.len() - sampled.partition_point(|&d| d < since)) as u64;
            let recent_sample = sampled.last().is_some_and(|&d| today.saturating_sub(d) < 7);
            let hint = p.source == "pacman"
                && hints
                    .get(&p.name)
                    .is_some_and(|&t| report.scanned_at.saturating_sub(t) < days * DAY);
            match p.last_seen {
                None => p.reason.push_str(&format!(
                    " · {days}-day review period, insufficient usage evidence"
                )),
                Some(at) if report.scanned_at.saturating_sub(at) < days * DAY => {
                    p.reason
                        .push_str(&format!(" · Activity within the {days}-day review period"));
                }
                Some(_) if hint => p
                    .reason
                    .push_str(" · Recent shell history suggests possible use"),
                Some(_) if !recent_sample || count < days.div_ceil(2) => {
                    p.reason.push_str(&format!(" · Insufficient coverage ({count} of {days} days). Review requires samples on at least half the days and within the last week."));
                }
                Some(at) => {
                    let elapsed = (report.scanned_at - at) / DAY;
                    p.suggested = true;
                    p.reason.push_str(&format!(" · Last observed {elapsed} days ago. Sampled {count} of {days} days. Short launches and observation gaps may hide activity."));
                }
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
    let sampled = crate::usage::enrich_with_days(&mut report)?;
    let hints = crate::history::enrich_with_hints(&mut report)?;
    apply(&mut report, &rules, &sampled, &hints);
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
        apply(
            &mut r,
            &toml::from_str("protect = ['demo']").unwrap(),
            &[],
            &Default::default(),
        );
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
        let sampled = (101..=200).collect::<Vec<_>>();
        apply(&mut r, &rules, &sampled, &Default::default());
        assert!(!r.packages[0].suggested);
        assert!(r.packages[0].reason.contains("insufficient"));
        r.packages[0].last_seen = Some(100 * 86400);
        apply(&mut r, &rules, &sampled, &Default::default());
        assert!(r.packages[0].reason.contains("observation gaps"));
        assert!(r.packages[0].suggested);
        for text in [
            "ignore=['test']",
            "protect=['test']",
            "[snooze_until]\ntest=99999999",
        ] {
            apply(
                &mut r,
                &toml::from_str(text).unwrap(),
                &sampled,
                &Default::default(),
            );
            assert!(!r.packages[0].suggested);
        }
    }
    #[test]
    fn orphan_status_never_overrides_activity_or_missing_evidence() {
        let days = (111..=200).collect::<Vec<_>>();
        let check = |last_seen, sampled: &[u64], hint: Option<u64>, rules: Rules| {
            let mut r = Report {
                scanned_at: 200 * 86400,
                packages: vec![crate::Package {
                    category: "Browsers".into(),
                    name: "tool".into(),
                    source: "pacman".into(),
                    last_seen,
                    orphan: true,
                    suggested: true,
                    ..Default::default()
                }],
                ..Default::default()
            };
            let hints = hint.map(|t| ("tool".into(), t)).into_iter().collect();
            apply(&mut r, &rules, sampled, &hints);
            assert!(r.packages[0].orphan);
            r.packages[0].suggested
        };
        let old = Some(110 * 86400);
        let recent = Some(199 * 86400);
        assert!(check(old, &days, None, Rules::default()));
        assert!(!check(None, &days, None, Rules::default()));
        assert!(!check(recent, &days, None, Rules::default()));
        assert!(!check(old, &days[..70], None, Rules::default()));
        assert!(!check(old, &days[70..], None, Rules::default()));
        assert!(!check(old, &days, recent, Rules::default()));
        for rule in [
            "protect=['tool']",
            "ignore=['tool']",
            "[snooze_until]\ntool=99999999",
        ] {
            assert!(!check(old, &days, None, toml::from_str(rule).unwrap()));
        }
    }

    #[test]
    fn malformed_config_is_an_error() {
        assert!(toml::from_str::<Rules>("protec = ['demo']").is_err());
    }
}
