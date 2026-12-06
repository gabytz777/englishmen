//! Rust-side conformance for the stable C ABI.
//!
//! `bootstrap-c/abi.h` freezes the native `host` module that third-party C
//! extensions and the self-hosted images target.  These tests check that the
//! Rust core mirrors that contract: version negotiation, the exact host key
//! set, and identical behaviour when a program imports `host` either from
//! source or from a compiled `.emb` image.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn isolated_env() -> [(&'static str, String); 3] {
    let dir = std::env::temp_dir().join(format!("em_c_abi_isolated_{}", std::process::id()));
    [
        ("EM_HOME", dir.join("home").display().to_string()),
        (
            "EM_PROJECTS_DIR",
            dir.join("projects_unused").display().to_string(),
        ),
        ("EM_NO_UPDATE_CHECK", "1".to_string()),
    ]
}

fn run(args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .envs(isolated_env())
        .current_dir(root())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("em_c_abi_{}_{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_source(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("program.enm");
    std::fs::write(&path, body).unwrap();
    path
}

#[test]
fn abi_command_reports_the_stable_contract() {
    let output = run(&["abi"]);
    assert!(output.status.success(), "{}", stderr_text(&output));
    let stdout = stdout_text(&output);
    assert!(stdout.contains("C ABI v1"), "stdout: {stdout}");
    assert!(stdout.contains("module 'host' v1"), "stdout: {stdout}");
    assert!(stdout.contains("conforms to C ABI v1"), "stdout: {stdout}");
    for key in [
        "args",
        "env",
        "readFile",
        "writeFile",
        "readBytes",
        "writeBytes",
        "stdout",
        "stderr",
        "exit",
        "cwd",
        "tempDir",
        "pid",
    ] {
        assert!(stdout.contains(key), "missing host key {key} in {stdout}");
    }
}

#[test]
fn abi_check_and_negotiation_succeed() {
    let check = run(&["abi", "--check"]);
    assert!(check.status.success(), "{}", stderr_text(&check));
    assert!(stdout_text(&check).contains("conforms"));

    let negotiate = run(&["abi", "--version", "1"]);
    assert!(negotiate.status.success(), "{}", stderr_text(&negotiate));
    assert!(stdout_text(&negotiate).contains("negotiated C ABI v1"));

    let rejected = run(&["abi", "--version", "99"]);
    assert!(!rejected.status.success());
    assert!(stderr_text(&rejected).contains("unsupported C ABI version"));
}

#[test]
fn host_module_is_importable_from_source_on_both_backends() {
    let dir = scratch("source_import");
    let source = write_source(
        &dir,
        r#"import host
ok = host.stdout("host source ok\n")
env_value = host.env("EM_C_ABI_DEFINITELY_UNSET", "fallback")
host.stdout(env_value + "\n")
cwd_value = host.cwd()
host.stdout("cwd:" + toString(type(cwd_value)) + "\n")
pid_value = host.pid()
host.stdout("pid:" + toString(type(pid_value)) + "\n")
"#,
    );
    let path = source.to_str().unwrap();

    for extra in [&[][..], &["--interpret"][..]] {
        let mut args = vec![path];
        args.extend_from_slice(extra);
        let output = run(&args);
        assert!(output.status.success(), "{}", stderr_text(&output));
        assert_eq!(
            stdout_text(&output),
            "host source ok\nfallback\ncwd:string\npid:number\n"
        );
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn host_module_survives_compilation_to_an_emb_image() {
    let dir = scratch("emb_image");
    let source = write_source(
        &dir,
        r#"import host
ok = host.stdout("host image ok\n")
values = host.args()
host.stdout(toString(len(values)) + ":" + values[0] + "\n")
"#,
    );
    let image = dir.join("program.emb");
    let source_path = source.to_str().unwrap();
    let image_path = image.to_str().unwrap();

    let built = run(&["build", source_path, "-o", image_path]);
    assert!(built.status.success(), "{}", stderr_text(&built));
    assert!(image.is_file(), "build did not write the .emb image");
    assert_eq!(&std::fs::read(&image).unwrap()[..4], b"EMBC");

    // The same host primitive surface must be available when the image is
    // executed directly, without a source file consulted.
    let output = run(&["run-fixed", image_path, "alpha", "beta"]);
    assert!(output.status.success(), "{}", stderr_text(&output));
    assert_eq!(stdout_text(&output), "host image ok\n2:alpha\n");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn file_primitives_match_the_abi_error_shape() {
    let dir = scratch("file_primitives");
    let file = dir.join("bytes.bin");
    let file_path = file.to_str().unwrap();
    let source = write_source(
        &dir,
        &format!(
            r#"import host
wrote = host.writeBytes("{file_path}", [72, 105])
host.stdout(toString(wrote) + "\n")
read = host.readBytes("{file_path}")
host.stdout(toString(read[0]) + "," + toString(read[1]) + "\n")
bad = host.readFile("{missing}")
host.stdout(toString(type(bad)) + ":" + toString(bad.__hostError) + "\n")
"#,
            missing = dir.join("no-such-file").display()
        ),
    );
    let output = run(&[source.to_str().unwrap()]);
    assert!(output.status.success(), "{}", stderr_text(&output));
    assert_eq!(stdout_text(&output), "true\n72,105\nobject:true\n");

    std::fs::remove_dir_all(&dir).unwrap();
}
