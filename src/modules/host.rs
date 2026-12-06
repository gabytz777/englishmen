//! Native `host` module required by the stable C ABI.
//!
//! The C bootstrap runtime exposes exactly one native module named `host`
//! through `import host` (see `bootstrap-c/ABI.md` and `bootstrap-c/abi.h`).
//! The Rust core exposes the same module so an image that targets the stable
//! ABI behaves identically on both hosts.  Failures are returned as ordinary
//! values of the shape `{__hostError: true, error: "<message>"}` rather than
//! raised as VM errors; `exit` is the one deliberately non-returning primitive.
//!
//! The twelve keys are listed in [`crate::abi::EM_HOST_FUNCTIONS`] and are
//! checked by [`crate::abi::conformance_report`].  Do not add or remove keys
//! without bumping the ABI version on *both* hosts.

use crate::abi;
use crate::runtime::native;
use crate::value::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::sync::OnceLock;

/// An explicit program argument list set by the CLI for the current run.
/// When unset, [`program_args`] derives it from the process argv in the same
/// shape as `emrun <image.emb> [program args...]`.
static PROGRAM_ARGS: OnceLock<Vec<String>> = OnceLock::new();

/// Override the program arguments exposed by `host.args()`.
///
/// The CLI calls this before executing a bytecode image; tests can call it to
/// make the host deterministic.  Only the first call takes effect, matching
/// the one-shot nature of a process image.
pub fn set_program_args(args: Vec<String>) {
    let _ = PROGRAM_ARGS.set(args);
}

/// Program arguments after the image path, matching C `argv[2..]`.
pub fn program_args() -> Vec<String> {
    if let Some(args) = PROGRAM_ARGS.get() {
        return args.clone();
    }
    let argv: Vec<String> = std::env::args().collect();
    // `em run[-fixed] <file> [args...]` inserts a subcommand before the file;
    // `em <file> [args...]` does not.  Everything after the file is a program
    // argument, just like `emrun <image.emb> [args...]`.
    let skip = if argv.get(1).is_some_and(|a| a == "run" || a == "run-fixed") {
        3
    } else {
        2
    };
    argv.into_iter().skip(skip).collect()
}

/// A host error value, mirroring `host_error()` in `bootstrap-c/host.c`.
fn host_error_value(message: impl Into<String>) -> Value {
    let mut fields = BTreeMap::new();
    fields.insert("__hostError".to_string(), Value::Bool(true));
    fields.insert("error".to_string(), Value::String(message.into()));
    Value::new_object(fields)
}

/// Convert a host-level failure message into a normal ABI error value.  Native
/// functions use this wrapper so bad arguments never become fatal VM errors.
fn host(result: Result<Value, String>) -> Result<Value, String> {
    Ok(result.unwrap_or_else(host_error_value))
}

/// Turn an I/O error into the same wording the C host's `strerror` path uses.
fn io_reason(error: &io::Error) -> String {
    let text = error.to_string();
    match text.rfind(" (os error ") {
        Some(index) => text[..index].to_string(),
        None => text,
    }
}

fn errno_error(what: &str, path: &str, error: &io::Error) -> Value {
    if path.is_empty() {
        host_error_value(format!("{what}: {}", io_reason(error)))
    } else {
        host_error_value(format!("{what} '{path}': {}", io_reason(error)))
    }
}

fn string_arg(
    args: &[Value],
    index: usize,
    function: &str,
    description: &str,
) -> Result<String, String> {
    match args.get(index) {
        Some(Value::String(value)) => Ok(value.clone()),
        _ => Err(format!(
            "{function} expects argument {} ({description}) as a string",
            index + 1
        )),
    }
}

fn exact_args(args: &[Value], count: usize, function: &str) -> Result<(), String> {
    if args.len() == count {
        Ok(())
    } else {
        Err(format!(
            "{function} expects {count} argument(s) but got {}",
            args.len()
        ))
    }
}

