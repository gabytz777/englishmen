//! Path helpers built on `std::path`.
//!
//! Paths are Englishmen strings. `join` uses the host platform's separator,
//! while `dirname`, `basename` and `extname` never touch the filesystem: the
//! operations are purely lexical and work for paths that do not exist yet.

#[cfg(test)]
use crate::modules::support::call_native;
use crate::runtime::native;
use crate::value::Value;
use std::collections::BTreeMap;
use std::path::{Path, MAIN_SEPARATOR};

pub fn module() -> Value {
    let mut fields = BTreeMap::new();

    fields.insert(
        "join".to_string(),
        native("path.join", |args| {
            let mut result = String::new();
            for (index, value) in args.iter().enumerate() {
                let part = match value {
                    Value::String(text) => text.clone(),
                    _ => {
                        return Err(format!(
                            "Type mismatch: expected a string as path part {}, found {}",
                            index + 1,
                            value.type_name()
                        ))
                    }
                };
                if part.is_empty() {
                    continue;
                }
                if result.is_empty() {
                    result.push_str(&part);
                } else {
                    if !result.ends_with(MAIN_SEPARATOR) && !part.starts_with(MAIN_SEPARATOR) {
                        result.push(MAIN_SEPARATOR);
                    }
                    result.push_str(&part);
                }
            }
            Ok(Value::String(result))
        }),
    );

    fields.insert(
        "dirname".to_string(),
        native("path.dirname", |args| {
            let path = text_arg(args, 0, "path.dirname")?;
            let parent = Path::new(&path).parent().unwrap_or(Path::new(""));
            Ok(Value::String(parent.to_string_lossy().into_owned()))
        }),
    );

    fields.insert(
        "basename".to_string(),
        native("path.basename", |args| {
            let path = text_arg(args, 0, "path.basename")?;
            let name = Path::new(&path)
                .file_name()
                .map(|os| os.to_string_lossy().into_owned())
                .unwrap_or_default();
            let name = match args.get(1) {
                Some(value) => {
                    let suffix = match value {
                        Value::String(text) => text.clone(),
                        other => {
                            return Err(format!(
                                "Type mismatch: expected a string as the suffix for path.basename, found {}",
                                other.type_name()
                            ))
                        }
                    };
                    if !suffix.is_empty() && name.ends_with(&suffix) {
                        name[..name.len() - suffix.len()].to_string()
                    } else {
                        name
                    }
                }
                None => name,
            };
            Ok(Value::String(name))
        }),
    );

    fields.insert(
        "extname".to_string(),
        native("path.extname", |args| {
            let path = text_arg(args, 0, "path.extname")?;
            let extension = Path::new(&path)
                .extension()
                .map(|os| os.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok(Value::String(if extension.is_empty() {
                String::new()
            } else {
                format!(".{extension}")
            }))
        }),
    );

    Value::new_object(fields)
}

fn text_arg(args: &[Value], index: usize, function: &str) -> Result<String, String> {
    match args.get(index) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(other) => Err(format!(
            "Type mismatch: expected a string as argument {} for {function}, found {}",
            index + 1,
            other.type_name()
        )),
        None => Err(format!(
            "{function} expects argument {} (a path)",
            index + 1
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: &[Value]) -> Result<Value, String> {
        call_native(&module(), name, args)
    }

    fn text(s: &str) -> Value {
        Value::String(s.to_string())
    }

    #[test]
    fn join_uses_the_platform_separator() {
        let separator = MAIN_SEPARATOR.to_string();
        assert_eq!(
            call("join", &[text("one"), text("two"), text("three.txt")])
                .unwrap()
                .display(),
            format!("one{separator}two{separator}three.txt")
        );
        assert_eq!(
            call("join", &[text(""), text("one"), text("two")])
                .unwrap()
                .display(),
            format!("one{separator}two")
        );
        assert_eq!(call("join", &[]).unwrap().display(), "");
        assert!(call("join", &[Value::Number(1.0)]).is_err());
    }

    #[test]
    fn path_parts_are_lexical() {
        let nested = format!("src{MAIN_SEPARATOR}main.enm");
        assert_eq!(call("dirname", &[text(&nested)]).unwrap().display(), "src");
        assert_eq!(
            call("basename", &[text(&nested)]).unwrap().display(),
            "main.enm"
        );
        assert_eq!(
            call("basename", &[text(&nested), text(".enm")])
                .unwrap()
                .display(),
            "main"
        );
        assert_eq!(call("extname", &[text(&nested)]).unwrap().display(), ".enm");
        assert_eq!(call("extname", &[text("README")]).unwrap().display(), "");
        assert_eq!(call("dirname", &[text("main.enm")]).unwrap().display(), "");
        assert!(call("dirname", &[]).is_err());
        assert!(call("basename", &[text("a"), Value::Number(1.0)]).is_err());
    }
}
