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
use std::path::{Component, Path, MAIN_SEPARATOR};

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

    fields.insert(
        "stem".to_string(),
        native("path.stem", |args| {
            let path = text_arg(args, 0, "path.stem")?;
            let stem = Path::new(&path)
                .file_stem()
                .map(|os| os.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok(Value::String(stem))
        }),
    );

    fields.insert(
        "isAbsolute".to_string(),
        native("path.isAbsolute", |args| {
            let path = text_arg(args, 0, "path.isAbsolute")?;
            Ok(Value::Bool(Path::new(&path).is_absolute()))
        }),
    );

    fields.insert(
        "normalize".to_string(),
        native("path.normalize", |args| {
            let path = text_arg(args, 0, "path.normalize")?;
            Ok(Value::String(normalize(&path)))
        }),
    );

    fields.insert(
        "parts".to_string(),
        native("path.parts", |args| {
            let path = text_arg(args, 0, "path.parts")?;
            let parts = Path::new(&path)
                .components()
                .filter(|component| !matches!(component, Component::CurDir))
                .map(|component| match component {
                    Component::RootDir => Value::String(MAIN_SEPARATOR.to_string()),
                    other => Value::String(other.as_os_str().to_string_lossy().into_owned()),
                })
                .collect();
            Ok(Value::new_array(parts))
        }),
    );

    Value::new_object(fields)
}

/// Lexically tidy a path: drop `.` parts and empty separators, and let `..`
/// cancel the part before it. Never touches the filesystem, so the path does
/// not need to exist. A `..` that would climb above a root is dropped; one at
/// the start of a relative path is kept.
fn normalize(path: &str) -> String {
    let mut prefix = String::new();
    let mut rooted = false;
    let mut parts: Vec<String> = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::Prefix(p) => prefix = p.as_os_str().to_string_lossy().into_owned(),
            Component::RootDir => rooted = true,
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(last) if last != ".." => {
                    parts.pop();
                }
                _ if rooted => {}
                _ => parts.push("..".to_string()),
            },
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
        }
    }
    let separator = MAIN_SEPARATOR.to_string();
    let mut out = prefix;
    if rooted {
        out.push(MAIN_SEPARATOR);
    }
    out.push_str(&parts.join(&separator));
    if out.is_empty() {
        ".".to_string()
    } else {
        out
    }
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

    #[test]
    fn stem_and_is_absolute() {
        assert_eq!(
            call("stem", &[text("notes.tar.gz")]).unwrap().display(),
            "notes.tar"
        );
        assert_eq!(call("stem", &[text("README")]).unwrap().display(), "README");
        assert_eq!(call("stem", &[text("")]).unwrap().display(), "");
        let absolute = if cfg!(windows) { "C:\\x" } else { "/x" };
        assert!(matches!(
            call("isAbsolute", &[text(absolute)]),
            Ok(Value::Bool(true))
        ));
        assert!(matches!(
            call("isAbsolute", &[text("x/y")]),
            Ok(Value::Bool(false))
        ));
        assert!(call("stem", &[Value::Null]).is_err());
    }

    #[test]
    fn normalize_is_lexical() {
        let sep = MAIN_SEPARATOR;
        assert_eq!(
            call("normalize", &[text("a/./b/../c")]).unwrap().display(),
            format!("a{sep}c")
        );
        assert_eq!(call("normalize", &[text("a/..")]).unwrap().display(), ".");
        assert_eq!(call("normalize", &[text("")]).unwrap().display(), ".");
        assert_eq!(
            call("normalize", &[text("../x/../../y")])
                .unwrap()
                .display(),
            format!("..{sep}..{sep}y")
        );
        if cfg!(unix) {
            assert_eq!(
                call("normalize", &[text("/../a//b/")]).unwrap().display(),
                "/a/b"
            );
        }
    }

    #[test]
    fn parts_split_components() {
        let parts = call("parts", &[text("a/./b/c.txt")]).unwrap();
        assert_eq!(parts.display(), r#"["a", "b", "c.txt"]"#);
        if cfg!(unix) {
            assert_eq!(
                call("parts", &[text("/usr/bin")]).unwrap().display(),
                r#"["/", "usr", "bin"]"#
            );
        }
        assert_eq!(call("parts", &[text("")]).unwrap().display(), "[]");
    }
}
