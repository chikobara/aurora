use crate::{Package, Report};
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// Classification is a name-based hint for review, never removal evidence.
fn category(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    let n = lower.rsplit('.').next().unwrap_or(&lower);
    let matches = |words: &[&str]| {
        words
            .iter()
            .any(|w| n == *w || n.starts_with(&format!("{w}-")))
    };
    if system_component(&lower) {
        "System components"
    } else if matches(&[
        "firefox",
        "chromium",
        "brave",
        "vivaldi",
        "google-chrome",
        "chrome",
        "librewolf",
    ]) {
        "Browsers"
    } else if matches(&[
        "discord",
        "telegram",
        "signal",
        "slack",
        "element",
        "thunderbird",
        "zoom",
        "whatsapp",
        "teams",
        "mumble",
    ]) {
        "Communication"
    } else if matches(&[
        "blender",
        "gimp",
        "inkscape",
        "krita",
        "obs-studio",
        "audacity",
        "kdenlive",
        "vlc",
        "mpv",
        "ffmpeg",
        "ardour",
        "darktable",
    ]) {
        "Creative software"
    } else if matches(&[
        "steam",
        "wine",
        "lutris",
        "gamescope",
        "proton",
        "retroarch",
        "heroic",
        "minecraft",
    ]) {
        "Gaming"
    } else if matches(&[
        "ollama",
        "pytorch",
        "torch",
        "tensorflow",
        "keras",
        "jupyter",
        "llama",
        "llama-cpp",
        "cuda",
        "cudnn",
        "transformers",
    ]) {
        "AI and machine learning"
    } else if matches(&[
        "gcc",
        "clang",
        "rust",
        "cargo",
        "uv",
        "ast-grep",
        "virtualbox",
        "git",
        "cmake",
        "llvm",
        "python",
        "nodejs",
        "go",
        "jdk",
        "jdk17-openjdk",
        "code",
        "vscode",
        "neovim",
    ]) {
        "Development tools"
    } else if matches(&[
        "vim", "nano", "htop", "btop", "rsync", "zip", "unzip", "ripgrep", "fd", "curl", "wget",
        "jq", "openssh",
    ]) {
        "Command-line utilities"
    } else if matches(&[
        "libreoffice",
        "obsidian",
        "thunar",
        "dolphin",
        "nautilus",
        "gparted",
        "evince",
        "okular",
        "keepassxc",
        "bitwarden",
        "firewalld",
    ]) {
        "General applications"
    } else if matches(&["lib", "lib32", "boost", "icu", "zlib"]) || n.starts_with("lib") {
        "Libraries"
    } else {
        "Uncategorized"
    }
}

pub(crate) fn system_component(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let exact = [
        "linux",
        "glibc",
        "filesystem",
        "systemd",
        "pacman",
        "bash",
        "coreutils",
        "util-linux",
        "mkinitcpio",
        "grub",
        "openssl",
        "gcc-libs",
        "sudo",
        "libc",
        "libc6",
        "dpkg",
        "apt",
        "init",
        "base",
        "linux-api-headers",
        "mesa",
        "libinput",
        "firmware",
        "amd-ucode",
        "intel-ucode",
        "hyprland",
        "plasma",
        "gnome",
        "sway",
        "waybar",
        "xorg",
        "networkmanager",
        "iwd",
        "bluez",
        "pipewire",
        "pulseaudio",
    ];
    exact.contains(&n.as_str())
        || [
            "linux-",
            "systemd-",
            "nvidia",
            "xf86",
            "mesa-",
            "vulkan-",
            "lib32-nvidia",
            "lib32-mesa",
            "kernel",
            "grub-",
            "mkinitcpio-",
            "util-linux-",
            "networkmanager-",
            "pipewire-",
        ]
        .iter()
        .any(|prefix| n.starts_with(prefix))
}

fn protected(name: &str) -> bool {
    system_component(name)
}

fn fields(desc: &str) -> HashMap<String, String> {
    let mut result = HashMap::new();
    let mut key = String::new();
    let mut value = String::new();
    for line in desc.lines().chain(std::iter::once("%END%")) {
        if line.starts_with('%') && line.ends_with('%') && line.len() > 2 {
            if !key.is_empty() {
                result.insert(key, value.trim().to_owned());
            }
            key = line.trim_matches('%').to_owned();
            value = String::new();
        } else if !line.is_empty() {
            if !value.is_empty() {
                value.push('\n');
            }
            value.push_str(line);
        }
    }
    result
}

