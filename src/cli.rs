use crate::abi;
use crate::appimage;
use crate::ast::{BinOp, Stmt};
use crate::bundle;
use crate::bytecode::{self, Chunk};
use crate::compiler;
use crate::config;
use crate::console;
use crate::error::{EmError, Span};
use crate::installer;
use crate::interpreter::Interpreter;
use crate::lexer::{tokenize, InterpPart, SpannedToken, Token};
use crate::modules;
use crate::packages;
use crate::parser::parse;
use crate::repl;
use crate::updater;
use crate::value::{Snapshot, Value};
use crate::vm::Vm;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn run() -> ExitCode {
    // A standalone build carries its program inside this executable. When one
    // is present it *is* the program, so it runs ahead of any command.
    if let Some(program) = bundle::embedded_program() {
        return finish(run_embedded(program));
    }

    let args: Vec<String> = std::env::args().skip(1).collect();

    // The automatic update check belongs to everyday use (REPL, running and
    // building programs). Update-related commands check by themselves, and
    // help output stays clean.
    let auto_check_due = !args.first().is_some_and(|arg| {
        matches!(
            arg.as_str(),
            "update"
                | "install"
                | "uninstall"
                | "repair"
                | "abi"
                | "--help"
                | "-h"
                | "--version"
                | "-v"
        )
    });
    if auto_check_due {
        updater::auto_check();
    }

    if args.is_empty() {
        if !installer::is_installed() {
            return cmd_install(&[]);
        }
        repl::run_repl();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "--help" | "-h" => {
            print_help();
            ExitCode::SUCCESS
        }
        "--version" | "-v" => {
            println!("Englishmen {VERSION}");
            ExitCode::SUCCESS
        }
        "new" => cmd_new(args.get(1).map(|s| s.as_str())),
        "add" => cmd_add(&args[1..]),
        "remove" => cmd_remove(&args[1..]),
        "uninstall" => cmd_uninstall(&args[1..]),
        "update" => cmd_update(&args[1..]),
        "repair" => cmd_repair(),
        // `em install` installs project dependencies inside a project; the
        // original toolchain installer stays available through its own flags
        // and outside a project directory.
        "install" => {
            let project_install = std::env::current_dir()
                .map(|dir| dir.join(packages::MANIFEST_FILE).exists())
                .unwrap_or(false)
                && !args[1..].iter().any(|arg| {
                    matches!(
                        arg.as_str(),
                        "-y" | "--yes"
                            | "--no-projects"
                            | "--projects"
                            | "--optional"
                            | "--no-optional"
                            | "--help"
                            | "-h"
                    )
                });
            if project_install {
                cmd_install_packages(&args[1..])
            } else {
                cmd_install(&args[1..])
            }
        }
        "build" => cmd_build(&args[1..]),
        "test" => cmd_test(&args[1..]),
        "check" => cmd_check(&args[1..]),
        "fmt" => cmd_fmt(&args[1..]),
        "eval" => cmd_eval(&args[1..]),
        "doc" => cmd_doc(&args[1..]),
        "abi" => cmd_abi(&args[1..]),
        "run" => match args.get(1) {
            Some(file) => finish(cmd_run_path(file, &args[2..])),
            None => {
                eprintln!("Error: 'em run' needs a file to run\n");
                print_help();
                ExitCode::FAILURE
            }
        },
        "run-fixed" => match args.get(1) {
            Some(file) => finish(cmd_run_fixed(Path::new(file), &args[2..])),
            None => {
                eprintln!("Error: 'em run-fixed' needs a .emb file to run\n");
                print_help();
                ExitCode::FAILURE
            }
        },
        other if other.ends_with(".em") => legacy_extension_notice(Path::new(other)),
        other if other.ends_with(".enm") || other.ends_with(".emb") => {
            finish(cmd_run_path(other, &args[1..]))
        }
        other => {
            eprintln!("Error: Unknown command or file '{other}'\n");
            print_help();
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!(
        r#"Englishmen

Usage:
    em <file.enm>             Compile and run a program
    em <file.emb>             Run compiled Englishmen bytecode
    em run <file>             Same as the two above
    em run-fixed <file.emb>   Run bytecode without consulting a source file
    em build [file.enm]       Compile to bytecode (defaults to the project main)
    em test [path]            Run test blocks discovered in .enm files
    em check <file.enm|dir>   Check syntax and compilation; write nothing
    em fmt <file.enm|dir>     Format source (--check verifies without writing)
    em eval "<source>"        Compile and run a one-line program
    em doc [topic]            Print the language quick reference, or the
                              functions of a module, type or 'builtins'
    em abi [--check|--version N]
                              Show the stable C ABI or check conformance
    em new [name]             Create a new project
    em add <name> [source]    Add a dependency to englishmen.emc
    em remove <name>          Remove a dependency from englishmen.emc
    em install [name...]      Install project dependencies into packages/
    em install [options]      Install or upgrade Englishmen
    em uninstall [options]    Remove Englishmen from this machine
    em update [options]       Check for and install Englishmen updates
    em repair                 Check and repair the installation
    em                        Start the REPL
    em --help
    em --version

Project dependencies:
    Dependencies are listed in the [dependencies] section of englishmen.emc.
    A value is a local path or a git URL (default: packages/<name>).
    'em install' writes englishmen.lock ([metadata] and [packages]) with
    lowercase-hex SHA-256 checksums of whole package directories.
    It never contacts a registry; git URLs use the git command when needed.

Install options:
    -y, --yes                 Accept defaults without prompting
    --no-projects             Do not create a projects folder
    --optional                Install optional packages (appimagetool, ~15 MB)
    --no-optional             Skip optional packages

Uninstall options:
    -y, --yes                 Remove without asking for confirmation
    --purge                   Also delete the projects folder
                              (projects are kept by default)

Update options:
    --check                   Check only; never downloads or installs
    --notifications on|off    Enable or disable automatic update notices

Test options:
    --filter <text>           Run only tests whose name contains <text>
    --help                    Show test-specific help

Check options:
    --help                    Show check-specific help

Format options:
    --check                   Report whether formatting would change the file;
                              exit nonzero when it would
    --help                    Show format-specific help

Eval options:
    --help                    Show eval-specific help

Run options:
    --interpret               Use the tree-walking interpreter instead of the
                              compiler and VM
    --time                    Print elapsed wall-clock time to stderr
    --write-emb <path>        Script flag used by self-hosting drivers to save
                              a loadable .emb image
    --                        Pass the remaining arguments to the script

Build options:
    -o, --out <file>          Where to write the compiled program
    --exe                     Build a standalone executable that runs without
                              Englishmen installed
    --appimage                Package the build as a portable Linux AppImage
                              (implies --exe; requires appimagetool)
    --emit asm                Print the disassembly instead of writing a file
    --emit ast                Print the parsed AST instead of writing a file
    --stats                   Print code statistics instead of writing a file
    --run                     Run the program after compiling it
"#
    );
}

/// Finish a program run, holding the window open if it was double-clicked.
/// Output and errors are already printed by this point, so the pause happens
/// whether the program succeeded or failed — a failure is the case where
/// reading the message matters most.
fn finish(code: ExitCode) -> ExitCode {
    console::pause_if_window_will_close();
    code
}

/// `.em` was the old source extension. Point people at the new one instead of
/// silently running a file that the current tooling no longer recognises.
fn legacy_extension_notice(path: &Path) -> ExitCode {
    eprintln!("Warning: Englishmen has switched from '.em' to '.enm' source files.");
    eprintln!(
        "         Rename '{}' to '{}' and try again.",
        path.display(),
        path.with_extension("enm").display()
    );
    ExitCode::FAILURE
}

/// Run the program bundled into this executable by `em build --exe`.
fn run_embedded(program: Result<Chunk, EmError>) -> ExitCode {
    let name = std::env::current_exe()
        .ok()
        .as_deref()
        .map(display_name)
        .unwrap_or_else(|| "program".to_string());

    let chunk = match program {
        Ok(chunk) => chunk,
        Err(e) => {
            eprintln!("{}", e.render(&name, ""));
            return ExitCode::FAILURE;
        }
    };

    let mut vm = Vm::new();
    if let Err(e) = vm.run(chunk) {
        eprintln!("{}", e.render(&name, ""));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Run an `.enm` source file or a pre-compiled `.emb` bytecode file.
/// `em run-fixed <file.emb>` is an explicit alias for running a bytecode image
/// directly, without consulting any source file. The normal `em <file.emb>`
/// and `em run <file.emb>` paths call the same runner.
fn cmd_run_fixed(path: &Path, rest: &[String]) -> ExitCode {
    let mut time = false;
    let mut script_args = false;
    for arg in rest {
        if script_args {
            continue;
        }
        match arg.as_str() {
            "--" => script_args = true,
            "--time" => time = true,
            bad if bad.starts_with('-') => {
                eprintln!("Error: Unknown option '{bad}'\n");
                print_help();
                return ExitCode::FAILURE;
            }
            _ => {}
        }
    }
    if path.extension().and_then(|e| e.to_str()) == Some("em") {
        return legacy_extension_notice(path);
    }
    cmd_run_bytecode(path, time, &program_args_from(rest))
}

/// Arguments after `--` (or after the CLI flags) become `host.args()` for a
/// bytecode image, exactly like `emrun <image.emb> [program args...]`.
fn program_args_from(rest: &[String]) -> Vec<String> {
    let mut args = Vec::new();
    let mut after_separator = false;
    for arg in rest {
        if after_separator {
            args.push(arg.clone());
            continue;
        }
        match arg.as_str() {
            "--" => after_separator = true,
            "--time" | "--interpret" | "--write-emb" => {}
            _ if arg.starts_with('-') => {}
            _ => args.push(arg.clone()),
        }
    }
    args
}

fn cmd_run_path(path: &str, rest: &[String]) -> ExitCode {
    let interpret = rest.iter().any(|a| a == "--interpret");
    let time = rest.iter().any(|a| a == "--time");
    // `--write-emb <path>` and `--` are script-level flags used by the
    // self-hosting drivers. Let them through for source files; the interpreter
    // builtin still sees the original argv.
    let script_flags = Path::new(path).extension().and_then(|e| e.to_str()) != Some("emb");
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--interpret" | "--time" => i += 1,
            "--write-emb" if script_flags => {
                if i + 1 >= rest.len() {
                    eprintln!("Error: '--write-emb' needs a file name\n");
                    return ExitCode::FAILURE;
                }
                i += 2;
            }
            "--" if script_flags => i += 1,
            bad if bad.starts_with('-') => {
                eprintln!("Error: Unknown option '{bad}'\n");
                print_help();
                return ExitCode::FAILURE;
            }
            _ => i += 1,
        }
    }

    let path = Path::new(path);
    if path.extension().and_then(|e| e.to_str()) == Some("em") {
        return legacy_extension_notice(path);
    }
    if path.extension().and_then(|e| e.to_str()) == Some("emb") {
        if interpret {
            eprintln!("Error: '--interpret' only applies to '.enm' source files");
            return ExitCode::FAILURE;
        }
        return cmd_run_bytecode(path, time, &program_args_from(rest));
    }
    cmd_run_file(path, interpret, time)
}

/// Print wall-clock timing only after a run has succeeded.
fn report_elapsed(start: Instant) {
    eprintln!(
        "Elapsed time: {:.3} ms (wall clock)",
        start.elapsed().as_secs_f64() * 1000.0
    );
}

/// Compile the file and run it on the VM, or walk the AST directly when the
/// interpreter backend was asked for.
fn cmd_run_file(path: &Path, interpret: bool, time: bool) -> ExitCode {
    let started = Instant::now();
    let (source, filename) = match read_source(path) {
        Some(pair) => pair,
        None => return ExitCode::FAILURE,
    };

    let program = match front_end(&source, &filename) {
        Ok(p) => p,
        Err(()) => return ExitCode::FAILURE,
    };

    if interpret {
        let mut interpreter = Interpreter::new();
        if let Err(e) = interpreter.run(&program) {
            eprintln!("{}", e.render(&filename, &source));
            return ExitCode::FAILURE;
        }
        if time {
            report_elapsed(started);
        }
        return ExitCode::SUCCESS;
    }

    let chunk = match compiler::compile(&program) {
        Ok(chunk) => chunk,
        Err(e) => {
            eprintln!("{}", e.render(&filename, &source));
            return ExitCode::FAILURE;
        }
    };

    let mut vm = Vm::new();
    if let Err(e) = vm.run(chunk) {
        eprintln!("{}", e.render(&filename, &source));
        return ExitCode::FAILURE;
    }
    if time {
        report_elapsed(started);
    }
    ExitCode::SUCCESS
}

fn cmd_run_bytecode(path: &Path, time: bool, script_args: &[String]) -> ExitCode {
    crate::modules::host::set_program_args(script_args.to_vec());
    let started = Instant::now();
    let filename = display_name(path);
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("Error: Could not read file '{}': {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let chunk = match bytecode::deserialize(&bytes) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e.render(&filename, ""));
            return ExitCode::FAILURE;
        }
    };
    let mut vm = Vm::new();
    if let Err(e) = vm.run(chunk) {
        // The source is not shipped with the bytecode, so errors carry the
        // recorded line and column but no source excerpt.
        eprintln!("{}", e.render(&filename, ""));
        return ExitCode::FAILURE;
    }
    if time {
        report_elapsed(started);
    }
    ExitCode::SUCCESS
}

/// `em build [file.enm] [-o out] [--emit asm|ast|ast-json] [--stats] [--exe] [--appimage] [--run]`
fn cmd_build(args: &[String]) -> ExitCode {
    let mut file: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut emit_asm = false;
    let mut emit_ast = false;
    let mut emit_ast_json = false;
    let mut stats = false;
    let mut standalone = false;
    let mut appimage = false;
    let mut run_after = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--out" => match args.get(i + 1) {
                Some(value) => {
                    out = Some(PathBuf::from(value));
                    i += 2;
                }
                None => {
                    eprintln!("Error: '{}' needs a file name", args[i]);
                    return ExitCode::FAILURE;
                }
            },
            "--emit" => match args.get(i + 1).map(|s| s.as_str()) {
                Some("asm") => {
                    emit_asm = true;
                    i += 2;
                }
                Some("ast") => {
                    emit_ast = true;
                    i += 2;
                }
                Some("ast-json") => {
                    emit_ast_json = true;
                    i += 2;
                }
                Some("bytecode") => i += 2,
                Some(other) => {
                    eprintln!(
                        "Error: Unknown emit format '{other}' (expected 'asm', 'ast', 'ast-json' or 'bytecode')"
                    );
                    return ExitCode::FAILURE;
                }
                None => {
                    eprintln!(
                        "Error: '--emit' needs a format ('asm', 'ast', 'ast-json' or 'bytecode')"
                    );
                    return ExitCode::FAILURE;
                }
            },
            "--stats" => {
                stats = true;
                i += 1;
            }
            "--exe" | "--standalone" => {
                standalone = true;
                i += 1;
            }
            "--appimage" => {
                appimage = true;
                i += 1;
            }
            "--run" => {
                run_after = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                eprintln!("Error: Unknown build option '{other}'\n");
                print_help();
                return ExitCode::FAILURE;
            }
            other => {
                if file.is_some() {
                    eprintln!("Error: 'em build' takes at most one source file");
                    return ExitCode::FAILURE;
                }
                file = Some(other.to_string());
                i += 1;
            }
        }
    }

    // The inspection modes all return before a file is written, and `--run`
    // needs the compiled program, so none of them can be combined. Reject the
    // combinations explicitly rather than letting whichever check comes first
    // silently win.
    let inspection_modes: [(&str, bool); 4] = [
        ("--emit asm", emit_asm),
        ("--emit ast", emit_ast),
        ("--emit ast-json", emit_ast_json),
        ("--stats", stats),
    ];
    let chosen: Vec<&str> = inspection_modes
        .iter()
        .filter_map(|(name, enabled)| enabled.then_some(*name))
        .collect();
    if chosen.len() > 1 {
        eprintln!(
            "Error: {} cannot be combined; choose one build mode",
            chosen.join(" with ")
        );
        return ExitCode::FAILURE;
    }
    if let Some(mode) = chosen.first() {
        if run_after {
            eprintln!("Error: '{mode}' cannot be combined with '--run'");
            return ExitCode::FAILURE;
        }
        if standalone || appimage {
            eprintln!("Error: '{mode}' cannot be combined with '--exe' or '--appimage'");
            return ExitCode::FAILURE;
        }
    }

    if appimage {
        if !cfg!(target_os = "linux") {
            eprintln!("Error: '--appimage' builds Linux AppImages and is only available on Linux");
            return ExitCode::FAILURE;
        }
        // An AppImage wraps the standalone binary, so ask for one.
        standalone = true;
    }

    let source_path = match file {
        Some(f) => PathBuf::from(f),
        None => match project_main() {
            Some(p) => p,
            None => {
                eprintln!("Error: No source file given and no project found here.");
                eprintln!();
                eprintln!("Run 'em build <file.enm>', or run 'em build' in a project directory");
                eprintln!("containing an 'englishmen.emc' with a 'main' entry.");
                return ExitCode::FAILURE;
            }
        },
    };

    if source_path.extension().and_then(|e| e.to_str()) == Some("em") {
        return legacy_extension_notice(&source_path);
    }

    let (source, filename) = match read_source(&source_path) {
        Some(pair) => pair,
        None => return ExitCode::FAILURE,
    };
    let program = match front_end(&source, &filename) {
        Ok(p) => p,
        Err(()) => return ExitCode::FAILURE,
    };
    if emit_ast {
        // Debug formatting is intentionally the whole output: it is the
        // unmodified AST, and nothing at all is written to disk.
        println!("{program:#?}");
        return ExitCode::SUCCESS;
    }
    if emit_ast_json {
        // The self-hosted compiler emits the same canonical JSON: object keys
        // are sorted by BTreeMap in both the Rust and Englishmen serializers.
        let text = match crate::ast_json::to_json_string(&program) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("Error: Could not encode AST JSON: {error}");
                return ExitCode::FAILURE;
            }
        };
        println!("{text}");
        return ExitCode::SUCCESS;
    }
    let chunk = match compiler::compile(&program) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e.render(&filename, &source));
            return ExitCode::FAILURE;
        }
    };

    if stats {
        println!("Statistics for {filename}");
        println!("  constants: {}", count_constants(&chunk));
        println!("  instructions: {}", count_instructions(&chunk));
        println!("  functions: {}", count_functions(&chunk));
        return ExitCode::SUCCESS;
    }

    if emit_asm {
        print!("{}", bytecode::disassemble(&chunk, &filename));
        return ExitCode::SUCCESS;
    }

    let instructions = count_instructions(&chunk);
    let out_path = out.unwrap_or_else(|| {
        if appimage {
            appimage::default_output_path(&source_path)
        } else if standalone {
            bundle::default_output_path(&source_path)
        } else {
            source_path.with_extension("emb")
        }
    });

    if appimage {
        if out_path == source_path {
            eprintln!(
                "Error: The AppImage build would overwrite '{}'",
                source_path.display()
            );
            eprintln!("Pass '-o <name>.AppImage' to choose a different output file.");
            return ExitCode::FAILURE;
        }
        let stem = source_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "program".to_string());
        let size = match appimage::create(&chunk, &stem, &out_path) {
            Ok(size) => size,
            Err(e) => {
                eprintln!("{}", e.render(&filename, &source));
                return ExitCode::FAILURE;
            }
        };
        println!(
            "Compiled {} -> {} ({instructions} instructions, {size} bytes, portable Linux AppImage)",
            source_path.display(),
            out_path.display(),
        );
    } else if standalone {
        // Refuse to write over the source: `em build --exe main` with a
        // missing extension would otherwise destroy the program.
        if out_path == source_path {
            eprintln!(
                "Error: The standalone build would overwrite '{}'",
                source_path.display()
            );
            eprintln!("Pass '-o <name>' to choose a different output file.");
            return ExitCode::FAILURE;
        }
        let size = match bundle::create(&chunk, &out_path) {
            Ok(size) => size,
            Err(e) => {
                eprintln!("{}", e.render(&filename, &source));
                return ExitCode::FAILURE;
            }
        };
        println!(
            "Compiled {} -> {} ({instructions} instructions, {size} bytes, runs on its own)",
            source_path.display(),
            out_path.display(),
        );
    } else {
        let bytes = bytecode::serialize(&chunk);
        if let Err(e) = std::fs::write(&out_path, &bytes) {
            eprintln!("Error: Could not write '{}': {e}", out_path.display());
            return ExitCode::FAILURE;
        }
        println!(
            "Compiled {} -> {} ({instructions} instructions, {} bytes)",
            source_path.display(),
            out_path.display(),
            bytes.len()
        );
    }

    if run_after {
        let mut vm = Vm::new();
        if let Err(e) = vm.run(chunk) {
            eprintln!("{}", e.render(&filename, &source));
            return ExitCode::FAILURE;
        }
    }

    ExitCode::SUCCESS
}

