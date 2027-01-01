//! Preview exact Pacman transactions. Never enable recursive removal during execution.
use crate::{Package, Report};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::MetadataExt,
    path::Path,
    process::{Command, Stdio},
};
pub const HELPER: &str = "/usr/lib/aurora/aurora-pacman-helper";
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub version: String,
    pub size: u64,
    pub evidence: String,
}
impl From<&Package> for Target {
    fn from(p: &Package) -> Self {
        Self {
            name: p.name.clone(),
            version: p.version.clone(),
            size: p.size,
            evidence: p.reason.clone(),
        }
    }
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq, Default)]
pub struct Plan {
    pub selected: Vec<Target>,
    pub excluded: Vec<String>,
    pub optional: Vec<Target>,
    pub notes: Vec<String>,
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with(['-', '.'])
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@._+-".contains(&c))
        && !crate::packages::system_component(name)
        && !matches!(
            name,
            "aurora-maintenance-core"
                | "aurora-maintenance-gui"
                | "polkit"
                | "dbus"
                | "base-devel"
                | "pacman-contrib"
        )
}
type Versions = BTreeMap<String, String>;
fn resolve(names: &[String], recursive: bool) -> Result<Versions> {
    ensure!(
        !names.is_empty() && names.len() <= 128 && names.iter().all(|p| valid(p)),
        "Invalid or protected Pacman target"
    );
    let out = Command::new("/usr/bin/pacman")
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("LC_ALL", "C")
        .current_dir("/")
        .args([
            if recursive { "-Rsp" } else { "-Rp" },
            "--print-format",
            "%n %v",
            "--",
        ])
        .args(names)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        bail!("{}", msg.lines().take(2).collect::<Vec<_>>().join(" "))
    }
    let mut found = Versions::new();
    for line in std::str::from_utf8(&out.stdout)?.lines() {
        let (name, version) = line
            .split_once(' ')
            .context("Unrecognized package preview")?;
        ensure!(
            !version.is_empty() && found.insert(name.into(), version.into()).is_none(),
            "Ambiguous preview"
        );
    }
    ensure!(
        names.iter().all(|n| found.contains_key(n)),
        "Pacman did not verify every target"
    );
    if !recursive {
        ensure!(found.len() == names.len(), "Pacman expanded the selection")
    }
    Ok(found)
}
fn prepare(
    report: &Report,
    names: &[String],
    query: impl Fn(&[String], bool) -> Result<Versions>,
) -> Result<Plan> {
    ensure!(
        !names.is_empty() && names.len() <= 128,
        "Select 1–128 packages"
    );
    ensure!(
        !report
            .warnings
            .iter()
            .any(|w| w.to_ascii_lowercase().contains("pacman")),
        "Incomplete inventory. {}",
        report.warnings.join(" ")
    );
    let installed: BTreeMap<_, _> = report
        .packages
        .iter()
        .filter(|p| p.source == "pacman")
        .map(|p| (p.name.as_str(), p))
        .collect();
    let mut plan = Plan::default();
    let mut batch = vec![];
    for name in names.iter().collect::<BTreeSet<_>>() {
        match installed.get(name.as_str()) {
            None => plan
                .excluded
                .push(format!("{name}: not installed through Pacman")),
            Some(p) if p.protected || !valid(name) => plan
                .excluded
                .push(format!("{name}: protected or unsupported")),
            Some(_) => batch.push(name.clone()),
        }
    }
    if batch.is_empty() {
        return Ok(plan);
    }
    // A failed batch may contain unrelated safe removals. Check each target
    // independently, then revalidate the surviving set as a whole.
    if query(&batch, false).is_err() {
        batch.retain(|name| match query(std::slice::from_ref(name), false) {
            Ok(_) => true,
            Err(e) => {
                plan.excluded.push(format!("{name}: {e}"));
                false
            }
        });
    }
    if batch.is_empty() {
        return Ok(plan);
    }
    let checked = query(&batch, false)?;
    ensure!(checked.len() == batch.len(), "Unexpected package expansion");
    for name in &batch {
        let p = installed[name.as_str()];
        ensure!(
            checked.get(name) == Some(&p.version),
            "Package versions changed. Scan again"
        );
        plan.selected.push(p.into());
    }
    match query(&batch, true) {
        Ok(all) => {
            for (name, version) in all {
                if !checked.contains_key(&name)
                    && let Some(&p) = installed.get(name.as_str())
                    && !p.explicit
                    && !p.orphan
                    && !p.protected
                    && valid(&name)
                    && p.version == version
                {
                    plan.optional.push(p.into());
                }
            }
        }
        Err(_) => plan
            .notes
            .push("Optional dependencies could not be verified and will be kept.".into()),
    }
    Ok(plan)
}
pub fn preview(names: &[String]) -> Result<Plan> {
    prepare(&crate::state::live_scan()?, names, resolve)
}

