//! Cross-backend coverage for the standard-library additions. Each snippet
//! runs through both the compiler/VM and the reference interpreter, so a module
//! that only works on one backend is caught here.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn em() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn isolated_env() -> [(&'static str, String); 3] {
    let dir = std::env::temp_dir().join(format!("em_stdlib_gaps_env_{}", std::process::id()));
    [
        ("EM_HOME", dir.join("home").display().to_string()),
        (
            "EM_PROJECTS_DIR",
            dir.join("projects_unused").display().to_string(),
        ),
        ("EM_NO_UPDATE_CHECK", "1".to_string()),
    ]
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(em())
        .args(args)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

fn scratch(name: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("em_stdlib_gaps_{name}_{}_{id}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn program(name: &str, source: &str) -> PathBuf {
    let dir = scratch(name);
    let file = dir.join("program.enm");
    fs::write(&file, source).unwrap();
    file
}

fn agree(name: &str, source: &str) -> String {
    let file = program(name, source);
    let path = file.to_str().unwrap();
    let vm = run(&[path]);
    let interpreted = run(&[path, "--interpret"]);
    assert!(
        vm.status.success(),
        "VM failed: {}",
        String::from_utf8_lossy(&vm.stderr)
    );
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(
        vm.stdout, interpreted.stdout,
        "backends disagree for {name}"
    );
    let stdout = String::from_utf8_lossy(&vm.stdout).into_owned();
    let _ = fs::remove_dir_all(file.parent().unwrap());
    stdout
}

#[test]
fn new_modules_work_on_both_backends() {
    let out = agree(
        "modules",
        r#"import time
import path
import regex
import process
import net
import crypto

say(type(time.now()))
say(type(time.format))
say(type(time.sleep))
say(path.join("one", "two", "file.txt"))
say(path.dirname("one/two/file.txt"))
say(path.basename("one/two/file.txt", ".txt"))
say(path.extname("file.txt"))
say(regex.test("^[a-z]+$", "hello"))
say(regex.match("[aeiou]", "hello"))
say(regex.replace("a.", "cat dog", "X"))
say(crypto.sha256("abc"))
say(crypto.uuid().length())
say(type(crypto.randomBytes(4)))
say(type(net.httpGet))
say(type(net.httpPost))
say(process.env("EM_STDLIB_GAPS_MISSING", "fallback"))
say(type(process.args()))
"#,
    );
    let separator = std::path::MAIN_SEPARATOR;
    for expected in [
        format!("one{separator}two{separator}file.txt"),
        "one".to_string(),
        "file".to_string(),
        ".txt".to_string(),
        "true".to_string(),
        "[\"e\", \"o\"]".to_string(),
        "cX dog".to_string(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_string(),
        "36".to_string(),
        "array".to_string(),
        "function".to_string(),
        "fallback".to_string(),
    ] {
        assert!(
            out.contains(&expected),
            "output is missing '{expected}':\n{out}"
        );
    }
}

#[test]
fn process_args_reach_scripts() {
    let file = program(
        "args",
        r#"import process
for value in process.args()
    say(value)
end
"#,
    );
    let path = file.to_str().unwrap();
    let output = run(&[path, "--", "alpha", "beta"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.lines().any(|line| line == "alpha"), "{stdout}");
    assert!(stdout.lines().any(|line| line == "beta"), "{stdout}");
    let _ = fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn process_exit_uses_the_requested_status() {
    let file = program("exit", "import process\nprocess.exit(7)\n");
    let path = file.to_str().unwrap();
    let output = run(&[path]);
    assert_eq!(output.status.code(), Some(7));
    let _ = fs::remove_dir_all(file.parent().unwrap());
}

#[test]
fn all_new_modules_are_importable_from_the_cli() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stdlib_gaps.rs");
    assert!(file.exists());
    let out = agree(
        "imports",
        "import path\nimport regex\nimport process\nimport net\nimport crypto\nsay(\"ok\")\n",
    );
    assert_eq!(out.trim(), "ok");
}
