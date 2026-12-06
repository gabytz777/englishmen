# Changelog

All notable changes to Englishmen are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/). Entries are reconstructed from the
git history and release notes; see `docs/release/3.0.0.md` for the long-form
3.0.0 notes.

## [Unreleased]

### Added

- Classes: `class`, `field` defaults and methods taking `self`, in both the VM and
  the interpreter (`docs/guides/12-classes.md`). Not yet in `selfhost/` or
  `bootstrap-c/`.
- `AGENTS.md` and per-agent instruction files (`CLAUDE.md`, `GEMINI.md`,
  Copilot and Cursor rules).
- `CHANGELOG.md`, `CONTRIBUTING.md` and `SECURITY.md`.

### Removed

- `CHATBOT.md`, the FAQ for chat assistants.

## [3.0.0] - 2026-11-29

The self-hosted release.

### Added

- `bootstrap-c/emrun`, an independent C11 host for version 2 `.emb` images that
  does not link the Rust crate, built on the versioned stable C ABI.
- Self-hosted compiler pipeline in `selfhost/*.enm` (lexer, parser, AST emitter,
  codegen, IR encoder, VM, runtime) plus pure-Englishmen wrappers for the
  native modules.
- A checked-in seed image (`bootstrap-c/images/em-stage0.emb`) and
  `tools/bootstrap_emrun.sh`, which reaches a byte-identical compiler fixed
  point without invoking Rust.
- C/Rust differential corpus test and `tools/regen_selfhost.py`.

### Fixed

- C VM array mutation methods and a binary-op leak.
- The C `.emb` decoder now rejects malformed images without crashing.
- Windows: LF checkout for sources, path escaping in tests, POSIX-only
  bootstrap test skipped.

## [2.0.0] - 2026-11-28

### Added

- Standard library growth: `text`, `gfx` (framebuffer plus an Englishmen 3D
  renderer), and the remaining shared native functions.
- Roughly 80 global builtins and 80 value methods across arrays, strings,
  objects, numbers and booleans.
- CLI commands `check`, `fmt`, `eval` and `doc`, plus run/build flags.
- Structured diagnostic APIs (error codes, JSON output, labels, helpers).
- REPL meta-commands and session helpers.
- Completed loops, operators and literals in both backends.
- Feature guides under `docs/guides/`.
- Self-hosting roadmap (`docs/SELF_HOSTING.md`).

### Changed

- Parser hardening.

## [1.7.0] - 2026-11-22

### Changed

- **Breaking:** source files now use the `.enm` extension. The old `.em`
  extension only prints a rename warning.

## [1.6.1] - 2026-11-16

### Added

- `LICENSE` file.

### Fixed

- Corrupt `.emb` files are reported instead of crashing.

## [1.6.0] - 2026-11-07

- Last release before the changelog was reconstructed; see the git history.

## Earlier betas

`v1.0.0-beta` (2026-08-21) through `v1.5.1-beta` (2026-10-31) predate the
stable 1.x line; see the git history and tags.

[Unreleased]: https://github.com/gabytz777/englishmen/compare/v3.0.0...HEAD
[3.0.0]: https://github.com/gabytz777/englishmen/compare/v2.0.0...v3.0.0
[2.0.0]: https://github.com/gabytz777/englishmen/compare/v1.7.0...v2.0.0
[1.7.0]: https://github.com/gabytz777/englishmen/compare/v1.6.1...v1.7.0
[1.6.1]: https://github.com/gabytz777/englishmen/compare/v1.6.0...v1.6.1
[1.6.0]: https://github.com/gabytz777/englishmen/releases/tag/v1.6.0
