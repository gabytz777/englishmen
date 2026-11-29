# 11. Stable C ABI

Englishmen 3.0.0 defines a **versioned stable ABI** for programs that execute
compiled `.emb` images. It is the contract between the independent C host
`bootstrap-c/emrun`, any other embedder, and the single native `host` module
available to images. It adds no new language syntax and no new language-facing
keys.

The authoritative specification is [`bootstrap-c/ABI.md`](../../bootstrap-c/ABI.md);
this guide is the practical entry point.

## Versions at a glance

| Item | Value | Meaning |
| --- | --- | --- |
| `EM_ABI_VERSION` | `1` | Highest C ABI version implemented |
| `EM_ABI_MIN_VERSION` | `1` | Oldest C ABI version still accepted |
| `EM_HOST_ABI_VERSION` | `1` | Version of the frozen `host` module key surface |
| `.emb` image version | `2` | Bytecode image format (unchanged by ABI v1) |

The `host` object contains **exactly twelve native keys**. There is no
`version()` key and no `abiVersion`, `moduleVersion`, `supports()` or
`negotiate()` key. Adding or removing a key requires a new ABI version on both
hosts, not an additive v1 extension.

## Using the `host` object from Englishmen

Images see exactly one native module, `host`, with these keys:

```text
args, env, readFile, writeFile, readBytes, writeBytes,
stdout, stderr, exit, cwd, tempDir, pid
```

```enm
import host

say("arguments: " + toString(len(host.args())))
say("cwd: " + host.cwd())
text = host.readFile("hello.txt")   -- invalid UTF-8 becomes U+FFFD
host.stdout(text)
```

For `emrun <image.emb> alpha beta`, `host.args()` returns `["alpha", "beta"]`.
`host.readFile()` returns a string decoded lossily from UTF-8, so invalid byte
sequences appear as U+FFFD; use `host.readBytes()` for byte-exact data. I/O and
argument failures are ordinary `{__hostError: true, error: "..."}` values, not
VM errors. Only `exit()` does not return.

Optional conveniences such as `stat`, `listDir`, `mkdir`, `removeFile`,
`rename`, `copyFile` and `appendFile` are **not** part of the ABI. Probe them at
call time and fall back to the twelve frozen primitives:

```enm
import host

if host.get("mkdir", null) != null
    host.mkdir("out")
else
    host.writeFile("out/.keep", "")
end
```

`selfhost/pure_fs_os.enm` does exactly this. Its `pfoHostHasExactAbiKeys(host)`
checks that a host has no missing or extra keys, and its self-test injects a
minimal host with exactly the twelve required keys.

## Version negotiation and the `em abi` command

Negotiation is a **C API** operation, not an Englishmen function:

```c
#include "abi.h"

EmHostNegotiation negotiation;
if (em_host_negotiate(EM_ABI_VERSION, &negotiation, &err) == 0) {
    /* negotiation.agreed == 1, moduleVersion == EM_HOST_ABI_VERSION */
}
```

Version `0` is rejected; only `1` is supported by this host. Embedders can also
ask `em_host_module_version("host")` for the module contract version and
`em_host_conformance(module, &report, &err)` for a strict missing/extra/non-native
key report. `em_host_functions[]` lists the twelve required keys.

The Rust CLI mirrors those checks with developer tooling:

```text
em abi [--check|--version N]
```

* `em abi` prints the implemented ABI and the built-in `host` conformance
  summary.
* `em abi --check` exits non-zero if `host` is not exactly conforming.
* `em abi --version 1` negotiates version `1` and prints the agreed versions.

This command is developer tooling. It does not add a language feature.

## Embedding in C

```c
#include "abi.h"

EmVm *vm = em_vm_new();
EmHostNegotiation negotiation;
char *err = NULL;

em_builtins_register(vm, &err);
if (em_host_register_versioned(vm, EM_ABI_VERSION, argc, argv,
                               &negotiation, &err) == 0) {
    em_vm_run(vm, &image->root, &err); /* image loaded with em_emb_parse_file */
}
```

`em_host_register(vm, argc, argv, &err)` remains the shorthand for requesting
`EM_ABI_VERSION`. Pass the process `argc`/`argv` unchanged: `argv[1]` is the
image path, so `host.args()` returns `argv[2..]`.

Every host primitive is also an exported C entry point (`em_host_args`,
`em_host_env`, `em_host_read_file`, …, `em_host_pid`), so an embedder can install
them individually. Include [`bootstrap-c/abi.h`](../../bootstrap-c/abi.h) rather
than redeclaring these functions by hand; `host.h` is kept only as a
compatibility header.

## Verification

```sh
make -C bootstrap-c CFLAGS='-std=c11 -Wall -Wextra -Werror -O2' test-abi
make -C bootstrap-c test
bash tools/bootstrap_emrun.sh
```

The conformance test checks constants, C-level negotiation, the exact twelve
`host` keys, lossy UTF-8 `readFile`, and versioned registration with argument
slicing. `bootstrap_emrun.sh` builds `emrun` from the C sources, compiles the
current compiler source twice with the checked-in seed image, requires both
images to be byte-identical, and prints the exact proof lines:

```text
rust-free bootstrap fixed point: stage1 == stage2 (byte-identical)
{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}
```
