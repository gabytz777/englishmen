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

/// Stack size for the thread that runs the CLI. The tree-walking interpreter
/// uses a lot of native stack per Englishmen call (its limit is 512 nested
/// calls, like the VM's), which does not fit in the default 8 MB main stack.
/// The memory is reserved, not committed, so this costs nothing unless used.
const STACK_BYTES: usize = 512 * 1024 * 1024;

fn main() -> ExitCode {
    match std::thread::Builder::new()
        .name("main".to_string())
        .stack_size(STACK_BYTES)
        .spawn(cli::run)
    {
        Ok(handle) => handle.join().unwrap_or(ExitCode::FAILURE),
        // Could not reserve the big stack (tight address-space limit): fall
        // back to running on the normal main thread.
        Err(_) => cli::run(),
    }
}
