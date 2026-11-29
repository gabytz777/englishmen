# Pure module objects and the import bridge

`selfhost/lib_modules.enm` is the A2 deliverable for round 3 of the
[full-selfhosting contract](ROUND3_CONTRACT.md). It supplies pure-Englishmen
replacements for the native `string` and `json` modules as ordinary objects
that the A1 import bridge can bind into a program's global environment.

The file is self-contained: there are no local `.enm` imports, every global
helper is prefixed with `lm`, and every local variable is prefixed with its
function name (for example `lmStringTrim_first`, `lmSelfTest_path`) so
concatenating it into `selfhost/full.enm` cannot shadow a caller's `i`, `text`,
`key`, or other common names. `os` is imported at the top only to read the
`EM_SELFTEST` guard; native `string` and `json` are imported **only** inside
the final guard and are used exclusively as oracles.

## Module-object shape

```js
lmStringModule() -> {
    upper: <function>, lower: <function>, trim: <function>,
    split: <function>, contains: <function>, ... }

lmJsonModule() -> {
    encode: <function>, decode: <function>, get: <function>,
    set: <function>, pretty: <function>, isValid: <function> }

lmAllModules() -> {string: lmStringModule(), json: lmJsonModule()}
```

Each value is an Englishmen function whose first argument is the native
module's first argument (`text` for `string.*`, `value` or `root` for
`json.*`). There is no receiver and no hidden state. Objects are built with
`{}.set("name", fn)`, so keys are stored in the same sorted `BTreeMap` order
as native module fields.

Call sites are identical to native module calls after the bridge binds the
object:

```js
modules = lmAllModules()
modules.string.upper("hello")       // "HELLO"
modules.json.get(modules.json.decode("{\"a\":1}"), "a")  // 1
```

Note that a module object with a `get` key shadows the object `get` *method*.
Use `keys()` and `values()` for reflection on a module object, and call the
exported function directly for JSON path lookups.

## Function coverage

### `string` module object

All 23 keys of the native `string` module are present:

`length`, `charAt`, `indexOf`, `lastIndexOf`, `substring`, `lines`, `upper`,
`lower`, `trim`, `split`, `join`, `replace`, `reverse`, `repeat`, `pad`,
`contains`, `startsWith`, `endsWith`, `isDigit`, `isAlpha`, `isAlphanumeric`,
`isWhitespace`, `isEmpty`.

The native runtime method surface is covered as well, including the keys
requested for round 3:

`replaceAll`, `slice`, `toNumber`, `capitalize`, `titleCase`, `padLeft`,
`padRight`, `chars`, `swapCase`, `isBlank`, `truncate`, plus an `isNumeric`
alias whose `isDigit` method semantics are kept separate from the ASCII-only
module `isDigit`.

Semantics follow the oracle that owns each name:

- Names that exist in the native **module** follow module semantics:
  `replace` replaces every match, `charAt` and `substring` validate indexes,
  `isDigit` accepts ASCII digits only, and `pad` takes its alignment as a
  fourth argument (`left`, `right`, `both`, or `center`).
- Names that only exist as native **string methods** follow method semantics:
  `slice` clamps negative/out-of-range indexes, `toNumber` returns `null`
  instead of raising, `capitalize` leaves the rest of the text untouched,
  `padLeft`/`padRight` repeat and truncate the fill string, and `isBlank`
  treats the empty string as blank.
- Character operations are character-indexed, not byte-indexed, including
  `indexOf`, `lastIndexOf`, `slice`, `substring`, `chars` and `repeat`'s size
  guard.

Englishmen functions have fixed arity. Optional native arguments are passed
explicitly as `null`: `slice(text, start, null)`, `substring(text, start,
null)`, `pad(text, width, null, null)`, `padLeft(text, width, null)`,
`truncate(text, width, null)`, and `join(items, null)`. `null` never becomes
JSON output or a string value; it always means "use the native default".

### `json` module object

All six native keys are present: `encode`, `decode`, `pretty`, `isValid`,
`get`, `set`.

- `encode`/`pretty` serialize `null`, booleans, finite numbers, strings,
  arrays and objects. Object keys use `keys()` order, which is the native
  sorted order. Strings escape `"`, `\\`, control characters below U+0020,
  and the short forms `\b`, `\f`, `\n`, `\r`, `\t`, matching
  `src/modules/json.rs`.
- `decode` implements the same JSON subset as a character-array parser:
  whitespace, literals, strings with `\uXXXX` and surrogate pairs, numbers
  (no leading zeros), arrays and objects. `isValid` shares that parser and
  returns `false` instead of raising.
- `get` resolves dotted paths through objects and arrays; missing paths yield
  `null`. `set` creates missing objects, appends at `array.length`, and
  mutates shared containers so the returned root matches native aliasing.

Functions and compiled closures are not JSON values, matching native.

## How the import bridge consumes these objects

The A1 bridge extends the self-hosted VM with `vmRunWithImports(ir, imports)`.
`imports` is an object mapping module name to a module object. The parent
driver builds it once with:

```js
imports = lmAllModules()
vmRunWithImports(irFull, imports)
```

On an `Import` opcode the VM binds `imports.get(moduleName)` into the global
environment under that name. Because the bound value has the same shape as a
native module object, existing calls such as `string.upper(...)`,
`json.encode(...)` and `json.get(...)` need no rewriting. A missing module
raises an error listing the available names (`string`, `json`); callers can
add the remaining native-only modules to the same table without changing this
file.

`vmRunWithRuntime(ir)` remains a wrapper that passes an empty table, so
existing callers and the B2 driver are unaffected until the parent wires the
table after A1/A2 merge.

## Self-tests and parity results

With `EM_SELFTEST=1`, `em run selfhost/lib_modules.enm` compares every exported
function against the native module or method on 24 string fixtures (empty and
whitespace text, ASCII, case mixtures, punctuation, CRLF/newlines, tabs,
Unicode BMP and supplementary characters, Greek, Cyrillic, `ß` and `İ`) and on
a JSON fixture set covering every representable value type, escapes, surrogate
pairs, malformed inputs, dotted `get` paths and `set` paths. It prints exactly
`ok`; with the variable unset it prints nothing. Both the compiler/VM and the
tree-walking interpreter pass.

## Caveats

- Unicode case mapping and character classes cover ASCII, Latin-1, common
  Latin Extended-A, Greek, Cyrillic, the scripts in the fixture set, and the
  Unicode whitespace set. Full Unicode casing/alphabetic tables are not
  reproduced for rare scripts or context-sensitive rules beyond the tested
  expansions (`ß` → `SS`, `İ` → `i` + combining dot).
- Error text is produced with `assert(false, message)`, so the engine prefixes
  it with `Assertion failed: `. Core messages match native; the inline
  self-tests compare successful values rather than exception text.
- Literal `{` and `}` in Englishmen source strings are written as `{{` and
  `}}`; this is a source-level escaping rule, not a behavior difference in
  the module objects.
- `string` and `json` are never used by the implementation. Native globals
  (`len`, `type`, `toString`, `toNumber`, `charCode`, `fromCharCode`, `floor`,
  `pow`, `isNaN`, `assert`, `jsonEncode` in the self-test only) are the only
  host substrate.
