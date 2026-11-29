# 3.0.0 status: full self-hosting pipeline

Englishmen 3.0.0 is the self-hosted release. The compiler pipeline (lexer,
parser, AST → IR, IR → bytes, VM, and runtime) exists in `selfhost/*.enm`, and
`bootstrap-c/emrun` is an independent C11 host for the version 2 `.emb` images
that pipeline produces. The Rust `em` CLI remains the normal host for `.enm`
source files and the one-time oracle used to emit the compiler image in the
acceptance proof. This document does not claim a Rust-free seed chain; that is
separate work.

The earlier round-2 work items landed on `selfhost-base` as PRs #30–#35,
cross-reviewed and merged sequentially.

| Layer | Pure-Englishmen implementation | Native reference |
| --- | --- | --- |
| Lex / parse / AST JSON | `selfhost/compiler.enm` | `selfhost/emit.enm` |
| AST → `emb` IR | `selfhost/codegen_ir.enm` (`cgCodegen`) | `src/compiler.rs` |
| IR → bytes | `selfhost/ir_encode.enm` (`ieEncode`) | `emb.encode` / `bytecode::serialize` |
| Byte buffers | `selfhost/lib_bytes.enm` (`bt*`) | `bytes` module |
| `.emc` manifests | `selfhost/lib_project.enm` (`pj*`) | `project` module |
| Bytecode VM | `selfhost/vm_core.enm` (`vmRun`) | `src/vm.rs` |
| Runtime / builtins | `selfhost/vm_runtime.enm` (`vmRunWithRuntime`) | `src/runtime.rs` |

## Combined entry point

`selfhost/full.enm` inlines the seven self-contained `.enm` pieces (self-test
and CLI tails removed) and adds a driver. It reads one source file and prints
one JSON line with the AST statement count, IR instruction count, encoded byte
count, and the output array produced by the self-hosted runtime:

```sh
em run selfhost/full.enm examples/objects.enm
```

Round-2 parity tests verified output identical to `em run <example>` for
`hello.enm`, `conditions.enm`, `arrays.enm`, `example.enm`, `objects.enm`, and
`objects-api.enm`. `cargo test --all-targets` passes with those parity tests
enabled.

## Built-in test runner

`selfhost/test_runner.enm` is inlined into `selfhost/full.enm`. When the first
program argument is `test`, the driver calls it instead of compiling the source
file:

```sh
em run selfhost/full.enm test tests/fixtures/em_test/pass
```

It uses the self-hosted lexer/parser, IR generator, and VM. The non-test
statements run once as a fixture; each test body gets a snapshot of the
resulting globals. Parse, compile, and setup failures become one synthetic
`not ok <n> - <filename> # <error>` line, matching the native `em test` runner.
See [the testing guide](../guides/11-testing.md).

## C bootstrap host

`bootstrap-c/emrun` loads a version 2 `.emb` image, registers the global
builtins and the `host` import, and runs the root chunk. It does not link the
Rust crate and does not execute `.enm` source directly.

```sh
make -C bootstrap-c CFLAGS='-std=c11 -Wall -Wextra -Werror -O2'
make -C bootstrap-c check-sources
test -x bootstrap-c/emrun
```

The acceptance proof for `examples/hello.enm` requires this exact stdout from
the C host, byte-for-byte identical to `em run-fixed` on the same image:

```text
{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}
```

The Rust `em` binary emits the compiler image from `selfhost/full.enm` once;
`bootstrap-c/emrun` is the execution host for that image. See
[bootstrap-c/ABI.md](../../bootstrap-c/ABI.md) and
[BOOTSTRAP.md](BOOTSTRAP.md).

## Supported image contract

Version 2 images produced by the pure Englishmen compiler use **only** the
`host` module. The C runtime supplies it through the `Import` opcode with
exactly twelve native keys: `args`, `env`, `readFile`, `writeFile`,
`readBytes`, `writeBytes`, `stdout`, `stderr`, `exit`, `cwd`, `tempDir`, and
`pid`; `readFile` decodes bytes as lossy UTF-8 (invalid sequences become U+FFFD).
Stable C ABI v1 keeps that object frozen — no version keys, no
`version()` key, and no extra helpers — and puts version negotiation in
`abi.h` (`em_host_negotiate`, `em_host_module_version`,
`em_host_conformance`). `bootstrap-c/tests/test_abi.c` checks conformance, and
the Rust CLI mirrors it with `em abi [--check|--version N]`. The pure-Englishmen
mirror (`selfhost/pure_fs_os.enm`) checks the exact key set with
`pfoHostHasExactAbiKeys()` and falls back to the baseline primitives when
non-ABI conveniences are absent.

Native modules — `fs`, `json`, `os`, `emb`, `bytes`, `project`, `math`,
`cowsay`, and `string` — are **not** part of the image contract. Generated
images must not depend on them; pure wrappers in `selfhost/pure_*.enm` provide
their Englishmen-level equivalents on top of `host` primitives. Those native
modules remain available when running `.enm` source with the Rust `em` CLI, but
an image intended for `emrun` must import only `host`.

## Driver flags

The driver accepts two flags before reading the source:

```sh
em run selfhost/full.enm examples/hello.enm --write-emb /tmp/hello.emb
em run selfhost/full.enm examples/hello.enm --write-emb /tmp/hello.emb -- user-arg
```

- `--write-emb <path>` writes the pure encoder's `encodedFull` byte array to
  `<path>` with the `writeBytes(path, bytes)` primitive. The JSON summary
  format is unchanged: one line with `source`, `astStatements`,
  `irInstructions`, `encodedBytes`, and `output`. No extra text is printed.
- `--` stops driver parsing. The source is the first non-flag argument after
  `full.enm` and before `--`; arguments after `--` are collected in
  `programArgsFull` and left for the compiled program's `args()` wiring.
- The generated sources import only `host`; `writeBytes` is available from the
  Rust oracle and from the C runtime through that bridge.

An image written by `--write-emb` loads with `em run-fixed <path>` and prints the
same lines as `em run <source>`.

## What is still native

- A Rust-built `em` executable is still needed to *run* `.enm` source, including
  `full.enm`, and to emit the first compiler image for the bootstrap proof.
  `emrun` only executes already-compiled images.
- Native modules are host or oracle facilities, not dependencies of a
  version 2 image produced by the pure compiler (see the image contract above).
- `emrun` is a bytecode host, not a replacement for the Rust CLI's installer,
  updater, REPL, or AppImage tooling.
- Englishmen cannot observe NaN sign or payload, so non-canonical NaNs are
  canonicalized to positive quiet NaN.
- Some runtime details are not reproduced: source spans and suggestion hints
  in errors, the 512-frame depth limit, exact arity validation messages, and
  host intrinsics for delegated globals.
- Local `.enm` imports do not exist, so the combined file is generated by
  concatenation rather than by an import graph.

## Language subset covered

Literals, `say`, variable define/get/assign (including compound and postfix),
unary and binary operators, short-circuit `and`/`or`/`??`, blocks,
`if`/`else`, `while`/`repeat`/`for`, `break`/`continue`, function declarations
and calls, closures, ternaries, arrays, and object literals and property/index
access. `test "name" ... end` blocks are parsed into the AST but skipped by
normal compilation; only the built-in test runner executes them. Unsupported
AST nodes raise explicit errors instead of emitting bad bytecode.
