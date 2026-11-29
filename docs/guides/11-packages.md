# Packages

Englishmen has an offline package manager built into the `em` command. It
records dependencies in `englishmen.emc`, resolves them from your project, and
writes a reproducible `englishmen.lock` file. There is no registry service and
no network lookup during `em install`.

These commands are developer tooling, not language syntax; they are not counted
in the language-feature catalogue in the [README](../../README.md).

## Adding and removing a dependency

Run package commands from a project directory containing `englishmen.emc`:

```bash
em add alpha
em add https://example.com/beta.git
em remove alpha
```

`em add alpha` records the local package path `packages/alpha` under a
`[dependencies]` section:

```toml
name = "MyProject"
version = "1.0.0"
main = "main.enm"

[dependencies]
alpha = "packages/alpha"
beta = "https://example.com/beta.git"
```

A value beginning with `git+`, `http://`, `https://`, `ssh://`, or `git@`, or
ending in `.git`, is treated as a git source. Its dependency key is the last
path component with `.git` removed, so the beta URL above is keyed as `beta`.
`em remove <name>` removes that key; the empty `[dependencies]` section is
removed too. Each command prints `Added <name>` or `Removed <name>` on stdout.

## Installing offline

```bash
em install
```

Inside a project, `em install` installs the dependencies recorded in
`englishmen.emc`. Outside a project it keeps its existing meaning: it installs
or upgrades the Englishmen runtime itself.

For every dependency, `em install` looks for the package files under
`packages/<name>`. Local packages are already there. Git packages must also
have a checkout there — Englishmen never fetches or clones during install, so a
fresh git dependency fails with an offline error until you place its files in
`packages/<name>` yourself. The package version comes from its own
`englishmen.emc`, defaulting to `0.0.0` when that field is absent.

After a successful install, stdout has one line per dependency:

```text
Installed alpha 1.2.3
```

With no dependencies, `em install` prints `No dependencies to install`.

## The lockfile

`em install` writes `englishmen.lock` with exactly LF line endings and a final
newline:

```text
[metadata]
lockVersion = "1"

[packages]
alpha = "1.2.3|abcdef..."
beta = "0.1.0|1234..."
```

Package names are sorted lexicographically. Each value is `version|checksum`,
where the checksum is lowercase-hex SHA-256 over the whole package directory:

1. Collect every regular file recursively.
2. Convert each relative path to `/`-separated UTF-8.
3. Sort the paths lexicographically by bytes.
4. For each file, feed `path_bytes + 0x00 + decimal_byte_length + 0x0a +
   raw_file_bytes` into SHA-256.

The same computation is available to self-hosted programs through
`pcpPackageModule().checksum(files)`, where each file is
`{path: <relative path>, bytes: <array of bytes>}`. On a later `em install`, a
changed directory produces `Checksum mismatch for package '<name>'` instead of
silently changing the locked version. A matching lockfile entry is verified and
rewritten byte-identically.

## Self-hosted parity

[`selfhost/pure_packages.enm`](../../selfhost/pure_packages.enm) contains the
same logic in pure Englishmen. It is inlined into `selfhost/full.enm` and
`selfhost/bootstrap_compile.enm`, so the C bootstrap VM can run it. The module
object exposes `add`, `checksum`, `dependencies`, `installPlan`, `lockText`,
`parseLock`, `remove`, `sha256` and `sourceInfo`; all functions work on text and
byte arrays, leaving file I/O to the host. It has no native imports and no new
language builtins.
