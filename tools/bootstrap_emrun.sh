#!/usr/bin/env bash
# Rust-free bootstrap fixed point.
#
# The checked-in seed image is the only compiler binary this script needs.
# Every later image is produced by the independent C host `emrun`; this chain
# never invokes the Rust toolchain or a Rust-built `em` binary.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

expected='{"astStatements":1,"encodedBytes":104,"irInstructions":4,"output":[]}'
seed='bootstrap-c/images/em-stage0.emb'
source='selfhost/bootstrap_compile.enm'

if [[ ! -f "$seed" ]]; then
    echo "bootstrap_emrun: missing seed image $seed" >&2
    exit 1
fi
if [[ "$(head -c 4 "$seed")" != 'EMBC' ]]; then
    echo "bootstrap_emrun: seed image has no EMBC magic header" >&2
    exit 1
fi

make -C bootstrap-c clean >/dev/null
make -C bootstrap-c CFLAGS='-std=c11 -Wall -Wextra -Werror -O2' >/dev/null
test -x bootstrap-c/emrun

work="$(mktemp -d "${TMPDIR:-/tmp}/em-bootstrap-emrun.XXXXXX")"
trap 'rm -rf "$work"' EXIT

run_emrun() {
    bootstrap-c/emrun "$@"
}

# Stage 1: seed image compiles the current compile-only driver source.
run_emrun "$seed" --write-emb "$work/stage1.emb" "$source" >/dev/null

# Stage 2: stage 1 compiles the same source. A byte-identical result proves
# the compiler image is a fixed point of itself.
run_emrun "$work/stage1.emb" --write-emb "$work/stage2.emb" "$source" >/dev/null
cmp -s "$work/stage1.emb" "$work/stage2.emb" || {
    echo "bootstrap_emrun: stage1 and stage2 images differ" >&2
    exit 1
}

# The stage 2 image must still compile and classify the proof program.
actual="$(run_emrun "$work/stage2.emb" examples/hello.enm)"
if [[ "$actual" != "$expected" ]]; then
    echo "bootstrap_emrun: expected $expected" >&2
    echo "bootstrap_emrun: actual   $actual" >&2
    exit 1
fi

echo "rust-free bootstrap fixed point: stage1 == stage2 (byte-identical)"
echo "$actual"
