# Self-compilation bootstrap proof

`tests/selfhost_self_compile.rs` is the round-3 proof that the
pure-Englishmen toolchain can compile its own compiler and run the result on
its own VM. It is intentionally strict: on `selfhost-base` it **fails**, because
`selfhost/bootstrap_compile.enm` (C1) does not exist yet and `full.enm` still
uses `vmRunWithRuntime` rather than the A1 import bridge.

## What the test proves

1. The host `em` binary runs the compile-only source:

   ```sh
   em run selfhost/bootstrap_compile.enm examples/hello.enm
   ```

   C1 must print exactly one compact JSON summary line with `astStatements`,
   `irInstructions`, `encodedBytes`, and `output: []`. The test captures that
   line verbatim and checks the stats are nonzero. A second native run must
   produce the identical line (determinism).

2. `selfhost/full.enm` — the inlined Englishmen lexer, parser, AST→IR code
   generator, IR encoder, and Englishmen VM — compiles
   `selfhost/bootstrap_compile.enm` itself. The documented invocation is:

   ```sh
   em run selfhost/full.enm selfhost/bootstrap_compile.enm -- examples/hello.enm
   ```

   `full.enm` prints one outer JSON summary. The test reads its `output`
   array and requires it to contain **exactly one string**, byte-for-byte
   equal to the native summary from step 1. It also checks that the outer
   summary identifies `selfhost/bootstrap_compile.enm` as the compiled script
   (via `compiler` or `source`), so the test cannot pass by compiling
   `examples/hello.enm` instead.

   This is the self-compilation claim: the pure-Englishmen compiler produced
   IR for the pure-Englishmen compiler, and the pure-Englishmen VM executed
   that IR to reproduce the native compiler's summary.

3. The three reported statistics are checked against host oracles and across
   both runs:

   ```sh
   em build examples/hello.enm --stats
   # Statistics for hello.enm
   #   constants: 1
   #   instructions: 4
   #   functions: 0

   em build examples/hello.enm --emit ast-json
   em build examples/hello.enm -o /tmp/em_self_compile_hello.emb
   ```

   `astStatements` must equal the number of top-level values in the native
   `--emit ast-json` `statements` array, `irInstructions` must equal the
   `--stats` instruction count, and `encodedBytes` must equal the size of the
   native `.emb` image. All three fields must be nonzero and identical in the
   native summary and the self-hosted `output` line.

   The outer summary from `full.enm` describes the compiler source it just
   compiled. Its `astStatements` must equal the Rust AST statement count for
   `selfhost/bootstrap_compile.enm`, and its `irInstructions`/`encodedBytes`
   must be nonzero. Native `--stats` and `.emb` numbers for the compiler source
   are collected as diagnostic context: Rust and pure code generators are not
   required to produce identical instruction sequences for a large program, so
   those two outer numbers are not cross-compared.

The test accepts a few argv shapes while looking for the one integration
actually implements: positional compiler path with or without `--`, and
`--compiler`/`--source` plus `--input` variants. Every candidate is still
subject to the same strict checks; a candidate that compiles the wrong script
or returns a different summary is rejected with a diagnostic.

## Isolation

Like `tests/selfhost_full_pipeline.rs`, every child process runs from the
manifest directory with `EM_HOME` and `EM_PROJECTS_DIR` pointed at a PID-scoped
temporary directory, `EM_NO_UPDATE_CHECK=1`, and `EM_SELFTEST` removed. The
temporary `.emb` image is deleted after its size is read. No repository file
is written by the test.

## Remaining host and import caveats

- The Rust `em` binary still starts the top-level script and supplies the
  native substrate (`args`, `fs.read`, `json.encode`, and module primitives).
  This test proves self-compilation of the compiler logic, not a hostless
  operating-system bootstrap.
- `bootstrap_compile.enm` uses imports (`fs`, `json`, `os`, `emb`, and/or the
  pure wrappers). On the base branch the pure VM's `Import` opcode raises
  `module '...' needs a native module; imports are not self-hosted yet`.
  A1's `vmRunWithImports(ir, imports)` and A2's pure module objects must be
  wired into `full.enm` before the self-hosted stage can run.
- `full.enm` currently calls `vmRunWithRuntime(irFull)` with no import table.
  Parent integration must switch that call (or add the wrapper) while keeping
  the existing native-free pipeline tests green.
- Englishmen has no local `.enm` imports: every self-hosted library is a
  self-contained file with prefixed global names. Only native modules are
  reference oracles; the pure `bytes`/`project`/`string`/`json` wrappers are
  preferred when building the import table.
- The compiled bootstrap compiler reads the target path from `args()`, which
  is currently the full process argv. The chosen argv form must leave
  `examples/hello.enm` visible to the compiled program; the test's diagnostics
  show all rejected forms if integration changes that convention.

## Verification

```sh
cargo test --test selfhost_self_compile -- --nocapture
cargo test --all-targets
rustfmt --check --edition 2021 tests/selfhost_self_compile.rs
```

Before A1/A2/C1 are integrated, the expected outcome is a failure naming the
missing `selfhost/bootstrap_compile.enm` or an `Import` opcode error. Do not
replace the assertions with a skip: the value of this test is that it starts
failing as soon as the self-hosting chain is broken.
