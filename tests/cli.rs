#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

/// Every test runs with EM_HOME/EM_PROJECTS_DIR pointed at nonexistent scratch
/// paths so `em`'s "prefer the configured install" logic never touches the real
/// machine's Englishmen install, even if one happens to be present.
/// EM_NO_UPDATE_CHECK=1 keeps the automatic update check off in every test;
/// the update tests re-enable it explicitly where they need it.
fn isolated_env() -> [(&'static str, String); 3] {
    let dir = std::env::temp_dir().join(format!("em_cli_isolated_env_{}", std::process::id()));
    [
        ("EM_HOME", dir.join("home").display().to_string()),
        (
            "EM_PROJECTS_DIR",
            dir.join("projects_unused").display().to_string(),
        ),
        ("EM_NO_UPDATE_CHECK", "1".to_string()),
    ]
}

/// stdin is pinned to null so `em` never sees a real terminal here — this keeps any
/// interactive prompt (install confirmations, the "press Enter to continue" pause)
/// from ever blocking a test, regardless of what stdin the test harness itself has.
fn run(args: &[&str]) -> std::process::Output {
    Command::new(bin())
        .args(args)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

#[test]
fn runs_the_required_example_program() {
    let dir = std::env::temp_dir().join(format!("em_cli_test_example_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("example.enm");
    std::fs::write(
        &file,
        r#"$-
    Englishmen example
-$

person.name = "Alex"
person.age = 21
person.active = true

if person.age >= 18 and person.active == true
    say("Welcome, " + person.name)
else
    say("Access denied")
end
"#,
    )
    .unwrap();

    let output = run(&[file.to_str().unwrap()]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "Welcome, Alex");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reports_a_helpful_error_for_unknown_variables() {
    let dir = std::env::temp_dir().join(format!("em_cli_test_err_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("bad.enm");
    std::fs::write(&file, "age = 18\nsay(agee)\n").unwrap();

    let output = run(&[file.to_str().unwrap()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Unknown variable"));
    assert!(stderr.contains("age"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn help_flag_lists_usage() {
    let output = run(&["--help"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Usage"));
    assert!(stdout.contains("em new"));
    assert!(stdout.contains("em repair"));
    assert!(stdout.contains("em uninstall"));
    assert!(stdout.contains("em update"));
    assert!(stdout.contains("em build"));
    assert!(stdout.contains("em check"));
    assert!(stdout.contains("em fmt"));
    assert!(stdout.contains("em eval"));
    assert!(stdout.contains("em doc"));
    assert!(stdout.contains("--emit ast"));
    assert!(stdout.contains("--stats"));
    assert!(stdout.contains("--time"));
    assert!(stdout.contains("--optional"));
    assert!(stdout.contains("appimagetool"));
}

#[test]
fn version_flag_prints_version() {
    let output = run(&["--version"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Englishmen"));
}

/// `em install --yes` is what install.sh calls. It must work without a
/// terminal, copy the runtime into EM_HOME, create the ~/.local/bin launcher,
/// and add a single guarded PATH block to the shell profile.
#[cfg(unix)]
#[test]
fn install_yes_sets_up_a_working_unix_install() {
    let dir = scratch("install_yes");
    let install_home = dir.join("runtime");
    let link_dir = dir.join("bin");
    let home = dir.join("home");
    let profile = home.join(".bashrc");
    std::fs::create_dir_all(&home).unwrap();

    let install_env = |command: &mut Command| {
        command
            .env("EM_HOME", &install_home)
            .env("EM_BIN_DIR", &link_dir)
            .env("EM_SHELL_PROFILE", &profile)
            .env("EM_PROJECTS_DIR", dir.join("projects_unused"))
            .env("HOME", &home)
            .env("SHELL", "/bin/bash")
            .stdin(Stdio::null());
    };

    let mut install = Command::new(bin());
    install.args(["install", "--yes", "--no-projects"]);
    install_env(&mut install);
    let output = install.output().expect("failed to run em install");
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let installed_exe = install_home.join("bin").join("em");
    assert!(installed_exe.exists(), "runtime was not copied");

    let link = link_dir.join("em");
    let link_meta = std::fs::symlink_metadata(&link).expect("launcher symlink missing");
    assert!(
        link_meta.file_type().is_symlink(),
        "{link:?} is not a symlink"
    );
    assert_eq!(std::fs::read_link(&link).unwrap(), installed_exe);

    let profile_text = std::fs::read_to_string(&profile).unwrap();
    assert!(profile_text.contains("# >>> Englishmen PATH >>>"));
    assert!(profile_text.contains(&link_dir.display().to_string()));

    let config = std::fs::read_to_string(install_home.join("config/englishmen.emc")).unwrap();
    assert!(config.contains("projects_enabled = \"false\""));

    // The launcher itself has to work, not just exist.
    let version = Command::new(&link)
        .arg("--version")
        .env("EM_HOME", &install_home)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run the installed em");
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains("Englishmen"));

    // Re-running is an upgrade/health check, not a second PATH block.
    let mut again = Command::new(bin());
    again.args(["install", "--yes", "--no-projects"]);
    install_env(&mut again);
    let output = again.output().expect("failed to re-run em install");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let profile_text = std::fs::read_to_string(&profile).unwrap();
    assert_eq!(profile_text.matches("# >>> Englishmen PATH >>>").count(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Optional packages are opt-in for scripted installs so `install.sh` never
/// pulls an extra ~15 MB without being asked.
#[cfg(unix)]
#[test]
fn install_yes_skips_optional_packages_by_default() {
    let dir = scratch("install_skip_optional");
    let runtime = dir.join("runtime");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();

    let output = Command::new(bin())
        .args(["install", "--yes", "--no-projects"])
        .env("EM_HOME", &runtime)
        .env("EM_BIN_DIR", dir.join("bin"))
        .env("EM_SHELL_PROFILE", home.join(".profile"))
        .env("EM_PROJECTS_DIR", dir.join("projects_unused"))
        .env("HOME", &home)
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em install");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Installed at"), "{stdout}");
    assert!(!stdout.contains("appimagetool"), "{stdout}");
    assert!(!runtime.join("tools/appimagetool").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

/// `--optional` downloads the tool into the install directory and repair then
/// reports it. A file:// URL keeps the test off the network.
#[cfg(target_os = "linux")]
#[test]
fn install_optional_downloads_the_tool_into_the_install_directory() {
    let have_curl = Command::new("curl")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !have_curl {
        return;
    }

    let dir = scratch("install_optional");
    let runtime = dir.join("runtime");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let fake = dir.join("fake-appimagetool");
    std::fs::write(&fake, "#!/bin/sh\necho fake appimagetool\n").unwrap();
    let url = format!("file://{}", fake.display());

    let output = Command::new(bin())
        .args(["install", "--yes", "--no-projects", "--optional"])
        .env("EM_HOME", &runtime)
        .env("EM_BIN_DIR", dir.join("bin"))
        .env("EM_SHELL_PROFILE", home.join(".profile"))
        .env("EM_PROJECTS_DIR", dir.join("projects_unused"))
        .env("EM_APPIMAGETOOL_URL", &url)
        .env("HOME", &home)
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em install");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("appimagetool"), "{stdout}");
    assert!(stdout.contains("~15 MB"), "{stdout}");

    let tool = runtime.join("tools/appimagetool");
    assert!(tool.exists(), "optional tool was not installed at {tool:?}");
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(
        std::fs::metadata(&tool).unwrap().permissions().mode() & 0o111,
        0,
        "optional tool should be executable"
    );

    let repair = Command::new(bin())
        .arg("repair")
        .env("EM_HOME", &runtime)
        .env("EM_BIN_DIR", dir.join("bin"))
        .env("EM_SHELL_PROFILE", home.join(".profile"))
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em repair");
    assert!(repair.status.success());
    assert!(
        String::from_utf8_lossy(&repair.stdout).contains("[OK] appimagetool (optional)"),
        "{}",
        String::from_utf8_lossy(&repair.stdout)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Environment for tests that install into a scratch directory.
#[cfg(unix)]
fn apply_install_env(command: &mut Command, dir: &Path) {
    command
        .env("EM_HOME", dir.join("runtime"))
        .env("EM_BIN_DIR", dir.join("bin"))
        .env("EM_SHELL_PROFILE", dir.join("home/.profile"))
        .env("EM_PROJECTS_DIR", dir.join("projects"))
        .env("HOME", dir.join("home"))
        .env("SHELL", "/bin/sh")
        .stdin(Stdio::null());
}

#[cfg(unix)]
fn run_install(dir: &Path, extra: &[&str]) -> std::process::Output {
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let mut command = Command::new(bin());
    command.args(["install", "--yes"]);
    command.args(extra);
    apply_install_env(&mut command, dir);
    command.output().expect("failed to run em install")
}

/// After `em uninstall` removes the profile block, reinstalling from a terminal
/// that still has the old PATH must put it back — otherwise the next terminal
/// would not find `em`.
#[cfg(unix)]
#[test]
fn install_restores_the_profile_block_even_when_bin_dir_is_on_path() {
    let dir = scratch("install_path_block");
    let profile = dir.join("home/.profile");
    std::fs::create_dir_all(dir.join("home")).unwrap();

    let current_path = std::env::var("PATH").unwrap_or_default();
    let path = format!("{}:{}", dir.join("bin").display(), current_path);

    let mut command = Command::new(bin());
    command.args(["install", "--yes", "--no-projects"]);
    apply_install_env(&mut command, &dir);
    command.env("PATH", path);
    let output = command.output().expect("failed to run em install");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = std::fs::read_to_string(&profile).unwrap();
    assert!(text.contains("# >>> Englishmen PATH >>>"), "{text}");
    assert!(
        text.contains(&dir.join("bin").display().to_string()),
        "{text}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn uninstall_removes_runtime_launcher_and_path_block() {
    let dir = scratch("uninstall");
    let profile = dir.join("home/.profile");
    let link = dir.join("bin/em");

    let install = run_install(&dir, &["--no-projects"]);
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(dir.join("runtime/bin/em").exists());
    assert!(std::fs::symlink_metadata(&link).is_ok());
    assert!(std::fs::read_to_string(&profile)
        .unwrap()
        .contains("Englishmen PATH"));

    // Uninstall must keep unrelated profile content.
    let mut text = std::fs::read_to_string(&profile).unwrap();
    text.push_str("\nexport USER_SETTING=1\n");
    std::fs::write(&profile, text).unwrap();

    let mut command = Command::new(bin());
    command.args(["uninstall", "--yes"]);
    apply_install_env(&mut command, &dir);
    let output = command.output().expect("failed to run em uninstall");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("uninstalled"), "{stdout}");

    assert!(
        !dir.join("runtime").exists(),
        "install directory was left behind"
    );
    assert!(
        std::fs::symlink_metadata(&link).is_err(),
        "launcher was left behind"
    );
    let profile_text = std::fs::read_to_string(&profile).unwrap();
    assert!(!profile_text.contains("Englishmen PATH"), "{profile_text}");
    assert!(
        profile_text.contains("export USER_SETTING=1"),
        "{profile_text}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn uninstall_without_yes_cancels_when_not_confirmed() {
    let dir = scratch("uninstall_cancel");

    let install = run_install(&dir, &["--no-projects"]);
    assert!(install.status.success());

    let mut command = Command::new(bin());
    command.arg("uninstall");
    apply_install_env(&mut command, &dir);
    let output = command.output().expect("failed to run em uninstall");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Uninstall cancelled."));
    assert!(dir.join("runtime/bin/em").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn uninstall_purge_deletes_the_projects_folder() {
    let dir = scratch("uninstall_purge");
    let projects = dir.join("projects");

    // No --no-projects here, so the installer creates the projects folder.
    let install = run_install(&dir, &[]);
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert!(projects.exists());
    std::fs::write(projects.join("hello.enm"), "say(\"hi\")\n").unwrap();

    let mut command = Command::new(bin());
    command.args(["uninstall", "--yes", "--purge"]);
    apply_install_env(&mut command, &dir);
    let output = command.output().expect("failed to run em uninstall");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!projects.exists(), "projects folder was not purged");
    assert!(!dir.join("runtime").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_creates_a_project_with_emc_and_main() {
    let dir = std::env::temp_dir().join(format!("em_cli_test_new_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let output = Command::new(bin())
        .args(["new", "TestProject"])
        .current_dir(&dir)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em new");
    assert!(output.status.success());

    let project_dir = dir.join("TestProject");
    assert!(project_dir.join("englishmen.emc").exists());
    assert!(project_dir.join("main.enm").exists());

    let emc = std::fs::read_to_string(project_dir.join("englishmen.emc")).unwrap();
    assert!(emc.contains("TestProject"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_refuses_to_overwrite_an_existing_project() {
    let dir = std::env::temp_dir().join(format!("em_cli_test_new_dup_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Dup")).unwrap();

    let output = Command::new(bin())
        .args(["new", "Dup"])
        .current_dir(&dir)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em new");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("already exists"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn runs_all_bundled_examples_successfully() {
    let examples_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples");
    for entry in std::fs::read_dir(&examples_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().map(|e| e == "em").unwrap_or(false) {
            let output = run(&[path.to_str().unwrap()]);
            assert!(
                output.status.success(),
                "example {:?} failed: {}",
                path,
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

/// A scratch directory for one test, removed on the way out.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("em_cli_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const SAMPLE: &str = r#"function double(n)
    return n * 2
end

total = 0
for n in [1, 2, 3]
    total = total + double(n)
end
say("total is " + total)
"#;

#[test]
fn build_writes_bytecode_that_runs_the_same_as_the_source() {
    let dir = scratch("build");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();

    let build = run(&["build", source.to_str().unwrap()]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let build_stdout = String::from_utf8_lossy(&build.stdout);
    assert!(build_stdout.contains("instructions"), "{build_stdout}");

    let bytecode = dir.join("prog.emb");
    assert!(bytecode.exists(), "em build should write prog.emb");

    let from_source = run(&[source.to_str().unwrap()]);
    let from_bytecode = run(&[bytecode.to_str().unwrap()]);
    assert!(from_bytecode.status.success());
    assert_eq!(
        String::from_utf8_lossy(&from_source.stdout),
        String::from_utf8_lossy(&from_bytecode.stdout)
    );
    assert!(String::from_utf8_lossy(&from_bytecode.stdout).contains("total is 12"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_honours_the_output_flag_and_can_run_immediately() {
    let dir = scratch("build_out");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();
    let out = dir.join("custom.emb");

    let output = run(&[
        "build",
        source.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--run",
    ]);
    assert!(output.status.success());
    assert!(out.exists());
    assert!(!dir.join("prog.emb").exists());
    assert!(String::from_utf8_lossy(&output.stdout).contains("total is 12"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_emit_asm_prints_a_disassembly_without_writing_a_file() {
    let dir = scratch("build_asm");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();

    let output = run(&["build", source.to_str().unwrap(), "--emit", "asm"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("== prog.enm =="), "{stdout}");
    assert!(stdout.contains("MAKE_CLOSURE"), "{stdout}");
    assert!(stdout.contains("function double"), "{stdout}");
    assert!(!dir.join("prog.emb").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_with_no_file_uses_the_project_main() {
    let dir = scratch("build_project");
    std::fs::write(
        dir.join("englishmen.emc"),
        "name = \"Demo\"\nversion = \"1.0.0\"\nmain = \"main.enm\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("main.enm"), "say(\"from the project main\")\n").unwrap();

    let output = Command::new(bin())
        .args(["build", "--run"])
        .current_dir(&dir)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em build");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.join("main.emb").exists());
    assert!(String::from_utf8_lossy(&output.stdout).contains("from the project main"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn running_a_file_that_is_not_bytecode_fails_clearly() {
    let dir = scratch("bad_emb");
    let fake = dir.join("fake.emb");
    std::fs::write(&fake, "say(\"hello\")\n").unwrap();

    let output = run(&[fake.to_str().unwrap()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Not an Englishmen bytecode file"),
        "{stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn both_backends_produce_the_same_output_for_every_example() {
    let examples_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples");
    for entry in std::fs::read_dir(&examples_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().map(|e| e == "em").unwrap_or(false) {
            let compiled = run(&[path.to_str().unwrap()]);
            let interpreted = run(&[path.to_str().unwrap(), "--interpret"]);
            assert_eq!(
                String::from_utf8_lossy(&compiled.stdout),
                String::from_utf8_lossy(&interpreted.stdout),
                "backends disagree on {path:?}"
            );
        }
    }
}

/// The platform's name for a standalone build of `stem`.
fn exe_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

#[test]
fn build_exe_produces_a_program_that_runs_on_its_own() {
    let dir = scratch("build_exe");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();

    let build = run(&["build", source.to_str().unwrap(), "--exe"]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(String::from_utf8_lossy(&build.stdout).contains("runs on its own"));

    let program = dir.join(exe_name("prog"));
    assert!(
        program.exists(),
        "expected a standalone build at {program:?}"
    );

    // Run it as itself, with no arguments and no reference to `em`.
    let output = Command::new(&program)
        .current_dir(&dir)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run the standalone program");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("total is 12"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn build_appimage_reports_a_missing_tool() {
    let dir = scratch("build_appimage_missing");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();

    let output = Command::new(bin())
        .args(["build", source.to_str().unwrap(), "--exe", "--appimage"])
        .envs(isolated_env())
        .env("PATH", "")
        .env_remove("APPIMAGETOOL")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em build");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("appimagetool"), "{stderr}");
    assert!(stderr.contains("APPIMAGETOOL"), "{stderr}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn build_appimage_refuses_to_combine_with_emit_asm() {
    let dir = scratch("build_appimage_asm");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();

    let output = run(&[
        "build",
        source.to_str().unwrap(),
        "--appimage",
        "--emit",
        "asm",
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--emit asm"));

    let _ = std::fs::remove_dir_all(&dir);
}

/// End-to-end AppImage packaging only runs when a tool is provided, since
/// `appimagetool` is not part of a normal `em` install.
#[cfg(target_os = "linux")]
#[test]
fn build_appimage_packages_a_runnable_program() {
    let Some(tool) = std::env::var_os("APPIMAGETOOL").filter(|p| Path::new(p).exists()) else {
        return;
    };

    let dir = scratch("build_appimage");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();
    let appimage = dir.join("prog.AppImage");

    let build = Command::new(bin())
        .args([
            "build",
            source.to_str().unwrap(),
            "--exe",
            "--appimage",
            "-o",
            appimage.to_str().unwrap(),
        ])
        .envs(isolated_env())
        .env("APPIMAGETOOL", &tool)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em build");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(String::from_utf8_lossy(&build.stdout).contains("portable Linux AppImage"));
    assert!(appimage.exists());

    let output = Command::new(&appimage)
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run the AppImage");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("total is 12"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_standalone_program_ignores_em_commands_and_stays_itself() {
    let dir = scratch("build_exe_args");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();
    assert!(run(&["build", source.to_str().unwrap(), "--exe"])
        .status
        .success());

    // The bundled program is the program, so `--version` is not em's anymore.
    let output = Command::new(dir.join(exe_name("prog")))
        .arg("--version")
        .envs(isolated_env())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run the standalone program");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("total is 12"), "{stdout}");
    assert!(!stdout.contains("Englishmen 1."), "{stdout}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_exe_refuses_to_overwrite_the_source() {
    let dir = scratch("build_exe_clobber");
    let source = dir.join("prog.enm");
    std::fs::write(&source, SAMPLE).unwrap();

    let output = run(&[
        "build",
        source.to_str().unwrap(),
        "--exe",
        "-o",
        source.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("would overwrite"));
    assert_eq!(std::fs::read_to_string(&source).unwrap(), SAMPLE);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn em_itself_is_not_mistaken_for_a_standalone_program() {
    // The runtime must only take the bundled path when a payload is present.
    let output = run(&["--version"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Englishmen"));
}

#[test]
fn runs_a_file_saved_with_a_utf8_byte_order_mark() {
    let dir = scratch("bom");
    let file = dir.join("bom.enm");
    // Notepad and PowerShell's Out-File write this BOM by default.
    let mut contents = String::from("\u{feff}");
    contents.push_str("say(\"hello from a BOM file\")\n");
    std::fs::write(&file, contents).unwrap();

    let output = run(&[file.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("hello from a BOM file"));

    // The compiler path must accept it too, not just the runner.
    let build = run(&["build", file.to_str().unwrap()]);
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// --- em update -------------------------------------------------------------

/// A command running against a scratch install directory with the release API
/// pointed at a local file (or a dead URL for failure tests).
fn update_command(home: &std::path::Path, api_url: &str) -> Command {
    let mut command = Command::new(bin());
    command
        .env("EM_HOME", home.display().to_string())
        .env("EM_RELEASES_API_URL", api_url)
        .env("EM_NO_UPDATE_CHECK", "1")
        .stdin(Stdio::null());
    command
}

fn release_json(tag: &str) -> String {
    format!("{{\"tag_name\": \"{tag}\", \"name\": \"{tag}\"}}")
}

fn write_release_file(dir: &std::path::Path, tag: &str) -> String {
    let file = dir.join("release.json");
    std::fs::write(&file, release_json(tag)).unwrap();
    format!("file://{}", file.display())
}

fn state_path(home: &std::path::Path) -> PathBuf {
    home.join("config/updates.emc")
}

/// Gate on curl being available (the file:// fetch goes through it), mirroring
/// the optional-packages test above.
fn have_curl() -> bool {
    Command::new("curl")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[test]
fn update_help_lists_the_update_commands() {
    let output = run(&["update", "--help"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("em update --check"));
    assert!(stdout.contains("Check for updates without installing anything"));
    assert!(stdout.contains("Turn the automatic startup notification"));
}

#[test]
fn update_rejects_unknown_options() {
    let output = run(&["update", "--bogus"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Unknown update option"));
}

#[test]
fn update_notifications_setting_is_persisted() {
    let dir = scratch("update_notifications");
    let home = dir.join("home");

    let off = update_command(&home, "unused")
        .args(["update", "--notifications", "off"])
        .output()
        .expect("failed to run em update");
    assert!(
        off.status.success(),
        "{}",
        String::from_utf8_lossy(&off.stderr)
    );
    let stdout = String::from_utf8_lossy(&off.stdout);
    assert!(stdout.contains("Automatic update notifications disabled"));
    let state = std::fs::read_to_string(state_path(&home)).unwrap();
    assert!(state.contains("notifications = \"off\""), "{state}");

    let on = update_command(&home, "unused")
        .args(["update", "--notifications", "on"])
        .output()
        .expect("failed to run em update");
    assert!(on.status.success());
    let state = std::fs::read_to_string(state_path(&home)).unwrap();
    assert!(state.contains("notifications = \"on\""), "{state}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn update_check_reports_the_latest_version_when_up_to_date() {
    if !have_curl() {
        return;
    }
    let dir = scratch("update_check_latest");
    let home = dir.join("home");
    let url = write_release_file(&dir, &format!("v{}", env!("CARGO_PKG_VERSION")));

    let output = update_command(&home, &url)
        .args(["update", "--check"])
        .output()
        .expect("failed to run em update");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Checking for Englishmen updates..."),
        "{stdout}"
    );
    assert!(
        stdout.contains("You are running the latest version!"),
        "{stdout}"
    );
    assert!(!stdout.contains("Update available"), "{stdout}");

    let state = std::fs::read_to_string(state_path(&home)).unwrap();
    assert!(state.contains("last_check = \"1"), "{state}");
    assert!(
        state.contains(&format!(
            "latest_version = \"v{}\"",
            env!("CARGO_PKG_VERSION")
        )),
        "{state}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn update_check_reports_an_available_update() {
    if !have_curl() {
        return;
    }
    let dir = scratch("update_check_available");
    let home = dir.join("home");
    let url = write_release_file(&dir, "v99.0.0");

    let output = update_command(&home, &url)
        .args(["update", "--check"])
        .output()
        .expect("failed to run em update");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Update available!"), "{stdout}");
    assert!(stdout.contains("Latest:    v99.0.0"), "{stdout}");
    assert!(stdout.contains("Run 'em update' to install."), "{stdout}");
    // A check must never install anything.
    assert!(!stdout.contains("Downloading"), "{stdout}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn update_check_fails_gracefully_when_the_api_is_unreachable() {
    if !have_curl() {
        return;
    }
    let dir = scratch("update_check_offline");
    let home = dir.join("home");

    // Port 9 (discard) refuses connections immediately, so no long timeouts.
    let output = update_command(&home, "http://127.0.0.1:9/releases/latest")
        .args(["update", "--check"])
        .output()
        .expect("failed to run em update");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Unable to check for updates."), "{stderr}");
    assert!(
        stderr.contains("Please check your internet connection and try again."),
        "{stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn update_check_bypasses_the_automatic_cooldown() {
    if !have_curl() {
        return;
    }
    let dir = scratch("update_check_cooldown");
    let home = dir.join("home");

    // A state file that claims a check just happened and found v0.0.9. The
    // manual check must ignore both: it always contacts the API.
    std::fs::create_dir_all(home.join("config")).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(
        state_path(&home),
        format!("[updates]\nlast_check = \"{now}\"\nlatest_version = \"v0.0.9\"\n"),
    )
    .unwrap();

    let url = write_release_file(&dir, "v99.0.0");
    let output = update_command(&home, &url)
        .args(["update", "--check"])
        .output()
        .expect("failed to run em update");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Update available!"), "{stdout}");

    let state = std::fs::read_to_string(state_path(&home)).unwrap();
    assert!(state.contains("latest_version = \"v99.0.0\""), "{state}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn update_check_preserves_the_notification_preference() {
    if !have_curl() {
        return;
    }
    let dir = scratch("update_check_preference");
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("config")).unwrap();
    std::fs::write(
        state_path(&home),
        "[updates]\nnotifications = \"off\"\nlatest_version = \"v0.0.9\"\n",
    )
    .unwrap();

    let url = write_release_file(&dir, &format!("v{}", env!("CARGO_PKG_VERSION")));
    let output = update_command(&home, &url)
        .args(["update", "--check"])
        .output()
        .expect("failed to run em update");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let state = std::fs::read_to_string(state_path(&home)).unwrap();
    assert!(state.contains("notifications = \"off\""), "{state}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// The automatic check prints a notice on program runs when the cooldown has
/// expired and a newer release exists — and stays silent when notifications
/// were turned off. EM_UPDATE_CHECK_FORCE=1 stands in for a terminal stdout.
#[cfg(target_os = "linux")]
#[test]
fn automatic_check_notifies_once_the_cooldown_has_expired() {
    if !have_curl() {
        return;
    }
    let dir = scratch("auto_check");
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("config")).unwrap();
    // The automatic check only runs on an installed Englishmen.
    std::fs::write(home.join("config/englishmen.emc"), "[installer]\n").unwrap();
    let stale = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 100_000;

    let program = dir.join("hello.enm");
    std::fs::write(&program, "say(\"hi\")\n").unwrap();
    let url = write_release_file(&dir, "v99.0.0");

    let notified = Command::new(bin())
        .arg(&program)
        .env("EM_HOME", home.display().to_string())
        .env("EM_RELEASES_API_URL", &url)
        .env("EM_NO_UPDATE_CHECK", "0")
        .env("EM_UPDATE_CHECK_FORCE", "1")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em");
    let stdout = String::from_utf8_lossy(&notified.stdout);
    assert!(stdout.contains("hi"), "{stdout}");
    assert!(stdout.contains("Update available: v99.0.0"), "{stdout}");
    let state = std::fs::read_to_string(state_path(&home)).unwrap();
    assert!(state.contains("latest_version = \"v99.0.0\""), "{state}");

    // With notifications off, the same run stays quiet.
    std::fs::write(
        state_path(&home),
        format!("[updates]\nnotifications = \"off\"\nlast_check = \"{stale}\"\n"),
    )
    .unwrap();
    let quiet = Command::new(bin())
        .arg(&program)
        .env("EM_HOME", home.display().to_string())
        .env("EM_RELEASES_API_URL", &url)
        .env("EM_NO_UPDATE_CHECK", "0")
        .env("EM_UPDATE_CHECK_FORCE", "1")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em");
    let stdout = String::from_utf8_lossy(&quiet.stdout);
    assert!(stdout.contains("hi"), "{stdout}");
    assert!(!stdout.contains("Update available"), "{stdout}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn old_em_extension_only_warns_instead_of_running() {
    let dir = std::env::temp_dir().join(format!("em_cli_legacy_ext_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("old.em");
    std::fs::write(&old, "say(\"should not run\")\n").unwrap();

    let direct = run(&[old.to_str().unwrap()]);
    let via_run = run(&["run", old.to_str().unwrap()]);
    for output in [direct, via_run] {
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("switched from '.em' to '.enm'"), "{stderr}");
        assert!(stderr.contains("old.enm"), "{stderr}");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("should not run"));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn building_an_old_em_file_only_warns() {
    let dir = std::env::temp_dir().join(format!("em_cli_legacy_build_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let old = dir.join("old.em");
    std::fs::write(&old, "say(\"should not build\")\n").unwrap();

    let output = run(&["build", old.to_str().unwrap()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("switched from '.em' to '.enm'"), "{stderr}");
    assert!(!dir.join("old.emb").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

// --- em check --------------------------------------------------------------

#[test]
fn check_reports_ok_for_a_valid_file() {
    let dir = scratch("check_ok");
    let file = dir.join("ok.enm");
    std::fs::write(&file, "x = 1 + 2\nsay(x)\n").unwrap();

    let output = run(&["check", file.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Checked ok.enm: OK"), "{stdout}");
    assert!(stdout.contains("statements"), "{stdout}");
    assert!(stdout.contains("instructions"), "{stdout}");
    assert!(
        !dir.join("ok.emb").exists(),
        "check must not write bytecode"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_reports_errors_without_writing_files() {
    let dir = scratch("check_err");
    let file = dir.join("bad.enm");
    std::fs::write(&file, "if true\n    say(1)\n").unwrap();

    let output = run(&["check", file.to_str().unwrap()]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("end"), "{stderr}");
    assert!(!dir.join("bad.emb").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_help_and_missing_file_are_clear() {
    let help = run(&["check", "--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("em check <file.enm>"));

    let missing = run(&["check"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("needs a file to check"));
}

// --- em fmt ----------------------------------------------------------------

#[test]
fn fmt_formats_a_file_in_place() {
    let dir = scratch("fmt_write");
    let file = dir.join("messy.enm");
    std::fs::write(&file, "if  true\nsay(  1+2  )\nend\n").unwrap();

    let output = run(&["fmt", file.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Formatted messy.enm"), "{stdout}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "if true\n    say(1 + 2)\nend\n"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_check_reports_whether_a_file_is_formatted() {
    let dir = scratch("fmt_check");
    let file = dir.join("style.enm");
    std::fs::write(&file, "x=1\n").unwrap();

    let needs = run(&["fmt", file.to_str().unwrap(), "--check"]);
    assert!(!needs.status.success());
    assert!(String::from_utf8_lossy(&needs.stdout).contains("is not formatted"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x=1\n");

    std::fs::write(&file, "x = 1\n").unwrap();
    let ok = run(&["fmt", file.to_str().unwrap(), "--check"]);
    assert!(ok.status.success());
    assert!(String::from_utf8_lossy(&ok.stdout).contains("already formatted"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_refuses_to_rewrite_broken_source() {
    let dir = scratch("fmt_broken");
    let file = dir.join("broken.enm");
    let broken = "if true\nsay(1)\n";
    std::fs::write(&file, broken).unwrap();

    let output = run(&["fmt", file.to_str().unwrap()]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_help_and_missing_file_are_clear() {
    let help = run(&["fmt", "--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("em fmt <file.enm>"));

    let missing = run(&["fmt"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("needs a file to format"));
}

#[test]
fn fmt_preserves_comments_inside_interpolation() {
    let dir = scratch("fmt_interp_comment");
    let file = dir.join("interp.enm");
    std::fs::write(&file, "x = 7\nsay(  \"v={x $- inside -$ + 1}\"  )\n").unwrap();

    let output = run(&["fmt", file.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let formatted = std::fs::read_to_string(&file).unwrap();
    assert!(formatted.contains("$- inside -$"), "{formatted}");
    // The comment must still live inside the braces, not be flushed to the
    // end of the file where it would no longer qualify the expression.
    let open = formatted.find('{').unwrap();
    let close = formatted.find('}').unwrap();
    let comment = formatted.find("$- inside -$").unwrap();
    assert!(comment > open && comment < close, "{formatted}");
    // A second pass must leave the preserved literal alone.
    let again = run(&["fmt", file.to_str().unwrap()]);
    assert!(again.status.success());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), formatted);
    let checked = run(&["check", file.to_str().unwrap()]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_keeps_comments_attached_in_multiline_literals() {
    let dir = scratch("fmt_multiline_comments");
    let file = dir.join("list.enm");
    std::fs::write(
        &file,
        "xs = [\n    1, $- first -$\n    2 $- second -$\n]\nsay(xs)\n",
    )
    .unwrap();

    let output = run(&["fmt", file.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let formatted = std::fs::read_to_string(&file).unwrap();
    let literal_line = formatted
        .lines()
        .find(|line| line.starts_with("xs = "))
        .expect("the literal should still be one canonical line");
    assert!(literal_line.contains("1, $- first -$ 2"), "{literal_line}");
    assert!(literal_line.contains("$- second -$"), "{literal_line}");
    // Neither annotation may be detached and moved after the program.
    assert!(
        !formatted.lines().any(|line| line.trim() == "$- first -$"),
        "{formatted}"
    );
    let checked = run(&["check", file.to_str().unwrap()]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_formats_indexed_access_without_space() {
    let dir = scratch("fmt_indexing");
    let file = dir.join("index.enm");
    std::fs::write(
        &file,
        "function pair()\n    return [10, 20]\nend\nxs = [10, 20]\nsay(xs [1])\nsay(xs [0] + xs [1])\nsay(pair() [1])\n",
    )
    .unwrap();

    let output = run(&["fmt", file.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "function pair()\n    return [10, 20]\nend\nxs = [10, 20]\nsay(xs[1])\nsay(xs[0] + xs[1])\nsay(pair()[1])\n"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// --- em eval ---------------------------------------------------------------

#[test]
fn eval_runs_source_from_the_command_line() {
    let output = run(&["eval", "say(40 + 2)"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "42");
}

#[test]
fn eval_joins_extra_arguments_and_reports_errors() {
    let joined = run(&["eval", "say(1", "+", "2)"]);
    assert!(joined.status.success());
    assert_eq!(String::from_utf8_lossy(&joined.stdout).trim(), "3");

    let err = run(&["eval", "say(missing)"]);
    assert!(!err.status.success());
    let stderr = String::from_utf8_lossy(&err.stderr);
    assert!(stderr.contains("Unknown variable"), "{stderr}");
    assert!(stderr.contains("<eval>"), "{stderr}");
}

#[test]
fn eval_help_and_missing_source_are_clear() {
    let help = run(&["eval", "--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("em eval"));

    let missing = run(&["eval"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("needs source to run"));
}

// --- em doc ----------------------------------------------------------------

#[test]
fn doc_prints_the_language_reference() {
    let output = run(&["doc"]);
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Englishmen quick reference"), "{stdout}");
    assert!(stdout.contains("if / else / end"), "{stdout}");
    assert!(stdout.contains("say(value, ...)"), "{stdout}");
}

#[test]
fn doc_help_and_unknown_option_are_clear() {
    let help = run(&["doc", "--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("em doc"));

    let bad = run(&["doc", "--bogus"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("Unknown doc option"));
}

// --- --emit ast / --stats / --time -----------------------------------------

#[test]
fn build_emit_ast_prints_the_parsed_ast_without_writing_a_file() {
    let dir = scratch("build_ast");
    let source = dir.join("prog.enm");
    std::fs::write(&source, "say(1 + 2)\n").unwrap();

    let output = run(&["build", source.to_str().unwrap(), "--emit", "ast"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ExprStmt"), "{stdout}");
    assert!(stdout.contains("Binary"), "{stdout}");
    assert!(!dir.join("prog.emb").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_stats_prints_code_statistics_without_writing_a_file() {
    let dir = scratch("build_stats");
    let source = dir.join("prog.enm");
    std::fs::write(
        &source,
        "function double(n)\n    return n * 2\nend\nsay(double(3))\n",
    )
    .unwrap();

    let output = run(&["build", source.to_str().unwrap(), "--stats"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Statistics for prog.enm"), "{stdout}");
    assert!(stdout.contains("constants:"), "{stdout}");
    assert!(stdout.contains("instructions:"), "{stdout}");
    assert!(stdout.contains("functions: 1"), "{stdout}");
    assert!(!dir.join("prog.emb").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_rejects_conflicting_mode_flags() {
    let dir = scratch("build_conflicts");
    let source = dir.join("prog.enm");
    std::fs::write(&source, "say(\"hi\")\n").unwrap();

    let combinations: &[&[&str]] = &[
        &["--stats", "--emit", "asm"],
        &["--stats", "--emit", "ast"],
        &["--emit", "asm", "--emit", "ast"],
        &["--stats", "--run"],
        &["--emit", "ast", "--run"],
        &["--stats", "--exe"],
        &["--stats", "--appimage"],
        &["--emit", "asm", "--appimage"],
    ];
    for flags in combinations {
        let mut args = vec!["build", source.to_str().unwrap()];
        args.extend_from_slice(flags);
        let output = run(&args);
        assert!(
            !output.status.success(),
            "flags {flags:?} unexpectedly succeeded"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("cannot be combined"),
            "flags {flags:?}: {stderr}"
        );
    }
    // A rejected combination must not go on to write a build product.
    assert!(!dir.join("prog.emb").exists());
    assert!(!dir.join("prog").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn run_time_reports_elapsed_wall_clock_time() {
    let dir = scratch("run_time");
    let source = dir.join("timed.enm");
    std::fs::write(&source, "say(\"ok\")\n").unwrap();

    let output = run(&[source.to_str().unwrap(), "--time"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "ok");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Elapsed time:"), "{stderr}");
    assert!(stderr.contains("ms (wall clock)"), "{stderr}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fmt_keeps_double_negation_and_spaces_ternary_colons() {
    let dir = scratch("fmt_neg_ternary");
    let file = dir.join("a.enm");
    std::fs::write(
        &file,
        "q = - - 3\nr = x>1?\"big\":\"small\"\no = {k: c ? 1 : 2, j: 3}\n",
    )
    .unwrap();
    let output = run(&["fmt", file.to_str().unwrap()]);
    assert!(output.status.success());
    let text = std::fs::read_to_string(&file).unwrap();
    // `--3` would lex as a decrement and no longer parse.
    assert_eq!(
        text,
        "q = - -3\nr = x > 1 ? \"big\" : \"small\"\no = {k: c ? 1 : 2, j: 3}\n"
    );
    let check = run(&["check", file.to_str().unwrap()]);
    assert!(check.status.success(), "formatted file must still parse");
    let _ = std::fs::remove_dir_all(&dir);
}