// ---------------------------------------------------------------------------
// em test
// ---------------------------------------------------------------------------

fn print_test_help() {
    println!(
        r#"Englishmen built-in test runner

    em test [path]                 Run 'test "name" ... end' blocks
    em test [path] --filter <text> Run only tests whose name contains <text>
    em test --help                 Show this help

'path' defaults to the current directory. A directory is searched for .enm
files in that directory only; a single .enm file may also be named directly.
Normal runs skip test blocks. Results use TAP-like output on stdout:
'TAP version 13', one 'ok'/'not ok' line per test, '1..<total>', and pass/fail
counts. The exit code is 0 when every test passes, 1 for failing tests, and 2
for usage or IO errors.
"#
    );
}

/// The .enm files a test run considers: every .enm directly inside a directory,
/// or the one explicitly named .enm file.
fn test_files(path: &Path) -> Result<Vec<PathBuf>, String> {
    let metadata =
        std::fs::metadata(path).map_err(|e| format!("Could not read '{}': {e}", path.display()))?;
    if metadata.is_file() {
        if path.extension().and_then(|e| e.to_str()) != Some("enm") {
            return Err(format!("'{}' is not a .enm file", path.display()));
        }
        return Ok(vec![path.to_path_buf()]);
    }
    if !metadata.is_dir() {
        return Err(format!("'{}' is not a file or directory", path.display()));
    }
    let mut files = Vec::new();
    let entries =
        std::fs::read_dir(path).map_err(|e| format!("Could not list '{}': {e}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not read '{}': {e}", path.display()))?;
        let file = entry.path();
        if file.is_file() && file.extension().and_then(|e| e.to_str()) == Some("enm") {
            files.push(file);
        }
    }
    files.sort();
    Ok(files)
}

