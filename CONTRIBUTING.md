# Contributing to Englishmen

Thanks for helping! Englishmen (`em`) is an English-inspired, beginner-friendly
language written in Rust, with a self-hosted compiler in `selfhost/` and an
independent C host in `bootstrap-c/`.

Start with [`AGENTS.md`](AGENTS.md): it has the source layout, the rules for
language changes, and the test environment notes. It is written for AI agents
but is equally the best map for humans. Also read the [`docs/`](docs/) folder
(`docs/guides/` for the language, `docs/fullselfhost/STATUS.md` for the
self-hosting pipeline).

## Setup

You need a stable Rust toolchain ([rustup](https://rustup.rs)) and a C compiler
(`cc`, `make`) for the bootstrap host.

```bash
cargo build
cargo run -- examples/hello.enm
```

## Before you open a pull request

Run what CI runs:

```bash
make -C bootstrap-c CFLAGS='-std=c11 -Wall -Wextra -Werror -O2' && make -C bootstrap-c check-sources
cargo test --all-targets -- --test-threads=1
bash tools/bootstrap_emrun.sh
```

Also:

- Language changes must work in **both** the VM and `--interpret` backends,
  and keep `selfhost/` and `bootstrap-c/` in parity (see `AGENTS.md`).
- Don't hand-edit generated self-hosted sources; use `tools/regen_selfhost.py`.
- Add tests (Rust integration tests, or `.enm` files with `test "name"` blocks
  run by `em test`) and update the relevant docs, `README.md` and
  `CHANGELOG.md`.
- Keep Linux and Windows builds working.
- Don't add dependencies without discussing it first.

## Commits and pull requests

- Use [Conventional Commits](https://www.conventionalcommits.org/):
  `feat:`, `fix:`, `docs:`, `test:`, `chore:`; `feat!:` for breaking changes.
- Keep pull requests focused, branch from `master`, and describe what changed
  and how you tested it.

## Reporting bugs

Open an issue with the `em --version` output, your OS, a minimal `.enm`
program that reproduces the problem, and the expected versus actual output.
For security problems, follow [`SECURITY.md`](SECURITY.md) instead.

By contributing you agree that your contributions are licensed under the
project's license (see `LICENSE`).
