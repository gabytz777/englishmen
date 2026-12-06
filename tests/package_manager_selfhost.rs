//! Contract tests for the offline package manager.
//!
//! These tests exercise the shared CLI contract used by both implementations:
//! dependencies live in `[dependencies]` in `englishmen.emc`, `em install`
//! resolves them from `packages/`, and `englishmen.lock` records a
//! `version|sha256` string per sorted package name.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn em() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn project(tag: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "em_package_manager_{tag}_{}_{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("englishmen.emc"),
        "name = \"Demo\"\nversion = \"1.0.0\"\nmain = \"main.enm\"\n",
    )
    .unwrap();
    dir
}

fn isolated_env(dir: &Path) -> [(&'static str, String); 3] {
    [
        ("EM_HOME", dir.join("home").display().to_string()),
        (
            "EM_PROJECTS_DIR",
            dir.join("projects_unused").display().to_string(),
        ),
        ("EM_NO_UPDATE_CHECK", "1".to_string()),
    ]
}

fn run(args: &[&str], cwd: &Path) -> Output {
    Command::new(em())
        .args(args)
        .current_dir(cwd)
        .envs(isolated_env(cwd))
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn success(output: &Output, what: &str) -> String {
    assert!(output.status.success(), "{what} failed: {}", stderr(output));
    stdout(output)
}

fn add_package(dir: &Path, name: &str, version: &str) {
    let root = dir.join("packages").join(name);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("englishmen.emc"),
        format!("name = \"{name}\"\nversion = \"{version}\"\nmain = \"main.enm\"\n"),
    )
    .unwrap();
    fs::write(root.join("main.enm"), "say(\"hello\")\n").unwrap();
}

fn locked_checksum(dir: &Path, name: &str) -> String {
    let text = fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    assert!(text.starts_with("[metadata]\nlockVersion = \"1\"\n\n[packages]\n"));
    assert!(text.ends_with('\n'));
    let line = text
        .lines()
        .find(|line| line.starts_with(&format!("{name} = ")))
        .unwrap_or_else(|| panic!("no lock entry for {name}: {text}"));
    let value = line.split_once(" = \"").unwrap().1.trim_end_matches('"');
    let (version, checksum) = value.split_once('|').unwrap();
    assert!(!version.is_empty(), "empty locked version: {line}");
    assert_eq!(checksum.len(), 64, "checksum is not SHA-256 hex: {line}");
    assert!(
        checksum
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "checksum is not lowercase hex: {line}"
    );
    checksum.to_string()
}

#[test]
fn help_lists_package_commands() {
    let dir = project("help");
    let output = run(&["--help"], &dir);
    let text = success(&output, "em --help");
    for line in ["em add <name>", "em remove <name>", "em install"] {
        assert!(text.contains(line), "help is missing '{line}'");
    }
}

#[test]
fn add_and_remove_update_the_manifest() {
    let dir = project("add-remove");
    let output = run(&["add", "alpha"], &dir);
    assert_eq!(success(&output, "em add alpha"), "Added alpha\n");
    let manifest = fs::read_to_string(dir.join("englishmen.emc")).unwrap();
    assert!(
        manifest.contains("[dependencies]\nalpha = \"packages/alpha\"\n"),
        "manifest did not record the dependency: {manifest}"
    );

    let output = run(&["remove", "alpha"], &dir);
    assert_eq!(success(&output, "em remove alpha"), "Removed alpha\n");
    let manifest = fs::read_to_string(dir.join("englishmen.emc")).unwrap();
    assert!(
        !manifest.contains("alpha"),
        "dependency was not removed: {manifest}"
    );
}

#[test]
fn install_writes_the_exact_lockfile_and_refreshes_on_change() {
    let dir = project("install");
    add_package(&dir, "alpha", "1.2.3");

    let output = run(&["add", "alpha"], &dir);
    success(&output, "em add alpha");
    let output = run(&["install"], &dir);
    assert_eq!(success(&output, "em install"), "Installed alpha\n");

    let first = fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    let checksum = locked_checksum(&dir, "alpha");
    assert!(
        first.contains(&format!("alpha = \"1.2.3|{checksum}\"\n")),
        "unexpected lock entry: {first}"
    );

    let output = run(&["install"], &dir);
    assert_eq!(success(&output, "second em install"), "Installed alpha\n");
    assert_eq!(
        fs::read_to_string(dir.join("englishmen.lock")).unwrap(),
        first,
        "a verified install must not change the lockfile"
    );

    fs::write(dir.join("packages/alpha/main.enm"), "say(\"changed\")\n").unwrap();
    let output = run(&["install"], &dir);
    assert_eq!(
        success(&output, "install after change"),
        "Installed alpha\n"
    );
    let refreshed = fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    assert_ne!(
        refreshed, first,
        "changed package must refresh the lockfile"
    );
    assert!(
        refreshed.contains(&format!(
            "alpha = \"1.2.3|{}\"\n",
            locked_checksum(&dir, "alpha")
        )),
        "refreshed lock entry is wrong: {refreshed}"
    );
}

#[test]
fn install_without_dependencies_reports_that_fact() {
    let dir = project("empty");
    let output = run(&["install"], &dir);
    assert_eq!(success(&output, "em install without dependencies"), "");
}

#[test]
fn git_urls_are_keyed_by_their_basename_and_install_offline() {
    let dir = project("git");
    let url = "https://example.com/beta.git";
    let output = run(&["add", url], &dir);
    assert_eq!(success(&output, "em add git URL"), "Added beta\n");
    let manifest = fs::read_to_string(dir.join("englishmen.emc")).unwrap();
    assert!(
        manifest.contains(&format!("[dependencies]\nbeta = \"{url}\"\n")),
        "manifest did not record the git URL: {manifest}"
    );

    // The checkout must already be present: install never fetches.
    add_package(&dir, "beta", "0.4.0");
    let output = run(&["install"], &dir);
    assert_eq!(
        success(&output, "em install git package"),
        "Installed beta\n"
    );
    locked_checksum(&dir, "beta");

    let output = run(&["remove", "beta"], &dir);
    assert_eq!(success(&output, "em remove git package"), "Removed beta\n");
}
