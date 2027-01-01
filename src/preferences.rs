//! User-controlled settings. A missing or unreadable opt-in never starts tracking.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use toml_edit::{Array, DocumentMut, Item, value};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub tracking: bool,
    pub interval_seconds: u64,
    pub retention_days: u64,
    pub sync_history: Option<PathBuf>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            tracking: false,
            interval_seconds: 60,
            retention_days: 365,
            sync_history: None,
        }
    }
}
fn config() -> Result<PathBuf> {
    crate::state::directory("XDG_CONFIG_HOME", ".config")
}
fn read(path: &Path) -> Result<String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() <= 1024 * 1024 => Ok(fs::read_to_string(path)?),
        Ok(_) => bail!("Expected a regular configuration file up to 1 MiB"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}
fn parse(s: &str) -> Result<Settings> {
    let conf: Settings = toml::from_str(s)?;
    if !(15..=3600).contains(&conf.interval_seconds) || !(1..=3650).contains(&conf.retention_days) {
        bail!("Set interval_seconds within 15–3600 and retention_days within 1–3650")
    }
    if let Some(path) = &conf.sync_history
        && !path.is_absolute()
    {
        bail!("Choose an absolute history path")
    }
    Ok(conf)
}
pub fn settings() -> Result<Settings> {
    parse(&read(&config()?.join("config.toml"))?)
}
fn edit(path: &Path, op: impl FnOnce(&mut DocumentMut) -> Result<()>) -> Result<()> {
    let parent = path.parent().context("Missing settings directory")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let dir = fs::File::open(parent)?;
    dir.lock()?;
    let text = read(path)?;
    let mut doc = text.parse::<DocumentMut>()?;
    op(&mut doc)?;
    let contents = doc.to_string();
    if path.ends_with("config.toml") {
        parse(&contents)?;
    } else {
        crate::state::validate_rules(&contents)?;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(contents.as_bytes())?;
    tmp.as_file().sync_all()?;
    if text != read(path)? {
        bail!("Settings changed during editing. Please review and retry.")
    }
    tmp.persist(path)?;
    dir.sync_all()?;
    Ok(())
}
pub fn set_tracking(enabled: bool) -> Result<()> {
    edit(&config()?.join("config.toml"), |doc| {
        doc["tracking"] = value(enabled);
        Ok(())
    })
}
pub fn set_history(path: Option<&Path>) -> Result<()> {
    let file = match path {
        Some(p) => {
            let p = p.canonicalize()?;
            if !p.is_file() {
                bail!("Select a regular history file")
            };
            Some(p)
        }
        None => None,
    };
    edit(&config()?.join("config.toml"), |doc| {
        if let Some(p) = file {
            doc["sync_history"] = value(p.to_str().context("Path must be UTF-8")?);
        } else {
            doc.remove("sync_history");
        }
        Ok(())
    })
}
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Rule {
    Protect,
    Unprotect,
    Ignore,
    Unignore,
    Snooze,
    Wake,
}
pub fn set_rule(name: &str, rule: Rule, days: u64) -> Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    edit(&config()?.join("rules.toml"), |doc| {
        update(doc, name, rule, days, now)
    })
}
fn update(doc: &mut DocumentMut, name: &str, rule: Rule, days: u64, now: u64) -> Result<()> {
    if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
        bail!("Invalid package name")
    }
    match rule {
        Rule::Snooze | Rule::Wake => {
            let t = doc
                .entry("snooze_until")
                .or_insert(Item::Table(toml_edit::Table::new()))
                .as_table_like_mut()
                .context("Invalid snooze table")?;
            if matches!(rule, Rule::Wake) {
                t.remove(name);
            } else {
                if !matches!(days, 30 | 60 | 90) {
                    bail!("Choose 30, 60 or 90 days")
                }
                t.insert(name, value((now + days * 86400) as i64));
            }
        }
        _ => {
            let key = if matches!(rule, Rule::Protect | Rule::Unprotect) {
                "protect"
            } else {
                "ignore"
            };
            let a = doc
                .entry(key)
                .or_insert(value(Array::new()))
                .as_array_mut()
                .context("Invalid rule list")?;
            a.retain(|v| v.as_str() != Some(name));
            if matches!(rule, Rule::Protect | Rule::Ignore) {
                a.push(name);
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_is_explicit() {
        assert!(!parse("").unwrap().tracking);
        for bad in [
            "interval_seconds=1",
            "tracking='no'",
            "retention_days=0",
            "sync_history='relative'",
        ] {
            assert!(parse(bad).is_err());
        }
    }
    #[test]
    fn changing_a_rule_preserves_unrelated_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("rules.toml");
        fs::write(&path, "# personal choices\nignore = ['foo']\n").unwrap();
        for rule in [Rule::Protect, Rule::Protect, Rule::Snooze] {
            edit(&path, |d| update(d, "bar", rule, 30, 1)).unwrap();
        }
        let s = read(&path).unwrap();
        assert!(s.contains("# personal choices") && s.contains("foo"));
        let v: toml::Value = toml::from_str(&s).unwrap();
        assert_eq!(v["protect"].as_array().unwrap().len(), 1);
        assert_eq!(v["snooze_until"]["bar"].as_integer(), Some(2592001));
        assert!(edit(&path, |d| update(d, "bar", Rule::Snooze, 2, 1)).is_err());
        assert_eq!(s, read(&path).unwrap());
    }
}