fn has_test_block(source: &str) -> bool {
    match tokenize(source) {
        Ok(tokens) => tokens.iter().any(|t| matches!(t.token, Token::Test)),
        Err(_) => false,
    }
}

/// Keep each TAP result on a single line. For an `assert` failure the runner
/// reports the message argument (or `assertion failed` when none was given);
/// other runtime errors report their message as-is.
fn tap_error(error: &EmError) -> String {
    let text = match error.message.strip_prefix("Assertion failed: ") {
        Some(message) => message.to_string(),
        None => error.message.clone(),
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        "assertion failed".to_string()
    } else {
        text
    }
}

/// `em test [path] [--filter <substring>]` — run `test` blocks and print TAP.
fn cmd_test(args: &[String]) -> ExitCode {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        print_test_help();
        return ExitCode::SUCCESS;
    }

    let mut path: Option<&str> = None;
    let mut filter: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--filter" => match args.get(i + 1) {
                Some(value) => {
                    filter = Some(value.as_str());
                    i += 2;
                }
                None => {
                    eprintln!("Error: '--filter' needs a substring\n");
                    print_test_help();
                    return ExitCode::from(2);
                }
            },
            arg if arg.starts_with("--filter=") => {
                filter = Some(&arg["--filter=".len()..]);
                i += 1;
            }
            arg if arg.starts_with('-') => {
                eprintln!("Error: Unknown test option '{arg}'\n");
                print_test_help();
                return ExitCode::from(2);
            }
            arg => {
                if path.is_some() {
                    eprintln!("Error: 'em test' takes at most one path");
                    return ExitCode::from(2);
                }
                path = Some(arg);
                i += 1;
            }
        }
    }

    let root = Path::new(path.unwrap_or("."));
    let is_dir = root.is_dir();
    let files = match test_files(root) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("Error: {error}");
            return ExitCode::from(2);
        }
    };

    println!("TAP version 13");
    let mut number = 0usize;
    let mut passed = 0usize;
    let mut failed = 0usize;

    for file in files {
        let (source, filename) = match read_source(&file) {
            Some(pair) => pair,
            None => return ExitCode::from(2),
        };
        // In a directory scan, only files with a `test` keyword take part;
        // ordinary programs in the same folder are left alone. An explicitly
        // named file always takes part.
        if is_dir && !has_test_block(&source) {
            continue;
        }
        let program = match front_end(&source, &filename) {
            Ok(program) => program,
            Err(()) => {
                number += 1;
                failed += 1;
                println!("not ok {number} - {filename} # could not parse test file");
                continue;
            }
        };

        // Top-level statements (imports, helpers, shared values) are the test
        // fixture. They run once; every test body then gets a snapshot of the
        // resulting globals so tests cannot leak state into each other.
        let mut setup = Vec::new();
        let mut tests = Vec::new();
        for stmt in program {
            match stmt {
                Stmt::Test(name, body, _) => tests.push((name, body)),
                other => setup.push(other),
            }
        }

        let setup_chunk = match compiler::compile(&setup) {
            Ok(chunk) => chunk,
            Err(e) => {
                number += 1;
                failed += 1;
                println!("not ok {number} - {filename} # {}", tap_error(&e));
                continue;
            }
        };
        let mut fixture = Vm::new();
        if let Err(e) = fixture.run(setup_chunk) {
            number += 1;
            failed += 1;
            println!("not ok {number} - {filename} # {}", tap_error(&e));
            continue;
        }

        for (name, body) in tests {
            if filter.is_some_and(|text| !name.contains(text)) {
                continue;
            }
            number += 1;
            let chunk = match compiler::compile(&body) {
                Ok(chunk) => chunk,
                Err(e) => {
                    failed += 1;
                    println!("not ok {number} - {name} # {}", tap_error(&e));
                    continue;
                }
            };
            let mut snapshot = Snapshot::new();
            let mut vm = Vm::with_globals(fixture.globals.snapshot(&mut snapshot));
            match vm.run(chunk) {
                Ok(()) => {
                    passed += 1;
                    println!("ok {number} - {name}");
                }
                Err(e) => {
                    failed += 1;
                    println!("not ok {number} - {name} # {}", tap_error(&e));
                }
            }
        }
    }

    println!("1..{number}");
    println!("# pass {passed}");
    println!("# fail {failed}");
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Instructions in a chunk and in every function nested inside it.
fn count_instructions(chunk: &Chunk) -> usize {
    chunk.code.len()
        + chunk
            .functions
            .iter()
            .map(|f| count_instructions(&f.chunk))
            .sum::<usize>()
}

/// Constants in a chunk and in every nested function, including names.
fn count_constants(chunk: &Chunk) -> usize {
    chunk.constants.len()
        + chunk
            .functions
            .iter()
            .map(|f| count_constants(&f.chunk))
            .sum::<usize>()
}

/// Function prototypes, counting nested functions too.
fn count_functions(chunk: &Chunk) -> usize {
    chunk.functions.len()
        + chunk
            .functions
            .iter()
            .map(|f| count_functions(&f.chunk))
            .sum::<usize>()
}

/// The `main` entry of an `englishmen.emc` in the current directory, if any.
fn project_main() -> Option<PathBuf> {
    let dir = std::env::current_dir().ok()?;
    let config = config::EmConfig::load(&dir.join("englishmen.emc")).ok()?;
    let path = dir.join(config.main_file().unwrap_or("main.enm"));
    path.exists().then_some(path)
}