fn pacman_package(desc: &str) -> Option<Package> {
    let f = fields(desc);
    let name = f.get("NAME")?.clone();
    let version = f.get("VERSION")?.clone();
    let explicit = f.get("REASON").is_some_and(|s| s == "0");
    // Pacman omits REASON for explicitly installed packages.
    let explicit = explicit || !f.contains_key("REASON");
    let category = category(&name).to_owned();
    let protected = protected(&name);
    Some(Package {
        name,
        version,
        size: f.get("SIZE").and_then(|v| v.parse().ok()).unwrap_or(0),
        source: "pacman".into(),
        orphan: false,
        explicit,
        protected,
        suggested: false,
        last_seen: None,
        category,
        reason: if explicit {
            "Pacman install reason: explicit".into()
        } else if f.get("REASON").is_some_and(|v| v == "1") {
            "Pacman install reason: dependency".into()
        } else {
            "Pacman install reason unknown".into()
        },
    })
}

fn orphan_names(output: std::process::Output) -> std::result::Result<HashSet<String>, String> {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    // pacman exits 1 when no packages match.
    if output.status.success()
        || (output.status.code() == Some(1) && stdout.trim().is_empty() && stderr.trim().is_empty())
    {
        Ok(stdout
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect())
    } else {
        Err(format!("pacman orphan query failed ({})", output.status))
    }
}

fn scan_pacman(path: &Path, report: &mut Report) {
    let entries = match fs::read_dir(path) {
        Ok(e) => e,
        Err(e) => {
            report
                .warnings
                .push(format!("Cannot read Pacman database: {e}"));
            return;
        }
    };
    let start = report.packages.len();
    let mut skipped = 0;
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        if !entry.path().is_dir() {
            continue;
        }
        match fs::read_to_string(entry.path().join("desc"))
            .ok()
            .and_then(|s| pacman_package(&s))
        {
            Some(p) => report.packages.push(p),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        report.warnings.push(format!(
            "Skipped {skipped} unreadable or incomplete Pacman records"
        ));
    }
    if report.packages.len() == start {
        return;
    }
    match Command::new("/usr/bin/pacman")
        .args(["-Qdtq"])
        .env("LC_ALL", "C")
        .output()
    {
        Ok(output) => match orphan_names(output) {
            Ok(names) => {
                for p in &mut report.packages[start..] {
                    if names.contains(&p.name) {
                        p.orphan = true;
                        p.reason.push_str("; listed by pacman -Qdtq");
                    }
                }
            }
            Err(e) => report.warnings.push(e),
        },
        Err(e) => report
            .warnings
            .push(format!("Cannot verify Pacman orphans: {e}")),
    }
}

// dpkg-query reports installed size in KiB. Only fully installed entries are included.
// APT manual marks are optional, and no orphan claim is made for APT.
fn dpkg_packages(output: &str, manual: Option<&HashSet<String>>) -> Vec<Package> {
    output
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let name = parts.next()?.to_owned();
            let version = parts.next()?.to_owned();
            let size = parts
                .next()?
                .parse::<u64>()
                .unwrap_or(0)
                .saturating_mul(1024);
            let status = parts.next()?;
            if status != "installed" || name.is_empty() {
                return None;
            }
            let base = name.split(':').next().unwrap_or(&name);
            let explicit = manual.is_some_and(|m| m.contains(&name) || m.contains(base));
            Some(Package {
                category: category(base).into(),
                protected: protected(base),
                name,
                version,
                size,
                source: "dpkg".into(),
                explicit,
                reason: match manual {
                    Some(_) if explicit => "APT manual installation mark",
                    Some(_) => "APT automatic installation mark",
                    None => "APT installation mark unavailable",
                }
                .into(),
                ..Package::default()
            })
        })
        .collect()
}

// APT simulation reports the exact packages it would remove locally.
fn apt_removals(output: &str) -> HashSet<String> {
    output
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == "Remv")
                .then(|| words.next().map(str::to_owned))
                .flatten()
        })
        .collect()
}

