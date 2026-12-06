//! Hardening checks for the independent C `.emb` v2 decoder.
//!
//! Every corrupt image must be rejected by `bootstrap-c/emrun` with a nonzero
//! exit status and a message on stderr. No case may crash the process or hang
//! it: the runner kills any child that outlives a short deadline.
//!
//! Both tests skip cleanly when `bootstrap-c/emrun` has not been built yet.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const EXPECTED: &str = r#"{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}"#;
const CASE_TIMEOUT: Duration = Duration::from_secs(10);
/// Emitting the compiler image through the Rust oracle takes ~30 s in a release
/// build but over 3 minutes in a debug build (the default for `cargo test`).
const ORACLE_TIMEOUT: Duration = Duration::from_secs(600);

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn emrun() -> Option<PathBuf> {
    let runtime = root().join("bootstrap-c").join("emrun");
    if runtime.is_file() {
        Some(runtime)
    } else {
        eprintln!(
            "SKIP malformed-emb: bootstrap-c/emrun is not built. \
             Run `make -C bootstrap-c` and rerun this test."
        );
        None
    }
}

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("em_malformed_emb_{label}_{}", std::process::id()));
    fs::create_dir_all(&dir).expect("could not create scratch directory");
    dir
}

fn isolated_env(dir: &Path) -> [(&'static str, String); 5] {
    [
        ("EM_HOME", dir.join("home").display().to_string()),
        (
            "EM_PROJECTS_DIR",
            dir.join("projects_unused").display().to_string(),
        ),
        ("EM_NO_UPDATE_CHECK", "1".to_string()),
        ("TMPDIR", dir.display().to_string()),
        ("EM_SELFTEST", "0".to_string()),
    ]
}

fn run_with_timeout(binary: &Path, args: &[&str], dir: &Path, timeout: Duration) -> Output {
    let mut child = Command::new(binary)
        .args(args)
        .current_dir(root())
        .envs(isolated_env(dir))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("failed to spawn {}: {e}", binary.display()));

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .expect("could not collect child output")
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("{} did not exit within {timeout:?}", binary.display());
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("could not poll {}: {e}", binary.display()),
        }
    }
}

/// Use the checked-in proof image when available; otherwise emit one with the
/// Rust oracle. `CARGO_BIN_EXE_em` avoids a nested `cargo` invocation holding
/// the build lock while this test is running.
fn valid_image(dir: &Path) -> PathBuf {
    let fixed = PathBuf::from("/tmp/opencode/bootstrap_compile.emb");
    if fixed.is_file() {
        return fixed;
    }
    let image = dir.join("bootstrap_compile.emb");
    let image_arg = image.to_str().expect("non-UTF-8 scratch path");
    let emitted = run_with_timeout(
        &PathBuf::from(env!("CARGO_BIN_EXE_em")),
        &[
            "run",
            "selfhost/full.enm",
            "selfhost/bootstrap_compile.enm",
            "--write-emb",
            image_arg,
            "--",
            "examples/hello.enm",
        ],
        dir,
        ORACLE_TIMEOUT,
    );
    assert!(
        emitted.status.success(),
        "Rust oracle could not emit a valid image: {}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    image
}

/* ------------------------------------------------------------------------- */
/* Locating mutation points in a valid image                                 */
/* ------------------------------------------------------------------------- */

#[derive(Default)]
struct Layout {
    const_count: Option<usize>,
    func_count: Option<usize>,
    code_count: Option<usize>,
    first_const_tag: Option<usize>,
    first_string_len: Option<usize>,
    first_string_payload: Option<(usize, usize)>,
    first_param_count: Option<usize>,
    nested_const_count: Option<usize>,
    first_instr: Option<usize>,
    name_instr: Option<(usize, usize)>, // instruction offset, operand field offset
    jump_instr: Option<(usize, usize)>,
    load_const_instr: Option<(usize, usize)>,
    closure_instr: Option<(usize, usize)>,
    rotate_instr: Option<(usize, usize)>,
    unconditional_jump: Option<(usize, usize)>,
}

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn u8(&mut self) -> Option<u8> {
        let value = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(value)
    }

    fn u32(&mut self) -> Option<u32> {
        let raw = self.bytes.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        if n > self.bytes.len().saturating_sub(self.pos) {
            return None;
        }
        self.pos += n;
        Some(())
    }

    fn string(&mut self, layout: &mut Layout) -> Option<()> {
        let len_off = self.pos;
        let len = self.u32()? as usize;
        if layout.first_string_len.is_none() {
            layout.first_string_len = Some(len_off);
        }
        let payload = self.pos;
        if layout.first_string_payload.is_none() && len > 0 {
            layout.first_string_payload = Some((payload, len));
        }
        self.skip(len)
    }
}