fn at_least_args(args: &[Value], count: usize, function: &str) -> Result<(), String> {
    if args.len() >= count {
        Ok(())
    } else {
        Err(format!(
            "{function} expects at least {count} argument(s) but got {}",
            args.len()
        ))
    }
}

fn native_args(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 0, "host.args")?;
        Ok(Value::new_array(
            program_args().into_iter().map(Value::String).collect(),
        ))
    })())
}

fn native_env(args: &[Value]) -> Result<Value, String> {
    host((|| {
        at_least_args(args, 1, "host.env")?;
        let name = string_arg(args, 0, "host.env", "variable name")?;
        match std::env::var(&name) {
            Ok(value) => Ok(Value::String(value)),
            Err(_) => Ok(args.get(1).cloned().unwrap_or(Value::Null)),
        }
    })())
}

fn native_read_file(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 1, "host.readFile")?;
        let path = string_arg(args, 0, "host.readFile", "path")?;
        match fs::read(&path) {
            Ok(bytes) => Ok(Value::String(String::from_utf8_lossy(&bytes).into_owned())),
            Err(error) => Ok(errno_error("Could not read", &path, &error)),
        }
    })())
}

fn native_write_file(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 2, "host.writeFile")?;
        let path = string_arg(args, 0, "host.writeFile", "path")?;
        let text = match args.get(1) {
            Some(Value::String(value)) => value.clone(),
            _ => {
                return Ok(host_error_value(
                    "host.writeFile expects argument 2 (text) as a string",
                ))
            }
        };
        match fs::write(&path, text.as_bytes()) {
            Ok(()) => Ok(Value::Bool(true)),
            Err(error) => Ok(errno_error("Could not write", &path, &error)),
        }
    })())
}

fn native_read_bytes(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 1, "host.readBytes")?;
        let path = string_arg(args, 0, "host.readBytes", "path")?;
        match fs::read(&path) {
            Ok(bytes) => Ok(Value::new_array(
                bytes
                    .into_iter()
                    .map(|byte| Value::Number(byte as f64))
                    .collect(),
            )),
            Err(error) => Ok(errno_error("Could not read", &path, &error)),
        }
    })())
}

fn native_write_bytes(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 2, "host.writeBytes")?;
        let path = string_arg(args, 0, "host.writeBytes", "path")?;
        let Value::Array(items) = &args[1] else {
            return Ok(host_error_value(
                "host.writeBytes expects argument 2 (bytes) as an array",
            ));
        };
        // Validate every item before touching the file: bad input must not
        // leave a truncated file behind.
        let mut bytes = Vec::with_capacity(items.borrow().len());
        for (index, item) in items.borrow().iter().enumerate() {
            let Value::Number(number) = item else {
                return Ok(host_error_value(format!(
                    "Expected a whole number from 0 to 255 at index {index} for host.writeBytes, found {}",
                    item.display()
                )));
            };
            if !number.is_finite() || number.fract() != 0.0 || !(0.0..=255.0).contains(number) {
                return Ok(host_error_value(format!(
                    "Expected a whole number from 0 to 255 at index {index} for host.writeBytes, found {number}"
                )));
            }
            bytes.push(*number as u8);
        }
        match fs::write(&path, &bytes) {
            Ok(()) => Ok(Value::Bool(true)),
            Err(error) => Ok(errno_error("Could not write", &path, &error)),
        }
    })())
}

fn write_stream(args: &[Value], function: &str, stderr: bool) -> Result<Value, String> {
    host((|| {
        exact_args(args, 1, function)?;
        let text = string_arg(args, 0, function, "text")?;
        let result = if stderr {
            let mut out = io::stderr().lock();
            out.write_all(text.as_bytes()).and_then(|()| out.flush())
        } else {
            let mut out = io::stdout().lock();
            out.write_all(text.as_bytes()).and_then(|()| out.flush())
        };
        match result {
            Ok(()) => Ok(Value::Bool(true)),
            Err(error) => Ok(host_error_value(format!(
                "Could not write to {}: {}",
                &function[5..],
                io_reason(&error)
            ))),
        }
    })())
}

