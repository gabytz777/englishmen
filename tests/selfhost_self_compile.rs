//! Self-compilation parity proof.
//!
//! The native `em` VM runs `selfhost/bootstrap_compile.enm` on
//! `examples/hello.enm` and captures its single JSON summary line. Then
//! `selfhost/full.enm` (the pure-Englishmen lexer/parser/codegen/encoder/VM)
//! compiles `selfhost/bootstrap_compile.enm` itself and executes that IR on
//! the pure-Englishmen VM. Its `output` array must contain exactly the native
//! summary line: that is the code produced by the pure-Englishmen compiler
//! running on the pure-Englishmen VM.
//!
//! On the `selfhost-base` commit this test is expected to fail:
//! `bootstrap_compile.enm` (C1) is missing and the import bridge (A1) is not
//! integrated into `full.enm`. Do not weaken the assertions to make it pass.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const COMPILER: &str = "selfhost/bootstrap_compile.enm";
const DRIVER: &str = "selfhost/full.enm";
const TARGET: &str = "examples/hello.enm";

/// `full.enm` has accepted the compiler path positionally and behind flags in
/// different integration drafts. Try the documented forms and require one that
/// actually compiles `bootstrap_compile.enm` and reproduces the native line.
const ARGV_FORMS: &[&[&str]] = &[
    &["run", DRIVER, COMPILER, "--", TARGET],
    &["run", DRIVER, COMPILER, TARGET],
    &["run", DRIVER, "--", COMPILER, "--", TARGET],
    &["run", DRIVER, "--compiler", COMPILER, "--", TARGET],
    &["run", DRIVER, "--source", COMPILER, "--input", TARGET],
];

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn isolated_env() -> [(&'static str, String); 3] {
    let dir = std::env::temp_dir().join(format!("em_self_compile_env_{}", std::process::id()));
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
        .current_dir(manifest_dir())
        .envs(isolated_env())
        .env_remove("EM_SELFTEST")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_string()
}

fn single_line(output: &Output, context: &str) -> String {
    assert!(
        output.status.success(),
        "{context} failed: {}",
        stderr_text(output)
    );
    let text = stdout_text(output);
    assert!(
        !text.is_empty() && !text.contains('\n'),
        "{context} must print exactly one JSON line, got {text:?}"
    );
    text
}

/// Offset of the value for a top-level `key` in compact JSON.
fn value_start(text: &str, key: &str) -> Option<usize> {
    let needle = format!("\"{key}\":");
    Some(text.find(&needle)? + needle.len())
}

/// Decode the JSON string starting at `start` (which must be a quote).
fn json_string_at(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut decoded = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((decoded, i + 1)),
            b'\\' => {
                i += 1;
                let escaped = *bytes.get(i)?;
                match escaped {
                    b'"' => decoded.push('"'),
                    b'\\' => decoded.push('\\'),
                    b'/' => decoded.push('/'),
                    b'b' => decoded.push('\u{0008}'),
                    b'f' => decoded.push('\u{000c}'),
                    b'n' => decoded.push('\n'),
                    b'r' => decoded.push('\r'),
                    b't' => decoded.push('\t'),
                    b'u' => {
                        let hex = std::str::from_utf8(bytes.get(i + 1..i + 5)?).ok()?;
                        decoded.push(char::from_u32(u32::from_str_radix(hex, 16).ok()?)?);
                        i += 4;
                    }
                    _ => return None,
                }
                i += 1;
            }
            _ => {
                let ch = text[i..].chars().next()?;
                decoded.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    None
}

fn json_string_field(text: &str, key: &str) -> Option<String> {
    json_string_at(text, value_start(text, key)?).map(|(value, _)| value)
}

fn json_number_field(text: &str, key: &str) -> Option<u64> {
    let start = value_start(text, key)?;
    let count = text[start..].bytes().take_while(u8::is_ascii_digit).count();
    if count == 0 {
        return None;
    }
    text[start..start + count].parse().ok()
}

/// Return the contents of a top-level JSON array (without the brackets).
fn json_array_field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let start = value_start(text, key)?;
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for (offset, byte) in bytes[start..].iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && *byte == b'\\' {
            escaped = true;
            continue;
        }
        match *byte {
            b'"' => quoted = !quoted,
            b'[' if !quoted => depth += 1,
            b']' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start + 1..start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Count top-level values in the contents of a JSON array.
fn json_array_len(raw: &str) -> usize {
    let mut depth = 1usize;
    let mut quoted = false;
    let mut escaped = false;
    let mut element_start = true;
    let mut count = 0usize;
    for byte in raw.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted {
            if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            continue;
        }
        match byte {
            b'"' => {
                if depth == 1 && element_start {
                    count += 1;
                    element_start = false;
                }
                quoted = true;
            }
            b'[' | b'{' => {
                if depth == 1 && element_start {
                    count += 1;
                    element_start = false;
                }
                depth += 1;
            }
            b']' | b'}' => depth -= 1,
            b',' if depth == 1 => element_start = true,
            byte if depth == 1 && element_start && !byte.is_ascii_whitespace() => {
                count += 1;
                element_start = false;
            }
            _ => {}
        }
    }
    count
}

fn json_string_array(raw: &str) -> Vec<String> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut values = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i == bytes.len() {
            break;
        }
        let (value, next) =
            json_string_at(raw, i).unwrap_or_else(|| panic!("expected a string in array {raw:?}"));
        values.push(value);
        i = next;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        assert!(
            i == bytes.len() || bytes[i] == b',',
            "expected ',' in output array {raw:?}"
        );
        if i < bytes.len() {
            i += 1;
        }
    }
    values
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stats {
    ast_statements: u64,
    ir_instructions: u64,
    encoded_bytes: u64,
}

fn host_instruction_count(output: &Output, context: &str) -> u64 {
    assert!(
        output.status.success(),
        "{context} failed: {}",
        stderr_text(output)
    );
    let text = stdout_text(output);
    text.lines()
        .find_map(|line| line.trim().strip_prefix("instructions: "))
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or_else(|| panic!("could not read instruction count from {text:?}"))
}

/// Read the integer printed immediately before `marker`, e.g. "104 bytes".
fn number_before(text: &str, marker: &str) -> u64 {
    let end = text
        .find(marker)
        .unwrap_or_else(|| panic!("missing '{marker}' in output: {text}"));
    let before = text[..end].trim_end();
    let start = before
        .rfind(|c: char| !c.is_ascii_digit())
        .map(|index| index + 1)
        .unwrap_or(0);
    before[start..]
        .parse()
        .unwrap_or_else(|_| panic!("no number before '{marker}' in output: {text}"))
}

fn stats_from(line: &str, context: &str) -> Stats {
    Stats {
        ast_statements: json_number_field(line, "astStatements")
            .unwrap_or_else(|| panic!("{context} has no astStatements: {line}")),
        ir_instructions: json_number_field(line, "irInstructions")
            .unwrap_or_else(|| panic!("{context} has no irInstructions: {line}")),
        encoded_bytes: json_number_field(line, "encodedBytes")
            .unwrap_or_else(|| panic!("{context} has no encodedBytes: {line}")),
    }
}

fn assert_nonzero(stats: Stats, context: &str) {
    assert!(
        stats.ast_statements > 0 && stats.ir_instructions > 0 && stats.encoded_bytes > 0,
        "{context} reported zero-valued stats: {stats:?}"
    );
}

/// The outer summary may call the compiled script `source` or `compiler`.
fn compiled_script(summary: &str) -> Option<String> {
    json_string_field(summary, "compiler").or_else(|| json_string_field(summary, "source"))
}

/// Find an argv form where `full.enm` compiled the bootstrap compiler and its
/// `output` array is exactly the native summary line.
fn self_hosted_summary(native_summary: &str) -> (String, String) {
    let mut failures = Vec::new();
    for args in ARGV_FORMS {
        let output = run(args);
        let text = stdout_text(&output);
        if !output.status.success() {
            failures.push(format!(
                "{}: exited with {:?}: {}",
                args.join(" "),
                output.status.code(),
                stderr_text(&output)
            ));
            continue;
        }
        if text.contains('\n') {
            failures.push(format!(
                "{}: expected one JSON line, got {text:?}",
                args.join(" ")
            ));
            continue;
        }
        let compiled = match compiled_script(&text) {
            Some(path) => path,
            None => {
                failures.push(format!(
                    "{}: summary has no compiled script path: {text}",
                    args.join(" ")
                ));
                continue;
            }
        };
        if compiled != COMPILER {
            failures.push(format!(
                "{}: compiled {compiled:?} instead of {COMPILER:?}",
                args.join(" ")
            ));
            continue;
        }
        let raw = match json_array_field(&text, "output") {
            Some(raw) => raw,
            None => {
                failures.push(format!(
                    "{}: summary has no output array: {text}",
                    args.join(" ")
                ));
                continue;
            }
        };
        let array = json_string_array(raw);
        if array.len() == 1 && array[0] == native_summary {
            return (text, args.join(" "));
        }
        failures.push(format!(
            "{}: output array {array:?} != [{native_summary:?}]",
            args.join(" ")
        ));
    }
    panic!(
        "no argv form produced a self-compiled bootstrap summary:\n{}",
        failures.join("\n")
    );
}

#[test]
fn self_compiled_bootstrap_matches_native_summary() {
    assert!(
        manifest_dir().join(COMPILER).is_file(),
        "{COMPILER} is missing: C1 must land before this self-compilation test can pass"
    );

    // 1. Native compiler produces the reference summary line.
    let native = run(&["run", COMPILER, TARGET]);
    let native_summary = single_line(&native, "native bootstrap run");
    assert!(
        native_summary.contains("\"output\":[]"),
        "{COMPILER} must print an empty output array per the C1 contract: {native_summary}"
    );
    let native_stats = stats_from(&native_summary, "native bootstrap summary");
    assert_nonzero(native_stats, "native bootstrap summary");

    // Stability: the native summary is deterministic across runs.
    let native_again = run(&["run", COMPILER, TARGET]);
    assert_eq!(
        single_line(&native_again, "second native bootstrap run"),
        native_summary,
        "native bootstrap summary is not stable"
    );

    // 2. Host build statistics and the actual .emb image give independent
    //    oracles for the two numbers that can be checked outside Englishmen.
    let stats = run(&["build", TARGET, "--stats"]);
    let host_instructions = host_instruction_count(&stats, "em build examples/hello.enm --stats");
    assert_eq!(
        host_instructions, native_stats.ir_instructions,
        "IR instruction count disagrees with native em build --stats"
    );

    let ast_json = run(&["build", TARGET, "--emit", "ast-json"]);
    assert!(
        ast_json.status.success(),
        "em build --emit ast-json failed: {}",
        stderr_text(&ast_json)
    );
    let ast_text = stdout_text(&ast_json);
    let statements =
        json_array_field(&ast_text, "statements").expect("native AST JSON has no statements array");
    assert_eq!(
        json_array_len(statements) as u64,
        native_stats.ast_statements,
        "statement count disagrees with the native AST JSON"
    );

    let image = std::env::temp_dir().join(format!("em_self_compile_{}.emb", std::process::id()));
    let image_text = image.to_string_lossy().into_owned();
    let build = run(&["build", TARGET, "-o", &image_text]);
    assert!(
        build.status.success(),
        "em build failed: {}",
        stderr_text(&build)
    );
    let image_len = fs::metadata(&image)
        .expect("em build did not create the .emb image")
        .len();
    let _ = fs::remove_file(&image);
    assert_eq!(
        image_len, native_stats.encoded_bytes,
        "encoded byte count disagrees with the native .emb image size"
    );

    // Native context for the compiler source itself. The Rust and pure code
    // generators need not emit identical instruction sequences for a large
    // program, so only the parser-level statement count is cross-checked.
    let compiler_ast = run(&["build", COMPILER, "--emit", "ast-json"]);
    assert!(
        compiler_ast.status.success(),
        "em build {COMPILER} --emit ast-json failed: {}",
        stderr_text(&compiler_ast)
    );
    let compiler_ast_text = stdout_text(&compiler_ast);
    let compiler_statements = json_array_len(
        json_array_field(&compiler_ast_text, "statements")
            .expect("bootstrap AST JSON has no statements array"),
    ) as u64;
    let compiler_stats = run(&["build", COMPILER, "--stats"]);
    let compiler_instructions = host_instruction_count(
        &compiler_stats,
        "em build selfhost/bootstrap_compile.enm --stats",
    );
    let compiler_image = std::env::temp_dir().join(format!(
        "em_self_compile_bootstrap_{}.emb",
        std::process::id()
    ));
    let compiler_image_text = compiler_image.to_string_lossy().into_owned();
    let compiler_build = run(&["build", COMPILER, "-o", &compiler_image_text]);
    assert!(
        compiler_build.status.success(),
        "em build {COMPILER} -o <tmp> failed: {}",
        stderr_text(&compiler_build)
    );
    let compiler_build_text = stdout_text(&compiler_build);
    let compiler_image_len = fs::metadata(&compiler_image)
        .expect("em build did not create the bootstrap .emb image")
        .len();
    let _ = fs::remove_file(&compiler_image);
    assert_eq!(
        compiler_instructions,
        number_before(&compiler_build_text, " instructions"),
        "native --stats and build disagree for {COMPILER}"
    );

    // 3. The pure-Englishmen compiler compiles the compiler and the pure VM
    //    runs it; its output array must be the native line, byte for byte.
    let (hosted_summary, argv) = self_hosted_summary(&native_summary);
    let raw_output = json_array_field(&hosted_summary, "output")
        .expect("self-hosted summary has no output array");
    let output = json_string_array(raw_output);
    assert_eq!(
        output,
        vec![native_summary.clone()],
        "the code produced by the pure-Englishmen compiler did not reproduce \
         the native summary on the pure-Englishmen VM ({argv})"
    );
    assert_eq!(
        compiled_script(&hosted_summary).as_deref(),
        Some(COMPILER),
        "full.enm did not compile the bootstrap compiler itself ({argv})"
    );

    let full_stats = stats_from(&hosted_summary, "self-hosted full.enm summary");
    assert_nonzero(full_stats, "self-hosted full.enm summary");
    assert_eq!(
        full_stats.ast_statements, compiler_statements,
        "pure parser disagrees with the Rust AST for {COMPILER}; native compiler \
         stats: instructions={compiler_instructions}/{compiler_instructions}, \
         encoded_bytes={compiler_image_len}"
    );

    let hosted_stats = stats_from(&output[0], "self-hosted output line");
    assert_nonzero(hosted_stats, "self-hosted output line");
    assert_eq!(
        hosted_stats, native_stats,
        "self-hosted and native statistics differ ({argv})"
    );
}
