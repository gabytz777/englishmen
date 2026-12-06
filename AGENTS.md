# AGENTS.md

Instructions for AI coding agents working on **Englishmen** (`em`), an
English-inspired, beginner-friendly programming language. The reference
implementation is Rust; since 3.0.0 the compiler and VM also exist in
Englishmen itself (`selfhost/`) with an independent C host (`bootstrap-c/`).
This file is the canonical guide; `CLAUDE.md`, `GEMINI.md`, and the Copilot /
Cursor rule files all point back here.

## Read the docs first

**Before changing anything, read the `/docs` folder.** It is large and is the
contract for much of this repo; several test suites enforce it.

| Path | What it covers |
| --- | --- |
| `docs/guides/01…11-*.md` | User-facing language guides: getting started, types, control flow, functions, arrays, objects, strings, numbers/math, modules, builtins, packages, stable C ABI, testing (`em test`) |
| `docs/SELF_HOSTING.md` | Self-hosting roadmap and capability checklist |
| `docs/selfhost/` | Round-1 contracts: AST JSON schema (`AST_JSON.md`), bytes, `.emb` IR and manifest formats, bootstrap |
| `docs/fullselfhost/` | Full self-hosting pipeline: `STATUS.md` (start here), `CONTRACT.md`, `CODEGEN.md`, `VM.md`, `MODULES.md`, `IMPORTS.md`, `BINARY_IO.md`, `NO_RUST_BOOTSTRAP.md`, `RUST_FREE_BOOTSTRAP.md` |
| `docs/release/3.0.0.md` | What 3.0.0 does and does not claim |
| `bootstrap-c/ABI.md`, `README.md`, `REQUIRED_SURFACE.md` | The versioned stable C ABI and the C host |
| `README.md` | CLI, installer, updater, file formats |
| `CHATBOT.md` | FAQ for *chat* assistants, not coding agents; keep it accurate if you change behaviour it describes |

Read the guide for the feature you touch, and `docs/fullselfhost/STATUS.md`
before touching the compiler, VM, builtins, or `.emb` format. Be conservative
in claims: the docs deliberately do **not** claim a Rust-free seed chain.

## Project overview

- Crate/binary `em` (edition 2021), entry `src/main.rs` → `cli::run()`.
  Source files are `.enm`, bytecode is `.emb`, project config is `.emc`
  (`englishmen.emc`, plus `englishmen.lock` for dependencies).
- Pipeline: **lexer → parser (AST) → compiler (bytecode) → VM**. The
  tree-walking **interpreter** (`--interpret`) is the executable reference for
  semantics. **Both backends must agree**, and `tests/differential_corpus.rs`
  checks it.
- Self-hosting: `selfhost/*.enm` is the compiler pipeline written in
  Englishmen (lexer, parser, emitter, codegen, IR encoder, VM, runtime, pure
  stdlib wrappers). `bootstrap-c/` is an independent C11 host (`emrun`) that
  runs version 2 `.emb` images and links nothing from the Rust crate. The Rust
  `em` stays the normal host for `.enm` source and the one-time oracle that
  emits the seed image `bootstrap-c/images/em-stage0.emb`.
- Dependencies are deliberately few (`qrcode`, `image`, `chrono`, `dirs`,
  plus `winreg`/`windows-sys` on Windows). Don't add crates; the self-hosting
  contract forbids `Cargo.toml` changes for module work.

## Source layout

| Path | Role |
| --- | --- |
| `src/main.rs`, `src/cli.rs` | Entry and command dispatch: run, `run-fixed`, `build`, `test`, `check`, `fmt`, `eval`, `doc`, `abi`, `new`, `add`, `remove`, `install`, `uninstall`, `update`, `repair`, REPL |
| `src/lexer.rs`, `parser.rs`, `ast.rs`, `ast_json.rs` | Front end; AST JSON is a frozen schema (`docs/selfhost/AST_JSON.md`) |
| `src/compiler.rs`, `bytecode.rs`, `vm.rs` | AST → `Chunk`; `.emb` encode/decode/validate; VM |
| `src/interpreter.rs` | Reference tree-walking interpreter |
| `src/runtime.rs`, `value.rs`, `environment.rs`, `builtins.rs` | Shared runtime: `Value`, natives (`runtime::native`), method dispatch, global builtins (seen by interpreter, VM and REPL alike) |
| `src/modules/` | Native stdlib, registered in `modules/mod.rs` (`STD_MODULES`, `load_module`): `math time qrc cowsay string json fs os random collections gfx text bytes emb project path regex process net crypto`, plus the ABI-frozen `host`. `support.rs` has test helpers |
| `src/abi.rs` | Rust side of the stable C ABI (`host` module key set is frozen by `bootstrap-c/abi.h`) |
| `src/packages.rs` | Dependency manager behind `em add/remove/install` |
| `src/error.rs` | `EmError`/`Span`; structured diagnostics with codes, line/column and hints |
| `src/bundle.rs`, `appimage.rs`, `installer.rs`, `updater.rs`, `config.rs`, `console.rs`, `repl.rs` | Packaging, install/update/repair, config, terminal output, REPL |
| `selfhost/` | Self-hosted pipeline in `.enm`; `full.enm` and generated pieces are produced by `tools/regen_selfhost.py` |
| `bootstrap-c/` | C host: `value.c`, `emb.c`, `vm*.c`, `builtins.c`, `host.c`, `Makefile`, seed image in `images/` |
| `tools/` | `regen_selfhost.py` (regenerate self-hosted sources), `bootstrap_emrun.sh` (Rust-free fixed-point check) |
| `examples/`, `renderer/` | Example programs; a 3D/ASCII renderer project |
| `tests/` | ~40 integration suites (CLI, features, differential corpus, selfhost_*, c_abi, emb_*, packages, structured_errors, …) |

