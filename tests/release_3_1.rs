//! Coverage for the 3.1.0 features and fixes. Program snippets run on both the
//! compiler/VM and the reference interpreter and must print the same output.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn em() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_em"))
}

fn scratch(name: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("em_release_3_1_{name}_{}_{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_in(dir: &PathBuf, args: &[&str]) -> Output {
    let env_dir = std::env::temp_dir().join(format!("em_release_3_1_env_{}", std::process::id()));
    Command::new(em())
        .args(args)
        .current_dir(dir)
        .env("EM_HOME", env_dir.join("home"))
        .env("EM_PROJECTS_DIR", env_dir.join("projects_unused"))
        .env("EM_NO_UPDATE_CHECK", "1")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run em")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Run `source` on both backends; both must succeed and agree.
fn agree(name: &str, source: &str) -> String {
    let dir = scratch(name);
    fs::write(dir.join("program.enm"), source).unwrap();
    let vm = run_in(&dir, &["program.enm"]);
    let interpreted = run_in(&dir, &["program.enm", "--interpret"]);
    assert!(vm.status.success(), "VM failed: {}", stderr(&vm));
    assert!(
        interpreted.status.success(),
        "interpreter failed: {}",
        stderr(&interpreted)
    );
    assert_eq!(
        stdout(&vm),
        stdout(&interpreted),
        "backends disagree for {name}"
    );
    let _ = fs::remove_dir_all(&dir);
    stdout(&vm)
}

/// Run `source` on both backends; both must fail, and the error lines (first
/// line of stderr) must agree.
fn both_fail(name: &str, source: &str) -> String {
    let dir = scratch(name);
    fs::write(dir.join("program.enm"), source).unwrap();
    let vm = run_in(&dir, &["program.enm"]);
    let interpreted = run_in(&dir, &["program.enm", "--interpret"]);
    assert!(!vm.status.success(), "VM unexpectedly succeeded");
    assert!(
        !interpreted.status.success(),
        "interpreter unexpectedly succeeded"
    );
    let vm_err = stderr(&vm);
    let in_err = stderr(&interpreted);
    assert_eq!(
        vm_err.lines().next(),
        in_err.lines().next(),
        "backends report different errors for {name}"
    );
    let _ = fs::remove_dir_all(&dir);
    in_err
}

#[test]
fn callback_array_methods_work_on_both_backends() {
    let out = agree(
        "callbacks",
        r#"function double(x)
    return x * 2
end
function isEven(n)
    return n % 2 == 0
end
function add(a, b)
    return a + b
end
function label(item, index)
    return "{index}:{item}"
end
xs = [1, 2, 3, 4]
say(xs.map(double))
say(xs.filter(isEven))
say(xs.reduce(add))
say(xs.reduce(add, 10))
say(xs.find(isEven))
say(xs.findIndex(isEven))
say(xs.any(isEven))
say(xs.all(isEven))
say(xs.map(label))
say(["bb", "a", "ccc"].sortBy(len))
say(xs.groupBy(isEven))
say(xs.map(toString))
total = 0
function tally(x)
    total += x
end
xs.each(tally)
say(total)
function risky(x)
    if x == 3
        raise "three"
    end
    return x
end
try
    xs.map(risky)
catch e
    say("caught " + e.message)
end
function safe(x)
    try
        return risky(x)
    catch e
        return -1
    end
end
say(xs.map(safe))
class Scale
    field by = 10
    function apply(self, x)
        return x * self.by
    end
end
s = Scale()
say(xs.map(s.apply))
say([].reduce(add, 0))
"#,
    );
    assert_eq!(
        out,
        "[2, 4, 6, 8]\n[2, 4]\n10\n20\n2\n1\ntrue\nfalse\n[\"0:1\", \"1:2\", \"2:3\", \"3:4\"]\n\
         [\"a\", \"bb\", \"ccc\"]\n{false: [1, 3], true: [2, 4]}\n[\"1\", \"2\", \"3\", \"4\"]\n10\n\
         caught three\n[1, 2, -1, 4]\n[10, 20, 30, 40]\n0\n"
    );
}

#[test]
fn callback_methods_report_bad_arguments() {
    let err = both_fail("callback_not_function", "say([1].map(3))\n");
    assert!(
        err.contains("map() expects a function, found number"),
        "{err}"
    );
    let err = both_fail(
        "callback_empty_reduce",
        "function add(a, b)\n    return a + b\nend\nsay([].reduce(add))\n",
    );
    assert!(err.contains("reduce() of an empty array"), "{err}");
    let err = both_fail(
        "callback_arity",
        "function f(a, b, c)\n    return a\nend\nsay([1].map(f))\n",
    );
    assert!(err.contains("takes 3 parameters"), "{err}");
}

#[test]
fn for_loops_walk_strings_and_object_keys() {
    let out = agree(
        "for_in",
        r#"for key in {b: 1, a: 2}
    say(key)
end
for ch in "hé!"
    say(ch)
end
try
    for n in 5
        say(n)
    end
catch e
    say(e.message)
end
"#,
    );
    assert_eq!(out, "a\nb\nh\né\n!\nCannot iterate over a number\n");
}

#[test]
fn error_messages_use_the_right_article() {
    let out = agree(
        "articles",
        r#"try
    say([1].name)
catch e
    say(e.message)
end
try
    x = null
    say(x.name)
catch e
    say(e.message)
end
try
    say({a: 1}[0])
catch e
    say(e.message)
end
"#,
    );
    assert_eq!(
        out,
        "Cannot access property 'name' on an array\nCannot access property 'name' on null\nCannot index into an object\n"
    );
}

#[test]
fn interpreter_stops_runaway_recursion_like_the_vm() {
    let err = both_fail(
        "recursion",
        "function f(n)\n    return f(n + 1)\nend\nf(0)\n",
    );
    assert!(
        err.contains("Too many nested calls while calling 'f'"),
        "{err}"
    );
}

#[test]
fn interpreter_errors_point_at_the_failing_statement() {
    let dir = scratch("spans");
    fs::write(dir.join("program.enm"), "say(1)\nxs = [1, 2]\nsay(xs[5])\n").unwrap();
    let out = run_in(&dir, &["program.enm", "--interpret"]);
    let err = stderr(&out);
    assert!(err.contains("program.enm:3:"), "{err}");
    assert!(!err.contains(":0:0"), "{err}");
    assert!(err.contains("3 | say(xs[5])"), "{err}");
}

#[test]
fn missing_module_function_lists_the_module_functions() {
    let err = both_fail("module_hint", "import path\nsay(path.nope(\"x\"))\n");
    assert!(
        err.contains("Object has no function or method 'nope'"),
        "{err}"
    );
    assert!(err.contains("basename"), "{err}");
}

#[test]
fn new_path_regex_and_collections_functions() {
    let out = agree(
        "stdlib",
        r#"import path
import regex
import collections
say(path.stem("notes.tar.gz"))
say(path.isAbsolute("rel/x"))
say(path.parts("a/./b/c.txt"))
say(regex.groups("(\\w+)@(\\w+)", "mail bob@site now"))
say(regex.groups("z", "abc"))
say(regex.split(",\\s*", "a, b,c"))
say(regex.escape("1+1"))
say(collections.frequencies(["a", "b", "a"]))
say(collections.windows([1, 2, 3], 2))
say(collections.union([1, 2], [2, 3]))
say(collections.intersection([1, 2, 3], [3, 1]))
say(collections.difference([1, 2, 3], [2]))
"#,
    );
    assert_eq!(
        out,
        "notes.tar\nfalse\n[\"a\", \"b\", \"c.txt\"]\n[\"bob@site\", \"bob\", \"site\"]\nnull\n\
         [\"a\", \"b\", \"c\"]\n1\\+1\n{a: 2, b: 1}\n[[1, 2], [2, 3]]\n[1, 2, 3]\n[1, 3]\n[1, 3]\n"
    );
}

#[test]
fn eval_prints_a_trailing_expression() {
    let dir = scratch("eval");
    let out = run_in(&dir, &["eval", "1 + 2"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "3\n");
    let out = run_in(&dir, &["eval", "say(\"hi\")"]);
    assert_eq!(stdout(&out), "hi\n");
    let out = run_in(&dir, &["eval", "x = 4"]);
    assert_eq!(stdout(&out), "");
    let out = run_in(&dir, &["eval", "[1, 2].map(toString)"]);
    assert_eq!(stdout(&out), "[\"1\", \"2\"]\n");
}

#[test]
fn fmt_and_check_accept_directories() {
    let dir = scratch("fmt_dirs");
    fs::create_dir_all(dir.join("src/nested")).unwrap();
    fs::create_dir_all(dir.join(".hidden")).unwrap();
    fs::write(dir.join("src/a.enm"), "while false\nsay(1)\nend\n").unwrap();
    fs::write(
        dir.join("src/nested/b.enm"),
        "try\nsay(1)\ncatch e\nsay(e)\nend\n",
    )
    .unwrap();
    fs::write(dir.join(".hidden/c.enm"), "x=1\n").unwrap();

    let check = run_in(&dir, &["fmt", "--check", "src"]);
    assert!(
        !check.status.success(),
        "unformatted files should fail --check"
    );
    assert!(
        stdout(&check).contains("2 files: 2 need formatting"),
        "{}",
        stdout(&check)
    );

    let fmt = run_in(&dir, &["fmt", "src"]);
    assert!(fmt.status.success(), "{}", stderr(&fmt));
    assert_eq!(
        fs::read_to_string(dir.join("src/a.enm")).unwrap(),
        "while false\n    say(1)\nend\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("src/nested/b.enm")).unwrap(),
        "try\n    say(1)\ncatch e\n    say(e)\nend\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join(".hidden/c.enm")).unwrap(),
        "x=1\n"
    );

    let checked = run_in(&dir, &["check", "src"]);
    assert!(checked.status.success(), "{}", stderr(&checked));
    assert!(stdout(&checked).contains("Checked 2 files: 2 OK, 0 with errors"));

    fs::write(dir.join("src/broken.enm"), "if true\n").unwrap();
    let broken = run_in(&dir, &["check", "src"]);
    assert!(!broken.status.success());
    assert!(
        stdout(&broken).contains("1 with errors"),
        "{}",
        stdout(&broken)
    );

    let empty = scratch("fmt_empty");
    let none = run_in(&empty, &["fmt", "."]);
    assert!(!none.status.success());
    assert!(stderr(&none).contains("No .enm files found"));
}

#[test]
fn doc_topics_list_modules_types_and_builtins() {
    let dir = scratch("doc");
    let math = run_in(&dir, &["doc", "math"]);
    assert!(math.status.success());
    let text = stdout(&math);
    assert!(text.contains("Module 'math'"), "{text}");
    assert!(text.contains("sqrt"), "{text}");
    assert!(text.contains("math.pi = 3.141592653589793"), "{text}");

    let array = stdout(&run_in(&dir, &["doc", "array"]));
    assert!(
        array.contains("map") && array.contains("groupBy"),
        "{array}"
    );

    let builtins = stdout(&run_in(&dir, &["doc", "builtins"]));
    assert!(builtins.contains("Global builtins"), "{builtins}");
    assert!(builtins.contains("jsonEncode"), "{builtins}");

    let unknown = run_in(&dir, &["doc", "pth"]);
    assert!(!unknown.status.success());
    assert!(stderr(&unknown).contains("Did you mean 'em doc path'?"));
}
