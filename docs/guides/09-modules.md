# Modules

`import <name>` loads a standard module into the current scope. All modules are compiled into the `em` binary; no Python, Node, or external tools are required.

```text
import math
import string
import json
import fs
import os
import gfx

say(math.sqrt(25))
say(string.upper("hello"))
```

## Available modules

| Module | Highlights |
| --- | --- |
| `math` | Trig, powers, rounding, GCD/LCM, primes, constants |
| `time` | `now`, `sleep`, date/time parts, `format`, `iso`, `isoUtc`, `millis`, `elapsed` |
| `qrc` | `make(text, path)` writes a QR-code PNG |
| `cowsay` | `say(text)` prints ASCII-art speech |
| `string` | Case, `pad`, splitting, joining, predicates, repeat/trim helpers |
| `json` | `encode`, `decode`, `pretty`, `isValid`, `get`, `set` |
| `fs` | `read`, `write`, `append`, `exists`, `list`, `mkdir`, `remove`, `copy`, `move`, `metadata`, `size` |
| `os` | `name`, `arch`, `platform`, `args`, `env`, `cwd`, `tempDir`, `homeDir`, `pid`, `version` |
| `random` | `float`, `int`, `choice`, `sample`, `shuffle`, `seed`, `uuid` |
| `collections` | Sorting, ranges, sums, zip/enumerate/chunk/windows, `frequencies`, set operations (`union`, `intersection`, `difference`), object helpers |
| `gfx` | `canvas(w, h)` with `set`, `get`, `clear`, `text`, `save` |
| `text` | `words`, `title`, case conversion, `slug`, whitespace cleanup, `indent`/`dedent`, `isPalindrome`, `levenshtein` |
| `bytes` | Binary buffers, hex helpers, little-endian `u8`–`u64`/`i16`–`i64`/`f64`, binary file I/O |
| `emb` | `encode`, `write`, `encodeOp`, `magic`, `version` — build a `.emb` image |
| `project` | `parse`, `load`, `get`, `section`, `name`, `version`, `main`, `default`, `write` — `.emc` manifests |
| `path` | Lexical `join`, `dirname`, `basename`, `extname`, `stem`, `normalize`, `parts`, `isAbsolute` for paths that need not exist |
| `regex` | `test`, `match`, `replace`, `groups`, `split`, `escape`: literals, classes, `.`, anchors, groups, alternation, quantifiers and `i`/`g`/`m` flags |
| `process` | `args`, `env`, `exit`, `spawn` with captured `code`, `stdout` and `stderr` |
| `net` | `httpGet`, `httpPost` for `http://` URLs, with an 8 MiB response limit |
| `crypto` | `sha256` for text or bytes, `randomBytes`, RFC-4122 v4 `uuid` |

`text` complements `string` with whole-text helpers: `text.snake("HTTP Server")` is `http_server`, `text.wrap("a b c", 2)` splits into lines, and `text.levenshtein("kitten", "sitting")` is `3`. Case conversion and palindrome checks handle Unicode (including full case folding for `ß`).

`time`, `path`, `regex`, `process`, `net` and `crypto` are the standard-library gap modules. `path.basename` accepts an optional suffix, `path.extname` includes the leading dot, and `path.join` keeps absolute parts as ordinary path components. `path.normalize("a/./b/../c")` is `a/c` (purely lexical; a leading `..` on a relative path is kept), and `path.parts` splits a path into its components. `regex.replace` expands `$0`–`$9` and `$$`; `regex.groups` returns the first match followed by its capture groups (`null` for a group that did not take part, or `null` overall when nothing matches); `regex.split` splits text on every match; `regex.escape` quotes metacharacters so text matches literally. Lookaround and backreferences are not supported.

`collections.frequencies(items)` counts each item (keyed by its text), `collections.windows(items, n)` returns every run of `n` neighbours, and `union`/`intersection`/`difference` combine two arrays in first-seen order without duplicates.

Run `em doc <module>` (for example `em doc path`) to list a module's functions and constants. `process.env()` without arguments returns all environment variables as an object. `net` is `http://` only and does not provide HTTPS/TLS.

## Example: files and JSON

```text
import json
import fs

data = {name: "Alex", scores: [9, 7, 10]}
fs.write("data.json", json.encode(data))
loaded = json.decode(fs.read("data.json"))
say(loaded.name)
```

## Module vs global APIs

Some names exist both as global builtins and module functions. Globals are convenient for one-off scripts; modules group related operations and are preferred for larger programs. Where semantics differ, the module form follows the behaviour documented in its guide (for example, `string.pad` alignment names and JSON cycle errors).

`import gfx` powers the bundled 3D renderer in `renderer/render.enm`. `renderer/render_ascii.enm` instead uses a character framebuffer with `math` and needs no `gfx` import.
