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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Authorizer {
    Pkexec,
    Sudo,
}

fn authorizer(pkexec_available: bool, terminal_fallback: bool) -> Result<Authorizer> {
    if pkexec_available {
        Ok(Authorizer::Pkexec)
    } else if terminal_fallback {
        Ok(Authorizer::Sudo)
    } else {
        bail!("Polkit is unavailable. Use the interactive terminal instead")
    }
}

// Dependencies are supplied separately so tests can exercise every outcome
// without spawning a privileged process or reading the live package database.
fn execute_with(
    plan: &Plan,
    terminal_fallback: bool,
    recheck: impl FnOnce(&[String]) -> Result<Plan>,
    installed: impl FnOnce() -> bool,
    pkexec_available: impl FnOnce() -> bool,
    launch: impl FnOnce(Authorizer, &[Target]) -> Result<bool>,
) -> Result<()> {
    ensure!(!plan.selected.is_empty(), "No safe targets");
    let names: Vec<_> = plan.selected.iter().map(|p| p.name.clone()).collect();
    let fresh = recheck(&names)?;
    ensure!(
        fresh.selected == plan.selected
            && fresh.optional == plan.optional
            && fresh.excluded.is_empty(),
        "Selection, rules or dependencies changed. Review again"
    );
    ensure!(
        installed(),
        "Install the matching Arch Core package to authorize changes"
    );
    let method = authorizer(pkexec_available(), terminal_fallback)?;
    // Never retry with another authorizer after a cancellation or failure.
    let success = launch(method, &fresh.selected).context(
        "Authorization or transaction could not be completed. Refresh the inventory before retrying",
    )?;
    ensure!(
        success,
        "Authorization cancelled or transaction failed. Refresh the inventory before retrying"
    );
    Ok(())
}

/// Called only after an interactive confirmation. No elevation for a stale selection.
pub fn execute(plan: &Plan, allow_terminal_fallback: bool) -> Result<()> {
    use std::io::IsTerminal;
    let terminal_fallback = allow_terminal_fallback
        && std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal();
    execute_with(
        plan,
        terminal_fallback,
        preview,
        helper_installed,
        || Path::new("/usr/bin/pkexec").exists(),
        |method, targets| {
            let mut cmd = match method {
                Authorizer::Pkexec => Command::new("/usr/bin/pkexec"),
                Authorizer::Sudo => {
                    let mut cmd = Command::new("/usr/bin/sudo");
                    cmd.arg("--");
                    cmd
                }
            };
            cmd.arg(HELPER);
            for p in targets {
                cmd.arg(&p.name).arg(&p.version);
            }
            Ok(cmd.status()?.success())
        },
    )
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
    // Explicit --hookdir replaces Pacman's configured hook search paths.
    // Read them from the system config, in order, before adding our own.
    let config = Command::new("/usr/bin/pacman-conf")
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("LC_ALL", "C")
        .current_dir("/")
        .arg("HookDir")
        .stdin(Stdio::null())
        .output()?;
    ensure!(
        config.status.success() && config.stderr.is_empty(),
        "Cannot verify Pacman hook directories"
    );
    let mut removal = Command::new("/usr/bin/pacman");
    removal.args(["-R", "--noconfirm"]);
    for directory in hook_dirs(std::str::from_utf8(&config.stdout)?)? {
        // Pacman tolerates an absent default hook directory in pacman.conf,
        // but rejects the same missing path when passed as --hookdir.
        if Path::new(directory).try_exists()? {
            removal.arg("--hookdir").arg(directory);
        }
    }
    let mut child = removal
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("LC_ALL", "C")
        .current_dir("/")
        .arg("--hookdir")
        .arg(hooks.path())
        .arg("--")
        .args(names)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    // A failed post-transaction hook can leave Pacman with a successful exit
    // status and a changed database. Never report that as a clean removal.
    let diagnostics = check_diagnostics(
        child.stderr.take().context("Missing Pacman diagnostics")?,
        std::io::stderr(),
    );
    let status = child.wait()?;
    ensure!(
        status.success() && !diagnostics?,
        "Pacman reported an error. Package changes may have already occurred. Refresh the inventory before retrying"
    );
    Ok(())
}
fn hook_dirs(config: &str) -> Result<Vec<&str>> {
    let dirs = config.lines().collect::<Vec<_>>();
    ensure!(
        !dirs.is_empty()
            && dirs
                .iter()
                .all(|d| Path::new(d).is_absolute() && !d.chars().any(char::is_control)),
        "Invalid Pacman hook search path"
    );
    Ok(dirs)
}

