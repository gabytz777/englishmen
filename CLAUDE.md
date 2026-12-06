# CLAUDE.md

@AGENTS.md

## Claude Code notes

- **Read the `/docs` folder first** (see "Read the docs first" in `AGENTS.md`).
  `docs/fullselfhost/STATUS.md` and `docs/guides/` are the best starting
  points.
- Verify with `cargo test --all-targets -- --test-threads=1` (build
  `bootstrap-c/emrun` first, as CI does) before calling work done; say plainly if anything
  fails or was not run.
- Any language change must work in **both** the VM and `--interpret` backends.
- Don't commit or push unless asked.
