# Security policy

## Supported versions

Security fixes are made against the latest release on `master`. Older versions
are not patched; please upgrade with `em update`.

| Version | Supported |
| --- | --- |
| 3.x (latest) | Yes |
| < 3.0 | No |

## Reporting a vulnerability

Please **do not** open a public issue for a security problem. Report it
privately through GitHub's "Report a vulnerability" button on the repository's
Security tab (https://github.com/gabytz777/englishmen/security/advisories/new).
Include the affected version (`em --version`), your OS, and steps or a
minimal `.enm` / `.emb` file that reproduces the issue.

You can expect an acknowledgement, and we'll keep you updated until a fix is
released. Please give us reasonable time to fix the issue before disclosing it.

## Areas of particular interest

- The `.emb` decoders (Rust `bytecode.rs` and C `bootstrap-c/emb.c`), which must
  reject malformed images without crashing.
- The updater and installer (`em update`, `install.sh`): download
  verification, archive extraction, and the transactional replace.
- Native modules that touch the outside world: `fs`, `process`, `net`,
  `crypto`, and `os`.

## Known limitations (not vulnerabilities)

- `net` supports plain `http://` only; there is no TLS, so don't send secrets
  with it.
- `crypto` uses a small self-contained SHA-256 and OS-seeded randomness; it has
  not been independently audited.
- `.enm` programs and `.emb` files run with the full permissions of the user
  who runs them. Only run programs you trust.