`MOCK.md` is an intentionally inert artifact; ignore it.

## Build, test, run

```bash
cargo build
cargo run -- examples/hello.enm
cargo run -- examples/hello.enm --interpret    # reference backend
cargo test --all-targets -- --test-threads=1   # what CI runs
```

CI (`.github/workflows/ci.yml`) does, in order:

```bash
make -C bootstrap-c CFLAGS='-std=c11 -Wall -Wextra -Werror -O2' && make -C bootstrap-c check-sources
test -x bootstrap-c/emrun
cargo test --all-targets -- --test-threads=1
bash tools/bootstrap_emrun.sh      # Rust-free fixed point
```

Some suites need `bootstrap-c/emrun` built first, and the C code must compile
warning-free under `-Wall -Wextra -Werror`. `release.yml` builds Linux and
Windows binaries, so keep both working (`cfg(unix)` / `cfg(windows)`). Use
`em test` (see `docs/guides/11-testing.md`) for `.enm` test blocks.

## Rules for language changes

A change usually spans many layers; do all of them:

1. `lexer.rs` → `parser.rs`/`ast.rs` (and `ast_json.rs` if the AST shape
   changes — that is a documented, tested schema).
2. `compiler.rs`/`bytecode.rs`/`vm.rs` **and** `interpreter.rs`. Changing the
   `.emb` encoding or ops requires updating the loader's validation, the C
   decoder (`bootstrap-c/emb.c`, `vm*.c`), and the `.emb` docs.
3. Natives go in `runtime.rs`/`builtins.rs`/`modules/` once, so both backends
   share them. New natives validate arguments and return `Err(String)` with a
   plain-English message, never panic. New modules include
   `#[cfg(test)] mod tests` using `modules::support::call_native`.
4. If the language, compiler, or builtins change, the self-hosted copies in
   `selfhost/` (and the C host's builtins) must keep parity. Regenerate with
   `python3 tools/regen_selfhost.py` (see `docs/fullselfhost/NO_RUST_BOOTSTRAP.md`
   for exact arguments) rather than hand-editing generated files, then
   re-emit the seed image as described in
   `docs/fullselfhost/RUST_FREE_BOOTSTRAP.md`. Don't weaken the acceptance
   outputs (e.g. the `hello.enm` JSON line) or the Rust-free guarantees that
   `tests/no_rust_bootstrap.rs` checks.
5. Tests: add `.enm` cases that run on both backends, and update parity /
   differential tests as needed.
6. Docs: update the relevant `docs/guides/*`, `README.md`, and `CHATBOT.md`.

Design principles: a small, strict **controlled grammar**, not a
natural-language parser; blocks end with `end`; no `var`/`let`; `say(...)`
prints; comments are `$- ... -$`. Errors should be plain English with
line/column and, where possible, a hint.

## Conventions

- Idiomatic Rust, `rustfmt` defaults, errors through `EmError` + `Span`; no
  `unwrap()`/`panic!` on user-controlled input (malformed `.emb` must be
  rejected cleanly, in Rust and in C).
- `.gitattributes` forces LF for `.enm` and `.sh`, and marks `.emb` binary.
  Don't introduce CRLF into `.enm` files.
- Don't commit generated `.emb` files (gitignored) except the checked-in seed
  `bootstrap-c/images/em-stage0.emb`, and never commit `*.png`.
- Keep changes focused; follow the ownership notes in
  `docs/selfhost/CONTRACT.md` / `docs/fullselfhost/CONTRACT.md` when they apply.

## Test environment safety

Tests isolate the machine: they set `EM_HOME` and `EM_PROJECTS_DIR` to scratch
paths, `EM_NO_UPDATE_CHECK=1`, and pin stdin to null. Reuse the helpers in
`tests/cli.rs`. Never run `em install`, `uninstall`, `repair` or `update`
against the real home directory, and never make tests use the network.
`EM_SELFTEST` toggles self-tests inside `selfhost/*.enm`. Other variables:
`EM_HOME`, `EM_BIN_DIR`, `EM_PROJECTS_DIR`, `EM_SHELL_PROFILE`,
`EM_UPDATE_CHECK_FORCE`, `EM_RELEASES_API_URL`, `EM_RELEASE_ASSET_URL`,
`EM_APPIMAGETOOL_URL`, `ENGLISHMEN_BIN`, and the `ENGLISHMEN_*` updater
switches in `README.md`.

## Git and releases

- Default branch `master`; Conventional Commits (`feat:`, `fix:`, `docs:`,
  `chore(release):`), `feat!:` for breaking changes. Version lives in
  `Cargo.toml` (currently 3.0.0).
- Don't commit, push, or open PRs unless asked; never force-push shared
  history.
