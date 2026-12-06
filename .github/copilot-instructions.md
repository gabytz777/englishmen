# Copilot instructions for Englishmen

Englishmen (`em`) is an English-inspired programming language written in Rust
(lexer → parser → compiler → VM, a reference tree-walking interpreter, a
self-hosted compiler in `selfhost/`, and a C host in `bootstrap-c/`).

**Read `AGENTS.md` at the repo root for the full guide, and look at the `/docs`
folder (`docs/guides/`, `docs/fullselfhost/STATUS.md`) and `README.md` before changing anything.**

Key rules:

- Source files are `.enm`; bytecode is `.emb`; project config is `.emc`.
- Language changes must touch lexer, parser, compiler/VM **and** interpreter,
  keep `selfhost/` and `bootstrap-c/` in parity, and be covered by tests that
  run both backends.
- Run `cargo test --all-targets -- --test-threads=1` before finishing; keep Linux and Windows builds working.
- Don't add dependencies lightly; never make tests touch the network or the
  real Englishmen install (use the isolated env helpers in `tests/cli.rs`).