fn mark_apt_removals(packages: &mut [Package], removals: &HashSet<String>) {
    let mut counts = HashMap::new();
    for p in packages.iter() {
        *counts
            .entry(p.name.split(':').next().unwrap_or(&p.name).to_owned())
            .or_insert(0usize) += 1;
    }
    for p in packages {
        let base = p.name.split(':').next().unwrap_or(&p.name);
        if removals.contains(&p.name) || (counts.get(base) == Some(&1) && removals.contains(base)) {
            p.orphan = true;
            p.reason.push_str("; listed by APT simulated autoremove");
        }
    }
}

fn scan_dpkg(report: &mut Report) {
    let out = Command::new("/usr/bin/dpkg-query")
        .args([
            "-W",
            "-f=${binary:Package}\t${Version}\t${Installed-Size}\t${db:Status-Status}\n",
        ])
        .env("LC_ALL", "C")
        .output();
    let out = match out {
        Ok(o) if o.status.success() => o,
        Ok(_) => {
            report.warnings.push("dpkg-query failed".into());
            return;
        }
        Err(e) => {
            report
                .warnings
                .push(format!("Cannot read dpkg inventory: {e}"));
            return;
        }
    };
    if dpkg_packages(&String::from_utf8_lossy(&out.stdout), None).is_empty() {
        return;
    }
    let manual = Command::new("/usr/bin/apt-mark")
        .arg("showmanual")
        .env("LC_ALL", "C")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::to_owned)
                .collect::<HashSet<_>>()
        });
    if manual.is_none() {
        report
            .warnings
            .push("APT manual marks unavailable; explicit status is unknown".into());
    }
    let mut packages = dpkg_packages(&String::from_utf8_lossy(&out.stdout), manual.as_ref());
    match Command::new("/usr/bin/apt-get")
        .args(["-s", "-o", "Debug::NoLocking=1", "autoremove"])
        .env("LC_ALL", "C")
        .output()
    {
        Ok(o) if o.status.success() => mark_apt_removals(
            &mut packages,
            &apt_removals(&String::from_utf8_lossy(&o.stdout)),
        ),
        _ => report
            .warnings
            .push("APT simulated autoremove unavailable; unused status unknown".into()),
    }
    report.packages.extend(packages);
}

// RPM reports installed size in bytes. DNF user marks are optional. No RPM
// package is called an orphan without a verified dependency query.
fn rpm_packages(output: &str, user: Option<&HashSet<String>>) -> Vec<Package> {
    output
        .lines()
        .filter_map(|line| {
            let mut f = line.split('\t');
            let name = f.next()?.to_owned();
            let arch = f.next()?;
            let version = f.next()?.to_owned();
            let size = f.next()?.parse::<u64>().unwrap_or(0);
            if name.is_empty() || arch.is_empty() || version.is_empty() {
                return None;
            }
            let identifier = format!("{name}.{arch}");
            let explicit = user.is_some_and(|u| u.contains(&identifier));
            let category = category(&name).to_owned();
            let protected = protected(&name);
            Some(Package {
                name: identifier,
                version,
                size,
                source: "dnf".into(),
                explicit,
                protected,
                category,
                reason: match user {
                    Some(_) if explicit => "DNF user-installed mark".into(),
                    Some(_) => {
                        "Not listed as user-installed by DNF; dependency status unverified".into()
                    }
                    None => "DNF installation reason unavailable".into(),
                },
                ..Package::default()
            })
        })
        .collect()
}

