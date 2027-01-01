use crate::Package;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Leftover {
    pub path: PathBuf,
    pub reason: String,
    /// Logical regular-file bytes observed, excluding links and other mounts.
    pub bytes: u64,
}

struct App {
    label: &'static str,
    paths: &'static [&'static str],
    // Package names and Flatpak IDs, including common distribution variants.
    packages: &'static [&'static str],
}
const APPS: &[App] = &[
    App {
        label: "Firefox",
        paths: &["mozilla/firefox", "firefox"],
        packages: &[
            "firefox",
            "firefox-esr",
            "librewolf",
            "org.mozilla.firefox",
            "io.gitlab.librewolf-community",
        ],
    },
    App {
        label: "Chromium",
        paths: &["chromium"],
        packages: &["chromium", "chromium-browser", "org.chromium.chromium"],
    },
    App {
        label: "VLC",
        paths: &["vlc"],
        packages: &["vlc", "vlc-bin", "org.videolan.vlc"],
    },
    App {
        label: "GIMP",
        paths: &["GIMP"],
        packages: &["gimp", "org.gimp.gimp"],
    },
    App {
        label: "Inkscape",
        paths: &["inkscape"],
        packages: &["inkscape", "org.inkscape.inkscape"],
    },
    App {
        label: "Krita",
        paths: &["kritarc", "krita"],
        packages: &["krita", "org.kde.krita"],
    },
    App {
        label: "Audacity",
        paths: &["audacity"],
        packages: &["audacity", "org.audacityteam.audacity"],
    },
    App {
        label: "OBS Studio",
        paths: &["obs-studio"],
        packages: &["obs-studio", "com.obsproject.studio"],
    },
    App {
        label: "Blender",
        paths: &["blender"],
        packages: &["blender", "org.blender.blender"],
    },
    App {
        label: "Kdenlive",
        paths: &["kdenlive", "kdenliverc"],
        packages: &["kdenlive", "org.kde.kdenlive"],
    },
    App {
        label: "Thunderbird",
        paths: &["thunderbird"],
        packages: &["thunderbird", "thunderbird-bin", "org.mozilla.thunderbird"],
    },
    App {
        label: "Signal",
        paths: &["Signal"],
        packages: &["signal-desktop", "signal-desktop-bin", "org.signal.signal"],
    },
    App {
        label: "Telegram",
        paths: &["TelegramDesktop"],
        packages: &["telegram-desktop", "telegram", "org.telegram.desktop"],
    },
    App {
        label: "KeePassXC",
        paths: &["keepassxc", "keepassxc.ini"],
        packages: &["keepassxc", "org.keepassxc.keepassxc"],
    },
    App {
        label: "VSCodium",
        paths: &["VSCodium"],
        packages: &["vscodium", "vscodium-bin", "com.vscodium.codium"],
    },
];

const MAX_ENTRIES: usize = 30_000;
const MAX_DEPTH: usize = 12;

// Normalize only known package-manager architecture suffixes. Flatpak IDs
// retain their dots, and arbitrary name prefixes never establish a match.
fn package_key(p: &Package) -> String {
    let n = p.name.to_ascii_lowercase();
    if p.source == "dpkg" {
        return n.split(':').next().unwrap_or(&n).to_owned();
    }
    if p.source == "dnf"
        && let Some((base, arch)) = n.rsplit_once('.')
        && [
            "x86_64", "i686", "aarch64", "armv7hl", "noarch", "ppc64le", "s390x",
        ]
        .contains(&arch)
    {
        return base.to_owned();
    }
    n
}

fn mounts() -> Result<HashSet<PathBuf>> {
    let mut result = HashSet::new();
    {
        let data = fs::read_to_string("/proc/self/mountinfo").context("read mount boundaries")?;
        for line in data.lines() {
            if let Some(p) = line.split_whitespace().nth(4) {
                let p = p
                    .replace("\\040", " ")
                    .replace("\\011", "\t")
                    .replace("\\012", "\n")
                    .replace("\\134", "\\");
                result.insert(PathBuf::from(p));
            }
        }
    }
    if result.is_empty() {
        bail!("Mount boundaries unavailable");
    }
    Ok(result)
}

