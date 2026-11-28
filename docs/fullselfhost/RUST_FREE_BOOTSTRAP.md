# Rust-free bootstrap fixed point

Version 3.0.0 closes the remaining bootstrap gap: after one checked-in seed
image, **no Rust binary is needed to produce further compiler images**. The
Rust CLI is no longer part of the compiler production chain.

## What is checked in

`bootstrap-c/images/em-stage0.emb` is a version 2 `EMBC` image of the
compile-only self-hosting driver (`selfhost/bootstrap_compile.enm`). It was
emitted once with the Rust oracle:

```sh
cargo run --quiet -- run selfhost/full.enm selfhost/bootstrap_compile.enm \
  --write-emb bootstrap-c/images/em-stage0.emb -- examples/hello.enm
```

The trailing `-- examples/hello.enm` is required: `full.enm` runs its own
self-hosted VM once while emitting the image, and that VM needs a program
argument.

## The Rust-free chain

```sh
bash tools/bootstrap_emrun.sh
```

The script only uses `cc`, `make`, and `bootstrap-c/emrun`:

1. Build `emrun` from `bootstrap-c/` with strict warnings enabled.
2. Run the seed image to compile `selfhost/bootstrap_compile.enm` into
   `stage1.emb`, using the driver's `--write-emb` flag and the global
   `writeBytes` builtin.
3. Run `stage1.emb` to compile the *same* source into `stage2.emb`.
4. Assert `stage1.emb` and `stage2.emb` are byte-identical. This is the
   compiler fixed point: the compiler can reproduce itself exactly.
5. Run `stage2.emb` on `examples/hello.enm` and assert the exact line:

   ```text
   {"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}
   ```

`tests/selfhost_bootstrap_fixed_point.rs` runs the script and also asserts
that the script contains no invocation of the Rust toolchain.

## What still needs a host

A host program is always required to execute bytes. In 3.0.0 that host is the
small C runtime `bootstrap-c/emrun`; it does not link against the Rust crate.
The C host must be compiled with a C compiler. This is a runtime-free
bootstrap in the sense that matters for the language toolchain: no Rust
compiler, no Rust VM, and no Rust CLI are needed to build the next generation
of compiler images.

The full pipeline image (`selfhost/full.enm` compiled to `.emb`) also runs on
`emrun` and prints the self-hosted VM's output, e.g. for `examples/hello.enm`:

```text
{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":["Hello, world!"],"source":"examples/hello.enm"}
```

## Regenerating sources after a compiler change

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

After any change to the compiler source or driver, re-emit the seed image with
the Rust oracle once and commit the new seed. Then `bash tools/bootstrap_emrun.sh`
must again reach a byte-identical fixed point.