fn read_source(path: &Path) -> Option<(String, String)> {
    match std::fs::read_to_string(path) {
        Ok(source) => Some((source, display_name(path))),
        Err(e) => {
            eprintln!("Error: Could not read file '{}': {e}", path.display());
            None
        }
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// Lex and parse, reporting any error against the source.
fn front_end(source: &str, filename: &str) -> Result<Vec<Stmt>, ()> {
    let report = |e: EmError| eprintln!("{}", e.render(filename, source));
    let tokens = tokenize(source).map_err(report)?;
    parse(tokens).map_err(report)
}

// ---------------------------------------------------------------------------
// em check / em fmt / em eval / em doc
// ---------------------------------------------------------------------------

fn print_check_help() {
    println!(
        r#"Englishmen syntax checker

    em check <file.enm>       Lex, parse and compile the file without writing
    em check <dir> [more...]  Check every .enm file under the directories and
                              files named (recursively)
    em check --help           Show this help

'em check' reports syntax and compilation errors but never creates or changes
any files. On success it prints a short summary of the checked program.
"#
    );
}

/// `em check <file.enm>` — validate a source file without producing output.
fn cmd_check(args: &[String]) -> ExitCode {
    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        print_check_help();
        return ExitCode::SUCCESS;
    }

    let mut targets: Vec<&str> = Vec::new();
    for arg in args {
        if arg.starts_with('-') {
            eprintln!("Error: Unknown check option '{arg}'\n");
            print_check_help();
            return ExitCode::FAILURE;
        }
        targets.push(arg);
    }
    if targets.is_empty() {
        eprintln!("Error: 'em check' needs a file to check\n");
        print_check_help();
        return ExitCode::FAILURE;
    }
    if let [single] = targets.as_slice() {
        let path = Path::new(single);
        if path.extension().and_then(|e| e.to_str()) == Some("em") {
            return legacy_extension_notice(path);
        }
    }
    let files = match source_files(&targets) {
        Ok(files) => files,
        Err(message) => {
            eprintln!("Error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let qualify = files.len() > 1;
    let failed = files
        .iter()
        .filter(|path| !check_one(path, qualify))
        .count();
    if files.len() > 1 {
        println!(
            "Checked {} files: {} OK, {} with errors",
            files.len(),
            files.len() - failed,
            failed
        );
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Check one source file, printing its result. Returns whether it is clean.
fn check_one(path: &Path, qualify: bool) -> bool {
    let Some((source, _)) = read_source(path) else {
        return false;
    };
    let filename = source_label(path, qualify);
    let Ok(program) = front_end(&source, &filename) else {
        return false;
    };
    let chunk = match compiler::compile(&program) {
        Ok(chunk) => chunk,
        Err(e) => {
            eprintln!("{}", e.render(&filename, &source));
            return false;
        }
    };
    println!(
        "Checked {filename}: OK ({} statements, {} instructions)",
        program.len(),
        count_instructions(&chunk)
    );
    true
}

/// The name `em check`/`em fmt` show for a file: just the file name for a
/// single file, or the path as found when several files are processed (so
/// files with the same name in different folders can be told apart).
fn source_label(path: &Path, qualify: bool) -> String {
    if qualify {
        path.display().to_string()
    } else {
        display_name(path)
    }
}

/// Expand command-line targets into `.enm` files. A directory is searched
/// recursively (sorted, skipping hidden folders, `target` and installed
/// `em_modules`); a file is taken as named.
fn source_files(targets: &[&str]) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for target in targets {
        let path = Path::new(target);
        if path.is_dir() {
            let before = files.len();
            collect_enm_files(path, &mut files)?;
            if files.len() == before {
                return Err(format!("No .enm files found in '{}'", path.display()));
            }
        } else {
            files.push(path.to_path_buf());
        }
    }
    Ok(files)
}

fn collect_enm_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("Could not list '{}': {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if name.starts_with('.') || name == "target" || name == "em_modules" {
                continue;
            }
            collect_enm_files(&path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("enm") {
            out.push(path);
        }
    }
    Ok(())
}

fn print_fmt_help() {
    println!(
        r#"Englishmen source formatter

    em fmt <file.enm>         Format the file in place
    em fmt <file.enm> --check Report whether formatting would change the file
    em fmt <dir> [more...]    Format every .enm file under the directories
                              and files named (recursively; hidden folders,
                              target and em_modules are skipped)
    em fmt --help             Show this help

Formatting is deterministic: blocks are indented with four spaces, operators
are spaced consistently, and comments are preserved. With --check nothing is
written; the command exits nonzero when the file is not formatted.
"#
    );
}

/// `em fmt <file.enm|dir>... [--check]` — deterministic source formatting.
fn cmd_fmt(args: &[String]) -> ExitCode {
    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        print_fmt_help();
        return ExitCode::SUCCESS;
    }

    let mut check_only = false;
    let mut targets: Vec<&str> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--check" => check_only = true,
            other if other.starts_with('-') => {
                eprintln!("Error: Unknown format option '{other}'\n");
                print_fmt_help();
                return ExitCode::FAILURE;
            }
            other => targets.push(other),
        }
    }
    if targets.is_empty() {
        eprintln!("Error: 'em fmt' needs a file to format\n");
        print_fmt_help();
        return ExitCode::FAILURE;
    }
    if let [single] = targets.as_slice() {
        let path = Path::new(single);
        if path.extension().and_then(|e| e.to_str()) == Some("em") {
            return legacy_extension_notice(path);
        }
    }
    let files = match source_files(&targets) {
        Ok(files) => files,
        Err(message) => {
            eprintln!("Error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let mut failed = 0;
    let mut changed = 0;
    let qualify = files.len() > 1;
    for path in &files {
        match fmt_one(path, check_only, qualify) {
            Some(true) => changed += 1,
            Some(false) => {}
            None => failed += 1,
        }
    }
    if files.len() > 1 {
        let verb = if check_only {
            "need formatting"
        } else {
            "formatted"
        };
        println!(
            "{} files: {changed} {verb}, {} unchanged{}",
            files.len(),
            files.len() - changed - failed,
            if failed > 0 {
                format!(", {failed} with errors")
            } else {
                String::new()
            }
        );
    }
    if failed > 0 || (check_only && changed > 0) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Format (or, with `check_only`, inspect) one file. Returns `Some(true)` when
/// it needed formatting, `Some(false)` when it was already formatted and
/// `None` when it could not be read, parsed or written.
fn fmt_one(path: &Path, check_only: bool, qualify: bool) -> Option<bool> {
    let (source, _) = read_source(path)?;
    let filename = source_label(path, qualify);
    // Never "format" broken source: a half-written program must stay as the
    // user wrote it so the diagnostic points at their text, not our rewrite.
    front_end(&source, &filename).ok()?;
    let formatted = match format_source(&source) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("{}", e.render(&filename, &source));
            return None;
        }
    };

    if formatted == source {
        println!("{filename} is already formatted");
        return Some(false);
    }
    if check_only {
        println!("{filename} is not formatted");
        return Some(true);
    }
    if let Err(e) = std::fs::write(path, &formatted) {
        eprintln!("Error: Could not write '{}': {e}", path.display());
        return None;
    }
    println!("Formatted {filename}");
    Some(true)
}

fn print_eval_help() {
    println!(
        r#"Englishmen one-liner runner

    em eval "<source>"       Compile and run a single line of source
    em eval --help           Show this help

The source is compiled and executed exactly like a '.enm' file; errors are
reported against the name '<eval>'. Extra arguments are joined with spaces.
When the source ends with a bare expression, its value is printed:
'em eval 2 + 3' prints 5. Calls that return null print nothing.
"#
    );
}

/// `em eval "<source>"` — compile and run source supplied on the command line.
fn cmd_eval(args: &[String]) -> ExitCode {
    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        print_eval_help();
        return ExitCode::SUCCESS;
    }
    if args.is_empty() {
        eprintln!("Error: 'em eval' needs source to run\n");
        print_eval_help();
        return ExitCode::FAILURE;
    }
    let source = args.join(" ");
    let filename = "<eval>";
    let mut program = match front_end(&source, filename) {
        Ok(p) => p,
        Err(()) => return ExitCode::FAILURE,
    };
    // `em eval '1 + 2'` shows 3: a trailing bare expression is printed, the
    // same way the REPL shows it. `say(...)` and null results print nothing.
    let echo = crate::repl::capture_trailing_expression(&mut program);
    let chunk = match compiler::compile(&program) {
        Ok(chunk) => chunk,
        Err(e) => {
            eprintln!("{}", e.render(filename, &source));
            return ExitCode::FAILURE;
        }
    };
    let mut vm = Vm::new();
    if let Err(e) = vm.run(chunk) {
        eprintln!("{}", e.render(filename, &source));
        return ExitCode::FAILURE;
    }
    if echo {
        if let Some(value) = crate::repl::take_echo_value(&vm) {
            println!("{}", value.display());
        }
    }
    ExitCode::SUCCESS
}

/// A built-in language reference, kept in the binary so `em doc` works
/// without an installation, a project, or a network connection.
const LANGUAGE_DOC: &str = r#"Englishmen quick reference

Keywords
    if / else / end          Conditional branches
    while / break / continue Conditional loops and loop control
    repeat <count> ... end   Counted loop
    for <name> in <list> ... end
                             Loop over array items, string characters or
                             object keys
    function ... end         Function definition
    return [value]           Return from a function
    import <module>          Load a standard module
    and / or / not           Boolean operators (also &&, ||, !)
    true / false / null      Literal values

Statement forms
    name = expression                     Assignment creates a variable
    object.property = expression          Dot notation / objects
    array[index] = expression             Indexed assignment
    x += 1 / x -= 1 / x++ / x--           In-place updates
    function add(a, b)                    Function definition
        return a + b
    end
    if age >= 18                          Condition (else if / else supported)
        say("Adult")
    end
    while n < 10                          Condition loop
        n += 1
        if n == 3
            continue
        end
        if n == 8
            break
        end
    end
    repeat 3                              Counted loop
        say("Hello")
    end
    for name in people                    Iterate an array
        say(name)
    end
    try                                   Catch a raised or runtime error
        raise error("boom", "E400")
    catch err
        say(err.message)
    end

Builtins
    say(value, ...)          Print values to stdout, separated by spaces
    error(message, code?)    Build an error value for `raise`
    isError(value)           True when a value is an error
    value.length()           Length of a string or array
    array.add(value)         Append an item
    array.remove(value)      Remove the first matching item
    "a{n}b"                  String interpolation
    84 global builtins       Conversions, collections, strings, math, files, JSON

Methods
    array (39)               add, push, map, filter, reduce, sortBy, ...
    object (13)              keys, values, pick, omit, entries, ...
    string (29)              upper, lower, swapCase, isBlank, truncate, ...
    number (17)              isEven, toFixed, toOctal, toDegrees, ...
    boolean (7)              toggle, toString, and, or, xor, implies, nand

Standard modules (import <name> first)
    math    sqrt, pow, sin/cos/tan, round, gcd, isPrime, pi, e
    time    now, sleep, format, iso, isoUtc, millis, elapsed
    qrc     make(text, path) — write a QR code PNG
    cowsay  say(text) — ASCII-art speech
    string  upper, lower, trim, pad, split, join, predicates
    json    encode, decode, pretty, isValid, get, set
    fs      read, write, append, exists, list, mkdir, remove, copy, move,
            metadata, size
    os      name, arch, platform, args, env, cwd, tempDir, homeDir, pid, version
    random  float, int, choice, sample, shuffle, seed, uuid
    collections
            sorted, range, sum, zip, chunk, get, set
    gfx     canvas(w, h) with set/get/clear/text/save
    text    words, title, snake, kebab, camel, pascal, slug, indent, dedent,
            isPalindrome, levenshtein
    bytes   fromString, toString, of, length, get, set, concat, slice, copy,
            fromHex, toHex, u8/u16/u32/u64, i16/i32/i64, f64, read, write
    emb     encode, write, encodeOp, magic, version — write .emb bytecode
    project parse, load, get, section, name, version, main, default, write
            — read and write .emc manifests
    path    join, dirname, basename, extname — lexical path helpers
    regex   test, match, replace — small built-in regular-expression engine
    process args, env, exit, spawn — command line, environment, child processes
    net     httpGet, httpPost — minimal HTTP/1.1 client over TcpStream
    crypto  sha256, randomBytes, uuid — hashing and OS-backed entropy

Comments
    $- single-line comment -$
    $- multi-line
       comment -$

Numbers, strings, booleans, arrays and objects are the value types. Operators:
+ - * / % ** // (or div), == != > < >= <=, and/or/not/&&/||/!,
& | ^ ~ << >>, ?: (ternary), ?? (null coalescing),
+= -= *= /= %= **= //= &= |= ^= <<= >>= ++ --.
Run 'em --help' for CLI commands.
"#;

fn cmd_doc(args: &[String]) -> ExitCode {
    if args.iter().any(|a| matches!(a.as_str(), "--help" | "-h")) {
        print_doc_help();
        return ExitCode::SUCCESS;
    }
    if let Some(option) = args.iter().find(|a| a.starts_with('-')) {
        eprintln!("Error: Unknown doc option '{option}'\n");
        print_doc_help();
        return ExitCode::FAILURE;
    }
    match args {
        [] => {
            println!("{}", LANGUAGE_DOC.trim_end());
            ExitCode::SUCCESS
        }
        [topic] => match doc_topic_lines(topic) {
            Some(lines) => {
                for line in lines {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("Error: No documentation for '{topic}'\n");
                let mut topics: Vec<&str> =
                    vec!["builtins", "array", "string", "object", "number", "boolean"];
                topics.extend(modules::STD_MODULES.iter().copied());
                if let Some(hint) = crate::error::suggest_closest(topic, topics.iter()) {
                    eprintln!("Did you mean 'em doc {hint}'?\n");
                }
                print_doc_help();
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("Error: 'em doc' takes at most one topic\n");
            print_doc_help();
            ExitCode::FAILURE
        }
    }
}

fn print_doc_help() {
    let mut modules_list: Vec<&str> = modules::STD_MODULES.to_vec();
    modules_list.sort_unstable();
    println!(
        "Englishmen documentation

    em doc                    Print the language quick reference
    em doc builtins           List every global builtin function
    em doc <type>             List the methods of array, string, object,
                              number or boolean values
    em doc <module>           List a standard module's functions and values

Modules: {}",
        modules_list.join(", ")
    );
}

/// The lines `em doc <topic>` prints, or `None` for an unknown topic.
fn doc_topic_lines(topic: &str) -> Option<Vec<String>> {
    if topic == "builtins" {
        let mut names: Vec<String> = crate::builtins::globals().into_keys().collect();
        names.sort();
        let mut lines = vec![format!("Global builtins ({}):", names.len())];
        lines.extend(wrap_names(&names));
        return Some(lines);
    }
    if let Some(methods) = crate::runtime::method_names(topic) {
        let kind = if topic == "bool" { "boolean" } else { topic };
        let mut lines = vec![format!("{kind} methods ({}):", methods.len())];
        let names: Vec<String> = methods.iter().map(|m| m.to_string()).collect();
        lines.extend(wrap_names(&names));
        return Some(lines);
    }
    if !modules::STD_MODULES.contains(&topic) {
        return None;
    }
    let Some(Value::Object(fields)) = modules::load_module(topic) else {
        return None;
    };
    let fields = fields.borrow();
    let mut functions = Vec::new();
    let mut values = Vec::new();
    for (name, value) in fields.iter() {
        match value {
            Value::Native(_) | Value::Function(_) | Value::Compiled(_) | Value::BoundMethod(_) => {
                functions.push(name.clone())
            }
            other => values.push(format!("    {topic}.{name} = {}", other.debug_display())),
        }
    }
    let mut lines = vec![format!("Module '{topic}' (import {topic})")];
    if !functions.is_empty() {
        lines.push(String::new());
        lines.push(format!("Functions ({}):", functions.len()));
        lines.extend(wrap_names(&functions));
    }
    if !values.is_empty() {
        lines.push(String::new());
        lines.push(format!("Values ({}):", values.len()));
        lines.extend(values);
    }
    Some(lines)
}

/// Lay names out as comma-separated lines of at most ~76 columns.
fn wrap_names(names: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::from("   ");
    for (index, name) in names.iter().enumerate() {
        let piece = if index + 1 < names.len() {
            format!(" {name},")
        } else {
            format!(" {name}")
        };
        if current.len() + piece.len() > 78 && current.trim().len() > 0 {
            lines.push(current);
            current = String::from("   ");
        }
        current.push_str(&piece);
    }
    if !current.trim().is_empty() {
        lines.push(current);
    }
    lines
}

/// `em abi` reports the stable C ABI implemented by this core and checks that
/// the built-in `host` module still matches the frozen key set.  It is the Rust
/// counterpart of the C conformance test and needs no installation or project.
fn cmd_abi(args: &[String]) -> ExitCode {
    let mut check = false;
    let mut version: Option<u32> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => check = true,
            "--version" => match args.get(i + 1).and_then(|v| v.parse::<u32>().ok()) {
                Some(value) => {
                    version = Some(value);
                    i += 1;
                }
                None => {
                    eprintln!("Error: 'em abi --version' needs an integer version\n");
                    return ExitCode::FAILURE;
                }
            },
            "--help" | "-h" => {
                println!("    em abi [--check|--version N]");
                return ExitCode::SUCCESS;
            }
            bad => {
                eprintln!("Error: Unknown abi option '{bad}'\n");
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }

    if let Some(requested) = version {
        match abi::negotiate(requested)
            .and_then(|_| abi::negotiate_module(abi::EM_HOST_MODULE_NAME, abi::EM_HOST_ABI_VERSION))
        {
            Ok(result) => {
                println!(
                    "requested {requested}; negotiated C ABI v{} with module '{}' v{}",
                    result.abi,
                    abi::EM_HOST_MODULE_NAME,
                    result.module
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Error: {error}");
                ExitCode::FAILURE
            }
        }
    } else {
        println!("core: Englishmen C ABI v{}", abi::ABI_VERSION);
        println!("{}", abi::description());
        println!(
            "native host modules: {}",
            crate::modules::HOST_MODULES.join(", ")
        );
        let module = crate::modules::host::module();
        let report = abi::conformance_report(&module);
        println!("{}", report.summary());
        if check && !report.is_conforming() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}

// ---------------------------------------------------------------------------
// Deterministic source formatter used by `em fmt`.
// ---------------------------------------------------------------------------

/// A comment lifted out of the source so the lexer can tokenise the rest.
/// Comments are later put back on their own line, at the end of a line, or
/// (for comments inside a string interpolation) restored with the raw literal.
struct FormatComment {
    line: usize,
    col: usize,
    text: String,
    /// `$- ... -$` inside `{...}`: these are put back with the string they
    /// belong to instead of being flushed after the rest of the file.
    inside_interp: bool,
}

/// One logical line: physical newlines inside brackets do not split it.
/// Spans are kept so comments from the intermediate physical lines can be
/// placed next to the element they annotate.
struct FormatLine {
    tokens: Vec<SpannedToken>,
    line: usize,
    first_col: usize,
    last_line: usize,
    last_col: usize,
}

/// Replace comments with spaces, preserving every position and newline so
/// lexer spans still refer to the original source. `$- ... -$` inside a plain
/// string literal is text, not a comment; inside an interpolation expression it
/// is a real comment and must be captured so formatting can put it back.
fn strip_comments(source: &str) -> (String, Vec<FormatComment>) {
    let chars: Vec<char> = source.chars().collect();
    let mut clean = String::with_capacity(source.len());
    let mut comments = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut col = 1;
    let mut in_string = false;
    let mut interp_depth: usize = 0;
    let mut in_interp_string = false;

    while i < chars.len() {
        let c = chars[i];

        if in_string {
            // Inside a nested string that lives in an interpolation expression.
            if in_interp_string {
                clean.push(c);
                if c == '\\' && i + 1 < chars.len() {
                    i += 1;
                    let escaped = chars[i];
                    clean.push(escaped);
                    if escaped == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                    col += 1;
                    continue;
                }
                if c == '"' {
                    in_interp_string = false;
                }
                if c == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
                continue;
            }

            // Inside interpolation expression text: comments are real comments,
            // nested strings and braces behave like normal source.
            if interp_depth > 0 {
                if c == '$' && chars.get(i + 1) == Some(&'-') {
                    let start_line = line;
                    let start_col = col;
                    let mut text = String::from("$-");
                    clean.push(' ');
                    clean.push(' ');
                    i += 2;
                    col += 2;
                    while i < chars.len() {
                        let ch = chars[i];
                        text.push(ch);
                        clean.push(if ch == '\n' { '\n' } else { ' ' });
                        if ch == '-' && chars.get(i + 1) == Some(&'$') {
                            text.push('$');
                            clean.push(' ');
                            i += 2;
                            col += 2;
                            break;
                        }
                        if ch == '\n' {
                            line += 1;
                            col = 1;
                        } else {
                            col += 1;
                        }
                        i += 1;
                    }
                    comments.push(FormatComment {
                        line: start_line,
                        col: start_col,
                        text,
                        inside_interp: true,
                    });
                    continue;
                }
                if c == '"' {
                    in_interp_string = true;
                    clean.push(c);
                    i += 1;
                    col += 1;
                    continue;
                }
                if c == '{' {
                    interp_depth += 1;
                    clean.push(c);
                    i += 1;
                    col += 1;
                    continue;
                }
                if c == '}' {
                    interp_depth = interp_depth.saturating_sub(1);
                    clean.push(c);
                    i += 1;
                    col += 1;
                    continue;
                }
                if c == '\\' && i + 1 < chars.len() {
                    clean.push(c);
                    i += 1;
                    let escaped = chars[i];
                    clean.push(escaped);
                    if escaped == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                    col += 1;
                    continue;
                }
                if c == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                clean.push(c);
                i += 1;
                continue;
            }

            // Plain string literal content.
            clean.push(c);
            if c == '\\' && i + 1 < chars.len() {
                i += 1;
                let escaped = chars[i];
                clean.push(escaped);
                if escaped == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
                col += 1;
                continue;
            }
            if c == '"' {
                in_string = false;
            } else if c == '{' {
                if chars.get(i + 1) == Some(&'{') {
                    // `{{` is a literal brace in strings.
                    i += 1;
                    clean.push('{');
                    if chars[i] == '\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                    col += 1;
                    continue;
                }
                interp_depth = 1;
            } else if c == '}' && chars.get(i + 1) == Some(&'}') {
                i += 1;
                clean.push('}');
                if chars[i] == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
                col += 1;
                continue;
            }
            if c == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
            i += 1;
            continue;
        }

        if c == '"' {
            in_string = true;
            interp_depth = 0;
            in_interp_string = false;
            clean.push(c);
            i += 1;
            col += 1;
            continue;
        }
        if c == '$' && chars.get(i + 1) == Some(&'-') {
            let start_line = line;
            let start_col = col;
            let mut text = String::from("$-");
            clean.push(' ');
            clean.push(' ');
            i += 2;
            col += 2;
            while i < chars.len() {
                let ch = chars[i];
                text.push(ch);
                clean.push(if ch == '\n' { '\n' } else { ' ' });
                if ch == '-' && chars.get(i + 1) == Some(&'$') {
                    text.push('$');
                    clean.push(' ');
                    i += 2;
                    col += 2;
                    break;
                }
                if ch == '\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            comments.push(FormatComment {
                line: start_line,
                col: start_col,
                text,
                inside_interp: false,
            });
            continue;
        }
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
        clean.push(c);
        i += 1;
    }
    (clean, comments)
}

/// Escape a string so the formatter's output lexes back to the same literal.
fn escape_string(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            other => out.push(other),
        }
    }
    out
}

/// Print one interpolation part without introducing statement formatting.
fn render_interpolation(parts: &[InterpPart]) -> String {
    let mut out = String::from("\"");
    for part in parts {
        match part {
            InterpPart::Literal(text) => out.push_str(&escape_string(text)),
            InterpPart::Expr(tokens) => {
                let expr: Vec<Token> = tokens
                    .iter()
                    .filter(|t| !matches!(t.token, Token::Newline | Token::Eof))
                    .map(|t| t.token.clone())
                    .collect();
                out.push('{');
                out.push_str(&render_tokens(&expr));
                out.push('}');
            }
        }
    }
    out.push('"');
    out
}

fn binop_text(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::FloorDiv => "//",
        BinOp::Pow => "**",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Eq => "==",
        BinOp::NotEq => "!=",
        BinOp::Gt => ">",
        BinOp::Lt => "<",
        BinOp::GtEq => ">=",
        BinOp::LtEq => "<=",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Coalesce => "??",
    }
}

fn token_text(token: &Token) -> String {
    match token {
        Token::Number(n) => format!("{n}"),
        Token::String(s) => format!("\"{}\"", escape_string(s)),
        Token::Interpolated(parts) => render_interpolation(parts),
        Token::Identifier(name) => name.clone(),
        Token::True => "true".to_string(),
        Token::False => "false".to_string(),
        Token::Null => "null".to_string(),
        Token::If => "if".to_string(),
        Token::Else => "else".to_string(),
        Token::End => "end".to_string(),
        Token::Function => "function".to_string(),
        Token::Class => "class".to_string(),
        Token::SelfKeyword => "self".to_string(),
        Token::Return => "return".to_string(),
        Token::Repeat => "repeat".to_string(),
        Token::While => "while".to_string(),
        Token::For => "for".to_string(),
        Token::In => "in".to_string(),
        Token::Import => "import".to_string(),
        Token::Test => "test".to_string(),
        Token::And => "and".to_string(),
        Token::Or => "or".to_string(),
        Token::Not => "not".to_string(),
        Token::Break => "break".to_string(),
        Token::Continue => "continue".to_string(),
        Token::Try => "try".to_string(),
        Token::Catch => "catch".to_string(),
        Token::Raise => "raise".to_string(),
        Token::Div => "div".to_string(),
        Token::Plus => "+".to_string(),
        Token::Minus => "-".to_string(),
        Token::Star => "*".to_string(),
        Token::Slash => "/".to_string(),
        Token::Percent => "%".to_string(),
        Token::Assign => "=".to_string(),
        Token::CompoundAssign(op) => format!("{}=", binop_text(*op)),
        Token::PlusPlus => "++".to_string(),
        Token::MinusMinus => "--".to_string(),
        Token::Eq => "==".to_string(),
        Token::NotEq => "!=".to_string(),
        Token::Gt => ">".to_string(),
        Token::Lt => "<".to_string(),
        Token::GtEq => ">=".to_string(),
        Token::LtEq => "<=".to_string(),
        Token::Pow => "**".to_string(),
        Token::FloorDiv => "//".to_string(),
        Token::BitAnd => "&".to_string(),
        Token::BitOr => "|".to_string(),
        Token::BitXor => "^".to_string(),
        Token::BitNot => "~".to_string(),
        Token::Shl => "<<".to_string(),
        Token::Shr => ">>".to_string(),
        Token::AndAlso => "&&".to_string(),
        Token::OrElse => "||".to_string(),
        Token::Bang => "!".to_string(),
        Token::Question => "?".to_string(),
        Token::NullCoalesce => "??".to_string(),
        Token::OptionalChain => "?.".to_string(),
        Token::OptionalBracket => "?[".to_string(),
        Token::LParen => "(".to_string(),
        Token::RParen => ")".to_string(),
        Token::LBracket => "[".to_string(),
        Token::RBracket => "]".to_string(),
        Token::LBrace => "{".to_string(),
        Token::RBrace => "}".to_string(),
        Token::Dot => ".".to_string(),
        Token::Comma => ",".to_string(),
        Token::Colon => ":".to_string(),
        Token::Newline | Token::Eof => String::new(),
    }
}

/// A `-` is unary when it starts an expression (after an operator, a keyword
/// introducing one, or an opening delimiter), not when it follows a value.
fn prefix_position(previous: Option<&Token>) -> bool {
    match previous {
        None => true,
        Some(
            Token::Plus
            | Token::Minus
            | Token::Star
            | Token::Slash
            | Token::Percent
            | Token::Assign
            | Token::CompoundAssign(_)
            | Token::Eq
            | Token::NotEq
            | Token::Gt
            | Token::Lt
            | Token::GtEq
            | Token::LtEq
            | Token::Pow
            | Token::FloorDiv
            | Token::BitAnd
            | Token::BitOr
            | Token::BitXor
            | Token::BitNot
            | Token::Shl
            | Token::Shr
            | Token::AndAlso
            | Token::OrElse
            | Token::Bang
            | Token::Question
            | Token::NullCoalesce
            | Token::OptionalChain
            | Token::OptionalBracket
            | Token::And
            | Token::Or
            | Token::Not
            | Token::If
            | Token::Return
            | Token::Repeat
            | Token::While
            | Token::For
            | Token::In
            | Token::Test
            | Token::Break
            | Token::Continue
            | Token::Try
            | Token::Catch
            | Token::Raise
            | Token::Div
            | Token::LParen
            | Token::LBracket
            | Token::LBrace
            | Token::Comma
            | Token::Colon,
        ) => true,
        Some(_) => false,
    }
}

/// Does the parenthesised list starting at `lparen` contain a top-level
/// comma? That distinguishes `repeat(text, count)` from `repeat (count)`.
fn paren_call_has_comma(tokens: &[Token], lparen: usize) -> bool {
    let Some(rest) = tokens.get(lparen..) else {
        return false;
    };
    let mut depth = 0usize;
    for token in rest {
        match token {
            Token::LParen => depth += 1,
            Token::RParen => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return false;
                }
            }
            Token::Comma if depth == 1 => return true,
            _ => {}
        }
    }
    false
}

