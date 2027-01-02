use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

struct Sandbox {
    _temp: TempDir,
    home: PathBuf,
    config: PathBuf,
    state: PathBuf,
    data: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let config = temp.path().join("config");
        let state = temp.path().join("state");
        let data = home.join(".local/share");
        for dir in [&home, &config, &state] {
            fs::create_dir(dir).unwrap();
        }
        fs::create_dir_all(&data).unwrap();
        Self {
            _temp: temp,
            home,
            config,
            state,
            data,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aurora"))
            .args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("XDG_STATE_HOME", &self.state)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_RUNTIME_DIR", self._temp.path())
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}/missing-bus", self._temp.path().display()),
            )
            .env("PATH", "/usr/bin:/bin")
            .current_dir(&self.home)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> Output {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    fn fail(&self, args: &[&str]) {
        let output = self.run(args);
        assert!(!output.status.success(), "unexpected success for {args:?}");
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_slice(&self.ok(args).stdout).unwrap()
    }

    fn config_file(&self, name: &str) -> PathBuf {
        self.config.join("aurora").join(name)
    }

    fn duplicates(&self) -> PathBuf {
        let dir = self.home.join("Documents");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("original.txt"), b"same content").unwrap();
        fs::write(dir.join("copy.txt"), b"same content").unwrap();
        dir
    }
}