fn scan_dnf(report: &mut Report) {
    let out = Command::new("/usr/bin/rpm")
        .args([
            "-qa",
            "--qf",
            "%{NAME}\t%{ARCH}\t%{VERSION}-%{RELEASE}\t%{SIZE}\n",
        ])
        .env("LC_ALL", "C")
        .output();
    let out = match out {
        Ok(o) if o.status.success() => o,
        Ok(_) => {
            report.warnings.push("RPM inventory query failed".into());
            return;
        }
        Err(e) => {
            report
                .warnings
                .push(format!("Cannot query RPM inventory: {e}"));
            return;
        }
    };
    // Cache-only prevents repository refreshes. If the installed DNF version
    // cannot provide marks, leave the state unknown.
    let marks = Command::new("/usr/bin/dnf")
        .args([
            "-C",
            "repoquery",
            "--installed",
            "--userinstalled",
            "--qf",
            "%{name}.%{arch}",
        ])
        .env("LC_ALL", "C")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::to_owned)
                .collect::<HashSet<_>>()
        });
    if marks.is_none() {
        report
            .warnings
            .push("DNF user-installed marks unavailable; explicit status is unknown".into());
    }
    let mut packages = rpm_packages(&String::from_utf8_lossy(&out.stdout), marks.as_ref());
    // Query only the local cache. DNF versions without --unneeded remain unknown.
    let unneeded = Command::new("/usr/bin/dnf")
        .args([
            "-C",
            "repoquery",
            "--installed",
            "--unneeded",
            "--qf",
            "%{name}.%{arch}",
        ])
        .env("LC_ALL", "C")
        .output()
        .ok()
        .filter(|o| o.status.success());
    if let Some(output) = unneeded {
        let names: HashSet<_> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        // Multiple installed versions share a name and architecture.
        let mut counts = HashMap::new();
        for p in &packages {
            *counts.entry(p.name.clone()).or_insert(0usize) += 1;
        }
        for p in &mut packages {
            if names.contains(&p.name) && counts.get(&p.name) == Some(&1) {
                p.orphan = true;
                p.reason.push_str("; listed by DNF repoquery --unneeded");
            }
        }
    } else {
        report
            .warnings
            .push("DNF unneeded query unavailable; unused status unknown".into());
    }
    report.packages.extend(packages);
}

// Flatpak list renders sizes rounded for display. Store the displayed estimate.
fn display_size(s: &str) -> Option<u64> {
    let mut parts = s.split_whitespace();
    let number = parts.next()?.replace(',', "").parse::<f64>().ok()?;
    if !number.is_finite() || number < 0.0 {
        return None;
    }
    let factor = match parts.next()? {
        "B" | "bytes" => 1.0,
        "kB" | "KB" => 1_000.0,
        "MB" => 1_000_000.0,
        "GB" => 1_000_000_000.0,
        "TB" => 1_000_000_000_000.0,
        "KiB" => 1024.0,
        "MiB" => 1_048_576.0,
        "GiB" => 1_073_741_824.0,
        _ => return None,
    };
    Some((number * factor) as u64)
}

fn flatpak_packages(output: &str) -> Vec<Package> {
    output.lines().filter_map(|line| {
        let mut f = line.split('\t');
        let name = f.next()?.trim().to_owned();
        let version = f.next()?.trim().to_owned();
        let size = display_size(f.next()?.trim()).unwrap_or(0);
        let installation = f.next()?.trim();
        if name.is_empty() { return None; }
        Some(Package { category: category(&name).into(), name, version, size, source: "flatpak".into(),
            reason: format!("Flatpak installation: {installation}; displayed size is approximate; install reason unknown"),
            ..Package::default() })
    }).collect()
}

fn scan_flatpak(report: &mut Report) {
    for (flag, runtime) in [("--app", false), ("--runtime", true)] {
        match Command::new("/usr/bin/flatpak")
            .args([
                "list",
                flag,
                "--columns=application,version,size,installation",
            ])
            .env("LC_ALL", "C")
            .output()
        {
            Ok(o) if o.status.success() => {
                let mut packages = flatpak_packages(&String::from_utf8_lossy(&o.stdout));
                if runtime {
                    for p in &mut packages {
                        p.source = "flatpak-runtime".into();
                        p.category = "System components".into();
                        p.protected = true;
                        p.reason.push_str("; runtime usage unverified");
                    }
                }
                report.packages.extend(packages);
            }
            Ok(_) => report
                .warnings
                .push("Flatpak inventory query failed".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                report
                    .warnings
                    .push(format!("Cannot query Flatpak inventory: {e}"));
                return;
            }
        }
    }
}

