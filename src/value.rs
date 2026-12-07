use crate::ast::Stmt;
use crate::bytecode::FunctionProto;
use crate::environment::Environment;
use crate::error::{EmError, Span};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::rc::Rc;

/// Tracks already-copied values and environments while taking a snapshot, so
/// shared and cyclic structures stay intact without aliasing the originals.
pub struct Snapshot {
    pub(crate) values: HashMap<usize, Value>,
    pub(crate) envs: HashMap<usize, Rc<Environment>>,
    pub(crate) methods: HashMap<usize, Value>,
}

impl Snapshot {
    pub fn new() -> Self {
        Snapshot {
            values: HashMap::new(),
            envs: HashMap::new(),
            methods: HashMap::new(),
        }
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub enum Value {
    Number(f64),
    String(String),
    Bool(bool),
    Null,
    Array(Rc<RefCell<Vec<Value>>>),
    Object(Rc<RefCell<BTreeMap<String, Value>>>),
    Function(Rc<FunctionValue>),
    /// A closure produced by the compiler backend and executed by the VM.
    Compiled(Rc<CompiledFunction>),
    Native(Rc<NativeFunction>),
    /// A class method with its receiver already attached. Calling it prepends
    /// the receiver as `self`, so `obj.method(args)` and
    /// `f = obj.method; f(args)` behave the same way.
    BoundMethod(Rc<RefCell<BoundMethodValue>>),
    /// A structured, catchable error. The wrapped diagnostic keeps the
    /// message, code, span and hints needed for an uncaught report.
    Error(Rc<ErrorValue>),
}

/// The value produced by `error(...)` and by `raise`.
#[derive(Debug, Clone)]
pub struct ErrorValue {
    pub error: EmError,
}

impl ErrorValue {
    /// Build an error value from a user-supplied message and optional code.
    pub fn new(message: impl Into<String>, code: Option<String>, span: Option<Span>) -> Self {
        let mut error = EmError::user(message);
        if let Some(code) = code {
            error = error.with_code(code);
        }
        if let Some(span) = span {
            error = error.with_span(span);
        }
        ErrorValue { error }
    }

    /// Keep the full diagnostic so an uncaught error renders exactly as it
    /// would have before `try`/`catch` existed.
    pub fn from_error(error: EmError) -> Self {
        ErrorValue { error }
    }

    pub fn message(&self) -> &str {
        &self.error.message
    }

    pub fn code(&self) -> String {
        self.error.resolved_code()
    }

    pub fn span(&self) -> Span {
        self.error.span.unwrap_or_default()
    }

    /// The three fields exposed to Englishmen programs.
    pub fn property(&self, name: &str) -> Option<Value> {
        match name {
            "message" => Some(Value::String(self.message().to_string())),
            "code" => Some(Value::String(self.code())),
            "span" => {
                let span = self.span();
                let mut fields = BTreeMap::new();
                fields.insert("line".to_string(), Value::Number(span.line as f64));
                fields.insert("col".to_string(), Value::Number(span.col as f64));
                fields.insert(
                    "end_col".to_string(),
                    match span.end_col {
                        Some(col) => Value::Number(col as f64),
                        None => Value::Null,
                    },
                );
                Some(Value::new_object(fields))
            }
            _ => None,
        }
    }

    /// Errors compare by their observable fields, not by allocation identity.
    pub fn same_as(&self, other: &ErrorValue) -> bool {
        self.message() == other.message()
            && self.code() == other.code()
            && self.span() == other.span()
    }
}

impl From<EmError> for ErrorValue {
    fn from(error: EmError) -> Self {
        ErrorValue::from_error(error)
    }
}

pub struct BoundMethodValue {
    pub name: String,
    pub receiver: Value,
    pub function: Value,
}

pub struct FunctionValue {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<Stmt>,
    pub closure: Rc<Environment>,
}

/// A compiled function bound to the scope it was created in.
pub struct CompiledFunction {
    pub proto: Rc<FunctionProto>,
    pub closure: Rc<Environment>,
}

pub struct NativeFunction {
    pub name: String,
    pub func: Box<dyn Fn(&[Value]) -> Result<Value, String>>,
}

thread_local! {
    /// Arrays and objects currently being printed on this thread, so a
    /// container that contains itself prints as `[...]` instead of recursing
    /// until the stack overflows.
    static DISPLAYING: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

struct DisplayGuard;

impl DisplayGuard {
    /// Mark `key` as being printed; `None` when it already is (a cycle).
    fn enter(key: usize) -> Option<DisplayGuard> {
        DISPLAYING.with(|active| {
            let mut active = active.borrow_mut();
            if active.contains(&key) {
                None
            } else {
                active.push(key);
                Some(DisplayGuard)
            }
        })
    }
}

impl Drop for DisplayGuard {
    fn drop(&mut self) {
        DISPLAYING.with(|active| {
            active.borrow_mut().pop();
        });
    }
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Bool(_) => "boolean",
            Value::Null => "null",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
            Value::Function(_) => "function",
            Value::Compiled(_) => "function",
            Value::Native(_) => "function",
            Value::Error(_) => "error",
            Value::BoundMethod(_) => "function",
        }
    }

    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Null => false,
            Value::Number(n) => *n != 0.0,
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.borrow().is_empty(),
            _ => true,
        }
    }

    pub fn new_array(items: Vec<Value>) -> Value {
        Value::Array(Rc::new(RefCell::new(items)))
    }

    pub fn new_object(fields: BTreeMap<String, Value>) -> Value {
        Value::Object(Rc::new(RefCell::new(fields)))
    }

    /// Deep-copy this value into a snapshot, preserving sharing and cycles.
    /// Natives are immutable and can be reused; closures get copied scopes.
    pub fn snapshot(&self, snapshot: &mut Snapshot) -> Value {
        match self {
            Value::Number(n) => Value::Number(*n),
            Value::String(s) => Value::String(s.clone()),
            Value::Bool(b) => Value::Bool(*b),
            Value::Null => Value::Null,
            Value::Native(f) => Value::Native(Rc::clone(f)),
            Value::Array(original) => {
                let key = Rc::as_ptr(original) as usize;
                if let Some(copy) = snapshot.values.get(&key) {
                    return copy.clone();
                }
                let copy = Value::new_array(Vec::new());
                snapshot.values.insert(key, copy.clone());
                let items: Vec<Value> = original
                    .borrow()
                    .iter()
                    .map(|v| v.snapshot(snapshot))
                    .collect();
                if let Value::Array(target) = &copy {
                    *target.borrow_mut() = items;
                }
                copy
            }
            Value::Object(original) => {
                let key = Rc::as_ptr(original) as usize;
                if let Some(copy) = snapshot.values.get(&key) {
                    return copy.clone();
                }
                let copy = Value::new_object(BTreeMap::new());
                snapshot.values.insert(key, copy.clone());
                let fields: BTreeMap<String, Value> = original
                    .borrow()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.snapshot(snapshot)))
                    .collect();
                if let Value::Object(target) = &copy {
                    *target.borrow_mut() = fields;
                }
                copy
            }
            Value::Function(f) => Value::Function(Rc::new(FunctionValue {
                name: f.name.clone(),
                params: f.params.clone(),
                body: f.body.clone(),
                closure: f.closure.snapshot(snapshot),
            })),
            Value::Compiled(f) => Value::Compiled(Rc::new(CompiledFunction {
                proto: Rc::clone(&f.proto),
                closure: f.closure.snapshot(snapshot),
            })),
            Value::Error(e) => Value::Error(Rc::new((**e).clone())),
            Value::BoundMethod(original) => {
                let key = Rc::as_ptr(original) as usize;
                if let Some(copy) = snapshot.methods.get(&key) {
                    return copy.clone();
                }
                let (name, receiver, function) = {
                    let method = original.borrow();
                    (
                        method.name.clone(),
                        method.receiver.clone(),
                        method.function.clone(),
                    )
                };
                // Insert the copy first: a bound method holds its instance and
                // the instance holds the method, so the cycle must be broken
                // the same way snapshots handle self-referential objects.
                let copy = Value::BoundMethod(Rc::new(RefCell::new(BoundMethodValue {
                    name,
                    receiver: Value::Null,
                    function: Value::Null,
                })));
                snapshot.methods.insert(key, copy.clone());
                let receiver = receiver.snapshot(snapshot);
                let function = function.snapshot(snapshot);
                if let Value::BoundMethod(cell) = &copy {
                    let mut method = cell.borrow_mut();
                    method.receiver = receiver;
                    method.function = function;
                }
                copy
            }
        }
    }

    pub fn display(&self) -> String {
        match self {
            Value::Number(n) => format_number(*n),
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Null => "null".to_string(),
            Value::Array(a) => {
                let Some(_guard) = DisplayGuard::enter(Rc::as_ptr(a) as usize) else {
                    return "[...]".to_string();
                };
                let items: Vec<String> = a.borrow().iter().map(|v| v.debug_display()).collect();
                format!("[{}]", items.join(", "))
            }
            Value::Object(o) => {
                let Some(_guard) = DisplayGuard::enter(Rc::as_ptr(o) as usize) else {
                    return "{...}".to_string();
                };
                let items: Vec<String> = o
                    .borrow()
                    .iter()
                    .map(|(k, v)| format!("{}: {}", k, v.debug_display()))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            Value::Function(f) => format!("<function {}>", f.name),
            Value::Compiled(f) => format!("<function {}>", f.proto.name),
            Value::Native(f) => format!("<native function {}>", f.name),
            Value::Error(e) => format!("Error: {} ({})", e.message(), e.code()),
            Value::BoundMethod(f) => format!("<bound method {}>", f.borrow().name),
        }
    }

    /// Like display, but strings are quoted (used inside array/object printing).
    pub fn debug_display(&self) -> String {
        match self {
            Value::String(s) => format!("\"{s}\""),
            other => other.display(),
        }
    }

    pub fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Null, Value::Null) => true,
            (Value::Array(a), Value::Array(b)) => Rc::ptr_eq(a, b),
            (Value::Object(a), Value::Object(b)) => Rc::ptr_eq(a, b),
            (Value::Compiled(a), Value::Compiled(b)) => Rc::ptr_eq(a, b),
            (Value::Error(a), Value::Error(b)) => a.same_as(b),
            (Value::BoundMethod(a), Value::BoundMethod(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

pub fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display())
    }
}