fn check_diagnostics(
    mut input: impl std::io::Read,
    mut output: impl std::io::Write,
) -> std::io::Result<bool> {
    // Bound buffering even when a hook emits a large line. Drain stderr even
    // when the original UI has stopped listening to this transaction.
    let mut buffer = [0u8; 8192];
    let mut prefix = 0;
    let mut failed = false;
    const ERROR: &[u8] = b"error:";
    loop {
        let n = match input.read(&mut buffer) {
            Ok(0) => return Ok(failed),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let _ = output.write_all(&buffer[..n]);
        for &byte in &buffer[..n] {
            if byte == b'\n' || byte == b'\r' {
                prefix = 0;
            } else if ERROR.get(prefix) == Some(&byte) {
                prefix += 1;
                failed |= prefix == ERROR.len();
            } else {
                prefix = ERROR.len();
            }
        }
    }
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
    fn sample_plan() -> Plan {
        Plan {
            selected: vec![Target {
                name: "example".into(),
                version: "1.2-1".into(),
                size: 42,
                evidence: "Explicit selection".into(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn hook_search_preserves_order_and_refuses_ambiguous_paths() {
        assert_eq!(
            hook_dirs("/etc/pacman.d/hooks/\n/opt/site hooks/\n").unwrap(),
            ["/etc/pacman.d/hooks/", "/opt/site hooks/"]
        );
        for v in ["", "relative/", "/ok/\n--untrusted", "/etc/test\rhook"] {
            assert!(hook_dirs(v).is_err());
        }
    }
    #[test]
    fn post_transaction_error_is_distinct_from_a_warning() {
        let mut bytes = vec![b'x'; 8189];
        bytes.extend_from_slice(b"\nerror: command failed to execute correctly\n");
        let mut copy = Vec::new();
        assert!(check_diagnostics(&bytes[..], &mut copy).unwrap());
        assert_eq!(copy, bytes);
        assert!(
            !check_diagnostics(&b"warning: optional dependency\n"[..], std::io::sink()).unwrap()
        );
    }
    #[test]
    fn authorization_precedence_and_terminal_only_fallback() {
        assert_eq!(authorizer(true, true).unwrap(), Authorizer::Pkexec);
        assert_eq!(authorizer(true, false).unwrap(), Authorizer::Pkexec);
        assert_eq!(authorizer(false, true).unwrap(), Authorizer::Sudo);
        assert!(authorizer(false, false).is_err());
    }

    #[test]
    fn cancelled_or_failed_authorization_is_never_retried() {
        use std::cell::Cell;
        for launch_error in [false, true] {
            let calls = Cell::new(0);
            let plan = sample_plan();
            let result = execute_with(
                &plan,
                true,
                |_| Ok(plan.clone()),
                || true,
                || true,
                |method, targets| {
                    calls.set(calls.get() + 1);
                    assert_eq!(method, Authorizer::Pkexec);
                    assert_eq!(targets, plan.selected);
                    if launch_error {
                        bail!("process failed")
                    }
                    Ok(false)
                },
            );
            let message = format!("{:#}", result.unwrap_err());
            assert!(message.contains("Refresh the inventory before retrying"));
            assert_eq!(calls.get(), 1);
        }
    }

    #[test]
    fn stale_or_unavailable_preview_cannot_launch_authorization() {
        use std::cell::Cell;
        let plan = sample_plan();
        for change in 0..4 {
            let calls = Cell::new(0);
            let result = execute_with(
                &plan,
                true,
                |_| {
                    let mut fresh = plan.clone();
                    match change {
                        0 => fresh.selected[0].version = "2".into(),
                        1 => fresh.excluded.push("example: protected".into()),
                        2 => fresh.optional.push(fresh.selected[0].clone()),
                        _ => bail!("inventory unavailable"),
                    }
                    Ok(fresh)
                },
                || {
                    calls.set(calls.get() + 1);
                    true
                },
                || true,
                |_, _| {
                    calls.set(calls.get() + 1);
                    Ok(true)
                },
            );
            assert!(result.is_err());
            assert_eq!(calls.get(), 0);
        }
    }

    #[test]
    fn missing_helper_or_graphical_authorizer_cannot_launch_sudo() {
        let plan = sample_plan();
        for installed in [false, true] {
            let result = execute_with(
                &plan,
                false,
                |_| Ok(plan.clone()),
                || installed,
                || false,
                |_, _| panic!("must not launch"),
            );
            assert!(result.is_err());
        }
    }

    #[test]
    fn terminal_fallback_runs_once_when_pkexec_is_absent() {
        let plan = sample_plan();
        execute_with(
            &plan,
            true,
            |_| Ok(plan.clone()),
            || true,
            || false,
            |method, _| {
                assert_eq!(method, Authorizer::Sudo);
                Ok(true)
            },
        )
        .unwrap();
    }

    #[test]
    #[ignore = "requires a disposable Ubuntu GitHub-hosted VM and a pseudo-terminal"]
    fn vm_authorization_lifecycle() {
        use std::{cell::Cell, io::IsTerminal};
        assert_eq!(
            std::env::var("RUNNER_ENVIRONMENT").as_deref(),
            Ok("github-hosted")
        );
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        assert!(std::io::stdin().is_terminal() && std::io::stderr().is_terminal());
        let plan = sample_plan();
        let calls = Cell::new(0);
        let cancelled = execute_with(
            &plan,
            true,
            |_| Ok(plan.clone()),
            || true,
            || true,
            |method, _| {
                calls.set(calls.get() + 1);
                assert_eq!(method, Authorizer::Pkexec);
                assert!(
                    Command::new("/usr/bin/python3")
                        .arg("tests/cancel-polkit.py")
                        .status()?
                        .success()
                );
                Ok(false)
            },
        );
        assert!(cancelled.is_err());
        assert_eq!(calls.get(), 1);
        // Probe sudo on the runner only with fixed, side-effect-free commands.
        // A nonzero child exit simulates an interrupted package transaction.
        for (command, expected) in [("/usr/bin/true", true), ("/usr/bin/false", false)] {
            let result = execute_with(
                &plan,
                true,
                |_| Ok(plan.clone()),
                || true,
                || false,
                |method, _| {
                    calls.set(calls.get() + 1);
                    assert_eq!(method, Authorizer::Sudo);
                    Ok(Command::new("/usr/bin/sudo")
                        .args(["-n", "--", command])
                        .status()?
                        .success())
                },
            );
            assert_eq!(result.is_ok(), expected);
            if let Err(e) = result {
                assert!(e.to_string().contains("Refresh the inventory"));
            }
        }
        assert_eq!(calls.get(), 3);
    }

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