fn repeat_line_is_call(line: &[SpannedToken]) -> bool {
    if !line
        .first()
        .is_some_and(|first| matches!(first.token, Token::Repeat))
    {
        return false;
    }
    let tokens: Vec<Token> = line.iter().map(|spanned| spanned.token.clone()).collect();
    tokens.get(1).is_some_and(|t| matches!(t, Token::LParen)) && paren_call_has_comma(&tokens, 1)
}

fn needs_space(tokens: &[Token], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    let token = &tokens[i];
    let prev = &tokens[i - 1];
    let before = tokens.get(i.wrapping_sub(2));

    // Closers and postfix punctuation hug the token before them.
    if matches!(
        token,
        Token::Comma
            | Token::RParen
            | Token::RBracket
            | Token::RBrace
            | Token::Dot
            | Token::OptionalChain
            | Token::OptionalBracket
            | Token::Colon
            | Token::PlusPlus
            | Token::MinusMinus
    ) {
        return false;
    }
    // An opening delimiter never has a space after it. Optional chaining
    // punctuation hugs both the receiver and the operation that follows.
    if matches!(
        prev,
        Token::LParen
            | Token::LBracket
            | Token::LBrace
            | Token::Dot
            | Token::OptionalChain
            | Token::OptionalBracket
    ) {
        return false;
    }
    // A prefix minus binds to its operand: `-1`, not `- 1`.
    if matches!(prev, Token::Minus | Token::BitNot | Token::Bang) && prefix_position(before) {
        return false;
    }
    // Calls and indexing hug the name/value they follow; `if (...)` and
    // `= [ ... ]` (an array literal) keep their space. Keyword tokens that
    // double as call names (`repeat(...)`, `text.repeat(...)`) must hug too,
    // but a keyword at statement level still keeps its separating space.
    if matches!(token, Token::LParen | Token::LBracket) {
        let keyword_member_call = matches!(before, Some(Token::Dot))
            && matches!(
                prev,
                Token::True
                    | Token::False
                    | Token::Null
                    | Token::If
                    | Token::Else
                    | Token::End
                    | Token::Function
                    | Token::Return
                    | Token::Repeat
                    | Token::While
                    | Token::For
                    | Token::In
                    | Token::Import
                    | Token::Test
                    | Token::And
                    | Token::Or
                    | Token::Not
                    | Token::Break
                    | Token::Continue
                    | Token::Div
            );
        let repeat_call = matches!(token, Token::LParen)
            && matches!(prev, Token::Repeat)
            && paren_call_has_comma(tokens, i);
        if keyword_member_call || repeat_call {
            return false;
        }
        return !matches!(
            prev,
            Token::Identifier(_)
                | Token::Number(_)
                | Token::String(_)
                | Token::Interpolated(_)
                | Token::True
                | Token::False
                | Token::Null
                | Token::RParen
                | Token::RBracket
                | Token::RBrace
        );
    }
    true
}

