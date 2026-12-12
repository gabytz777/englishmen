//! Rust-side checks for the self-hosted/C side of the Stable C ABI.
//!
//! The Rust core owns `src/abi.rs` and the `em abi` command; this test keeps
//! the C header, the C runtime, the self-hosted mirror and the docs in sync
//! with the same pinned v1 decisions. It does not edit or depend on Rust-core
//! implementation details.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const KEYS: [&str; 12] = [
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
];

const PROOF_LINE: &str = r#"{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}"#;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    let path = root().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn quoted_strings(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut value = String::new();
        let mut closed = false;
        while let Some(ch) = chars.next() {
            if ch == '"' {
                closed = true;
                break;
            }
            value.push(ch);
        }
        assert!(closed, "unterminated quoted string in macro block");
        found.push(value);
    }
    found
}

fn macro_block<'a>(header: &'a str, name: &str) -> &'a str {
    let marker = format!("#define {name}");
    let start = header
        .find(&marker)
        .unwrap_or_else(|| panic!("abi.h is missing {marker}"));
    let rest = &header[start..];
    let end = rest
        .find("\n#define ")
        .map(|offset| offset + 1)
        .unwrap_or(rest.len());
    &rest[..end]
}

fn scratch(tag: &str) -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root().join("target"));
    let dir = base
        .join("em_stable_c_abi")
        .join(format!("{}_{}", tag, std::process::id()));
    fs::create_dir_all(&dir).expect("could not create scratch directory");
    dir
}

#[test]
fn abi_header_pins_v1_constants_and_exact_key_list() {
    let header = read("bootstrap-c/abi.h");
    for constant in [
        "#define EM_ABI_VERSION 1u",
        "#define EM_ABI_MIN_VERSION 1u",
        "#define EM_HOST_ABI_VERSION 1u",
        "#define EM_HOST_MODULE_NAME \"host\"",
        "#define EM_HOST_FUNCTION_COUNT 12u",
    ] {
        assert!(header.contains(constant), "abi.h is missing `{constant}`");
    }
    assert!(
        !header.contains("EM_HOST_MODULE_VERSION"),
        "EM_HOST_MODULE_VERSION was superseded by EM_HOST_ABI_VERSION"
    );

    let names = quoted_strings(macro_block(&header, "EM_HOST_FUNCTIONS"));
    assert_eq!(names.len(), KEYS.len(), "EM_HOST_FUNCTIONS key count");
    assert_eq!(
        names, KEYS,
        "EM_HOST_FUNCTIONS must match the frozen key list"
    );

    for declaration in [
        "em_host_negotiate(uint32_t requested, EmHostNegotiation *out, char **err)",
        "em_host_module_version(const char *name)",
        "em_host_conformance(const EmValue *module, EmHostConformance *out,",
        "em_host_conformance_summary(const EmValue *module)",
    ] {
        assert!(
            header.contains(declaration),
            "abi.h is missing `{declaration}`"
        );
    }
    assert!(
        !header.contains("em_host_negotiate_native"),
        "negotiation must stay a C API operation"
    );
    assert!(
        !header.contains("em_host_supports_native"),
        "there is no language-facing supports() key"
    );
}

#[test]
fn c_runtime_installs_exactly_twelve_native_keys() {
    let host_c = read("bootstrap-c/host.c");
    let host_module = host_c
        .split("EmValue *em_host_module(EmVm *vm)")
        .nth(1)
        .expect("host.c is missing em_host_module")
        .split("EmValue *em_stdlib_os_module")
        .next()
        .expect("unterminated em_host_module");
    let table = host_module
        .split("} members[] = {")
        .nth(1)
        .expect("em_host_module is missing its member table")
        .split("};")
        .next()
        .expect("unterminated host member table");
    let names: Vec<&str> = table
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("{\""))
        .map(|line| line.split('"').next().expect("missing key name"))
        .collect();
    assert_eq!(
        names, KEYS,
        "host.c must install exactly the frozen key list"
    );
    assert!(
        !host_c.contains("\"negotiate\""),
        "host.c must not install a negotiate key"
    );
    assert!(
        !host_c.contains("\"version\""),
        "host.c must not install a version key"
    );
    assert!(
        host_c.contains("host_lossy_utf8"),
        "host.readFile must use lossy UTF-8 decoding"
    );
    assert!(
        host_c.contains("em_host_register_versioned"),
        "host.c must expose versioned registration"
    );
}

