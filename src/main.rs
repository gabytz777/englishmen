mod abi;
mod appimage;
mod ast;
mod ast_json;
mod builtins;
mod bundle;
mod bytecode;
mod cli;
mod compiler;
mod config;
mod console;
mod environment;
mod error;
mod installer;
mod interpreter;
mod lexer;
mod modules;
mod packages;
mod parser;
mod repl;
mod runtime;
mod updater;
mod value;
mod vm;

use std::process::ExitCode;

/// Englishmen programs can nest deeply (recursion, callbacks, the
/// tree-walking interpreter). Both backends cap call depth themselves; this
/// stack just guarantees that cap is reached before the native stack runs out,
/// even in debug builds.
const MAIN_STACK_BYTES: usize = 256 * 1024 * 1024;

fn main() -> ExitCode {
    match std::thread::Builder::new()
        .name("em-main".to_string())
        .stack_size(MAIN_STACK_BYTES)
        .spawn(cli::run)
    {
        Ok(handle) => handle.join().unwrap_or(ExitCode::FAILURE),
        // Fall back to the current thread if a big stack is unavailable.
        Err(_) => cli::run(),
    }
}