/// Render a token sequence with normalised spacing. Newlines are not
/// significant inside an expression, so they are dropped here.
fn render_tokens(tokens: &[Token]) -> String {
    let mut out = String::new();
    for (i, token) in tokens.iter().enumerate() {
        if matches!(token, Token::Newline | Token::Eof) {
            continue;
        }
        if needs_space(tokens, i) {
            out.push(' ');
        }
        out.push_str(&token_text(token));
    }
    out
}

fn push_format_line(
    groups: &mut Vec<FormatLine>,
    current: &mut Vec<SpannedToken>,
    first: Option<Span>,
    last: Option<Span>,
) {
    if let (Some(first), Some(last)) = (first, last) {
        groups.push(FormatLine {
            tokens: std::mem::take(current),
            line: first.line,
            first_col: first.col,
            last_line: last.line,
            last_col: last.col,
        });
    }
}

fn comment_before(comment: &FormatComment, line: &FormatLine) -> bool {
    (comment.line, comment.col) < (line.line, line.first_col)
}

fn comment_trailing(comment: &FormatComment, line: &FormatLine) -> bool {
    comment.line == line.last_line && comment.col > line.last_col
}

/// Character index of a 1-based (line, col) position.
fn position_index(chars: &[char], line: usize, col: usize) -> usize {
    let mut current_line = 1;
    let mut index = 0;
    while current_line < line && index < chars.len() {
        if chars[index] == '\n' {
            current_line += 1;
        }
        index += 1;
    }
    (index + col.saturating_sub(1)).min(chars.len())
}