#[test]
fn docs_describe_the_pinned_contract() {
    let spec = read("bootstrap-c/ABI.md");
    let guide = read("docs/guides/11-stable-c-abi.md");
    let c_readme = read("bootstrap-c/README.md");
    let status = read("docs/fullselfhost/STATUS.md");
    let top_readme = read("README.md");

    for (name, text) in [
        ("ABI.md", &spec),
        ("guide", &guide),
        ("bootstrap-c/README.md", &c_readme),
        ("STATUS.md", &status),
    ] {
        assert!(
            text.contains("exactly twelve") || text.contains("exactly the twelve"),
            "{name} must state the exact twelve-key contract"
        );
        assert!(
            text.contains("lossy UTF-8") || text.contains("lossily"),
            "{name} must state the lossy UTF-8 readFile behaviour"
        );
    }
    for text in [&spec, &guide, &status] {
        assert!(
            text.contains("em abi [--check|--version N]"),
            "docs must document the pinned em abi CLI"
        );
        assert!(
            text.contains(PROOF_LINE),
            "docs must include the proof line"
        );
    }
    assert!(
        top_readme.contains("em abi"),
        "README must link the Stable C ABI tooling"
    );
    assert!(
        top_readme.contains("The Stable C ABI v1 is developer tooling"),
        "README must keep the ABI out of the language-feature count"
    );

    for stale in [
        "EM_HOST_MODULE_VERSION",
        "pfoNegotiateHostAbi",
        "pfoHostAbiVersionOf",
        "em_host_negotiate_native",
        "em_host_supports_native",
        "sixteen `host` keys",
        "host.abiVersion",
        "host.negotiate(",
    ] {
        for (name, text) in [
            ("ABI.md", &spec),
            ("guide", &guide),
            ("bootstrap-c/README.md", &c_readme),
            ("STATUS.md", &status),
        ] {
            assert!(
                !text.contains(stale),
                "{name} still documents the superseded `{stale}` design"
            );
        }
    }
}

#[test]
fn selfhost_mirror_checks_the_exact_key_set() {
    let source = read("selfhost/pure_fs_os.enm");
    assert!(
        source.contains("pfoHostHasExactAbiKeys"),
        "selfhost mirror must check the exact host key set"
    );
    assert!(
        source.contains("minimal host has exactly the 12 ABI keys"),
        "selfhost self-test must assert the minimal host surface"
    );
    for stale in ["pfoNegotiateHostAbi", "pfoHostAbiVersionOf", "abiVersion"] {
        assert!(
            !source.contains(stale),
            "selfhost mirror still uses the superseded `{stale}` helper"
        );
    }
    for key in KEYS {
        assert!(
            source.contains(&format!("\"{key}\"")),
            "selfhost mirror is missing required key '{key}'"
        );
    }

    let output = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_em")))
        .args(["run", "selfhost/pure_fs_os.enm", "--", "pfo-selftest"])
        .current_dir(root())
        .env("EM_SELFTEST", "1")
        .env("EM_HOME", scratch("selftest").join("home"))
        .env(
            "EM_PROJECTS_DIR",
            scratch("selftest").join("projects_unused"),
        )
        .env("EM_NO_UPDATE_CHECK", "1")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run the selfhost self-test");
    assert!(
        output.status.success(),
        "selfhost self-test failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "ok",
        "selfhost self-test must print exactly `ok`"
    );
}

#[test]
fn c_conformance_test_compiles_and_passes() {
    if cfg!(windows) {
        eprintln!("SKIP C ABI conformance: bootstrap-c is a POSIX host");
        return;
    }
    let compiler = Command::new("cc")
        .arg("--version")
        .stdin(Stdio::null())
        .output();
    let compiler = match compiler {
        Ok(output) if output.status.success() => "cc",
        _ => {
            eprintln!("SKIP C ABI conformance: no working cc on PATH");
            return;
        }
    };

    let bootstrap_c = root().join("bootstrap-c");
    let mut sources: Vec<PathBuf> = [
        "builtins.c",
        "emb.c",
        "host.c",
        "value.c",
        "vm.c",
        "vm_call.c",
        "vm_method.c",
    ]
    .iter()
    .map(|name| bootstrap_c.join(name))
    .collect();
    sources.push(bootstrap_c.join("tests/test_abi.c"));
    for source in &sources {
        assert!(source.is_file(), "missing C source {}", source.display());
    }

    let binary = scratch("cc").join("test_abi");
    let mut build = Command::new(compiler);
    build
        .arg("-std=c11")
        .arg("-Wall")
        .arg("-Wextra")
        .arg("-Werror")
        .arg("-O2")
        .arg(format!("-I{}", bootstrap_c.display()))
        .arg("-o")
        .arg(&binary);
    for source in &sources {
        build.arg(source);
    }
    build.arg("-lm");
    let built = build
        .stdin(Stdio::null())
        .output()
        .expect("failed to run cc");
    assert!(
        built.status.success(),
        "C ABI conformance test did not compile: {}",
        String::from_utf8_lossy(&built.stderr)
    );

    let run = Command::new(&binary)
        .current_dir(root())
        .stdin(Stdio::null())
        .output()
        .expect("failed to run the C ABI conformance test");
    assert!(
        run.status.success(),
        "C ABI conformance test failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "ok: Stable C ABI v1 conformance"
    );
}