fn snap_packages(output: &str) -> Vec<Package> {
    output
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next()?.to_owned();
            let version = words.next()?.to_owned();
            if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return None;
            }
            let protected = name == "snapd"
                || name == "core"
                || name.starts_with("core")
                || name.starts_with("bare");
            Some(Package {
                category: if protected {
                    "System components".into()
                } else {
                    category(&name).into()
                },
                name,
                version,
                source: "snap".into(),
                protected,
                reason: "Snap list; installed size and install reason unavailable".into(),
                ..Package::default()
            })
        })
        .collect()
}

fn scan_snap(report: &mut Report) {
    match Command::new("/usr/bin/snap")
        .arg("list")
        .env("LC_ALL", "C")
        .output()
    {
        Ok(o) if o.status.success() => report
            .packages
            .extend(snap_packages(&String::from_utf8_lossy(&o.stdout))),
        Ok(_) => report.warnings.push("Snap inventory unavailable".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => report.warnings.push(format!("Cannot query Snap: {e}")),
    }
}

// Review only regular top-level files. Never execute or inspect AppImage code.
fn appimages(dir: &Path, label: &str, warnings: &mut Vec<String>) -> Vec<Package> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => {
            warnings.push(format!("Cannot read {label} for AppImage review"));
            return Vec::new();
        }
    };
    let mut packages = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= 512 {
            warnings.push(format!("{label} review limited to 512 entries"));
            break;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.to_ascii_lowercase().ends_with(".appimage") {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        packages.push(Package {
            name: format!("{label}/{name}"),
            version: String::new(),
            size: metadata.len(),
            source: "appimage".into(),
            category: "General applications".into(),
            reason: "Top-level AppImage file; version and usage unverified".into(),
            ..Package::default()
        });
    }
    packages
}

pub fn source_detail(p: &Package) -> String {
    match p.source.as_str() {
        "flatpak-runtime" => "Flatpak runtime, usage unverified".into(),
        "appimage" => "Local AppImage file, version unverified".into(),
        "snap" => "Snap installed package".into(),
        "dnf" => "RPM package, DNF inventory".into(),
        "dpkg" => "Debian package, APT inventory".into(),
        "pacman" => "Pacman local package".into(),
        "flatpak" => "Flatpak application".into(),
        _ => p.source.clone(),
    }
}

pub fn scan() -> Result<Report> {
    let mut report = Report {
        scanned_at: now(),
        ..Report::default()
    };
    let pacman = Path::new("/var/lib/pacman/local");
    let dpkg = Path::new("/var/lib/dpkg/status");
    let rpm = Path::new("/usr/lib/sysimage/rpm").exists() || Path::new("/var/lib/rpm").exists();
    if pacman.exists() {
        scan_pacman(pacman, &mut report);
    }
    if dpkg.exists() {
        scan_dpkg(&mut report);
    }
    if rpm {
        scan_dnf(&mut report);
    }
    scan_flatpak(&mut report);
    scan_snap(&mut report);
    if let Some(home) = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        for (dir, label) in [
            (home.join("Applications"), "~/Applications"),
            (home.join(".local/bin"), "~/.local/bin"),
        ] {
            report
                .packages
                .extend(appimages(&dir, label, &mut report.warnings));
        }
    }
    if !pacman.exists() && !dpkg.exists() && !rpm && report.packages.is_empty() {
        report
            .warnings
            .push("No supported package inventory found".into());
    }
    report
        .packages
        .sort_by(|a, b| a.name.cmp(&b.name).then(a.source.cmp(&b.source)));
    Ok(report)
}

