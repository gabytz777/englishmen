//! Rust-free bootstrap fixed point.
//!
//! `tools/bootstrap_emrun.sh` must produce compiler images using only the
//! checked-in seed and the independent C host. This test asserts the script
//! contains no `cargo` invocation, then runs it and checks the exact output.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const EXPECTED: &str = r#"{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}"#;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn run(script: &Path) -> Output {
    Command::new("bash")
        .arg(script)
        .current_dir(root())
        .env("EM_HOME", root().join("target").join("em_fixed_point_home"))
        .env("EM_NO_UPDATE_CHECK", "1")
        .env("EM_SELFTEST", "0")
        .stdin(Stdio::null())
        .output()
        .expect("could not run bootstrap script")
}

#[test]
fn bootstrap_script_never_invokes_rust() {
    let script = root().join("tools").join("bootstrap_emrun.sh");
    let text = fs::read_to_string(&script).expect("bootstrap script is missing");
    assert!(
        !text.contains("cargo"),
        "the Rust-free bootstrap script must not invoke cargo"
    );
    assert!(
        !text.contains("em run"),
        "the Rust-free bootstrap script must not invoke the Rust CLI"
    );

    let seed = root()
        .join("bootstrap-c")
        .join("images")
        .join("em-stage0.emb");
    let bytes = fs::read(seed).expect("checked-in seed image is missing");
    assert!(bytes.starts_with(b"EMBC"), "seed image has no EMBC magic");
}

#[test]
#[cfg_attr(
    windows,
    ignore = "needs a POSIX shell, make and a C compiler; covered by Linux CI"
)]
fn c_host_reaches_a_compiler_fixed_point() {
    let script = root().join("tools").join("bootstrap_emrun.sh");
    let output = run(&script);
    assert!(
        output.status.success(),
        "bootstrap script failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("stage1 == stage2 (byte-identical)"),
        "bootstrap script did not report a byte-identical fixed point: {stdout}"
    );
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.last().copied(),
        Some(EXPECTED),
        "stage 2 image produced the wrong summary: {stdout}"
    );
}