pub fn helper_installed() -> bool {
    ["/usr", "/usr/lib", "/usr/lib/aurora", HELPER]
        .into_iter()
        .all(|s| {
            std::fs::symlink_metadata(s).is_ok_and(|m| {
                m.uid() == 0
                    && m.mode() & 0o022 == 0
                    && if s == HELPER {
                        m.is_file() && m.mode() & 0o111 != 0
                    } else {
                        m.is_dir()
                    }
            })
        })
}
/// Called only after an interactive confirmation. No elevation for a stale selection.
pub fn execute(plan: &Plan, allow_terminal_fallback: bool) -> Result<()> {
    ensure!(!plan.selected.is_empty(), "No safe targets");
    let names: Vec<_> = plan.selected.iter().map(|p| p.name.clone()).collect();
    let fresh = preview(&names)?;
    ensure!(
        fresh.selected == plan.selected
            && fresh.optional == plan.optional
            && fresh.excluded.is_empty(),
        "Selection, rules or dependencies changed. Review again"
    );
    ensure!(
        helper_installed(),
        "Install the matching Arch Core package to authorize changes"
    );
    let mut cmd = if Path::new("/usr/bin/pkexec").exists() {
        Command::new("/usr/bin/pkexec")
    } else if allow_terminal_fallback {
        let mut sudo = Command::new("/usr/bin/sudo");
        sudo.arg("--");
        sudo
    } else {
        bail!("Polkit is unavailable. Use the interactive terminal instead")
    };
    cmd.arg(HELPER);
    for p in &fresh.selected {
        cmd.arg(&p.name).arg(&p.version);
    }
    let status = cmd.status()?;
    ensure!(
        status.success(),
        "Authorization cancelled or transaction failed. Refresh the inventory before retrying"
    );
    Ok(())
}

