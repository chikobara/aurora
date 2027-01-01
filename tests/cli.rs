use serde_json::Value;
use std::fs;
use std::process::{Command, Output};

fn aurora(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aurora"))
        .args(args)
        .output()
        .expect("run aurora")
}

fn json(args: &[&str]) -> Value {
    let output = aurora(args);
    assert!(
        output.status.success(),
        "command {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("valid JSON")
}

#[test]
fn demo_inventory_and_filters() {
    let report = json(&["scan", "--demo", "--json"]);
    let packages = report["packages"].as_array().expect("packages");
    assert!(packages.iter().any(|p| p["name"] == "firefox"));
    assert!(packages.iter().any(|p| p["orphan"] == true));

    let report = json(&["scan", "--demo", "--orphans", "--json"]);
    let orphans = report["packages"].as_array().expect("orphans");
    assert!(!orphans.is_empty());
    assert!(orphans.iter().all(|p| p["orphan"] == true));

    let output = aurora(&["scan", "--demo", "--search", "firefox"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("firefox"));
    assert!(!text.contains("hyprland"));
}

#[test]
fn storage_is_read_only_and_excludes_hard_links() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original");
    let copy = temp.path().join("copy");
    let hard = temp.path().join("hard");
    fs::write(&original, b"duplicate content").unwrap();
    fs::copy(&original, &copy).unwrap();
    fs::hard_link(&original, &hard).unwrap();

    let report = json(&["storage", temp.path().to_str().unwrap(), "--json"]);
    assert_eq!(report["files"], 2);
    assert_eq!(report["hard_links_skipped"], 1);
    let groups = report["duplicates"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["paths"].as_array().unwrap().len(), 2);
    for path in [&original, &copy, &hard] {
        assert_eq!(fs::read(path).unwrap(), b"duplicate content");
    }
    use std::os::unix::fs::MetadataExt;
    assert_eq!(
        fs::metadata(original).unwrap().ino(),
        fs::metadata(hard).unwrap().ino()
    );
}

#[test]
fn rejects_paths_and_removal_flags() {
    for args in [
        vec!["which", "../bad"],
        vec!["scan", "--demo", "--remove"],
        vec!["scan", "--demo", "--delete"],
        vec!["remove", "firefox"],
    ] {
        let output = aurora(&args);
        assert!(!output.status.success(), "unexpected success for {args:?}");
    }
}