fn is_name_tag(tag: u8) -> bool {
    matches!(tag, 2..=8 | 14 | 15 | 38 | 41 | 52)
}

fn is_jump_tag(tag: u8) -> bool {
    matches!(tag, 31 | 32 | 33 | 34 | 36 | 38 | 54)
}

fn scan_chunk(cur: &mut Cursor<'_>, depth: usize, layout: &mut Layout) -> Option<()> {
    let count_off = cur.pos;
    let nconsts = cur.u32()?;
    if depth == 0 {
        layout.const_count = Some(count_off);
    } else if layout.nested_const_count.is_none() {
        layout.nested_const_count = Some(count_off);
    }
    for _ in 0..nconsts {
        let tag_pos = cur.pos;
        match cur.u8()? {
            0 => {
                cur.skip(8)?;
            }
            1 => {
                cur.string(layout)?;
            }
            2 => {
                cur.skip(1)?;
            }
            3 => {}
            _ => return None,
        }
        if layout.first_const_tag.is_none() {
            layout.first_const_tag = Some(tag_pos);
        }
    }

    let count_off = cur.pos;
    let nfuncs = cur.u32()?;
    if depth == 0 {
        layout.func_count = Some(count_off);
    }
    for _ in 0..nfuncs {
        cur.string(layout)?;
        let param_off = cur.pos;
        let nparams = cur.u32()?;
        if layout.first_param_count.is_none() {
            layout.first_param_count = Some(param_off);
        }
        for _ in 0..nparams {
            cur.string(layout)?;
        }
        scan_chunk(cur, depth + 1, layout)?;
    }

    let count_off = cur.pos;
    let ncode = cur.u32()?;
    if depth == 0 {
        layout.code_count = Some(count_off);
    }
    for _ in 0..ncode {
        let ins = cur.pos;
        let tag = cur.u8()?;
        cur.skip(16)?; // a, b, line, col
        let a = ins + 1;
        let b = ins + 5;

        if layout.first_instr.is_none() {
            layout.first_instr = Some(ins);
        }
        if tag == 0 && layout.load_const_instr.is_none() {
            layout.load_const_instr = Some((ins, a));
        }
        if tag == 13 && layout.closure_instr.is_none() {
            layout.closure_instr = Some((ins, a));
        }
        if tag == 51 && layout.rotate_instr.is_none() {
            layout.rotate_instr = Some((ins, a));
        }
        if is_name_tag(tag) && layout.name_instr.is_none() {
            // OP_CALL names its operand in `b`; other name ops use `a`.
            layout.name_instr = Some((ins, if tag == 14 { b } else { a }));
        }
        if is_jump_tag(tag) {
            let target = if tag == 38 { b } else { a };
            if layout.jump_instr.is_none() {
                layout.jump_instr = Some((ins, target));
            }
            if tag == 31 && layout.unconditional_jump.is_none() {
                layout.unconditional_jump = Some((ins, a));
            }
        }
    }
    Some(())
}

fn scan_layout(bytes: &[u8]) -> Option<Layout> {
    let mut cur = Cursor {
        bytes,
        pos: 6, // magic and version
    };
    let mut layout = Layout::default();
    scan_chunk(&mut cur, 0, &mut layout)?;
    Some(layout)
}

/* ------------------------------------------------------------------------- */
/* Corrupt image construction                                                */
/* ------------------------------------------------------------------------- */

