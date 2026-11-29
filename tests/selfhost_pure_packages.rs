//! Guarded checks for `selfhost/pure_packages.enm`.
//!
//! The package helpers are pure Englishmen and have no native imports. This
//! test concatenates them with their `ppcParse`/`ppcSerialize` dependency and
//! runs the result on both the compiler/VM and the reference interpreter.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn em() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn library() -> String {
    let project = fs::read_to_string(root().join("selfhost/pure_project_cowsay.enm"))
        .expect("selfhost/pure_project_cowsay.enm is missing");
    let project = project.split("if os.env(").next().unwrap();
    let packages = fs::read_to_string(root().join("selfhost/pure_packages.enm"))
        .expect("selfhost/pure_packages.enm is missing");
    format!("{project}\n{packages}")
}

fn scratch(tag: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "em_pure_packages_{tag}_{}_{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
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

fn run(script: &Path, cwd: &Path, selftest: bool, interpret: bool) -> Output {
    let mut command = Command::new(em());
    command
        .arg("run")
        .arg(script)
        .envs(isolated_env(cwd))
        .stdin(Stdio::null());
    if selftest {
        command.env("EM_SELFTEST", "1");
    } else {
        command.env_remove("EM_SELFTEST");
    }
    if interpret {
        command.arg("--interpret");
    }
    command.output().expect("failed to run em")
}

fn success(output: &Output, what: &str) -> String {
    assert!(
        output.status.success(),
        "{what} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn source_is_formatted() {
    let output = Command::new(em())
        .arg("fmt")
        .arg(root().join("selfhost/pure_packages.enm"))
        .arg("--check")
        .envs(isolated_env(&scratch("fmt")))
        .output()
        .expect("failed to run em fmt --check");
    assert!(
        output.status.success(),
        "em fmt --check failed: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn inline_selftest_is_quiet_by_default_and_prints_ok_when_guarded() {
    let dir = scratch("guard");
    let script = dir.join("library.enm");
    fs::write(&script, library()).unwrap();
    for interpret in [false, true] {
        let quiet = run(&script, &dir, false, interpret);
        assert!(
            success(&quiet, "quiet library load").is_empty(),
            "library printed output without EM_SELFTEST (interpret={interpret})"
        );
        let guarded = run(&script, &dir, true, interpret);
        assert_eq!(
            success(&guarded, "inline selftest").trim_end(),
            "ok",
            "unexpected selftest output (interpret={interpret})"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn module_api_matches_the_shared_package_contract() {
    let dir = scratch("api");
    let mut source = library();
    source.push_str(
        r#"
p = pcpPackageModule()
assert(jsonEncode(sorted(keys(p))) == jsonEncode(["add", "checksum", "dependencies", "installPlan", "lockText", "parseLock", "remove", "sha256", "sourceInfo"]), "package API mismatch")
assert(p.sha256("") == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", "empty SHA mismatch")
assert(p.sha256("abc") == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "abc SHA mismatch")
filesA = [{bytes: [3], path: "a.txt"}, {bytes: [1, 2], path: "b.txt"}]
filesB = [{bytes: [1, 2], path: "b.txt"}, {bytes: [3], path: "a.txt"}]
expected = "1db59b1da309c28eb7c46d5c76a6dac5ebb96467cf361864e692710805979adf"
assert(p.checksum(filesA) == expected, "checksum mismatch: " + p.checksum(filesA))
assert(p.checksum(filesB) == expected, "checksum depends on input order")
manifest = "name = \"Demo\"\nmain = \"main.enm\"\nversion = \"1.0.0\"\n"
added = p.add(manifest, "alpha", "packages/alpha")
assert(added.indexOf("[dependencies]\nalpha = \"packages/alpha\"\n") >= 0, "add mismatch: " + jsonEncode(added))
assert(p.dependencies(added).get("alpha") == "packages/alpha", "dependencies mismatch")
lock = p.lockText({alpha: {checksum: expected, version: "9.8.7"}})
assert(lock == "[metadata]\nlockVersion = \"1\"\n\n[packages]\nalpha = \"9.8.7|" + expected + "\"\n", "lock text mismatch")
assert(p.parseLock(lock).get("packages").get("alpha").get("version") == "9.8.7", "lock parse mismatch")
plan = p.installPlan(added, lock, {alpha: filesA})
assert(plan.length() == 1 and plan[0].get("action") == "verify" and plan[0].get("version") == "9.8.7", "install plan mismatch")
git = p.sourceInfo("unused", "git@github.com:org/beta.git")
assert(git.get("kind") == "git" and git.get("name") == "beta" and git.get("path") == "packages/beta", "git source mismatch")
removed = p.remove(added, "alpha")
assert(removed.indexOf("alpha") < 0 and removed.indexOf("[dependencies]") < 0, "remove mismatch: " + jsonEncode(removed))
say("ok")
"#,
    );
    let script = dir.join("api.enm");
    fs::write(&script, source).unwrap();
    for interpret in [false, true] {
        let output = run(&script, &dir, false, interpret);
        assert_eq!(
            success(&output, "package API driver").trim_end(),
            "ok",
            "unexpected API output (interpret={interpret})"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}
