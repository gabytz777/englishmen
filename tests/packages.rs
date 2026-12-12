//! End-to-end tests for the `em add` / `em remove` / `em install` commands.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("em_packages_cli_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_in(dir: &Path, args: &[&str]) -> std::process::Output {
    let home = dir.join("unused_home");
    Command::new(bin())
        .args(args)
        .current_dir(dir)
        .env("EM_HOME", &home)
        .env("EM_PROJECTS_DIR", dir.join("unused_projects"))
        .env("EM_NO_UPDATE_CHECK", "1")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

fn manifest(dir: &Path, name: &str, version: &str) {
    let package = dir.join("packages").join(name);
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("englishmen.emc"),
        format!("name = \"{name}\"\nversion = \"{version}\"\nmain = \"main.enm\"\n"),
    )
    .unwrap();
    std::fs::write(package.join("main.enm"), "say(\"hi\")\n").unwrap();
}

fn lock_value(lock: &str, name: &str) -> String {
    let line = lock
        .lines()
        .find(|line| line.starts_with(&format!("{name} = \"")))
        .unwrap_or_else(|| panic!("no lock entry for {name} in:\n{lock}"));
    line.split_once("\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
        .to_string()
}

fn checksum_of_lock(lock: &str, name: &str) -> String {
    let value = lock_value(lock, name);
    let digest = value
        .split_once('|')
        .unwrap_or_else(|| panic!("lock entry is not version|checksum: {value}"))
        .1;
    assert_eq!(digest.len(), 64, "checksum is not SHA-256 hex: {digest}");
    assert!(digest
        .chars()
        .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
    digest.to_string()
}

#[test]
fn add_install_remove_manage_the_manifest_and_lockfile() {
    let dir = scratch("flow");
    std::fs::write(
        dir.join("englishmen.emc"),
        "name = \"Demo\"\nversion = \"1.0.0\"\nmain = \"main.enm\"\n",
    )
    .unwrap();
    manifest(&dir, "hello", "1.2.3");

    let output = run_in(&dir, &["add", "hello"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Added hello"
    );
    let emc = std::fs::read_to_string(dir.join("englishmen.emc")).unwrap();
    assert!(
        emc.contains("[dependencies]\nhello = \"packages/hello\"\n"),
        "{emc}"
    );

    let output = run_in(&dir, &["install"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Installed hello"
    );
    let lock = std::fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    assert_eq!(
        &lock[.."[metadata]\nlockVersion = \"1\"\n\n[packages]\n".len()],
        "[metadata]\nlockVersion = \"1\"\n\n[packages]\n"
    );
    assert_eq!(
        lock_value(&lock, "hello").split_once('|').unwrap().0,
        "1.2.3"
    );
    let first = checksum_of_lock(&lock, "hello");

    // Changing a package file changes the digest on the next install.
    std::fs::write(dir.join("packages/hello/main.enm"), "say(\"changed\")\n").unwrap();
    let output = run_in(&dir, &["install"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lock = std::fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    assert_ne!(checksum_of_lock(&lock, "hello"), first);

    let output = run_in(&dir, &["remove", "hello"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Removed hello"
    );
    let emc = std::fs::read_to_string(dir.join("englishmen.emc")).unwrap();
    assert!(!emc.contains("hello"), "{emc}");
    assert!(emc.contains("name = \"Demo\""), "{emc}");

    let output = run_in(&dir, &["install"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lock = std::fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    assert!(!lock.contains("hello = "), "{lock}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn add_a_git_url_derives_the_name_and_install_clones_it_offline() {
    let dir = scratch("git_url");
    std::fs::write(dir.join("englishmen.emc"), "name = \"Demo\"\n").unwrap();

    let repo = dir.join("widget.git");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(
        repo.join("englishmen.emc"),
        "name = \"widget\"\nversion = \"3.2.1\"\n",
    )
    .unwrap();
    std::fs::write(repo.join("main.enm"), "say(\"widget\")\n").unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "-qm",
            "init",
        ],
    ] {
        let output = Command::new("git")
            .args(&args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    // A well-formed file URL uses forward slashes on every platform:
    // file:///tmp/x on Unix, file:///C:/Users/x on Windows. Backslashes would
    // also be escaped when the manifest quotes the URL.
    let path = repo.display().to_string().replace('\\', "/");
    let url = if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    };
    let output = run_in(&dir, &["add", &url]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Added widget"
    );
    let emc = std::fs::read_to_string(dir.join("englishmen.emc")).unwrap();
    assert!(emc.contains(&format!("widget = \"{url}\"")), "{emc}");

    let output = run_in(&dir, &["install"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Installed widget"
    );
    assert!(dir.join("packages/widget/main.enm").exists());
    let lock = std::fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    assert_eq!(
        lock_value(&lock, "widget").split_once('|').unwrap().0,
        "3.2.1"
    );
    checksum_of_lock(&lock, "widget");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn add_accepts_an_explicit_local_directory_source() {
    let dir = scratch("local_source");
    std::fs::write(dir.join("englishmen.emc"), "name = \"Demo\"\n").unwrap();
    let vendor = dir.join("vendor");
    std::fs::create_dir_all(&vendor).unwrap();
    std::fs::write(
        vendor.join("englishmen.emc"),
        "name = \"gadget\"\nversion = \"4.5.6\"\n",
    )
    .unwrap();
    std::fs::write(vendor.join("main.enm"), "say(\"gadget\")\n").unwrap();

    let output = run_in(&dir, &["add", "gadget", "./vendor"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Added gadget"
    );
    let output = run_in(&dir, &["install"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Installed gadget"
    );
    assert!(dir.join("packages/gadget/main.enm").exists());
    let lock = std::fs::read_to_string(dir.join("englishmen.lock")).unwrap();
    assert_eq!(
        lock_value(&lock, "gadget").split_once('|').unwrap().0,
        "4.5.6"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn help_lists_the_developer_commands() {
    let output = run_in(&scratch("help"), &["--help"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("em add <name>"));
    assert!(stdout.contains("em remove <name>"));
    assert!(stdout.contains("em install [name...]"));
    assert!(stdout.contains("[packages]"));
}