fn patch(bytes: &mut [u8], offset: usize, raw: &[u8]) {
    assert!(
        offset <= bytes.len() && raw.len() <= bytes.len() - offset,
        "mutation at {offset} is outside the image"
    );
    bytes[offset..offset + raw.len()].copy_from_slice(raw);
}

fn patch_u32(bytes: &mut [u8], offset: usize, value: u32) {
    patch(bytes, offset, &value.to_le_bytes());
}

fn header() -> Vec<u8> {
    let mut out = b"EMBC".to_vec();
    out.extend_from_slice(&2u16.to_le_bytes());
    out
}

fn instruction(tag: u8, a: u32, b: u32, line: u32, col: u32) -> [u8; 17] {
    let mut out = [0u8; 17];
    out[0] = tag;
    out[1..5].copy_from_slice(&a.to_le_bytes());
    out[5..9].copy_from_slice(&b.to_le_bytes());
    out[9..13].copy_from_slice(&line.to_le_bytes());
    out[13..17].copy_from_slice(&col.to_le_bytes());
    out
}

fn minimal_image(code: &[u8]) -> Vec<u8> {
    let mut out = header();
    out.extend_from_slice(&0u32.to_le_bytes()); // constants
    out.extend_from_slice(&0u32.to_le_bytes()); // functions
    out.extend_from_slice(&((code.len() / 17) as u32).to_le_bytes());
    out.extend_from_slice(code);
    out
}

fn nested_chunk(out: &mut Vec<u8>, remaining_functions: usize) {
    out.extend_from_slice(&0u32.to_le_bytes()); // constants
    if remaining_functions > 0 {
        out.extend_from_slice(&1u32.to_le_bytes()); // one nested prototype
        out.extend_from_slice(&0u32.to_le_bytes()); // empty name
        out.extend_from_slice(&0u32.to_le_bytes()); // no parameters
        nested_chunk(out, remaining_functions - 1);
    } else {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // no instructions
}

fn build_cases(bytes: &[u8], layout: &Layout) -> Vec<(&'static str, Vec<u8>)> {
    let mut cases: Vec<(&'static str, Vec<u8>)> = Vec::new();
    let mut add = |name: &'static str, image: Vec<u8>| cases.push((name, image));

    add("empty-file", Vec::new());
    add("one-byte-header", b"E".to_vec());
    add("magic-only", b"EMBC".to_vec());
    add("version-truncated", b"EMBC\x02".to_vec());
    add("counts-truncated", header());

    let mut bad_magic = bytes.to_vec();
    patch(&mut bad_magic, 0, b"NOPE");
    add("bad-magic", bad_magic);

    let mut bad_version = bytes.to_vec();
    patch(&mut bad_version, 4, &3u16.to_le_bytes());
    add("bad-version", bad_version);

    let mut future_version = bytes.to_vec();
    patch(&mut future_version, 4, &0xffffu16.to_le_bytes());
    add("future-version", future_version);

    add("truncated-quarter", bytes[..bytes.len() / 4].to_vec());
    add("truncated-half", bytes[..bytes.len() / 2].to_vec());
    add("truncated-last-byte", bytes[..bytes.len() - 1].to_vec());

    if let Some(off) = layout.first_const_tag {
        let mut image = bytes.to_vec();
        patch(&mut image, off, &[0xff]);
        add("unknown-constant-tag", image);
    }
    if let Some(off) = layout.first_string_len {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, off, u32::MAX);
        add("bogus-string-length", image);

        let mut image = bytes.to_vec();
        patch_u32(&mut image, off, 0x7fff_ffff);
        add("huge-string-length", image);
    }
    if let Some((off, len)) = layout.first_string_payload {
        if len > 0 {
            let mut image = bytes.to_vec();
            patch(&mut image, off, &[0xff]);
            add("invalid-utf8-string", image);
        }
    }
    if let Some(off) = layout.const_count {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, off, u32::MAX);
        add("huge-constant-count", image);
    }
    if let Some(off) = layout.func_count {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, off, u32::MAX);
        add("huge-function-count", image);
    }
    if let Some(off) = layout.code_count {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, off, u32::MAX);
        add("huge-instruction-count", image);
    }
    if let Some(off) = layout.first_param_count {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, off, u32::MAX);
        add("huge-parameter-count", image);
    }
    if let Some(off) = layout.nested_const_count {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, off, u32::MAX);
        add("huge-nested-constant-count", image);
    }
    if let Some(off) = layout.first_instr {
        let mut image = bytes.to_vec();
        patch(&mut image, off, &[0xff]);
        add("unknown-opcode", image);

        add("truncated-instruction", bytes[..off + 3].to_vec());
    }
    if let Some((_, operand)) = layout.name_instr {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, operand, u32::MAX);
        add("name-index-out-of-range", image);
    }
    if let Some((_, operand)) = layout.jump_instr {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, operand, u32::MAX);
        add("jump-target-out-of-range", image);
    }
    if let Some((_, operand)) = layout.load_const_instr {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, operand, u32::MAX);
        add("constant-index-out-of-range", image);
    }
    if let Some((_, operand)) = layout.closure_instr {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, operand, u32::MAX);
        add("function-index-out-of-range", image);
    }
    if let Some((_, operand)) = layout.rotate_instr {
        let mut image = bytes.to_vec();
        patch_u32(&mut image, operand, 0xffff_ffff);
        add("rotate-count-out-of-range", image);
    }
    if layout.unconditional_jump.is_some() {
        // A one-instruction image whose only jump targets itself could hang
        // a decoder that does not reject no-progress loops.
        let loop_image = minimal_image(&instruction(31, 0, 0, 1, 1));
        add("self-jump", loop_image);
    }

    let mut deep = header();
    nested_chunk(&mut deep, 40);
    add("nested-too-deeply", deep);

    cases
}

