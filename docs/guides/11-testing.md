# Testing with `em test`

Englishmen has a built-in test runner. Tests live beside the code they exercise, in ordinary `.enm` files:

```text
$- math.enm -$
offset = 2
function double(value)
    return value * 2
end

test "addition works"
    assert(1 + offset == 3, "addition failed")
end

test "doubling works"
    assert(double(offset) == 4)
end
```

Run them with:

```bash
em test                       # discover *.enm in the current directory
em test tests/                # discover *.enm in one directory
em test tests/math.enm        # run every test in one file
em test tests --filter double # run only names containing "double"
```

Discovery is intentionally simple: a directory argument scans only that directory (not subdirectories) for `*.enm` files; an explicit file argument is used as-is. `--filter` matches a case-sensitive substring of the test name. `--filter=value` is also accepted.

## What a test can do

A `test "name" ... end` block is a statement. Code outside `test` blocks is setup and runs before each test, so helpers and constants are shared by the whole file. Tests use the existing `assert(condition, message?)` builtin; a failed assertion reports `message` when present and `assertion failed` otherwise.

Normal `em run`, `em build`, and `em check` ignore `test` blocks rather than executing or compiling them. Adding tests therefore never changes a program's runtime output. The parser still records them in the AST as `{"kind":"Test","span":...,"name":...,"body":[...]}`.

## Output and exit status

The runner prints a TAP-like summary to stdout:

```text
TAP version 13
ok 1 - addition works
not ok 2 - doubling works # assertion failed
1..2
# pass 1
# fail 1
```

Exit status is `0` when every test passes, `1` when at least one test fails, and `2` for usage or I/O errors. Diagnostics beyond the TAP summary go to stderr.

If a test file cannot be parsed, fails to compile, or errors while running its top-level setup, the runner emits one synthetic line for that file instead of any per-test lines:

```text
not ok 1 - tests/broken.enm # could not parse test file
```

The name in a synthetic line is the file path; an assertion failure inside a test still uses the test name. The final plan and counts include the synthetic failure.

## Self-hosted parity

The same runner exists in Englishmen itself. `selfhost/test_runner.enm` is inlined into `selfhost/full.enm`, which dispatches to it when its first program argument is `test`:

```bash
em run selfhost/full.enm test tests/fixtures/em_test/pass
```

It uses the self-hosted lexer, parser, IR generator, and VM with the same discovery, filtering, and TAP stdout contract. The VM gains a parent scope for builtins and call/method hooks only in test mode; no new bytecode opcodes or host builtins are required. The Rust and self-hosted halves share fixtures under [`tests/fixtures/em_test/`](../../tests/fixtures/em_test/).

The self-hosted driver has no `host.exit` bridge on every host, so a failing run signals its nonzero status with `assert(false, "em test: N test(s) failed")`. The TAP lines still go to stdout unchanged; the host's assertion diagnostic goes to stderr. The native `em test` command uses exit status `2` for usage and I/O errors, while the self-hosted driver reports those as failed assertions.

A host that filters unknown flags before script arguments can pass a second positional argument as the filter (for example, `em run selfhost/full.enm test tests/fixtures/em_test/pass alpha`); the canonical spelling is still `--filter alpha`.
