//! Differential corpus: the independent C host and the native Rust VM must
//! print byte-identical output for the same `.emb` images.
//!
//! Only examples that do not import native modules are included: version 2
//! images target the `host` module contract (see bootstrap-c/ABI.md), and the
//! C host deliberately does not implement the Rust CLI's native stdlib.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Examples with no `import` statements; all of them exercise a different
/// part of the language subset implemented by both VMs.
const CORPUS: &[&str] = &[
    "arrays",
    "conditions",
    "example",
    "hello",
    "objects",
    "objects-api",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn em() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn emrun() -> PathBuf {
    root().join("bootstrap-c").join("emrun")
}

fn scratch() -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root().join("target"));
    let dir = base
        .join("em_differential_corpus")
        .join(std::process::id().to_string());
    fs::create_dir_all(&dir).expect("could not create scratch directory");
    dir
}

fn run(binary: &Path, args: &[&str]) -> Output {
    Command::new(binary)
        .args(args)
        .current_dir(root())
        .env("EM_HOME", scratch().join("home"))
        .env("EM_PROJECTS_DIR", scratch().join("projects_unused"))
        .env("EM_NO_UPDATE_CHECK", "1")
        .env("TMPDIR", scratch())
        .env("EM_SELFTEST", "0")
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("failed to run {}: {e}", binary.display()))
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn c_and_rust_vms_agree_on_compiled_corpus() {
    let runtime = emrun();
    if !runtime.is_file() {
        eprintln!(
            "SKIP differential-corpus: bootstrap-c/emrun is not built yet. \
             Run `make -C bootstrap-c CFLAGS='-std=c11 -Wall -Wextra -Werror -O2'`."
        );
        return;
    }

    for name in CORPUS {
        let source = format!("examples/{name}.enm");
        let image = scratch().join(format!("{name}.emb"));
        let image_arg = image.to_str().expect("non-UTF-8 scratch path");

        let built = run(&em(), &["build", &source, "-o", image_arg]);
        assert!(
            built.status.success(),
            "could not compile {source}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let bytes = fs::read(&image).expect("compiled image is missing");
        assert!(bytes.starts_with(b"EMBC"), "{source}: missing EMBC magic");

        let c = run(&runtime, &[image_arg]);
        let rust = run(&em(), &["run-fixed", image_arg]);
        assert!(
            c.status.success(),
            "emrun failed on {source}: {}",
            String::from_utf8_lossy(&c.stderr)
        );
        assert!(
            rust.status.success(),
            "run-fixed failed on {source}: {}",
            String::from_utf8_lossy(&rust.stderr)
        );
        assert_eq!(
            stdout_text(&c),
            stdout_text(&rust),
            "emrun and run-fixed disagree on {source}"
        );
    }
}