fn native_stdout(args: &[Value]) -> Result<Value, String> {
    write_stream(args, "host.stdout", false)
}

fn native_stderr(args: &[Value]) -> Result<Value, String> {
    write_stream(args, "host.stderr", true)
}

fn native_exit(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 1, "host.exit")?;
        let Value::Number(code) = &args[0] else {
            return Ok(host_error_value(
                "host.exit expects argument 1 (code) as a number",
            ));
        };
        let status = if code.is_finite() {
            if *code > i32::MAX as f64 {
                i32::MAX
            } else if *code < i32::MIN as f64 {
                i32::MIN
            } else {
                *code as i32
            }
        } else {
            0
        };
        let _ = io::stdout().flush();
        let _ = io::stderr().flush();
        std::process::exit(status)
    })())
}

fn native_cwd(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 0, "host.cwd")?;
        match std::env::current_dir() {
            Ok(path) => Ok(Value::String(path.display().to_string())),
            Err(error) => Ok(errno_error(
                "Could not determine the current directory",
                "",
                &error,
            )),
        }
    })())
}

fn native_temp_dir(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 0, "host.tempDir")?;
        match std::env::var("TMPDIR") {
            Ok(value) if !value.is_empty() => Ok(Value::String(value)),
            _ => Ok(Value::String("/tmp".to_string())),
        }
    })())
}

fn native_pid(args: &[Value]) -> Result<Value, String> {
    host((|| {
        exact_args(args, 0, "host.pid")?;
        Ok(Value::Number(std::process::id() as f64))
    })())
}

type HostFn = fn(&[Value]) -> Result<Value, String>;

/// Construct the ABI host module with the exact twelve required keys.
pub fn module() -> Value {
    module_with_args(program_args())
}

/// Construct the ABI host module with an explicit `host.args()` result.
pub fn module_with_args(args: Vec<String>) -> Value {
    build_module(args)
}

