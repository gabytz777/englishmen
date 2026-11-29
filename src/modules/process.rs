//! Process-level helpers: command-line arguments, environment variables,
//! exiting and running a child process. `spawn` waits for the child and returns
//! an object with `code`, `stdout` and `stderr`.

#[cfg(test)]
use crate::modules::support::call_native;
use crate::runtime::native;
use crate::value::Value;
use std::collections::BTreeMap;

pub fn module() -> Value {
    let mut fields = BTreeMap::new();

    fields.insert(
        "args".to_string(),
        native("process.args", |_args| {
            let values = std::env::args_os()
                .skip(1)
                .map(|arg| Value::String(arg.to_string_lossy().into_owned()))
                .collect();
            Ok(Value::new_array(values))
        }),
    );

    fields.insert(
        "env".to_string(),
        native("process.env", |args| match args.first() {
            None => {
                let mut variables = BTreeMap::new();
                for (key, value) in std::env::vars() {
                    variables.insert(key, Value::String(value));
                }
                Ok(Value::new_object(variables))
            }
            Some(name) => {
                let name = text_arg(name, "as the variable name for process.env")?;
                match std::env::var(&name) {
                    Ok(value) => Ok(Value::String(value)),
                    Err(_) => Ok(args.get(1).cloned().unwrap_or(Value::Null)),
                }
            }
        }),
    );

    fields.insert(
        "exit".to_string(),
        native("process.exit", |args| {
            let code = match args.first() {
                None => 0i32,
                Some(Value::Number(n)) if n.is_finite() && n.fract() == 0.0 => {
                    if *n < i32::MIN as f64 || *n > i32::MAX as f64 {
                        return Err("process.exit code is out of range".to_string());
                    }
                    *n as i32
                }
                Some(other) => {
                    return Err(format!(
                        "Type mismatch: expected a whole number as the process.exit code, found {}",
                        other.type_name()
                    ))
                }
            };
            std::process::exit(code)
        }),
    );

    fields.insert(
        "spawn".to_string(),
        native("process.spawn", |args| {
            let program = text_arg(
                args.first().unwrap_or(&Value::Null),
                "as the command for process.spawn",
            )?;
            let arguments = match args.get(1) {
                None => Vec::new(),
                Some(Value::Array(items)) => items
                    .borrow()
                    .iter()
                    .map(|value| text_arg(value, "as an argument for process.spawn"))
                    .collect::<Result<Vec<String>, String>>()?,
                Some(_) => args[1..]
                    .iter()
                    .map(|value| text_arg(value, "as an argument for process.spawn"))
                    .collect::<Result<Vec<String>, String>>()?,
            };
            let output = std::process::Command::new(&program)
                .args(&arguments)
                .output()
                .map_err(|error| format!("process.spawn could not run '{program}': {error}"))?;
            let mut result = BTreeMap::new();
            result.insert(
                "code".to_string(),
                Value::Number(output.status.code().unwrap_or(-1) as f64),
            );
            result.insert(
                "stdout".to_string(),
                Value::String(String::from_utf8_lossy(&output.stdout).into_owned()),
            );
            result.insert(
                "stderr".to_string(),
                Value::String(String::from_utf8_lossy(&output.stderr).into_owned()),
            );
            Ok(Value::new_object(result))
        }),
    );

    Value::new_object(fields)
}

fn text_arg(value: &Value, context: &str) -> Result<String, String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        other => Err(format!(
            "Type mismatch: expected a string {context}, found {}",
            other.type_name()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: &[Value]) -> Result<Value, String> {
        call_native(&module(), name, args)
    }

    #[test]
    fn args_are_an_array() {
        assert!(matches!(call("args", &[]).unwrap(), Value::Array(_)));
    }

    #[test]
    fn env_reads_one_variable_or_all_of_them() {
        let key = format!("EM_PROCESS_MODULE_TEST_{}", std::process::id());
        std::env::set_var(&key, "value");
        assert_eq!(
            call("env", &[Value::String(key.clone())])
                .unwrap()
                .display(),
            "value"
        );
        assert_eq!(
            call(
                "env",
                &[
                    Value::String(key.clone()),
                    Value::String("fallback".to_string())
                ]
            )
            .unwrap()
            .display(),
            "value"
        );
        std::env::remove_var(&key);
        assert!(matches!(
            call("env", &[Value::String(key.clone())]).unwrap(),
            Value::Null
        ));
        let Value::Object(all) = call("env", &[]).unwrap() else {
            panic!("env() should return an object");
        };
        assert!(all.borrow().contains_key("PATH") || all.borrow().contains_key("Path"));
        assert!(call("env", &[Value::Number(1.0)]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn spawn_captures_output_and_exit_code() {
        let result = call(
            "spawn",
            &[
                Value::String("/bin/sh".to_string()),
                Value::new_array(vec![
                    Value::String("-c".to_string()),
                    Value::String("printf hello; printf oops >&2; exit 7".to_string()),
                ]),
            ],
        )
        .unwrap();
        let Value::Object(fields) = result else {
            panic!("spawn should return an object");
        };
        let fields = fields.borrow();
        assert_eq!(fields.get("code").unwrap().display(), "7");
        assert_eq!(fields.get("stdout").unwrap().display(), "hello");
        assert_eq!(fields.get("stderr").unwrap().display(), "oops");
        assert!(call("spawn", &[]).is_err());
        assert!(call(
            "spawn",
            &[Value::String("em_definitely_not_a_command".to_string())]
        )
        .is_err());
    }

    #[test]
    fn exit_rejects_non_numeric_codes() {
        assert!(call("exit", &[Value::String("7".to_string())]).is_err());
        assert!(call("exit", &[Value::Number(1.5)]).is_err());
    }
}