/// Restricted root entry point. Accepts only a bounded list of name/version
/// pairs, rechecks the exact transaction using system Pacman, then runs -R.
pub fn authorized_pacman(args: &[String]) -> Result<()> {
    ensure!(
        unsafe { libc::geteuid() } == 0,
        "Administrator authorization required"
    );
    ensure!(
        std::env::current_exe()? == Path::new(HELPER) && helper_installed(),
        "Run only the installed helper"
    );
    if let Some((flag, pairs)) = args.split_first()
        && flag == "--verify-locked"
    {
        let expected = validate_pairs(pairs)?;
        let mut input = String::new();
        use std::io::Read;
        std::io::stdin().take(65536).read_to_string(&mut input)?;
        let installed = Command::new("/usr/bin/pacman")
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("LC_ALL", "C")
            .current_dir("/")
            .args(["-Q", "--"])
            .args(expected.keys())
            .stdin(Stdio::null())
            .output()?;
        ensure!(
            installed.status.success(),
            "Cannot recheck installed versions"
        );
        return verify_locked(&expected, &input, std::str::from_utf8(&installed.stdout)?);
    }
    let targets = validate_pairs(args)?;
    let names: Vec<_> = targets.keys().cloned().collect();
    ensure!(resolve(&names, false)? == targets, "Pacman preview changed");
    // A competing transaction can change a version after -Rp. Pacman runs
    // this private, one-use hook while holding its own database lock.
    let hooks = tempfile::Builder::new()
        .prefix("aurora-")
        .tempdir_in("/run")?;
    let hook = hooks.path().join("00-aurora-verify.hook");
    std::fs::write(
        &hook,
        format!(
            "[Trigger]\nOperation = Remove\nType = Package\nTarget = *\n\n[Action]\nDescription = Checking Aurora selection\nWhen = PreTransaction\nExec = {HELPER} --verify-locked {}\nNeedsTargets\nAbortOnFail\n",
            args.join(" ")
        ),
    )?;
    let status = Command::new("/usr/bin/pacman")
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("LC_ALL", "C")
        .current_dir("/")
        .args(["-R", "--noconfirm", "--hookdir"])
        .arg(hooks.path())
        .arg("--")
        .args(names)
        .stdin(Stdio::null())
        .status()?;
    ensure!(
        status.success(),
        "Pacman reported a failure. Check package state before retrying"
    );
    Ok(())
}
fn verify_locked(expected: &Versions, input: &str, installed: &str) -> Result<()> {
    let names = input.lines().collect::<BTreeSet<_>>();
    ensure!(
        input.lines().count() == expected.len()
            && names
                .iter()
                .copied()
                .eq(expected.keys().map(String::as_str)),
        "Transaction targets changed"
    );
    let records = installed
        .lines()
        .map(|line| line.split_once(' ').context("Invalid installed package"))
        .collect::<Result<BTreeMap<_, _>>>()?;
    ensure!(
        records.len() == expected.len()
            && expected.iter().all(
                |(name, version)| records.get(name.as_str()).copied() == Some(version.as_str())
            ),
        "Installed versions changed"
    );
    Ok(())
}

fn validate_pairs(args: &[String]) -> Result<Versions> {
    ensure!(
        !args.is_empty() && args.len() <= 256 && args.len().is_multiple_of(2),
        "Invalid package list"
    );
    let mut result = Versions::new();
    for pair in args.as_chunks::<2>().0 {
        ensure!(
            valid(&pair[0])
                && !pair[1].is_empty()
                && pair[1].len() <= 512
                && pair[1]
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"@._+~:-".contains(&c)),
            "Invalid or protected target"
        );
        ensure!(
            result.insert(pair[0].clone(), pair[1].clone()).is_none(),
            "Duplicate target"
        );
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_stale_or_expanded_locked_transactions() {
        let expected = validate_pairs(&["app".into(), "1:2.1-3".into()]).unwrap();
        assert!(verify_locked(&expected, "app\n", "app 1:2.1-3\n").is_ok());
        assert!(verify_locked(&expected, "app\n", "app 2.2-1\n").is_err());
        assert!(verify_locked(&expected, "app\nextra\n", "app 1:2.1-3\n").is_err());
        assert!(validate_pairs(&["app".into(), "1\nExec = other".into()]).is_err());
    }
    #[test]
    fn rejects_flags_protected_and_ambiguous_names() {
        for name in ["--root", "../x", "linux", "pacman", "a b", "a/b", ""] {
            assert!(validate_pairs(&[name.into(), "1".into()]).is_err());
        }
        assert!(validate_pairs(&["a".into(), "1".into(), "a".into(), "2".into()]).is_err());
    }
    #[test]
    fn skip_unsafe_and_offer_dependencies_separately() {
        let r = Report {
            packages: ["example", "blocked", "companion", "linux"]
                .map(|name| Package {
                    name: name.into(),
                    version: "1".into(),
                    source: "pacman".into(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        };
        let p = prepare(
            &r,
            &["example".into(), "blocked".into(), "linux".into()],
            |names, recursive| {
                ensure!(
                    !names.contains(&"blocked".into()),
                    "would break another package"
                );
                let mut v = Versions::from([("example".into(), "1".into())]);
                if recursive {
                    v.insert("companion".into(), "1".into());
                }
                Ok(v)
            },
        )
        .unwrap();
        assert_eq!(p.excluded.len(), 2);
        assert_eq!(p.selected.len(), 1);
        assert_eq!(p.optional[0].name, "companion");
    }
}
