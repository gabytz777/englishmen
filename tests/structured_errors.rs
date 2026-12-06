//! End-to-end coverage for structured errors.
//!
//! Every program is run through the compiler/VM and the reference interpreter,
//! so the two backends have to agree on which errors are catchable and on the
//! fields exposed by a caught error.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn em() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn run(args: &[&str], cwd: Option<&Path>) -> std::process::Output {
    let dir = std::env::temp_dir().join(format!("em_errors_env_{}", std::process::id()));
    let mut command = Command::new(em());
    command
        .args(args)
        .env("EM_HOME", dir.join("home"))
        .env("EM_PROJECTS_DIR", dir.join("projects_unused"))
        .env("EM_NO_UPDATE_CHECK", "1")
        .env("EM_SELFTEST", "0")
        .stdin(Stdio::null());
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    command.output().expect("failed to run em")
}

fn scratch(name: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("em_errors_{name}_{}_{id}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn diagnostics(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn program(name: &str, source: &str) -> (PathBuf, PathBuf) {
    let dir = scratch(name);
    let file = dir.join("program.enm");
    fs::write(&file, source).unwrap();
    (dir, file)
}

/// Run `source` on both backends and require the same successful output.
fn agree(name: &str, source: &str) -> String {
    let (_, file) = program(name, source);
    let path = file.to_str().unwrap();
    let vm = run(&[path], None);
    let interpreted = run(&[path, "--interpret"], None);
    assert!(
        vm.status.success(),
        "VM failed for {name}: {}",
        diagnostics(&vm)
    );
    assert!(
        interpreted.status.success(),
        "interpreter failed for {name}: {}",
        diagnostics(&interpreted)
    );
    assert_eq!(
        text(&vm),
        text(&interpreted),
        "backends disagree for {name}"
    );
    assert!(
        diagnostics(&vm).is_empty() && diagnostics(&interpreted).is_empty(),
        "unexpected diagnostics for {name}"
    );
    text(&vm)
}

#[test]
fn catch_binds_an_error_with_message_code_and_span() {
    let output = agree(
        "fields",
        r#"try
  raise error("boom", "E400")
catch err
  say(isError(err))
  say(err.message)
  say(err.code)
  say(err.span.line)
  say(type(err))
end
say("done")
"#,
    );
    assert_eq!(output, "true\nboom\nE400\n2\nerror\ndone\n");
}

#[test]
fn runtime_failures_are_catchable() {
    let output = agree(
        "runtime",
        r#"try
  result = 10 / 0
catch err
  say(err.message)
  say(err.code)
end
"#,
    );
    assert_eq!(output, "Division by zero\nE008\n");
}

#[test]
fn errors_unwind_from_functions_and_can_be_raised_again() {
    let output = agree(
        "nested",
        r#"function inner()
  raise error("deep", "E500")
end
function outer()
  try
    inner()
  catch local
    raise error(local.message, local.code)
  end
end
try
  outer()
catch err
  say(err.message)
  say(err.code)
end
"#,
    );
    assert_eq!(output, "deep\nE500\n");
}

#[test]
fn a_catch_handler_does_not_catch_its_own_errors() {
    let output = agree(
        "handler",
        r#"try
  try
    raise "first"
  catch inner
    say(inner.message)
    raise error("second", "E600")
  end
catch outer
  say(outer.message)
end
"#,
    );
    assert_eq!(output, "first\nsecond\n");
}

#[test]
fn control_flow_signals_pass_through_try() {
    let output = agree(
        "signals",
        r#"function choose(value)
  try
    if value
      return "returned"
    end
    repeat 3
      try
        break
      catch inner
        return "broken catch"
      end
    end
    return "looped"
  catch err
    return "caught"
  end
end
say(choose(true))
say(choose(false))
"#,
    );
    assert_eq!(output, "returned\nlooped\n");
}

#[test]
fn uncaught_errors_keep_the_stable_diagnostic_format() {
    let source = "say(\"before\")\nraise error(\"boom\", \"E400\")\n";
    let (_, file) = program("uncaught", source);
    let path = file.to_str().unwrap();
    let vm = run(&[path], None);
    let interpreted = run(&[path, "--interpret"], None);

    assert!(!vm.status.success());
    assert!(!interpreted.status.success());
    assert_eq!(text(&vm), "before\n");
    assert_eq!(text(&interpreted), "before\n");
    let expected =
        "Error: boom\n  --> program.enm:2:1\n\n2 | raise error(\"boom\", \"E400\")\n  | ^\n\n";
    assert_eq!(diagnostics(&vm), expected);
    assert_eq!(diagnostics(&interpreted), expected);
}

#[test]
fn structured_errors_survive_an_emb_round_trip() {
    let (dir, file) = program(
        "emb",
        r#"try
  raise error("saved", "E700")
catch err
  say(err.message)
end
"#,
    );
    let source = file.to_str().unwrap();
    let image = dir.join("program.emb");
    let image = image.to_str().unwrap();
    let built = run(&["build", source, "-o", image], None);
    assert!(
        built.status.success(),
        "build failed: {}",
        diagnostics(&built)
    );
    let executed = run(&["run-fixed", image], None);
    assert!(
        executed.status.success(),
        "run-fixed failed: {}",
        diagnostics(&executed)
    );
    assert_eq!(text(&executed), "saved\n");
}
