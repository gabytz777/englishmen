use std::path::PathBuf;
use std::process::{Command, Stdio};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn isolated_env() -> [(&'static str, String); 3] {
    let dir = std::env::temp_dir().join(format!("em_test_runner_env_{}", std::process::id()));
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
    Command::new(bin())
        .args(args)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("em_test_runner_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

#[test]
fn passing_tests_print_tap_and_exit_zero() {
    let dir = scratch("passing");
    std::fs::write(
        dir.join("math.enm"),
        r#"function double(n)
    return n * 2
end

test "doubles numbers"
    assert(double(2) == 4)
end

test "checks strings"
    assert(upper("hi") == "HI", "upper failed")
end
"#,
    )
    .unwrap();

    let output = run(&["test", dir.to_str().unwrap()]);
    let text = stdout(&output);
    assert!(output.status.success(), "stdout: {text}");
    assert!(text.starts_with("TAP version 13\n"));
    assert!(text.contains("ok 1 - doubles numbers"));
    assert!(text.contains("ok 2 - checks strings"));
    assert!(text.contains("1..2"));
    assert!(text.contains("# pass 2"));
    assert!(text.contains("# fail 0"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failing_assert_reports_its_message_and_exits_one() {
    let dir = scratch("failing");
    std::fs::write(
        dir.join("math.enm"),
        r#"test "passes"
    assert(1 + 1 == 2)
end

test "fails on purpose"
    assert(false, "not today")
end

test "default message"
    assert(false)
end
"#,
    )
    .unwrap();

    let output = run(&["test", dir.to_str().unwrap()]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(1), "stdout: {text}");
    assert!(text.contains("ok 1 - passes"));
    assert!(text.contains("not ok 2 - fails on purpose # not today"));
    assert!(text.contains("not ok 3 - default message # assertion failed"));
    assert!(text.contains("1..3"));
    assert!(text.contains("# pass 1"));
    assert!(text.contains("# fail 2"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn filter_keeps_only_matching_test_names() {
    let dir = scratch("filter");
    let file = dir.join("filtered.enm");
    std::fs::write(
        &file,
        r#"test "alpha"
    assert(true)
end

test "beta keeps this"
    assert(true)
end

test "gamma"
    assert(true)
end
"#,
    )
    .unwrap();

    let output = run(&["test", file.to_str().unwrap(), "--filter", "beta"]);
    let text = stdout(&output);
    assert!(output.status.success(), "stdout: {text}");
    assert!(!text.contains("alpha"));
    assert!(!text.contains("gamma"));
    assert_eq!(text.matches("ok 1 - beta keeps this").count(), 1);
    assert!(text.contains("1..1"));
    assert!(text.contains("# pass 1"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn directory_discovery_is_not_recursive() {
    let dir = scratch("discovery");
    let nested = dir.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(
        nested.join("nested.enm"),
        "test \"nested\"\n    assert(true)\nend\n",
    )
    .unwrap();
    std::fs::write(dir.join("readme.txt"), "not a program\n").unwrap();

    let output = run(&["test", dir.to_str().unwrap()]);
    let text = stdout(&output);
    assert!(output.status.success(), "stdout: {text}");
    assert!(text.contains("1..0"), "{text}");
    assert!(text.contains("# pass 0"), "{text}");

    let explicit = run(&["test", nested.join("nested.enm").to_str().unwrap()]);
    let explicit_text = stdout(&explicit);
    assert!(explicit.status.success(), "stdout: {explicit_text}");
    assert!(explicit_text.contains("ok 1 - nested"), "{explicit_text}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn usage_errors_exit_two() {
    let output = run(&["test", "--not-an-option"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Unknown test option"));

    let output = run(&["test", "--filter"]);
    assert_eq!(output.status.code(), Some(2));

    let output = run(&["test", "/definitely/not/a/path.enm"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn ordinary_runs_skip_test_blocks() {
    let dir = scratch("normal_run");
    let file = dir.join("program.enm");
    std::fs::write(
        &file,
        "say(\"ran\")\n\ntest \"would fail\"\n    assert(false)\nend\n",
    )
    .unwrap();

    let output = run(&[file.to_str().unwrap()]);
    assert!(output.status.success());
    assert_eq!(stdout(&output).trim(), "ran");

    let check = run(&["check", file.to_str().unwrap()]);
    assert!(check.status.success(), "stdout: {}", stdout(&check));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ast_json_uses_the_test_statement_kind() {
    let dir = scratch("ast_json");
    let file = dir.join("program.enm");
    std::fs::write(&file, "test \"named\"\n    assert(true)\nend\n").unwrap();
    let output = run(&["build", file.to_str().unwrap(), "--emit", "ast-json"]);
    let text = stdout(&output);
    assert!(output.status.success(), "stdout: {text}");
    assert!(text.contains("\"kind\":\"Test\""), "{text}");
    assert!(text.contains("\"name\":\"named\""), "{text}");
    assert!(text.contains("\"body\":["), "{text}");

    let _ = std::fs::remove_dir_all(&dir);
}
