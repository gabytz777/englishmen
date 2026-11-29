# Stable C ABI (version 1)

This document is the versioned contract between an Englishmen `.emb` image and
the host program that executes it. Version 1 is introduced with Englishmen
3.0.0. The contract covers the C entry points in [`abi.h`](abi.h), the
language-facing `host` module, the `.emb` v2 image format, and the bootstrap
proof. **It adds no Englishmen syntax and no new language-facing keys.**

## Version history

| ABI version | Since | Changes |
| --- | --- | --- |
| 1 | 3.0.0 | `.emb` v2 image, exactly twelve native `host` primitives, exported `em_host_*` entry points, C-level version negotiation |

Three version numbers are used, all currently `1`:

* `EM_ABI_VERSION` is the highest C ABI version the runtime implements.
* `EM_ABI_MIN_VERSION` is the oldest C ABI version it still accepts.
* `EM_HOST_ABI_VERSION` versions the frozen key surface of the native `host`
  module. The `host` object contains **exactly twelve native keys** and no
  version keys or other extras.

An incompatible change requires a new ABI version on both hosts. Adding a
language-facing key is not an additive change under v1: strict conformance
rejects extra keys.

### Negotiation rules

1. A caller requests a specific version with
   `em_host_negotiate(requested, &out, &err)`. Version `0` is not a "newest"
   alias; it is rejected.
2. The host agrees on `requested` when
   `EM_ABI_MIN_VERSION <= requested <= EM_ABI_VERSION`; otherwise it returns
   `-1`, sets `err`, and leaves `out` untouched.
3. `em_host_module_version(name)` returns `EM_HOST_ABI_VERSION` for
   `EM_HOST_MODULE_NAME` (`"host"`) and `0` for unknown modules.
4. `em_host_register_versioned()` negotiates first and only installs the
   `host` import on success. `em_host_register()` is the shorthand for
   requesting `EM_ABI_VERSION`.
5. Version negotiation is a **C API** concern. Pure Englishmen code never
   calls a language-level `negotiate` or `supports` function and must not
   expect version keys on the `host` object.

## CLI surface

The Rust core exposes the developer command:

```text
em abi [--check|--version N]
```

* `em abi` prints the implemented ABI, the host module list, and the
  conformance summary.
* `em abi --check` additionally exits non-zero when the built-in `host` module
  is not exactly conforming.
* `em abi --version N` negotiates `N` and prints the agreed versions; an
  unsupported `N` exits non-zero.

The independent C host's CLI remains `emrun <image.emb> [program args...]`.
Its arguments after the image path are exposed verbatim as `host.args()`.

## Files

* [`abi.h`](abi.h) — canonical, versioned public declarations. Include this
  header to embed the host or call its primitives directly.
* [`host.h`](host.h) — compatibility header retained for older integrations.
* `value.h`, `emb.h`, `vm.h`, `builtins.h` — shared runtime headers, unchanged
  by this contract.
* [`tests/test_abi.c`](tests/test_abi.c) — conformance test for version 1.

The exported `em_host_*` entry points are:

```c
uint32_t em_host_abi_version(void);
uint32_t em_host_min_abi_version(void);
uint32_t em_host_module_version(const char *name);
const char *em_host_module_name(void);
bool em_host_supports_version(uint32_t version);
int em_host_negotiate(uint32_t requested, EmHostNegotiation *out, char **err);
int em_host_register(EmVm *vm, int argc, char **argv, char **err);
int em_host_register_versioned(EmVm *vm, uint32_t requested, int argc,
                               char **argv, EmHostNegotiation *out,
                               char **err);
EmValue *em_host_module(EmVm *vm);

int em_host_conformance(const EmValue *module, EmHostConformance *out,
                        char **err);
void em_host_conformance_free(EmHostConformance *report);
char *em_host_conformance_summary(const EmValue *module); /* caller frees */

/* Direct C entry points behind the host object's keys. */
EmValue *em_host_args(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_env(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_read_file(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_write_file(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_read_bytes(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_write_bytes(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_stdout(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_stderr(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_exit(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_cwd(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_temp_dir(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_pid(EmVm *vm, EmValue **args, size_t argc, char **err);
```

`EmHostNegotiation` carries `requested`, `agreed`, `minSupported`,
`maxSupported` and `moduleVersion`, all `uint32_t`. `EmHostConformance` carries
owned `missing`, `extra` and `nonFunctions` string arrays; release it with
`em_host_conformance_free()`. `em_host_functions[]` is the ordered,
`NULL`-terminated list of the twelve required keys and must match
`EM_HOST_FUNCTION_COUNT`.

## `.emb` format (version 2, unchanged)

Read `src/bytecode.rs`; the C decoder must match it exactly:

* magic `EMBC`, version `u16` little-endian (`2`)
* `write_chunk`: constant count, constants, function count, prototypes, code
  count, instructions
* constant tags: `0` number/f64 LE, `1` length-prefixed UTF-8 string, `2` bool
  byte, `3` null
* every instruction: tag byte, `a:u32` LE, `b:u32` LE, `line:u32` LE, `col:u32` LE
* op tags are enumerated in `bootstrap-c/emb.h` and mirror `encode_op`

A v1 host rejects image versions it does not implement; it never reinterprets a
newer image as v2.

## Host module