fn build_module(args: Vec<String>) -> Value {
    let entries: [(&str, HostFn); 12] = [
        ("args", native_args),
        ("env", native_env),
        ("readFile", native_read_file),
        ("writeFile", native_write_file),
        ("readBytes", native_read_bytes),
        ("writeBytes", native_write_bytes),
        ("stdout", native_stdout),
        ("stderr", native_stderr),
        ("exit", native_exit),
        ("cwd", native_cwd),
        ("tempDir", native_temp_dir),
        ("pid", native_pid),
    ];
    let mut fields = BTreeMap::new();
    for (key, function) in entries {
        debug_assert!(abi::EM_HOST_FUNCTIONS.contains(&key));
        fields.insert(key.to_string(), native(&format!("host.{key}"), function));
    }
    fields.insert(
        "args".to_string(),
        native("host.args", move |values| {
            host((|| {
                exact_args(values, 0, "host.args")?;
                Ok(Value::new_array(
                    args.iter().cloned().map(Value::String).collect(),
                ))
            })())
        }),
    );
    Value::new_object(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(module: &Value, key: &str, args: Vec<Value>) -> Value {
        let Value::Object(fields) = module else {
            unreachable!()
        };
        let Some(Value::Native(function)) = fields.borrow().get(key).cloned() else {
            panic!("{key} is not a native function");
        };
        (function.func)(&args).unwrap()
    }

    fn as_strings(value: &Value) -> Vec<String> {
        let Value::Array(items) = value else {
            panic!("expected an array, got {}", value.display());
        };
        items
            .borrow()
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => panic!("args item is not a string: {}", other.display()),
            })
            .collect()
    }

    fn as_numbers(value: &Value) -> Vec<f64> {
        let Value::Array(items) = value else {
            panic!("expected an array, got {}", value.display());
        };
        items
            .borrow()
            .iter()
            .map(|item| match item {
                Value::Number(number) => *number,
                other => panic!("byte is not a number: {}", other.display()),
            })
            .collect()
    }

    fn assert_host_error(value: &Value, expected_fragment: &str) {
        let Value::Object(fields) = value else {
            panic!("expected a host error object, got {}", value.display());
        };
        let fields = fields.borrow();
        assert!(matches!(fields.get("__hostError"), Some(Value::Bool(true))));
        assert!(
            fields
                .get("error")
                .is_some_and(|v| v.display().contains(expected_fragment)),
            "error did not contain '{expected_fragment}': {}",
            value.display()
        );
    }

    #[test]
    fn module_conforms_to_the_stable_abi() {
        let report = abi::conformance_report(&module_with_args(vec![]));
        assert!(report.is_conforming(), "{}", report.summary());
    }

    #[test]
    fn args_returns_the_explicit_program_arguments() {
        let module = module_with_args(vec!["one".into(), "two".into()]);
        assert_eq!(
            as_strings(&call(&module, "args", vec![])),
            vec!["one", "two"]
        );
    }

    #[test]
    fn env_uses_the_fallback_then_null() {
        let module = module_with_args(vec![]);
        let result = call(
            &module,
            "env",
            vec![
                Value::String("EM_C_ABI_TEST_UNSET_VAR".into()),
                Value::String("fallback".into()),
            ],
        );
        assert!(matches!(&result, Value::String(text) if text == "fallback"));
        let result = call(
            &module,
            "env",
            vec![Value::String("EM_C_ABI_TEST_UNSET_VAR".into())],
        );
        assert!(matches!(result, Value::Null));
    }

    #[test]
    fn file_round_trip_and_errors_use_host_error_values() {
        let dir = std::env::temp_dir().join(format!("em_host_abi_test_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("abi.txt");
        let path_text = path.to_string_lossy().into_owned();
        let module = module_with_args(vec![]);

        let write = call(
            &module,
            "writeFile",
            vec![
                Value::String(path_text.clone()),
                Value::String("hello".into()),
            ],
        );
        assert!(matches!(write, Value::Bool(true)));
        assert!(matches!(
            call(&module, "readFile", vec![Value::String(path_text.clone())]),
            Value::String(text) if text == "hello"
        ));
        let bytes = call(&module, "readBytes", vec![Value::String(path_text.clone())]);
        assert_eq!(as_numbers(&bytes), vec![104.0, 101.0, 108.0, 108.0, 111.0]);

        let bytes_written = call(
            &module,
            "writeBytes",
            vec![
                Value::String(path_text.clone()),
                Value::new_array(vec![Value::Number(65.0), Value::Number(66.0)]),
            ],
        );
        assert!(matches!(bytes_written, Value::Bool(true)));
        assert!(matches!(
            call(&module, "readFile", vec![Value::String(path_text.clone())]),
            Value::String(text) if text == "AB"
        ));

        let missing = dir.join("definitely-missing");
        let error = call(
            &module,
            "readFile",
            vec![Value::String(missing.to_string_lossy().into_owned())],
        );
        assert_host_error(&error, "Could not read");

        let bad_bytes = call(
            &module,
            "writeBytes",
            vec![
                Value::String(path_text.clone()),
                Value::new_array(vec![Value::Number(300.0)]),
            ],
        );
        assert_host_error(&bad_bytes, "0 to 255");

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cwd_temp_dir_and_pid_have_the_expected_shapes() {
        let module = module_with_args(vec![]);
        assert!(matches!(call(&module, "cwd", vec![]), Value::String(_)));
        assert!(matches!(call(&module, "tempDir", vec![]), Value::String(_)));
        assert!(matches!(call(&module, "pid", vec![]), Value::Number(_)));
    }

    #[test]
    fn bad_arguments_return_host_errors() {
        let module = module_with_args(vec![]);
        assert_host_error(
            &call(&module, "args", vec![Value::Null]),
            "host.args expects",
        );
    }

    #[test]
    fn stdout_and_stderr_report_success() {
        let module = module_with_args(vec![]);
        assert!(matches!(
            call(&module, "stdout", vec![Value::String(String::new())]),
            Value::Bool(true)
        ));
        assert!(matches!(
            call(&module, "stderr", vec![Value::String(String::new())]),
            Value::Bool(true)
        ));
    }
}