fn assert_rejected(runtime: &Path, dir: &Path, name: &str, image: &[u8]) {
    let path = dir.join(format!("{name}.emb"));
    fs::write(&path, image).unwrap_or_else(|e| panic!("could not write {name}: {e}"));
    let path_arg = path.to_str().expect("non-UTF-8 scratch path");
    let output = run_with_timeout(runtime, &[path_arg], dir, CASE_TIMEOUT);

    #[cfg(unix)]
    assert!(
        output.status.code().is_some(),
        "case '{name}' crashed with {:?}",
        output.status
    );
    let code = output
        .status
        .code()
        .expect("case terminated without an exit status");
    assert_ne!(
        code,
        0,
        "case '{name}' was accepted as a valid image; stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.trim().is_empty(),
        "case '{name}' failed without an error message"
    );
    eprintln!("case '{name}': exit {code}: {}", stderr.trim());
}

#[test]
fn valid_image_still_runs_under_emrun() {
    let Some(runtime) = emrun() else {
        return;
    };
    let dir = scratch("valid");
    let image = valid_image(&dir);
    let image_arg = image.to_str().expect("non-UTF-8 scratch path");
    let output = run_with_timeout(
        &runtime,
        &[image_arg, "examples/hello.enm"],
        &dir,
        CASE_TIMEOUT,
    );
    assert!(
        output.status.success(),
        "emrun failed on the valid image: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "expected one output line, got {lines:?}");
    assert_eq!(lines[0], EXPECTED);
}

#[test]
fn malformed_images_are_rejected_without_crashing() {
    let Some(runtime) = emrun() else {
        return;
    };
    let dir = scratch("malformed");
    let image = valid_image(&dir);
    let bytes = fs::read(&image).expect("valid image is missing");
    let layout = scan_layout(&bytes).expect("valid image has an unexpected layout");

    assert!(layout.first_const_tag.is_some(), "no constant tag found");
    assert!(layout.first_string_len.is_some(), "no string length found");
    assert!(layout.first_param_count.is_some(), "no prototype found");
    assert!(layout.nested_const_count.is_some(), "no nested chunk found");
    assert!(layout.name_instr.is_some(), "no name instruction found");
    assert!(layout.jump_instr.is_some(), "no jump instruction found");
    assert!(layout.first_instr.is_some(), "no instruction found");

    let cases = build_cases(&bytes, &layout);
    assert!(
        cases.len() >= 20,
        "only {} malformed cases were generated",
        cases.len()
    );
    for (name, image) in cases {
        assert_rejected(&runtime, &dir, name, &image);
    }
}