The stable ABI exposes exactly one native module named `host`
(`EM_HOST_MODULE_NAME`) through the existing `Import` opcode. Its object
contains exactly these twelve native keys, in this order in
`em_host_functions[]`:

* `args()` -> array of program arguments after the image path
* `env(name, fallback)` -> string or fallback/null
* `readFile(path)` -> string contents, decoded as **lossy UTF-8** (each invalid
  byte sequence becomes U+FFFD), or error object with `__hostError`
* `writeFile(path, text)` -> bool, or error object with `__hostError`
* `readBytes(path)` -> array of byte numbers, or error object
* `writeBytes(path, bytes)` -> bool, or error object
* `stdout(text)` -> bool
* `stderr(text)` -> bool
* `exit(code)` -> no return
* `cwd()` -> string
* `tempDir()` -> string
* `pid()` -> number

## Separate OS helpers

The pure standard library's OS primitives live in a separate `os` import, not
in the frozen `host` module:

* `envAll()` -> object containing every environment variable
* `spawn(command, args)` -> object with `code`, `stdout` and `stderr`
* `httpGet(url, headers)` -> object with `status`, `headers` and `body`, or error object with `__hostError`
* `httpPost(url, body, headers)` -> object with `status`, `headers` and `body`, or error object with `__hostError`

`spawn` waits for the child and captures both output streams. `httpGet` and
`httpPost` accept only `http://` URLs, cap the complete response at 8 MiB and
never use HTTPS/TLS. This module is an extension outside ABI v1; conformance
checks apply only to `host`.

There is deliberately **no** `version()`, `abiVersion`, `moduleVersion`,
`supports()` or `negotiate()` key. Strict conformance rejects a missing key, an
extra key, or a required key whose value is not native. `host.args()` receives
the process arguments after `argv[1]` (the image path), exactly like
`emrun <image.emb> [args...]`.

I/O failures and bad arguments are ordinary values shaped
`{__hostError: true, error: "..."}`, never VM errors or process aborts, except
for the deliberately non-returning `exit()`.

## Required builtins

Implement the global names listed in `selfhost/vm_runtime.enm`'s `rtGlobalEnv`,
plus `jsonEncode`/`jsonDecode`/`args`/`assert`. Method dispatch for runtime
methods may be implemented in the VM core and must cover the methods used by
the self-hosted compiler.

## Self-hosted parity

`selfhost/pure_fs_os.enm` is the pure-Englishmen mirror of this contract:

* `pfoHostHasExactAbiKeys(host)` checks the twelve required names with `keys()`
  and rejects both missing and extra keys.
* Pure wrappers depend only on that frozen set. Optional non-ABI keys
  (`stat`, `listDir`, `mkdir`, `removeFile`, `rename`, `copyFile`,
  `appendFile`) stay probed at call time and fall back to the baseline
  primitives.
* The guarded self-test injects a fake host with the exact twelve keys and
  asserts the minimal-host path; it does not fake a language-level negotiation.

Regenerate the concatenated sources after editing any self-hosted component:

```sh
python3 tools/regen_selfhost.py --root selfhost \
    --driver-from selfhost/full.enm \
    --marker '$- === combined full-self-hosting pipeline ===' \
    --out selfhost/full.enm
python3 tools/regen_selfhost.py --root selfhost \
    --driver-from selfhost/bootstrap_compile.enm \
    --marker '$- === compile-only bootstrap driver ===' \
    --out selfhost/bootstrap_compile.enm --no-vm-exec
```

Generated sources must contain no native `import` statements outside stripped
`EM_SELFTEST` guards; `import host` is the only permitted import.

## Conformance test

```sh
make -C bootstrap-c CFLAGS='-std=c11 -Wall -Wextra -Werror -O2' test-abi
make -C bootstrap-c test
```

`tests/test_abi.c` checks the version constants, the exported version entry
points, negotiation success/rejection (including version `0`), the exact
twelve-key module surface, rejection of missing/extra/non-native keys, lossy
UTF-8 `readFile`, and versioned registration with `args()` slicing. `make test`
also runs the `emrun` CLI smoke test.

## Acceptance proof

1. Build `bootstrap-c/emrun` with `make`.
2. Regenerate `selfhost/full.enm` and `selfhost/bootstrap_compile.enm` as above,
   with no native `import` statements outside guarded self-tests.
3. Use the Rust `em` binary only as a one-time oracle to emit the compiler
   image (and to refresh the checked-in seed image, once):

   ```sh
   target/debug/em run selfhost/full.enm selfhost/bootstrap_compile.enm \
       --write-emb bootstrap-c/images/em-stage0.emb -- examples/hello.enm
   ```

4. Run the seed and each later image with `emrun` via
   `bash tools/bootstrap_emrun.sh`. Stage 1 and stage 2 images must be
   byte-identical, and the stage 2 image must print exactly:

   `{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}`

   for `examples/hello.enm`. The script prints
   `rust-free bootstrap fixed point: stage1 == stage2 (byte-identical)`.
5. Run the same `.emb` with the native Rust `em run-fixed` and compare stdout
   byte-for-byte.

## Non-goals

* No linking against the Rust crate and no use of `src/vm.rs` at runtime.
* No replacement for the Rust CLI's installer/appimage/updater/repl features.
* No claim of a runtime-free bootstrap: some host program must execute bytes.
  This project makes that host small, explicit, and non-Rust.
* No new Englishmen language syntax or standard-module surface.