fn toml_file(path: &Path) -> toml::Value {
    toml::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn rules_change_only_the_named_package() {
    let s = Sandbox::new();
    s.ok(&["rule", "protect", "alpha"]);
    s.ok(&["rule", "protect", "beta"]);
    s.ok(&["rule", "protect", "alpha"]);
    s.ok(&["rule", "unprotect", "alpha"]);
    s.ok(&["rule", "ignore", "gamma"]);
    s.ok(&["rule", "snooze", "beta", "--days", "30"]);
    let path = s.config_file("rules.toml");
    let rules = toml_file(&path);
    assert_eq!(rules["protect"].as_array().unwrap().len(), 1);
    assert_eq!(rules["protect"][0].as_str(), Some("beta"));
    assert_eq!(rules["ignore"][0].as_str(), Some("gamma"));
    assert!(rules["snooze_until"]["beta"].as_integer().unwrap() > 0);
    let before = fs::read(&path).unwrap();
    s.fail(&["rule", "snooze", "alpha", "--days", "2"]);
    assert_eq!(fs::read(&path).unwrap(), before);
    s.ok(&["rule", "wake", "beta"]);
    assert!(toml_file(&path)["snooze_until"].get("beta").is_none());
}

#[test]
fn tracking_and_history_sync_are_independent() {
    let s = Sandbox::new();
    let history = s.home.join("fake-history");
    fs::write(&history, b"#123\ngit status\n").unwrap();
    let history_arg = history.to_str().unwrap();
    let initial = s.json(&["tracking", "status", "--json"]);
    assert_eq!(initial["settings"]["tracking"], false);
    assert!(initial["settings"]["sync_history"].is_null());
    s.ok(&["tracking", "sync", history_arg]);
    s.ok(&["tracking", "on"]);
    s.ok(&["tracking", "off"]);
    let after_off = s.json(&["tracking", "status", "--json"]);
    assert_eq!(after_off["settings"]["tracking"], false);
    assert_eq!(
        after_off["settings"]["sync_history"].as_str(),
        Some(history_arg)
    );
    s.ok(&["tracking", "on"]);
    s.ok(&["tracking", "unsync"]);
    let after_unsync = s.json(&["tracking", "status", "--json"]);
    assert_eq!(after_unsync["settings"]["tracking"], true);
    assert!(after_unsync["settings"]["sync_history"].is_null());
    assert_eq!(fs::read(history).unwrap(), b"#123\ngit status\n");
    assert!(s.config_file("config.toml").exists());
    assert!(!s.state.join("aurora/history.sqlite3").exists());
}

#[test]
fn malformed_settings_are_never_overwritten() {
    let s = Sandbox::new();
    let dir = s.config.join("aurora");
    fs::create_dir(&dir).unwrap();
    let config = dir.join("config.toml");
    let rules = dir.join("rules.toml");
    fs::write(&config, b"tracking = [broken\n").unwrap();
    fs::write(&rules, b"protect = [broken\n").unwrap();
    s.fail(&["tracking", "on"]);
    s.fail(&["rule", "protect", "alpha"]);
    assert_eq!(fs::read(&config).unwrap(), b"tracking = [broken\n");
    assert_eq!(fs::read(&rules).unwrap(), b"protect = [broken\n");
}

#[test]
fn duplicate_preview_and_noninteractive_apply_preserve_files() {
    let s = Sandbox::new();
    let dir = s.duplicates();
    let path = dir.to_str().unwrap();
    let preview = s.json(&["duplicates", path, "copy.txt", "--json"]);
    assert_eq!(preview["items"].as_array().unwrap().len(), 1);
    s.fail(&["duplicates", path, "copy.txt", "--apply"]);
    s.fail(&["duplicates", path, "copy.txt", "--apply", "--json"]);
    // Selecting every copy leaves no retained copy.
    s.fail(&["duplicates", path, "copy.txt", "original.txt", "--apply"]);
    s.fail(&["duplicates", path, "copy.txt", "copy.txt", "--apply"]);
    assert_eq!(fs::read(dir.join("original.txt")).unwrap(), b"same content");
    assert_eq!(fs::read(dir.join("copy.txt")).unwrap(), b"same content");
    assert!(!s.data.join("Trash").exists());
}

#[test]
fn trash_list_is_read_only_and_invalid_inputs_fail_closed() {
    let s = Sandbox::new();
    assert_eq!(s.json(&["trash", "list", "--json"]), serde_json::json!([]));
    assert!(!s.data.join("Trash").exists());
    s.fail(&["trash", "list", "../invalid"]);
    s.fail(&["trash", "purge", "../invalid", "../entry"]);
    s.fail(&["which", "../command"]);
    s.fail(&["tracking", "sync", s.home.to_str().unwrap()]);
    let dir = s.duplicates();
    let outside = s._temp.path().join("outside.txt");
    fs::write(&outside, b"same content").unwrap();
    s.fail(&[
        "duplicates",
        dir.to_str().unwrap(),
        outside.to_str().unwrap(),
        "--apply",
    ]);
    assert_eq!(fs::read(outside).unwrap(), b"same content");
    assert!(!s.data.join("Trash").exists());
}

#[test]
fn policy_cli_shares_settings_and_rejects_bad_thresholds() {
    let sandbox = Sandbox::new();
    let before = sandbox.json(&["policy", "show", "--json"]);
    assert_eq!(before["settings"]["tracking"], false);
    sandbox.ok(&[
        "policy",
        "settings",
        "--interval-seconds",
        "90",
        "--retention-days",
        "180",
    ]);
    sandbox.ok(&["policy", "category", "Browsers", "--days", "60"]);
    sandbox.ok(&["policy", "package", "example", "--days", "42"]);
    let settings = sandbox.json(&["--json", "policy", "show"]);
    assert_eq!(settings["settings"]["interval_seconds"], 90);
    assert_eq!(settings["settings"]["retention_days"], 180);
    assert_eq!(settings["category_overrides"]["Browsers"], 60);
    sandbox.fail(&["policy", "category", "Browsers", "--days", "0"]);
    sandbox.fail(&["policy", "package", "example", "--days", "3700"]);
    let rules = sandbox.json(&["policy", "rules", "--json"]);
    assert_eq!(rules["package_days"]["example"], 42);
    sandbox.ok(&["policy", "package", "example", "--reset"]);
    assert!(sandbox.json(&["policy", "rules", "--json"])["package_days"]["example"].is_null());
}

#[test]
fn thumbnails_require_interactive_confirmation_and_a_known_path() {
    let sandbox = Sandbox::new();
    let folder = sandbox.home.join(".cache/thumbnails");
    let relative = "large/0123456789abcdef0123456789abcdef.png";
    let p = folder.join(relative);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, b"\x89PNG\r\n\x1a\nexample").unwrap();
    let root = folder.to_str().unwrap();
    assert_eq!(
        sandbox.json(&["thumbnails", root, "--json"])[0]["path"],
        p.to_str().unwrap()
    );
    assert_eq!(
        sandbox.json(&["thumbnails", root, relative, "--json"])["items"][0]["path"],
        p.to_str().unwrap()
    );
    sandbox.fail(&["thumbnails", root, relative, "--apply"]);
    sandbox.fail(&["thumbnails", root, "../other.png", "--apply"]);
    assert!(p.exists() && !sandbox.data.join("Trash").exists());
}

#[test]
fn cli_personal_data_and_permanent_thumbnails_never_apply_from_a_pipe() {
    let sandbox = Sandbox::new();
    let docs = sandbox.duplicates();
    let file = docs.join("original.txt");
    let path = file.to_str().unwrap();
    let plan = sandbox.json(&["personal", path, "--json"]);
    assert_eq!(plan["items"][0]["path"], path);
    sandbox.fail(&["personal", path, "--apply"]);
    sandbox.fail(&["personal", path, "--apply", "--permanent"]);
    let folder = sandbox.home.join(".cache/thumbnails");
    let root = folder.to_str().unwrap();
    let name = "normal/0123456789abcdef0123456789abcdef.png";
    fs::create_dir_all(folder.join("normal")).unwrap();
    fs::write(folder.join(name), b"\x89PNG\r\n\x1a\nexample").unwrap();
    sandbox.fail(&["thumbnails", root, name, "--permanent"]);
    sandbox.fail(&["thumbnails", root, name, "--apply", "--permanent"]);
    assert!(folder.join(name).exists() && file.exists() && !sandbox.data.join("Trash").exists());
}
