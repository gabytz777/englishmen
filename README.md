# Englishmen

[![Watch the 30-second Englishmen launch video](docs/media/englishmen-launch.jpg)](docs/media/englishmen-launch.mp4)

Englishmen is an English-inspired, beginner-friendly general-purpose programming
language. The normal `em` command-line tool, compiler, and VM are implemented in
Rust; release 3.0.0 also includes an independent C11 bootstrap host for the
bytecode images produced by the pure-Englishmen compiler. It uses `.enm` source
files and the `em` command-line tool to run them.

```text
$- Your first Englishmen program -$

say("Hello, world!")
```

```bash
em hello.enm
```

## Contents

- [Why Englishmen exists](#why-englishmen-exists)
- [Installation](#installation)
- [Updating Englishmen](#updating-englishmen)
- [Standalone executables](#standalone-executables)
- [Running programs](#running-programs)
- [Developer commands](#developer-commands)
- [Package manager](#package-manager)
- [Language tour](#language-tour)
- [Feature catalogue and guides](#feature-catalogue-and-guides)
- [Project structure](#project-structure)
- [Examples](#examples)
- [Compiler](#compiler)
- [Self-hosting roadmap](#self-hosting-roadmap)
- [License](#license)

## Why Englishmen exists

Most beginner languages either dumb down programming into blocks/visual tools,
or throw learners straight into C-family punctuation soup. Englishmen aims for
a middle ground: real, predictable, parseable syntax that reads like plain
English sentences — `if age >= 18`, `say("Hello")`, `for person in people` —
without trying to understand arbitrary natural language. It has a controlled
grammar, not an AI sentence parser.

**Current status: compiled to Englishmen bytecode.** Programs are lexed,
parsed into an AST, compiled to bytecode, and executed by a virtual machine.
`em build` saves that bytecode as a `.emb` file you can run directly, and
`em build --exe` bundles it with the runtime into a single executable that needs
nothing installed. On Linux, add `--appimage` to package that executable as a
portable AppImage. There is no *native* machine-code compiler; the original
tree-walking interpreter is still available behind `--interpret`. Release 3.0.0
is the self-hosted release: the compiler pipeline also exists in
`selfhost/*.enm`, and `bootstrap-c/emrun` runs its version 2 images without the
Rust VM. See [Compiler](#compiler) and [Self-hosting roadmap](#self-hosting-roadmap)
for exactly what is and is not there.

## Installation

### Requirements

Running `em` needs nothing beyond the binary itself: the standard library and
all twenty modules ship inside it. Building from source instead — either
`install.sh --from-source` or a local `cargo build --release` — needs a Rust
toolchain from https://rustup.rs. Building the optional C bootstrap host needs
a C11 compiler (`cc`); it is not required to use `em`.

### Linux and macOS

The easiest way is the one-line installer:

```bash
curl -fsSL https://raw.githubusercontent.com/gabytz777/englishmen/master/install.sh | sh
```

It installs entirely under your home directory — no `sudo`, no system
packages. If the current release has a prebuilt binary for your platform it
uses that; otherwise it builds from source, which needs a Rust toolchain
(https://rustup.rs). The script accepts `--from-source`, `--version <tag>`,
`--no-projects`, and `--optional`; run it with `--help` for details.

`em` is linked into `~/.local/bin`, and the installer adds that directory to
your shell profile (`~/.bashrc`, `~/.zshrc`, `~/.profile`, or the fish config)
when it isn't already on `PATH`. Open a new terminal, then check:

```bash
em --version
```

### Windows

Download `em.exe` from the [releases page](https://github.com/gabytz777/englishmen/releases)
and run it once.

### First launch (any platform)

Running an uninstalled `em` with no arguments enters a first-launch installer
that:

- Installs the runtime and standard library into a per-user directory (no
  admin rights required — e.g. `%LOCALAPPDATA%\Englishmen` on Windows,
  `~/.local/share/Englishmen` on Linux)
- Makes the `em` command available (`PATH` on Windows, a `~/.local/bin`
  symlink plus a shell-profile entry on Linux/macOS)
- Optionally creates a projects folder at `Documents/EMProjects`
- Offers **optional packages** with their download size and what they unlock —
  currently `appimagetool` (~15 MB), needed for `em build --appimage`
- If VS Code is detected on your machine, offers to install the free
  ["Code Runner"](https://marketplace.visualstudio.com/items?itemName=formulahendry.code-runner)
  extension and wire it up so `.enm` files get a ▶ Run button
- Pauses for you to read the summary before the window closes (the
  installer used to exit the instant it finished, which — especially when
  launched by double-clicking `em.exe` — closed the console before anyone
  could see what had happened)

After installation, open a **new terminal** (PATH changes don't apply
retroactively to already-open shells) and run:

```bash
em --version
```

You can also install a local checkout without the script:

```bash
cargo build --release
./target/release/em install --yes
```

`em install` is idempotent and also upgrades an existing installation. Add
`--no-projects` to skip the projects folder, `--yes` to run without prompts,
and `--optional` / `--no-optional` to decide up front whether to install the
optional packages. Scripted installs (`--yes`, including `install.sh`) skip
them unless `--optional` is passed.

## Updating Englishmen

Englishmen can check GitHub Releases for a newer stable version and install it
for you. Nothing is installed automatically: automatic checks only print a
short notice, and only `em update` changes the executable.

### Automatic checks

An installed `em` checks for updates at most once every 24 hours. The result is
cached in the platform configuration directory (or `$EM_HOME/config` when
`EM_HOME` is set), so normal commands do not make a network request every time.
When a newer stable release exists, the next command prints a one-line notice
on stdout:

```text
Update available: v3.2.0 (you have v3.1.0). Run 'em update' to install.
```

Automatic checks are quiet, bounded by a short timeout, and never fail a
command if the network is unavailable. They run only when stdout is a terminal,
so scripts and CI stay clean; set `EM_UPDATE_CHECK_FORCE=1` to opt in. They are
also skipped for `update`, `install`, `uninstall`, `repair`, `--help`/`-h`, and
`--version`/`-v`, and when notifications are disabled. Deprecated and
prerelease tags (such as `v1.6.0-beta`) are ignored, and an older release is
never installed over a newer build.

### Manual updates

```bash
em update                       # install the latest stable release
em update --check               # check without installing
em update --notifications off   # or 'on' to re-enable startup notices
em update --help
```

`--check` always contacts GitHub Releases and never changes your notification
preference or installs anything. Turning notifications off also stops automatic
network checks; manual `em update` and `em update --check` still work.

### Environment variables

| Variable | Effect |
| --- | --- |
| `EM_NO_UPDATE_CHECK=1` | Disable automatic checks only. Manual checks still work. |
| `EM_UPDATE_CHECK_FORCE=1` | Run an automatic check even when stdout is not a terminal. |

### How installation is verified

`em update` selects the asset for the current OS and architecture and
downloads it to a temporary file. When the release publishes
`<asset>.sha256` next to the asset (the official releases do), the download is
verified against it and a mismatch aborts the update; if no checksum is
published it warns and continues. The new binary must then run `--version`
successfully before it replaces the installed one. On Windows, where a running
executable cannot be overwritten, the old file is renamed out of the way first
and restored if the replacement fails.

Prebuilt release assets are currently produced for Linux x86_64
(`em-linux-x86_64`) and Windows x86_64 (`em-windows-x86_64.exe`), each with a
published `<asset>.sha256` checksum. On other platforms (macOS, Linux aarch64)
`install.sh` builds from source, which needs a Rust toolchain, and `em update`
reports that no matching asset exists; download or build a release manually
from the [releases page](https://github.com/gabytz777/englishmen/releases).

## The `.enm` format

`.enm` files contain Englishmen source code. They're plain UTF-8 text files
parsed by Englishmen's own lexer/parser — not a subset of any other language.

The old `.em` extension has been retired. Running or building a `.em` file only
prints a warning asking you to rename it to `.enm`.

## The `.emc` format

`.emc` ("Englishmen Configuration") files hold project metadata using a small
TOML-style key/value format:

```toml
name = "MyProject"
version = "1.0.0"
main = "main.enm"
```

This is intentionally a simple, predictable configuration format — not a
natural-language parser. A `.emc` file is optional; you can always run or
build a single file directly with `em file.enm` or `em build file.enm`. Inside
a project, `em build` with no arguments compiles the file named by `main`.

## Standalone executables
>[!WARNING]
>⚠️ **OS requirement:** You must build executables on the target platform. Building on Windows produces a Windows executable; building on Linux produces a Linux executable. The runtime is platform-specific.

`em build --exe` produces a single file that runs on a machine with no
Englishmen installed:

```bash
em build hello.enm --exe
```

```text
Compiled hello.enm -> hello.exe (4 instructions, 913 KB, runs on its own)
```

```bash
./hello.exe
```

This is not native code generation. The `em` runtime is copied, your compiled
bytecode is appended to it, and a 16-byte trailer records where that payload
starts:

```text
[ em runtime ][ bytecode ][ length: u64 ][ magic: 8 bytes ]
```

Executables are loaded using the headers at the *front* of the file, so the
appended bytes are ignored by the operating system. On startup `em` checks its
own file for that trailer; when it finds one, it runs the embedded program
instead of reading the command line. The same trick is how PyInstaller and
`deno compile` produce single-file programs.

What that means in practice:

- **The file is self-contained.** No install, no PATH entry, no `.emb`
  alongside it.
- **It is the program, not `em`.** A bundled `hello.exe --version` runs your
  program; it is no longer the Englishmen CLI.
- **Every build is about 900 KB**, because the whole runtime rides along —
  a hello-world and a large program are nearly the same size.
- **It is not cross-platform.** Building on Windows produces a Windows
  executable, since it is a copy of the Windows `em`.

### Linux AppImages

On Linux, `--appimage` packages the standalone build as a portable
[AppImage](https://appimage.org/):

```bash
em build hello.enm --appimage
```

```text
Compiled hello.enm -> hello-x86_64.AppImage (4 instructions, 1518072 bytes, portable Linux AppImage)
```

The result runs on x86-64 (or aarch64) Linux without Englishmen installed and
includes a desktop entry and icon for launchers. `--appimage` implies `--exe`;
pass `-o <file>` to choose the output name.

Packaging uses the official
[`appimagetool`](https://github.com/AppImage/appimagetool/releases). Install it
automatically with:

```bash
em install --optional
```

It is stored under the Englishmen install directory (`tools/appimagetool`), so
`em build --appimage` finds it without changing your `PATH`. You can also point
`APPIMAGETOOL` at your own copy:

```bash
APPIMAGETOOL=/path/to/appimagetool em build hello.enm --appimage
```

The build runs `appimagetool` with `APPIMAGE_EXTRACT_AND_RUN=1`, so FUSE is not
required on the build machine. AppImages are only produced on Linux.

## The `.emb` format

`.emb` ("Englishmen Bytecode") files are compiled programs, produced by
`em build` and run with `em file.emb`. They are binary, version-stamped, and
validated on load, so a truncated or hand-edited file is refused with a clear
message rather than misbehaving halfway through a run. See
[Compiler](#compiler).

## Running programs

```bash
em hello.enm
```

This compiles the program and runs it. To run a program you compiled earlier:

```bash
em hello.emb
```

To run it on the original tree-walking interpreter instead:

```bash
em hello.enm --interpret
```

`--time` prints elapsed wall-clock time to stderr for either backend.

## Developer commands

```bash
em run hello.enm            # Same as `em hello.enm`; accepts .enm or .emb
em check hello.enm          # Report syntax/compiler errors without writing files
em check src/               # Check every .enm file under a directory
em test [path]              # Run `test "name" ... end` blocks with TAP output
em fmt hello.enm            # Format in place; --check only reports differences
em fmt .                    # Format every .enm file in the project
em eval '1 + 2'             # Compile and run a one-line program; prints 3
em doc                      # Print the built-in language quick reference
em doc math                 # List a module's functions (or a type's methods)
em add <name>               # Add a project dependency
em remove <name>            # Remove a project dependency
em install                  # Install project dependencies (or the runtime)
```

`em build` can show intermediate representations instead of writing bytecode:

```bash
em build hello.enm --emit ast   # Print the parsed AST
em build hello.enm --emit asm   # Print the VM instruction stream
em build hello.enm --stats      # Print code statistics
em build hello.enm --run        # Save bytecode, then run it
```

Conflicting build modes are rejected with a clear error: `--emit` and `--stats`
cannot be combined with each other or with `--run`, `--exe`, or `--appimage`.

## Package manager

Inside a project, the package manager reads `[dependencies]` from
`englishmen.emc` and writes `englishmen.lock`. It works offline: local packages
are resolved from `packages/`, and git URLs use an existing checkout there — no
registry or network fetch is involved.

```bash
em add alpha                            # adds packages/alpha
em add https://example.com/beta.git     # keyed as beta
em remove alpha
em install                              # installs project dependencies
```

`em add` prints `Added <name>`, `em remove` prints `Removed <name>`, and
`em install` prints one `Installed <name> <version>` line per dependency. The
lockfile records `version|checksum` per package, sorted by name; the checksum is
lowercase-hex SHA-256 over the whole package directory (sorted relative paths,
then each path, a NUL, its decimal byte length, a newline and the file bytes).
See [the packages guide](docs/guides/11-packages.md) for the exact format and
checksum contract. Outside a project, `em install` still installs the
Englishmen runtime.

## `em new`

Creates a new Englishmen project (an `englishmen.emc` plus a starter
`main.enm`). If Englishmen is installed and a projects directory is
configured, new projects go there by default; otherwise they're created in
the current directory.

```bash
em new MyProject
```

`em new` never overwrites an existing project directory.

## `em build`

Compiles a program to bytecode, or to a standalone executable with `--exe`.
See [Compiler](#compiler) and
[Standalone executables](#standalone-executables).

```bash
em build main.enm
em build main.enm --exe
```

## `em repair`

Diagnoses and repairs an Englishmen installation: the executable, runtime,
standard library modules, configuration, `PATH` entry (including the
`~/.local/bin/em` launcher on Linux/macOS), and projects directory. It prints
`[OK]`/`[WARN]` for each check, and offers to fix anything broken — it never
deletes existing project files.

```bash
em repair
```

## `em uninstall`

Removes Englishmen from the machine: the runtime, configuration, optional
tools, the `em` launcher, and the guarded `PATH` block in your shell profile.
Your projects folder is kept unless you ask otherwise.

```bash
em uninstall          # asks first
em uninstall --yes    # no questions, keeps projects
em uninstall --purge  # also delete the projects folder
```

`em uninstall` never removes a launcher or profile entry it does not recognise
as its own, and an interactive uninstall asks separately before deleting
projects.

## REPL

Running `em` with no arguments (once installed) launches an interactive
REPL:

```text
Englishmen REPL

> age = 18
> say(age)
18
```

Multiline constructs (`if`/`function`/`repeat`/`for` ... `end`) are
buffered until they're complete. Each completed snippet is compiled and run on
the same VM as a program file, so the REPL and `em file.enm` behave identically;
the variables you define stay in the VM between inputs.

REPL meta commands:

| Command | Effect |
| --- | --- |
| `:help` | Show the command list |
| `:vars` | List globals with values and types |
| `:clear` | Clear all globals and start a fresh VM |
| `:history` | Show commands entered in this session |
| `:load <file>` | Load and run a `.enm` file in this VM |
| `:save <file>` | Write entered session source to a `.enm` file |
| `:time <expr>` | Run and time a single expression |
| `:about` | Show version and language information |
| `:echo <text>` | Print a line of text |
| `:source` | Show numbered source entered in this session |
| `:again` | Re-run the most recent source snippet |
| `:eval <expr>` | Evaluate an expression and show its value |
| `:type <expr>` | Show an expression's value and type |
| `:repeat <n> <src>` | Run one source statement `n` times |
| `:reset` | Clear globals, history, source and prompt state |
| `:quit`, `:exit` | Leave the REPL (`quit` also works) |

## Editing in VS Code

If VS Code is installed, the first-launch installer offers to set this up for
you automatically. To do it by hand instead:

1. Install the [Code Runner](https://marketplace.visualstudio.com/items?itemName=formulahendry.code-runner) extension.
2. Add to your VS Code `settings.json`:

   ```json
   "code-runner.executorMapByFileExtension": {
       ".enm": "em"
   },
   "code-runner.runInTerminal": true,
   "code-runner.saveFileBeforeRun": true
   ```

Reopen an `.enm` file and a ▶ Run button appears in the editor's title bar
(also available via right-click → "Run Code", or `Ctrl+Alt+N`); it runs
`em <file>` in the integrated terminal.

## Language tour

### Variables

No `var`/`let` keyword — assignment creates a variable:

```text
age = 18
name = "Alex"
active = true
```

### Dot notation / objects

```text
person.age = 18
person.name = "Alex"
say(person.name)

person.address.city = "London"
```

Object literals:

```text
person = {
    name: "Alex",
    age: 18,
    active: true
}
```

### Arrays

```text
people = ["Alex", "Sam", "John"]
say(people[0])
people[0] = "Sarah"

people.add("Zoe")
people.remove("Sam")
say(people.length())
```

### Conditions

```text
if age >= 18
    say("Adult")
else if age >= 13
    say("Teen")
else
    say("Child")
end
```

Boolean logic: `and`, `or`, `not`.

### Functions

```text
function add(a, b)
    return a + b
end

say(add(10, 20))
```

### Classes

```text
class Counter
    field value = 0

    function inc(self)
        self.value = self.value + 1
        return self.value
    end
end

c = Counter()
c.inc()
say(c.value)
```

See [the classes guide](docs/guides/12-classes.md).

### Loops

```text
repeat 10
    say("Hello")
end

for person in people
    say(person)
end

n = 0
while n < 10
    n += 1
    if n == 3
        continue
    end
    if n == 8
        break
    end
    say(n)
end
```

`break` and `continue` work in `repeat`, `for ... in`, and `while` loops.

### Operators

Alongside `+ - * / %`, equality/comparison, `and`/`or`/`not`, Englishmen also
supports `**` (power), `//` or `div` (floor division), bitwise `& | ^ ~ << >>`,
`&&`/`||`, `!`, `+=`/`-=`/`*=`/`/=`/`%=`/`**=`/`//=`, `++`/`--`, ternary
`condition ? yes : no`, and `??` (null coalescing). Hex (`0xff`), binary
(`0b1010`), and exponent (`1.5e3`) numeric literals are accepted.

```text
say(2 ** 8)                         $- 256 -$
say(7 // 2)                         $- 3 -$
say(score > 50 ? "pass" : "retry")  $- ternary -$
say(name ?? "anonymous")            $- null coalescing -$
```

### Comments

```text
$- single-line comment -$

$-
multiline
comment
-$
```

### Standard libraries

```text
import math
import json
import fs
import random

say(math.sqrt(25))
say(math.pow(2, 8))

data = {name: "Alex", scores: [9, 7, 10]}
fs.write("data.json", json.encode(data))
say(json.decode(fs.read("data.json")).name)
say(random.int(1, 6))
```

Twenty modules ship inside the binary:

- **math** — trigonometry, powers, rounding, GCD/LCM, primes, constants
- **time** — `now`, `sleep`, date/time parts, `format`, `iso`, `isoUtc`, `millis`, `elapsed`
- **qrc** — `make(text, path)` generates a QR-code PNG (no external binaries)
- **cowsay** — `say(text)` prints ASCII-art speech (no external `cowsay` required)
- **string** — case, `pad`, splitting, joining, predicates, repeat/trim helpers
- **json** — `encode`, `decode`, `pretty`, `isValid`, `get`, `set`
- **fs** — `read`, `write`, `append`, `exists`, `list`, `mkdir`, `remove`, `copy`, `move`, `metadata`, `size`
- **os** — `name`, `arch`, `platform`, `args`, `env`, `cwd`, `tempDir`, `homeDir`, `pid`, `version`
- **random** — `float`, `int`, `choice`, `sample`, `shuffle`, `seed`, `uuid`
- **collections** — sorting, ranges, sums, zip/enumerate/chunk, object helpers
- **gfx** — `canvas(width, height)` with `set`, `get`, `clear`, `text`, `save(path)`
- **text** — `words`, `title`, `capitalize`, `swapCase`, `snake`, `kebab`, `camel`, `pascal`, `slug`, `collapseWhitespace`, `count`, `truncate`, `wrap`, `indent`, `dedent`, `reverseWords`, `initials`, `isPalindrome`, `levenshtein`
- **bytes** — binary buffers, hex helpers and little-endian `u8`–`u64`, `i16`–`i64` and `f64` packing
- **emb** — assemble an `.emb` image from a documented IR with `encode`/`write`
- **project** — read, inspect and write `.emc` manifests
- **path** — lexical `join`, `dirname`, `basename`, `extname` (the paths need not exist)
- **regex** — `test`, `match`, `replace` with classes, groups, alternation, quantifiers and `i`/`g`/`m` flags
- **process** — `args`, `env`, `exit`, and `spawn` with captured `code`, `stdout` and `stderr`
- **net** — `httpGet` and `httpPost` for plain `http://` URLs (no HTTPS/TLS), 8 MiB response limit
- **crypto** — `sha256` for text or bytes, `randomBytes`, RFC-4122 v4 `uuid`

All standard libraries are implemented in Rust and ship inside the `em`
binary — no Python, Node, or other external runtimes required. See
[the modules guide](docs/guides/09-modules.md) for signatures and examples.

## Feature catalogue and guides

The current language surface has **233 named language features** across five
groups, before counting developer tooling (including the package manager):

| Group | Count | What it covers |
| --- | --- | --- |
| Global builtins | 84 | Conversions, collections, strings, math, files, JSON, assertions |
| Runtime methods | 95 | Array (29), object (13), string (29), number (17), boolean (7) |
| Syntax and operator features | 19 | Loops, loop control, compound assignment, bitwise/ternary/coalescing operators, literals, interpolation, test blocks |
| Standard modules | 20 | `math` through `gfx`, plus `text`, `bytes`, `emb`, `project`, `path`, `regex`, `process`, `net` and `crypto`, all bundled into `em` |
| REPL meta-commands | 16 | Help, variables, history, loading/saving, timing, inspection, repetition, exit |

The Stable C ABI v1 is developer tooling and does not change these
language-surface counts.

On top of that are developer commands (`check`, `test`, `fmt`, `eval`, `doc`,
`--emit`, `--stats`, `--run`), structured diagnostics with source spans and
hints, the versioned [Stable C ABI](bootstrap-c/ABI.md) v1 for `.emb` hosts
(`bootstrap-c/abi.h`, `em_host_*`, C-level version negotiation, `em abi` checks),
and the Englishmen-written 3D renderer under `renderer/`.

Step-by-step guides:

1. [Getting started](docs/guides/01-getting-started.md)
2. [Variables and types](docs/guides/02-variables-and-types.md)
3. [Control flow and operators](docs/guides/03-control-flow.md)
4. [Functions](docs/guides/04-functions.md)
5. [Arrays](docs/guides/05-arrays.md)
6. [Objects](docs/guides/06-objects.md)
7. [Strings](docs/guides/07-strings.md)
8. [Numbers and math](docs/guides/08-numbers-and-math.md)
9. [Modules](docs/guides/09-modules.md)
10. [Global builtins](docs/guides/10-builtins.md)
11. [Packages](docs/guides/11-packages.md)
12. [Stable C ABI](docs/guides/11-stable-c-abi.md) (developer tooling, not a language feature)
13. [Testing with `em test`](docs/guides/11-testing.md)
14. [Classes](docs/guides/12-classes.md)

## Project structure

```text
EMProjects/
└── MyProject/
    ├── englishmen.emc
    ├── englishmen.lock  (after 'em install')
    ├── main.enm
    ├── main.emb        (after 'em build')
    └── packages/       (local and checked-out git dependencies)
```

Larger projects can add more `.enm` files and an `assets/` directory
alongside `main.enm`. Compiled `.emb` files are build output — they can be
deleted and rebuilt at any time with `em build`.

## Examples

See [`examples/`](examples/) for runnable programs: `hello.enm`,
`conditions.enm`, `objects.enm`, `libraries.enm`, the canonical `example.enm`,
plus `strings.enm`, `arrays.enm`, `objects-api.enm`, `files.enm`, and
`json.enm`. Every example runs on both the VM and `--interpret`. The
[`renderer/`](renderer/) directory contains a framebuffer demo and a 3D
renderer written in Englishmen.

## Compiler

Lexing, parsing, and the AST are shared stages with two execution backends
behind them:

```text
                AST
               /   \
              /     \
     Interpreter    Compiler
         ↓             ↓
      run .enm      bytecode  →  VM  →  run
                       ↓
                    .emb file
```

Running a program compiles it first — `em hello.enm` lexes, parses, compiles
and runs the bytecode in one go, leaving no files behind. `em build` keeps the
bytecode instead:

```bash
em build hello.enm
```

```text
Compiled hello.enm -> hello.emb (4 instructions, 104 bytes)
```

```bash
em hello.emb
```

A `.emb` file is a self-contained image of the compiled program: constants,
instructions, function prototypes, and the line/column of every instruction so
runtime errors still point at the right place in the original source. It is
*not* a native executable — it needs `em` to run, and it is portable across
machines that have the same `em` version.

### What `em build` does

| Command | Effect |
| --- | --- |
| `em build hello.enm` | Compile to `hello.emb` |
| `em build hello.enm -o out.emb` | Choose the output path |
| `em build hello.enm --run` | Compile, save, then run |
| `em build hello.enm --exe` | Build a standalone executable (see [Standalone executables](#standalone-executables)) |
| `em build hello.enm --exe --appimage` | Package a Linux AppImage (see [Linux AppImages](#linux-appimages)) |
| `em build hello.enm --emit asm` | Print the disassembly, write nothing |
| `em build hello.enm --emit ast` | Print the parsed AST, write nothing |
| `em build hello.enm --stats` | Print code statistics, write nothing |
| `em build` | Compile the `main` of the `englishmen.emc` in this directory |

`--emit` and `--stats` are mutually exclusive and cannot be combined with
`--run`, `--exe`, or `--appimage`.

`--emit asm` prints the instruction stream, which is the readable form of
exactly what the VM executes:

```text
== hello.enm ==
   3     0  LOAD_CONST     0  ("Hello, world!")
   3     1  SAY            1
   3     2  POP
   3     3  RETURN_NULL
```

### What the compiler does to your program

- **Control flow becomes jumps.** `if`, `repeat` and `for ... in` compile to
  conditional and unconditional jumps instead of a recursive walk over the AST.
- **Constants are interned and folded.** `2 + 3 * 4` is computed once at
  compile time and stored as a single constant; repeated literals share one
  slot in the constant pool.
- **Functions are compiled once.** Each function becomes a prototype with its
  own chunk; calling it binds that prototype to the scope it was defined in.
- **Calls run on the VM's own frame stack**, so runaway recursion is reported
  as an Englishmen error instead of crashing the process.
- **Errors that cannot be decided at compile time stay at runtime.** Division
  by zero is never folded away, so `1 / 0` still reports `Division by zero`
  with the same wording as the interpreter.

### The interpreter is still there

```bash
em hello.enm --interpret
```

Both backends implement the same language, and the test suite checks that they
agree — on program output for every bundled example, and on the exact error
message and hint for each runtime error. The interpreter remains the
executable reference for the semantics; the compiler is the fast path.

### Not included

No native code generation, no LLVM, and no optimization levels. `em build`
produces Englishmen bytecode, not machine code — including `--exe`, which
bundles that bytecode with the runtime rather than compiling to machine code.

The reason is that Englishmen is dynamically typed: a variable can hold a
number now and a string later, so `a + b` cannot become a CPU `add`
instruction. Native code would have to call back into a runtime that checks
the types anyway. This is the same reason Python, Ruby, Java, and C# all ship
bytecode and a VM.

## Self-hosting roadmap

Release 3.0.0 is the self-hosted release. The compiler front end is written in
Englishmen: `selfhost/lexer.enm`, `selfhost/parser.enm`, `selfhost/emit.enm` and
the combined `selfhost/compiler.enm` produce the same AST JSON as
`em build --emit ast-json` for every bundled example. The combined
`selfhost/full.enm` adds AST → IR, IR → bytes, a bytecode VM and a runtime in
Englishmen. `bootstrap-c/emrun` is an independent C11 host that executes the
resulting version 2 `.emb` images; it does not link the Rust crate. The Rust
`em` binary remains the normal host for `.enm` source files and the one-time
oracle that emits the compiler image for the bootstrap proof. See
[docs/SELF_HOSTING.md](docs/SELF_HOSTING.md) and
[docs/fullselfhost/STATUS.md](docs/fullselfhost/STATUS.md) for the checklist and
current status.

### Supported image contract

Version 2 `.emb` images produced by the pure Englishmen compiler use only the
`host` module, which `emrun` supplies through the `Import` opcode. Native modules
— `fs`, `json`, `os`, `emb`, `bytes`, `project`, `math`, `cowsay`, and `string` —
are **not** part of the image contract: generated images must not depend on
them. Pure wrappers in `selfhost/pure_*.enm` provide their equivalents on top
of `host` primitives. Those native modules remain available to `.enm` programs
run by the Rust `em` CLI; they are host facilities, not image dependencies.

## License

Englishmen is MIT licensed. See [LICENSE](LICENSE).