pub fn demo() -> Report {
    let samples = [
        ("linux", "6.12.8", 148, true, true, false),
        ("firefox", "133.0", 260, true, false, false),
        ("hyprland", "0.46.2", 28, true, false, false),
        ("python", "3.13.1", 94, false, false, false),
        ("old-render-lib", "1.4.0", 18, false, false, true),
        ("git", "2.47.1", 42, true, false, false),
        ("ffmpeg", "7.1", 36, false, false, false),
    ];
    Report {
        scanned_at: now(),
        warnings: vec!["Demo data is illustrative and does not describe this machine".into()],
        packages: samples
            .into_iter()
            .map(
                |(name, version, mib, explicit, protected, orphan)| Package {
                    name: name.into(),
                    version: version.into(),
                    size: mib * 1024 * 1024,
                    source: "demo".into(),
                    explicit,
                    protected,
                    orphan,
                    suggested: false,
                    last_seen: None,
                    category: category(name).into(),
                    reason: if orphan {
                        "Illustrative orphan".into()
                    } else {
                        "Illustrative package".into()
                    },
                },
            )
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pacman_metadata() {
        let p = pacman_package("%NAME%\nlinux\n\n%VERSION%\n6.1\n\n%SIZE%\n12345\n\n%REASON%\n1\n")
            .unwrap();
        assert_eq!(p.size, 12345);
        assert!(p.protected);
        assert!(!p.explicit);
        assert!(!p.orphan);
        assert!(pacman_package("%NAME%\nmissing\n").is_none());
    }
    #[test]
    fn missing_reason_is_explicit() {
        assert!(
            pacman_package("%NAME%\ngit\n\n%VERSION%\n1\n")
                .unwrap()
                .explicit
        );
    }
    #[test]
    fn dpkg_filters_and_marks() {
        let manual = HashSet::from(["git".to_owned()]);
        let ps = dpkg_packages(
            "git:amd64\t1\t12\tinstalled\nold\t1\t4\tconfig-files\n",
            Some(&manual),
        );
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].size, 12288);
        assert!(ps[0].explicit);
        assert!(!ps[0].orphan);
    }
    #[test]
    fn rpm_marks_are_optional_and_never_orphans() {
        let marks = HashSet::from(["git.x86_64".into()]);
        let ps = rpm_packages(
            "git\tx86_64\t2.1-1\t1234\nlibfoo\tnoarch\t1-1\t88\n",
            Some(&marks),
        );
        assert_eq!(ps.len(), 2);
        assert!(ps[0].explicit);
        assert!(!ps[1].explicit && !ps[1].orphan);
        assert_eq!(ps[0].size, 1234);
        assert!(
            rpm_packages("git\tx86_64\t2-1\t10", None)[0]
                .reason
                .contains("unavailable")
        );
    }
    #[test]
    fn flatpak_display_sizes_and_unknown_marks() {
        let ps = flatpak_packages("org.mozilla.firefox\t133\t1.5 GB\tuser\n");
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].size, 1_500_000_000);
        assert_eq!(ps[0].category, "Browsers");
        assert!(!ps[0].orphan && !ps[0].explicit);
        assert_eq!(display_size("2 MiB"), Some(2_097_152));
        assert_eq!(display_size("unknown"), None);
    }
    #[test]
    fn apt_simulation_requires_exact_or_unique_names() {
        let mut packages = dpkg_packages(
            "foo:amd64\t1\t1\tinstalled\nfoo:i386\t1\t1\tinstalled\nbar\t1\t1\tinstalled\n",
            None,
        );
        let removals = apt_removals("Remv foo [1]\nRemv bar [1]\nInst baz [1]\n");
        mark_apt_removals(&mut packages, &removals);
        assert!(!packages[0].orphan && !packages[1].orphan);
        assert!(packages[2].orphan);
    }

    #[test]
    fn snap_and_appimage_review_is_conservative() {
        let snaps = snap_packages(
            "Name Version Rev Tracking Publisher Notes\ncore22 1 1 stable x base\nfirefox 2 2 stable x -\n",
        );
        assert_eq!(snaps.len(), 2);
        assert!(snaps[0].protected);
        assert!(!snaps[1].orphan);
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("test.AppImage"), b"not executed").unwrap();
        fs::write(tmp.path().join("ignore.txt"), b"ignored").unwrap();
        fs::create_dir(tmp.path().join("dir.AppImage")).unwrap();
        std::os::unix::fs::symlink("test.AppImage", tmp.path().join("link.AppImage")).unwrap();
        let found = appimages(tmp.path(), "~/Applications", &mut Vec::new());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].size, 12);
        assert!(found[0].version.is_empty());
        assert!(!found[0].orphan);
    }

    #[test]
    fn classification_and_demo() {
        assert_eq!(category("mesa"), "System components");
        assert_eq!(category("firefox"), "Browsers");
        assert_eq!(category("libfoo"), "Libraries");
        assert!(protected("linux-image-6.1"));
        assert!(!protected("firefox"));
        assert!(demo().packages.iter().any(|p| p.orphan));
    }
}