struct Budget {
    entries: usize,
    incomplete: bool,
    seen: HashSet<(u64, u64)>,
}
fn measure(
    path: &Path,
    dev: u64,
    depth: usize,
    mounts: &HashSet<PathBuf>,
    budget: &mut Budget,
) -> u64 {
    if depth > MAX_DEPTH || budget.entries >= MAX_ENTRIES {
        budget.incomplete = true;
        return 0;
    }
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => {
            budget.incomplete = true;
            return 0;
        }
    };
    if m.file_type().is_symlink() || m.dev() != dev || mounts.contains(path) {
        budget.incomplete = true;
        return 0;
    }
    if m.is_file() {
        return if budget.seen.insert((m.dev(), m.ino())) {
            m.len()
        } else {
            0
        };
    }
    if !m.is_dir() {
        return 0;
    }
    // A changed parent or directory must not redirect the walk outside home.
    if path.canonicalize().ok().as_deref() != Some(path) {
        budget.incomplete = true;
        return 0;
    }
    let entries = match fs::read_dir(path) {
        Ok(e) => e,
        Err(_) => {
            budget.incomplete = true;
            return 0;
        }
    };
    let mut size = 0u64;
    for entry in entries {
        if budget.entries >= MAX_ENTRIES {
            budget.incomplete = true;
            break;
        }
        budget.entries += 1;
        match entry {
            Ok(e) => size = size.saturating_add(measure(&e.path(), dev, depth + 1, mounts, budget)),
            Err(_) => budget.incomplete = true,
        }
    }
    size
}

/// Explicit read-only review of a curated set of application data locations.
/// Absence from the supplied inventory is only a hint, never proof of removal.
pub fn review(home: &Path, packages: &[Package]) -> Result<Vec<Leftover>> {
    let installed: HashSet<_> = packages
        .iter()
        .filter(|p| ["pacman", "dpkg", "dnf", "flatpak"].contains(&p.source.as_str()))
        .map(package_key)
        .collect();
    if installed.is_empty() {
        bail!("No supported installed-package inventory available for comparison");
    }
    let home = home.canonicalize().context("resolve home directory")?;
    let meta = fs::metadata(&home).context("inspect home directory")?;
    if !meta.is_dir() {
        bail!("home must be a directory");
    }
    let mount_points = mounts()?;
    let mut budget = Budget {
        entries: 0,
        incomplete: false,
        seen: HashSet::new(),
    };
    let mut result = vec![];
    let mut visited = HashSet::new();
    for app in APPS {
        if app
            .packages
            .iter()
            .any(|id| installed.contains(&id.to_ascii_lowercase()))
        {
            continue;
        }
        for base in [".config", ".local/share", ".local/state"] {
            for name in app.paths {
                let path = home.join(base).join(name);
                if !visited.insert(path.clone()) {
                    continue;
                }
                let m = match fs::symlink_metadata(&path) {
                    Ok(m) => m,
                    Err(_) => continue,
                };
                if m.file_type().is_symlink()
                    || m.dev() != meta.dev()
                    || path.canonicalize().ok().as_deref() != Some(path.as_path())
                    || mount_points
                        .iter()
                        .any(|m| m != &home && path.starts_with(m) && m.starts_with(&home))
                {
                    continue;
                }
                budget.incomplete = false;
                let bytes = measure(&path, meta.dev(), 0, &mount_points, &mut budget);
                let mut reason = format!(
                    "{} data location; no matching package or Flatpak ID in supplied inventory. It may belong to a manual installation, another application, or contain personal data. Review before taking action.",
                    app.label
                );
                if budget.incomplete {
                    reason.push_str(" Size is partial because some entries were inaccessible, linked, mounted, or exceeded scan limits.");
                }
                result.push(Leftover {
                    path,
                    reason,
                    bytes,
                });
            }
        }
    }
    result.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.path.cmp(&b.path)));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn package(name: &str, source: &str) -> Package {
        Package {
            name: name.into(),
            source: source.into(),
            ..Package::default()
        }
    }

    #[test]
    fn checks_aliases_and_flatpak_ids_without_following_links() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");
        fs::create_dir_all(config.join("vlc")).unwrap();
        fs::write(config.join("vlc/settings"), b"abc").unwrap();
        fs::create_dir_all(config.join("chromium")).unwrap();
        fs::write(config.join("chromium/data"), b"present").unwrap();
        fs::create_dir_all(config.join("blender")).unwrap();
        symlink(config.join("chromium"), config.join("vlc/link")).unwrap();
        let inventory = vec![
            package("org.chromium.Chromium", "flatpak"),
            package("git:amd64", "dpkg"),
            package("blender.x86_64", "dnf"),
        ];
        let result = review(home.path(), &inventory).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].path, config.join("vlc"));
        assert_eq!(result[0].bytes, 3);
        assert!(result[0].reason.contains("partial"));
        assert!(config.join("vlc/settings").exists());
    }

    #[test]
    fn refuses_empty_or_demo_inventory_and_skips_linked_candidates() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");
        fs::create_dir_all(&config).unwrap();
        symlink(home.path(), config.join("vlc")).unwrap();
        assert!(review(home.path(), &[]).is_err());
        assert!(review(home.path(), &[package("git", "demo")]).is_err());
        assert!(
            review(home.path(), &[package("git", "pacman")])
                .unwrap()
                .is_empty()
        );
    }
}