fn index_position(chars: &[char], index: usize) -> (usize, usize) {
    let mut line = 1;
    let mut col = 1;
    for &c in chars.iter().take(index.min(chars.len())) {
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// End (exclusive) of a string literal starting at `start`. Nested strings in
/// interpolations and escaped characters are skipped.
fn string_literal_end(chars: &[char], start: Span) -> (usize, usize) {
    let mut index = position_index(chars, start.line, start.col) + 1;
    let mut depth = 0usize;
    let mut in_nested_string = false;
    while index < chars.len() {
        if chars[index] == '\\' {
            index = (index + 2).min(chars.len());
            continue;
        }
        if in_nested_string {
            if chars[index] == '"' {
                in_nested_string = false;
            }
            index += 1;
            continue;
        }
        match chars[index] {
            '"' if depth == 0 => {
                index += 1;
                break;
            }
            '"' => {
                in_nested_string = true;
                index += 1;
            }
            '{' => {
                depth += 1;
                index += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => index += 1,
        }
    }
    index_position(chars, index)
}

fn comment_in_span(comment: &FormatComment, start: Span, end: (usize, usize)) -> bool {
    (comment.line, comment.col) >= (start.line, start.col) && (comment.line, comment.col) < end
}

/// Render one logical line, placing comments from intermediate physical lines
/// immediately after the token they follow. A comment inside an interpolation
/// is restored with the raw string literal instead of being moved elsewhere.
fn render_line_tokens(
    line: &FormatLine,
    comments: &[FormatComment],
    consumed: &mut [bool],
    clean_chars: &[char],
    source_chars: &[char],
) -> String {
    let plain: Vec<Token> = line.tokens.iter().map(|t| t.token.clone()).collect();
    let mut out = String::new();

    for (i, token) in plain.iter().enumerate() {
        if matches!(token, Token::Newline | Token::Eof) {
            continue;
        }
        if needs_space(&plain, i) {
            out.push(' ');
        }

        if matches!(token, Token::Interpolated(_)) {
            let span = line.tokens[i].span;
            let end = string_literal_end(clean_chars, span);
            let interpolation_comments: Vec<usize> = comments
                .iter()
                .enumerate()
                .filter(|(j, c)| !consumed[*j] && c.inside_interp && comment_in_span(c, span, end))
                .map(|(j, _)| j)
                .collect();
            if !interpolation_comments.is_empty() {
                // The comment is part of the string's source text. Re-emit the
                // literal verbatim so the comment stays inside `{...}`.
                let from = position_index(source_chars, span.line, span.col);
                let to = position_index(source_chars, end.0, end.1);
                out.extend(source_chars[from..to].iter());
                for j in interpolation_comments {
                    consumed[j] = true;
                }
                continue;
            }
        }
        out.push_str(&token_text(token));

        let token_pos = (line.tokens[i].span.line, line.tokens[i].span.col);
        let next_pos = line.tokens.get(i + 1).map(|t| (t.span.line, t.span.col));
        for (j, comment) in comments.iter().enumerate() {
            if consumed[j] || comment.inside_interp || comment_trailing(comment, line) {
                continue;
            }
            let pos = (comment.line, comment.col);
            if pos <= token_pos || comment.line > line.last_line {
                continue;
            }
            if next_pos.is_some_and(|next| pos >= next) {
                continue;
            }
            out.push(' ');
            out.push_str(&comment.text.replace('\n', " "));
            consumed[j] = true;
        }
    }
    out
}

/// Turn lexer tokens plus the saved comments into canonical source.
fn render_format(
    tokens: &[SpannedToken],
    comments: &[FormatComment],
    clean: &str,
    source: &str,
) -> String {
    let mut groups: Vec<FormatLine> = Vec::new();
    let mut current: Vec<SpannedToken> = Vec::new();
    let mut first: Option<Span> = None;
    let mut last: Option<Span> = None;
    let mut depth = 0usize;

    for spanned in tokens {
        match &spanned.token {
            Token::Eof => break,
            Token::Newline => {
                // Arrays and object literals may span lines; bring them
                // together on one canonical line instead.
                if depth == 0 {
                    push_format_line(&mut groups, &mut current, first, last);
                    first = None;
                    last = None;
                }
                continue;
            }
            Token::LParen | Token::LBracket | Token::LBrace => depth += 1,
            Token::RParen | Token::RBracket | Token::RBrace => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        if first.is_none() {
            first = Some(spanned.span);
        }
        last = Some(spanned.span);
        current.push(spanned.clone());
    }
    push_format_line(&mut groups, &mut current, first, last);

    let clean_chars: Vec<char> = clean.chars().collect();
    let source_chars: Vec<char> = source.chars().collect();
    let mut consumed = vec![false; comments.len()];
    let mut out = String::new();
    let mut comment_index = 0;
    let mut indent = 0usize;

    for line in &groups {
        while let Some(comment) = comments.get(comment_index) {
            if consumed[comment_index] {
                comment_index += 1;
                continue;
            }
            if !comment_before(comment, line) {
                break;
            }
            out.push_str(&comment.text);
            out.push('\n');
            consumed[comment_index] = true;
            comment_index += 1;
        }

        let first_token = &line.tokens[0].token;
        let ends_block = matches!(first_token, Token::End);
        let is_else_if = matches!(first_token, Token::Else)
            && matches!(line.tokens.get(1).map(|t| &t.token), Some(Token::If));
        // `catch` splits a `try` block exactly like a plain `else` splits an `if`.
        let plain_else = (matches!(first_token, Token::Else) && !is_else_if)
            || matches!(first_token, Token::Catch);
        let mut level = indent;
        if ends_block || plain_else || is_else_if {
            level = level.saturating_sub(1);
        }
        if level > 0 {
            out.push_str(&"    ".repeat(level));
        }
        out.push_str(&render_line_tokens(
            line,
            comments,
            &mut consumed,
            &clean_chars,
            &source_chars,
        ));

        while let Some(comment) = comments.get(comment_index) {
            if consumed[comment_index] {
                comment_index += 1;
                continue;
            }
            if !comment_trailing(comment, line) {
                break;
            }
            out.push(' ');
            out.push_str(&comment.text);
            consumed[comment_index] = true;
            comment_index += 1;
        }
        out.push('\n');

        if ends_block {
            indent = indent.saturating_sub(1);
        } else if is_else_if {
            // A single `end` closes the whole chain, so an `else if` line
            // keeps the indent of the `if` that started it.
        } else if plain_else {
            indent = level + 1;
        } else if matches!(
            first_token,
            Token::If
                | Token::Function
                | Token::Class
                | Token::For
                | Token::While
                | Token::Try
                | Token::Test
        ) || (matches!(first_token, Token::Repeat) && !repeat_line_is_call(&line.tokens))
        {
            indent += 1;
        }
    }

    for (i, comment) in comments.iter().enumerate() {
        if !consumed[i] {
            out.push_str(&comment.text);
            out.push('\n');
        }
    }
    out
}

/// Lex and render source in the canonical format. The caller parses first so
/// malformed source gets the normal diagnostic instead of a rewrite.
fn format_source(source: &str) -> Result<String, EmError> {
    let (clean, comments) = strip_comments(source);
    let tokens = tokenize(&clean)?;
    Ok(render_format(&tokens, &comments, &clean, source))
}

/// `em uninstall [-y|--yes] [--purge]`
fn cmd_uninstall(args: &[String]) -> ExitCode {
    let mut assume_yes = false;
    let mut purge = false;

    for arg in args {
        match arg.as_str() {
            "-y" | "--yes" => assume_yes = true,
            "--purge" => purge = true,
            "--keep-projects" => purge = false,
            "--help" | "-h" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Error: Unknown uninstall option '{other}'\n");
                print_help();
                return ExitCode::FAILURE;
            }
        }
    }

    match installer::run_uninstall(assume_yes, purge) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: Uninstall failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_repair() -> ExitCode {
    match installer::run_repair(true) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: Repair failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_update_help() {
    println!(
        r#"Englishmen update commands

    em update                 Check for and install the latest version
    em update --check         Check for updates without installing anything
    em update --notifications on|off
                              Turn the automatic startup notification on or
                              off (default: on)

Notes:
    'em update --check' always contacts GitHub, even when an automatic check
    ran recently or notifications are turned off. It never downloads or
    installs anything. Automatic checks run at most once every 24 hours and
    also never install anything — they only print a notice when a newer
    version exists.
"#
    );
}

/// `em update [--check] [--notifications on|off]`
fn cmd_update(args: &[String]) -> ExitCode {
    let mut check_only = false;
    let mut notifications: Option<bool> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => {
                check_only = true;
                i += 1;
            }
            "--notifications" => {
                match args.get(i + 1).map(|s| s.as_str()) {
                    Some("on") => {
                        notifications = Some(true);
                        i += 2;
                    }
                    Some("off") => {
                        notifications = Some(false);
                        i += 2;
                    }
                    Some(other) => {
                        eprintln!("Error: Unknown notifications setting '{other}' (expected 'on' or 'off')");
                        return ExitCode::FAILURE;
                    }
                    None => {
                        eprintln!("Error: '--notifications' needs a value ('on' or 'off')");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--help" | "-h" => {
                print_update_help();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Error: Unknown update option '{other}'\n");
                print_update_help();
                return ExitCode::FAILURE;
            }
        }
    }

    if notifications.is_some() && check_only {
        eprintln!("Error: '--notifications' cannot be combined with '--check'");
        return ExitCode::FAILURE;
    }

    if let Some(enabled) = notifications {
        return updater::set_notifications(enabled);
    }
    if check_only {
        return updater::run_manual_check();
    }
    updater::run_install()
}

/// `em add <name> [source]` — record a dependency in `englishmen.emc`.
fn cmd_add(args: &[String]) -> ExitCode {
    let (name, source) = match packages::split_add_args(args) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let dir = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("Error: Could not determine the current directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    match packages::add(&dir, &name, source.as_deref()) {
        Ok(_) => {
            println!("Added {name}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `em remove <name>` — drop a dependency from `englishmen.emc`.
fn cmd_remove(args: &[String]) -> ExitCode {
    let [name] = args else {
        eprintln!("Error: 'em remove' expects exactly one package name");
        return ExitCode::FAILURE;
    };
    let dir = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("Error: Could not determine the current directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    match packages::remove(&dir, name) {
        Ok(()) => {
            println!("Removed {name}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `em install [name...]` — resolve project dependencies and lock them.
fn cmd_install_packages(args: &[String]) -> ExitCode {
    if let Some(option) = args.iter().find(|arg| arg.starts_with('-')) {
        eprintln!("Error: Unknown install option '{option}'");
        return ExitCode::FAILURE;
    }
    let dir = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("Error: Could not determine the current directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    match packages::install(&dir, args) {
        Ok(installed) => {
            for name in installed.keys() {
                println!("Installed {name}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `em install [-y|--yes] [--no-projects] [--optional|--no-optional]`
///
/// The flags exist so install scripts can run the installer without a terminal.
/// Without `--yes`, the projects-folder question is still asked interactively.
fn cmd_install(args: &[String]) -> ExitCode {
    let mut assume_yes = false;
    let mut create_projects: Option<bool> = None;
    let mut optional: Option<bool> = None;

    for arg in args {
        match arg.as_str() {
            "-y" | "--yes" => assume_yes = true,
            "--no-projects" => create_projects = Some(false),
            "--projects" => create_projects = Some(true),
            "--optional" => optional = Some(true),
            "--no-optional" => optional = Some(false),
            "--help" | "-h" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Error: Unknown install option '{other}'\n");
                print_help();
                return ExitCode::FAILURE;
            }
        }
    }

    let create_projects = create_projects.unwrap_or_else(|| {
        if assume_yes {
            true
        } else {
            confirm_projects_dir()
        }
    });

    match installer::run_installer(create_projects, !assume_yes, optional) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: Installation failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn confirm_projects_dir() -> bool {
    use std::io::{self, Write};
    println!("Would you like Englishmen to create a projects folder?");
    println!("Location: {}", installer::default_projects_dir().display());
    print!("[Y/n] ");
    let _ = io::stdout().flush();
    let mut input = String::new();
    if io::stdin().read_line(&mut input).is_err() {
        return true;
    }
    let input = input.trim().to_lowercase();
    input.is_empty() || input == "y" || input == "yes"
}

fn cmd_new(name: Option<&str>) -> ExitCode {
    let project_name = name.unwrap_or("MyProject").to_string();
    let base_dir = resolve_projects_base();
    let project_dir = base_dir.join(&project_name);

    if project_dir.exists() {
        eprintln!(
            "Error: A project already exists at '{}'.\nChoose a different name or remove the existing directory.",
            project_dir.display()
        );
        return ExitCode::FAILURE;
    }

    if let Err(e) = std::fs::create_dir_all(&project_dir) {
        eprintln!("Error: Could not create project directory: {e}");
        return ExitCode::FAILURE;
    }

    let emc_path = project_dir.join("englishmen.emc");
    let main_path = project_dir.join("main.enm");

    let emc_contents = config::default_emc(&project_name);
    let main_contents = "$- Welcome to Englishmen! -$\n\nsay(\"Hello, world!\")\n";

    if let Err(e) = std::fs::write(&emc_path, emc_contents) {
        eprintln!("Error: Could not write '{}': {e}", emc_path.display());
        return ExitCode::FAILURE;
    }
    if let Err(e) = std::fs::write(&main_path, main_contents) {
        eprintln!("Error: Could not write '{}': {e}", main_path.display());
        return ExitCode::FAILURE;
    }

    println!(
        "Created new Englishmen project '{project_name}' at:\n    {}\n",
        project_dir.display()
    );
    println!("Run it with:\n    em {}", main_path.display());

    ExitCode::SUCCESS
}

fn resolve_projects_base() -> PathBuf {
    if installer::is_installed() {
        if let Ok(config) = config::EmConfig::load(&installer::config_file()) {
            if let Some(section) = config.sections.get("installer") {
                if let Some(dir) = section.get("projects_dir") {
                    if !dir.is_empty() {
                        let path = PathBuf::from(dir);
                        if path.exists() {
                            return path;
                        }
                    }
                }
            }
        }
    }

    let default_dir = installer::default_projects_dir();
    if default_dir.exists() {
        return default_dir;
    }

    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatter_normalises_spacing_and_indents_blocks() {
        let source = "if  true\nsay(  1+2  )\nend\n";
        assert_eq!(
            format_source(source).unwrap(),
            "if true\n    say(1 + 2)\nend\n"
        );
    }

    #[test]
    fn formatter_keeps_else_if_at_the_if_indent() {
        let source = "if false\n\tsay(1)\nelse   if true\n    say(2)\nelse\n say(3)\nend\n";
        assert_eq!(
            format_source(source).unwrap(),
            "if false\n    say(1)\nelse if true\n    say(2)\nelse\n    say(3)\nend\n"
        );
    }

    #[test]
    fn formatter_indents_an_if_nested_under_a_plain_else() {
        // `else` followed by `if` on the next line is a nested `if` with its
        // own `end`, not an `else if` chain.
        let source = "if a\nsay(1)\nelse\nif b\nsay(2)\nend\nsay(3)\nend\nsay(4)\n";
        assert_eq!(
            format_source(source).unwrap(),
            "if a\n    say(1)\nelse\n    if b\n        say(2)\n    end\n    say(3)\nend\nsay(4)\n"
        );
    }

    #[test]
    fn formatter_indents_while_try_catch_and_test_blocks() {
        let source = "while x\nx -= 1\nend\ntry\nraise \"a\"\ncatch e\nsay(e)\nend\ntest \"t\"\nassert(true)\nend\n";
        assert_eq!(
            format_source(source).unwrap(),
            "while x\n    x -= 1\nend\ntry\n    raise \"a\"\ncatch e\n    say(e)\nend\ntest \"t\"\n    assert(true)\nend\n"
        );
    }

    #[test]
    fn formatter_preserves_comments() {
        let source = "$- heading -$\nx=1 $- trailing -$\n";
        assert_eq!(
            format_source(source).unwrap(),
            "$- heading -$\nx = 1 $- trailing -$\n"
        );
    }

    #[test]
    fn formatter_preserves_string_and_interpolation_text() {
        let source = "say(  \"a{b}c\"  )\nsay(\"$- literal -$\")\n";
        let formatted = format_source(source).unwrap();
        assert_eq!(formatted, "say(\"a{b}c\")\nsay(\"$- literal -$\")\n");
        assert_eq!(format_source(&formatted).unwrap(), formatted);
    }

    #[test]
    fn formatter_collapses_multiline_literals_and_is_idempotent() {
        let source = "xs = [\n  1,\n  2\n]\nperson = {\n name: \"Alex\",\n age: 18\n}\n";
        let expected = "xs = [1, 2]\nperson = {name: \"Alex\", age: 18}\n";
        let formatted = format_source(source).unwrap();
        assert_eq!(formatted, expected);
        assert_eq!(format_source(&formatted).unwrap(), expected);
    }

    #[test]
    fn formatter_normalises_unary_minus_and_calls() {
        let source = "x = -  1\nsay( -x )\nfunction f( a,b )\n return a-b\nend\n";
        assert_eq!(
            format_source(source).unwrap(),
            "x = -1\nsay(-x)\nfunction f(a, b)\n    return a - b\nend\n"
        );
    }

    #[test]
    fn formatter_distinguishes_repeat_call_from_loop() {
        let source = "repeat(\"ab\",2)\nrepeat (3)\n say(1)\nend\n";
        let expected = "repeat(\"ab\", 2)\nrepeat (3)\n    say(1)\nend\n";
        let formatted = format_source(source).unwrap();
        assert_eq!(formatted, expected);
        assert_eq!(format_source(&formatted).unwrap(), expected);
    }
}
