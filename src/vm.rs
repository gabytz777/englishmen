//! The Englishmen virtual machine: executes the bytecode produced by the
//! compiler (or loaded from a `.emb` file).
//!
//! The VM keeps Englishmen's semantics identical to the tree-walking
//! interpreter — same scoping rules, same error wording — but control flow is
//! flat, so loops and conditionals cost a jump instead of a recursive walk,
//! and calls run on an explicit frame stack rather than the host stack.

use crate::bytecode::{Chunk, Const, FunctionProto, Op};
use crate::environment::Environment;
use crate::error::{suggest_closest, EmError, Span};
use crate::modules;
use crate::runtime;
use crate::value::{CompiledFunction, ErrorValue, Value};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Maximum call depth. Englishmen has no tail calls, so runaway recursion is
/// reported as an error instead of crashing the process.
const MAX_FRAMES: usize = 512;

/// The code a frame is executing: either the top-level program or a function.
/// Cloning one is a reference-count bump, so switching frames is cheap.
#[derive(Clone)]
enum CodeUnit {
    Program(Rc<Chunk>),
    Function(Rc<FunctionProto>),
}

impl CodeUnit {
    fn chunk(&self) -> &Chunk {
        match self {
            CodeUnit::Program(c) => c,
            CodeUnit::Function(f) => &f.chunk,
        }
    }
}

/// One active `try` block in a frame.
struct TryCtx {
    /// Address of the `catch` handler.
    handler: u32,
    /// Stack height on entry, so the handler always starts with an empty
    /// operand stack for this frame.
    stack_height: usize,
}

struct Frame {
    unit: CodeUnit,
    ip: usize,
    env: Rc<Environment>,
    /// Stack height when the frame was pushed; anything above it belongs to
    /// this frame and is discarded when it returns.
    stack_base: usize,
    /// Innermost active handler first.
    tries: Vec<TryCtx>,
}

/// What the instruction dispatcher wants the outer loop to do next.
enum Step {
    Next,
    /// A call pushed a frame (or the program finished a frame).
    NewFrame,
    Done,
}

pub struct Vm {
    pub globals: Rc<Environment>,
    stack: Vec<Value>,
    frames: Vec<Frame>,
}

impl Vm {
    pub fn new() -> Self {
        Vm {
            globals: Environment::new(),
            stack: Vec::with_capacity(256),
            frames: Vec::new(),
        }
    }

    /// Build a VM with a specific global scope. The test runner uses this to
    /// give each test a snapshot of the file's setup globals, so a failing test
    /// cannot leak mutations into the next one.
    pub fn with_globals(globals: Rc<Environment>) -> Self {
        Vm {
            globals,
            stack: Vec::with_capacity(256),
            frames: Vec::new(),
        }
    }

    /// Execute a compiled program in this VM's global scope.
    pub fn run(&mut self, chunk: Chunk) -> Result<(), EmError> {
        self.run_rc(Rc::new(chunk))
    }

    pub fn run_rc(&mut self, chunk: Rc<Chunk>) -> Result<(), EmError> {
        self.stack.clear();
        self.frames.clear();
        self.frames.push(Frame {
            unit: CodeUnit::Program(chunk),
            ip: 0,
            env: Rc::clone(&self.globals),
            stack_base: 0,
            tries: Vec::new(),
        });
        let result = self.execute_until(0).map(|_| ());
        // Leave the VM reusable (the REPL keeps globals between inputs).
        self.stack.clear();
        self.frames.clear();
        result
    }

    /// Run frames until the program finishes (`Ok(None)`) or, for a nested
    /// callback call, until the frame count drops back to `floor`
    /// (`Ok(Some(result))`). Errors are only caught by `try` blocks in frames
    /// above `floor`; anything else is returned to the caller.
    fn execute_until(&mut self, floor: usize) -> Result<Option<Value>, EmError> {
        'frames: loop {
            let (unit, env) = {
                let frame = self.frames.last().expect("a frame to run");
                (frame.unit.clone(), Rc::clone(&frame.env))
            };
            let chunk = unit.chunk();

            loop {
                let ip = self.frames.last().expect("a frame to run").ip;
                if ip >= chunk.code.len() {
                    // Falling off the end of a chunk returns null.
                    if self.pop_frame(Value::Null) {
                        return Ok(None);
                    }
                    if floor > 0 && self.frames.len() == floor {
                        return self.pop().map(Some);
                    }
                    continue 'frames;
                }
                let op = chunk.code[ip];
                self.frames.last_mut().expect("a frame to run").ip = ip + 1;
                let span = chunk.span(ip);

                // Execute one instruction. Errors are collected here so a
                // `try` handler can unwind the frame before they escape.
                let outcome: Result<Step, EmError> = (|| {
                    match op {
                        Op::LoadConst(idx) => {
                            let value = const_to_value(chunk.constant(idx));
                            self.stack.push(value);
                        }
                        Op::Pop => {
                            self.pop()?;
                        }

                        Op::GetVar(idx) => {
                            let name = chunk.name(idx);
                            match env.get(name) {
                                Some(v) => self.stack.push(v),
                                None => return Err(at(unknown_variable(name, &env), span)),
                            }
                        }
                        Op::SetVar(idx) => {
                            let value = self.pop()?;
                            env.assign(chunk.name(idx), value);
                        }
                        Op::DefineVar(idx) => {
                            let value = self.pop()?;
                            env.define(chunk.name(idx), value);
                        }

                        Op::GetProp(idx) => {
                            let base = self.pop()?;
                            let name = chunk.name(idx);
                            let value = get_property(&base, name).map_err(|e| at(e, span))?;
                            self.stack.push(value);
                        }
                        Op::SetProp(idx) => {
                            let base = self.pop()?;
                            let value = self.pop()?;
                            let name = chunk.name(idx);
                            match base {
                                Value::Object(obj) => {
                                    obj.borrow_mut().insert(name.to_string(), value);
                                }
                                other => {
                                    return Err(at(
                                        EmError::new(format!(
                                            "Cannot set property '{name}' on {}",
                                            runtime::a_type(other.type_name())
                                        )),
                                        span,
                                    ))
                                }
                            }
                        }
                        Op::GetVarOrObject(idx) => {
                            let name = chunk.name(idx);
                            if !env.has(name) {
                                env.define(name, Value::new_object(BTreeMap::new()));
                            }
                            let value = env.get(name).expect("just defined");
                            self.stack.push(value);
                        }
                        Op::GetPropOrObject(idx) => {
                            let base = self.pop()?;
                            let name = chunk.name(idx);
                            let value = match &base {
                                Value::Object(obj) => {
                                    let missing = !obj.borrow().contains_key(name);
                                    if missing {
                                        obj.borrow_mut().insert(
                                            name.to_string(),
                                            Value::new_object(BTreeMap::new()),
                                        );
                                    }
                                    obj.borrow().get(name).cloned().expect("just inserted")
                                }
                                other => get_property(other, name).map_err(|e| at(e, span))?,
                            };
                            self.stack.push(value);
                        }
                        Op::GetPropKeep(idx) => {
                            let base = self.peek()?.clone();
                            let name = chunk.name(idx);
                            let value = get_property(&base, name).map_err(|e| at(e, span))?;
                            self.stack.push(value);
                        }

                        Op::GetIndex => {
                            let index = self.pop()?;
                            let base = self.pop()?;
                            let value = get_index(&base, &index).map_err(|e| at(e, span))?;
                            self.stack.push(value);
                        }
                        Op::GetIndexKeep => {
                            let len = self.stack.len();
                            let base_pos = len.checked_sub(2).ok_or_else(stack_underflow)?;
                            let index_pos = len.checked_sub(1).ok_or_else(stack_underflow)?;
                            let base = self.stack[base_pos].clone();
                            let index = self.stack[index_pos].clone();
                            let value = get_index(&base, &index).map_err(|e| at(e, span))?;
                            self.stack.push(value);
                        }
                        Op::SetIndex => {
                            let index = self.pop()?;
                            let base = self.pop()?;
                            let value = self.pop()?;
                            set_index(&base, &index, value).map_err(|e| at(e, span))?;
                        }

                        Op::MakeArray(count) => {
                            let items = self.drain(count as usize)?;
                            self.stack.push(Value::new_array(items));
                        }
                        Op::MakeObject(count) => {
                            let flat = self.drain((count as usize).saturating_mul(2))?;
                            let mut map = BTreeMap::new();
                            let mut it = flat.into_iter();
                            while let (Some(key), Some(value)) = (it.next(), it.next()) {
                                map.insert(key.display(), value);
                            }
                            self.stack.push(Value::new_object(map));
                        }
                        Op::MakeClosure(idx) => {
                            let proto = Rc::clone(&chunk.functions[idx as usize]);
                            self.stack.push(Value::Compiled(Rc::new(CompiledFunction {
                                proto,
                                closure: Rc::clone(&env),
                            })));
                        }

                        Op::MakeClass(name_idx) => {
                            let descriptor = self.pop()?;
                            let constructor =
                                runtime::class_constructor_from(&descriptor, chunk.name(name_idx))
                                    .map_err(|message| at(EmError::new(message), span))?;
                            self.stack.push(constructor);
                        }

                        Op::Call(argc, name_idx) => {
                            let args = self.drain(argc as usize)?;
                            let callee = self.pop()?;
                            if self.call(&callee, args, span, chunk.name(name_idx))? {
                                return Ok(Step::NewFrame);
                            }
                        }
                        Op::MethodCall(name_idx, argc) => {
                            let args = self.drain(argc as usize)?;
                            let receiver = self.pop()?;
                            let method = chunk.name(name_idx);
                            if self.method_call(&receiver, method, args, span)? {
                                return Ok(Step::NewFrame);
                            }
                        }
                        Op::Say(argc) => {
                            let args = self.drain(argc as usize)?;
                            runtime::say(&args);
                            self.stack.push(Value::Null);
                        }

                        Op::Add
                        | Op::Sub
                        | Op::Mul
                        | Op::Div
                        | Op::Mod
                        | Op::FloorDiv
                        | Op::Pow
                        | Op::BitAnd
                        | Op::BitOr
                        | Op::BitXor
                        | Op::Shl
                        | Op::Shr
                        | Op::Eq
                        | Op::NotEq
                        | Op::Gt
                        | Op::Lt
                        | Op::GtEq
                        | Op::LtEq => {
                            let right = self.pop()?;
                            let left = self.pop()?;
                            let value = binary(op, &left, &right).map_err(|e| at(e, span))?;
                            self.stack.push(value);
                        }
                        Op::Neg => {
                            let value = self.pop()?;
                            let n = runtime::expect_number(&value, "for unary '-'")
                                .map_err(|m| at(EmError::new(m), span))?;
                            self.stack.push(Value::Number(-n));
                        }
                        Op::Not => {
                            let value = self.pop()?;
                            self.stack.push(Value::Bool(!value.is_truthy()));
                        }
                        Op::BitNot => {
                            let value = self.pop()?;
                            let n = runtime::expect_number(&value, "for bitwise '~'")
                                .map_err(|m| at(EmError::new(m), span))?;
                            self.stack.push(Value::Number(!(n as i64) as f64));
                        }
                        Op::ToBool => {
                            let value = self.pop()?;
                            self.stack.push(Value::Bool(value.is_truthy()));
                        }
                        Op::Dup => {
                            let top = self.peek()?.clone();
                            self.stack.push(top);
                        }
                        Op::Rotate(n) => {
                            let count = n as usize + 1;
                            if self.stack.len() < count {
                                return Err(stack_underflow());
                            }
                            let split = self.stack.len() - count;
                            let top = self.pop()?;
                            self.stack.insert(split, top);
                        }

                        Op::Jump(target) => self.jump(target),
                        Op::JumpIfFalse(target) => {
                            if !self.pop()?.is_truthy() {
                                self.jump(target);
                            }
                        }
                        Op::JumpIfFalsePeek(target) => {
                            if !self.peek()?.is_truthy() {
                                self.jump(target);
                            }
                        }
                        Op::JumpIfTruePeek(target) => {
                            if self.peek()?.is_truthy() {
                                self.jump(target);
                            }
                        }
                        Op::JumpIfNullPeek(target) => {
                            if matches!(self.peek()?, Value::Null) {
                                self.jump(target);
                            }
                        }

                        Op::RepeatSetup => {
                            let count = self.pop()?;
                            let n = runtime::expect_number(&count, "as a repeat count")
                                .map_err(|m| at(EmError::new(m), span))?;
                            if n < 0.0 {
                                return Err(at(
                                    EmError::new("repeat count must not be negative"),
                                    span,
                                ));
                            }
                            self.stack.push(Value::Number((n as i64) as f64));
                        }
                        Op::RepeatNext(target) => {
                            let remaining = match self.peek()? {
                                Value::Number(n) => *n,
                                _ => return Err(corrupt_stack()),
                            };
                            if remaining <= 0.0 {
                                self.pop()?;
                                self.jump(target);
                            } else {
                                let last = self.stack.len() - 1;
                                self.stack[last] = Value::Number(remaining - 1.0);
                            }
                        }
                        Op::IterSetup => {
                            let iterable = self.pop()?;
                            // Snapshot the array so mutation inside the body does
                            // not disturb the iteration, as the interpreter does.
                            let items =
                                runtime::iteration_items(&iterable).map_err(|e| at(e, span))?;
                            self.stack.push(Value::new_array(items));
                            self.stack.push(Value::Number(0.0));
                        }
                        Op::IterNext(name_idx, target) => {
                            let cursor = match self.peek()? {
                                Value::Number(n) => *n as usize,
                                _ => return Err(corrupt_stack()),
                            };
                            let source = self.stack.len().checked_sub(2).map(|i| &self.stack[i]);
                            let items = match source {
                                Some(Value::Array(a)) => Rc::clone(a),
                                _ => return Err(corrupt_stack()),
                            };
                            let item = items.borrow().get(cursor).cloned();
                            match item {
                                Some(value) => {
                                    env.define(chunk.name(name_idx), value);
                                    let last = self.stack.len() - 1;
                                    self.stack[last] = Value::Number((cursor + 1) as f64);
                                }
                                None => {
                                    self.pop()?;
                                    self.pop()?;
                                    self.jump(target);
                                }
                            }
                        }

                        Op::Return => {
                            let value = self.pop()?;
                            if self.pop_frame(value) {
                                return Ok(Step::Done);
                            }
                            return Ok(Step::NewFrame);
                        }
                        Op::ReturnNull => {
                            if self.pop_frame(Value::Null) {
                                return Ok(Step::Done);
                            }
                            return Ok(Step::NewFrame);
                        }

                        Op::Import(idx) => {
                            let name = chunk.name(idx);
                            match modules::load_module(name) {
                                Some(module) => env.define(name, module),
                                None => return Err(at(unknown_module(name), span)),
                            }
                        }

                        Op::TryStart(handler) => {
                            self.frames
                                .last_mut()
                                .expect("a frame to run")
                                .tries
                                .push(TryCtx {
                                    handler,
                                    stack_height: self.stack.len(),
                                });
                        }
                        Op::TryEnd => {
                            self.frames.last_mut().expect("a frame to run").tries.pop();
                        }
                        Op::Raise => {
                            let value = self.pop()?;
                            return Err(runtime::raise_error(&value, span));
                        }
                    }
                    Ok(Step::Next)
                })();

                match outcome {
                    Ok(Step::Next) => {}
                    Ok(Step::NewFrame) => {
                        if floor > 0 && self.frames.len() == floor {
                            return self.pop().map(Some);
                        }
                        continue 'frames;
                    }
                    Ok(Step::Done) => return Ok(None),
                    Err(error) => {
                        if !self.unwind(&error, floor) {
                            return Err(error);
                        }
                        // The handler may live in a different frame (and
                        // therefore a different chunk) from the failing one,
                        // so re-read the current frame before dispatching it.
                        continue 'frames;
                    }
                }
            }
        }
    }

    /// Find the innermost `try` that can handle `error`, discard any frames
    /// entered since it began, and position that frame at its handler with the
    /// error value on the stack. Returns false when nothing can catch it.
    fn unwind(&mut self, error: &EmError, floor: usize) -> bool {
        while self.frames.len() > floor {
            let frame = self.frames.last_mut().expect("a frame above the floor");
            if let Some(ctx) = frame.tries.pop() {
                self.stack.truncate(ctx.stack_height);
                self.stack
                    .push(Value::Error(Rc::new(ErrorValue::from(error.clone()))));
                self.frames.last_mut().expect("a frame to run").ip = ctx.handler as usize;
                return true;
            }
            let base = frame.stack_base;
            self.frames.pop();
            self.stack.truncate(base);
        }
        false
    }

    /// Call `callee` and run it to completion before returning its result.
    /// Array methods such as `map` and `filter` use this to invoke user
    /// callbacks from inside a native method.
    fn call_sync(
        &mut self,
        callee: &Value,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, EmError> {
        let floor = self.frames.len();
        if !self.call(callee, args, span, "callback")? {
            // Natives finish immediately and leave their result on the stack.
            return self.pop();
        }
        match self.execute_until(floor)? {
            Some(value) => Ok(value),
            None => Err(at(
                EmError::new("A callback ended the program unexpectedly"),
                span,
            )),
        }
    }

    /// Call a value. Returns `true` when a new frame was pushed and the
    /// interpreter loop must switch to it; native calls complete immediately.
    fn call(
        &mut self,
        callee: &Value,
        args: Vec<Value>,
        span: Span,
        name_hint: &str,
    ) -> Result<bool, EmError> {
        match callee {
            Value::Compiled(func) => {
                if args.len() != func.proto.params.len() {
                    let signature = format!("({})", func.proto.params.join(", "));
                    return Err(at(
                        EmError::arity(format!(
                            "Function '{}{}' expects {} argument(s) but got {}",
                            func.proto.name,
                            signature,
                            func.proto.params.len(),
                            args.len()
                        ))
                        .with_hint(if func.proto.params.is_empty() {
                            "This function takes no arguments.".to_string()
                        } else {
                            format!(
                                "Pass {}: {}.",
                                if func.proto.params.len() == 1 {
                                    "one argument"
                                } else {
                                    "the arguments"
                                },
                                func.proto.params.join(", ")
                            )
                        }),
                        span,
                    ));
                }
                if self.frames.len() >= MAX_FRAMES {
                    return Err(at(
                        EmError::new(format!(
                            "Too many nested calls while calling '{}'",
                            func.proto.name
                        ))
                        .with_hint("This usually means a function calls itself without a stopping condition."),
                        span,
                    ));
                }
                let call_env = Environment::child(&func.closure);
                for (param, value) in func.proto.params.iter().zip(args) {
                    call_env.define(param, value);
                }
                self.frames.push(Frame {
                    unit: CodeUnit::Function(Rc::clone(&func.proto)),
                    ip: 0,
                    env: call_env,
                    stack_base: self.stack.len(),
                    tries: Vec::new(),
                });
                Ok(true)
            }
            Value::Native(native) => {
                let value = (native.func)(&args).map_err(|m| at(EmError::new(m), span))?;
                self.stack.push(value);
                Ok(false)
            }
            Value::BoundMethod(method) => {
                let (receiver, function) = {
                    let method = method.borrow();
                    (method.receiver.clone(), method.function.clone())
                };
                let mut with_receiver = Vec::with_capacity(args.len() + 1);
                with_receiver.push(receiver);
                with_receiver.extend(args);
                self.call(&function, with_receiver, span, name_hint)
            }
            other => Err(at(
                EmError::new(format!(
                    "'{name_hint}' is not callable (found {})",
                    other.type_name()
                )),
                span,
            )),
        }
    }

    fn method_call(
        &mut self,
        receiver: &Value,
        method: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<bool, EmError> {
        match receiver {
            Value::Array(arr) => {
                let callback_result =
                    runtime::call_array_callback_method(arr, method, &args, span, &mut |f, a| {
                        self.call_sync(f, a, span)
                    });
                let value = match callback_result {
                    Some(result) => result?,
                    None => runtime::call_array_method(arr, method, &args, span)?,
                };
                self.stack.push(value);
                Ok(false)
            }
            Value::Object(obj) => {
                // A function stored on the object wins over the builtin methods,
                // so objects can carry their own behaviour.
                let field = obj.borrow().get(method).cloned();
                if let Some(func) = field {
                    return self.call(&func, args, span, method);
                }
                let value = runtime::call_object_method(obj, method, &args, span)?;
                self.stack.push(value);
                Ok(false)
            }
            Value::String(s) => {
                let value = runtime::call_string_method(s, method, &args, span)?;
                self.stack.push(value);
                Ok(false)
            }
            Value::Number(n) => {
                let value = runtime::call_number_method(*n, method, &args, span)?;
                self.stack.push(value);
                Ok(false)
            }
            Value::Bool(b) => {
                let value = runtime::call_bool_method(*b, method, &args, span)?;
                self.stack.push(value);
                Ok(false)
            }
            other => Err(at(
                EmError::new(format!(
                    "Cannot call method '{method}' on {}",
                    runtime::a_type(other.type_name())
                )),
                span,
            )),
        }
    }

    /// Discard the finished frame and hand its result to the caller.
    /// Returns `true` when the program itself has finished.
    fn pop_frame(&mut self, result: Value) -> bool {
        let frame = self.frames.pop().expect("a frame to pop");
        self.stack.truncate(frame.stack_base);
        if self.frames.is_empty() {
            return true;
        }
        self.stack.push(result);
        false
    }

    fn jump(&mut self, target: u32) {
        self.frames.last_mut().expect("a frame to run").ip = target as usize;
    }

    fn pop(&mut self) -> Result<Value, EmError> {
        self.stack.pop().ok_or_else(stack_underflow)
    }

    fn peek(&self) -> Result<&Value, EmError> {
        self.stack.last().ok_or_else(stack_underflow)
    }

    fn drain(&mut self, count: usize) -> Result<Vec<Value>, EmError> {
        let at = self
            .stack
            .len()
            .checked_sub(count)
            .ok_or_else(stack_underflow)?;
        Ok(self.stack.split_off(at))
    }
}

impl Default for Vm {
    fn default() -> Self {
        Self::new()
    }
}

fn const_to_value(c: &Const) -> Value {
    match c {
        Const::Number(n) => Value::Number(*n),
        Const::String(s) => Value::String(s.clone()),
        Const::Bool(b) => Value::Bool(*b),
        Const::Null => Value::Null,
    }
}

/// Compiled code never pops more than it pushed, so these only fire for a
/// damaged or hand-edited `.emb` file. Report it instead of panicking.
fn stack_underflow() -> EmError {
    EmError::new("Corrupt bytecode: the value stack ran empty")
        .with_hint("Recompile the program with 'em build'.")
}

fn corrupt_stack() -> EmError {
    EmError::new("Corrupt bytecode: unexpected value on the stack")
        .with_hint("Recompile the program with 'em build'.")
}

/// Attach a source position to an error that does not have one yet.
fn at(mut error: EmError, span: Span) -> EmError {
    if error.span.is_none() {
        error.span = Some(span);
    }
    error
}

fn unknown_variable(name: &str, env: &Rc<Environment>) -> EmError {
    let names = env.names();
    let mut err = EmError::name(format!("Unknown variable '{name}'"));
    if let Some(hint) = suggest_closest(name, names.iter()) {
        err = err.with_hint(format!("Did you mean '{hint}'?"));
    }
    err
}

fn unknown_module(name: &str) -> EmError {
    let module_names: Vec<String> = modules::STD_MODULES.iter().map(|s| s.to_string()).collect();
    let mut err = EmError::import(format!("Unknown module '{name}'"));
    if let Some(hint) = suggest_closest(name, module_names.iter()) {
        err = err.with_hint(format!("Did you mean '{hint}'?"));
    } else {
        err = err.with_hint(format!(
            "Available standard modules: {}",
            modules::STD_MODULES.join(", ")
        ));
    }
    err
}

fn get_property(base: &Value, name: &str) -> Result<Value, EmError> {
    match base {
        Value::Object(obj) => {
            if let Some(v) = obj.borrow().get(name) {
                return Ok(v.clone());
            }
            let names: Vec<String> = obj.borrow().keys().cloned().collect();
            let mut err = EmError::name(format!("Unknown property '{name}'"));
            if let Some(hint) = suggest_closest(name, names.iter()) {
                err = err.with_hint(format!("Did you mean '{hint}'?"));
            }
            Err(err)
        }
        Value::Error(error) => error.property(name).ok_or_else(|| {
            EmError::name(format!("Unknown property '{name}'"))
                .with_hint(format!("An error value has: {}.", "message, code, span"))
        }),
        other => Err(EmError::new(format!(
            "Cannot access property '{name}' on {}",
            runtime::a_type(other.type_name())
        ))),
    }
}

fn get_index(base: &Value, index: &Value) -> Result<Value, EmError> {
    match base {
        Value::Array(arr) => {
            let i = runtime::expect_number(index, "as an array index").map_err(EmError::new)?;
            let arr = arr.borrow();
            let idx = i as i64;
            if idx < 0 || idx as usize >= arr.len() {
                return Err(EmError::new(format!(
                    "Array index {idx} is out of bounds (length {})",
                    arr.len()
                )));
            }
            Ok(arr[idx as usize].clone())
        }
        Value::String(s) => {
            let i = runtime::expect_number(index, "as a string index").map_err(EmError::new)?;
            let chars: Vec<char> = s.chars().collect();
            let idx = i as i64;
            if idx < 0 || idx as usize >= chars.len() {
                return Err(EmError::new(format!(
                    "String index {idx} is out of bounds (length {})",
                    chars.len()
                )));
            }
            Ok(Value::String(chars[idx as usize].to_string()))
        }
        other => Err(EmError::new(format!(
            "Cannot index into {}",
            runtime::a_type(other.type_name())
        ))),
    }
}

fn set_index(base: &Value, index: &Value, value: Value) -> Result<(), EmError> {
    match base {
        Value::Array(arr) => {
            let i = runtime::expect_number(index, "as an array index").map_err(EmError::new)?;
            let mut arr = arr.borrow_mut();
            let idx = i as i64;
            if idx < 0 || idx as usize >= arr.len() {
                return Err(EmError::new(format!(
                    "Array index {idx} is out of bounds (length {})",
                    arr.len()
                )));
            }
            arr[idx as usize] = value;
            Ok(())
        }
        other => Err(EmError::new(format!(
            "Cannot index into {}",
            runtime::a_type(other.type_name())
        ))),
    }
}

fn binary(op: Op, left: &Value, right: &Value) -> Result<Value, EmError> {
    match op {
        Op::Eq => return Ok(Value::Bool(left.equals(right))),
        Op::NotEq => return Ok(Value::Bool(!left.equals(right))),
        Op::Add => {
            return match (left, right) {
                (Value::Number(a), Value::Number(b)) => Ok(Value::Number(a + b)),
                (Value::String(a), Value::String(b)) => Ok(Value::String(format!("{a}{b}"))),
                (Value::String(a), b) => Ok(Value::String(format!("{a}{}", b.display()))),
                (a, Value::String(b)) => Ok(Value::String(format!("{}{b}", a.display()))),
                _ => Err(EmError::new(format!(
                    "Cannot add {} and {}",
                    left.type_name(),
                    right.type_name()
                ))),
            }
        }
        // String repetition: `"ha" * 3` and `3 * "ha"` both yield "hahaha".
        Op::Mul => {
            if let (Value::String(s), Value::Number(n)) | (Value::Number(n), Value::String(s)) =
                (left, right)
            {
                return Ok(Value::String(s.repeat(repeat_count(*n))));
            }
        }
        _ => {}
    }

    let context = match op {
        Op::Gt | Op::Lt | Op::GtEq | Op::LtEq => (
            "on the left of the comparison",
            "on the right of the comparison",
        ),
        _ => (
            "on the left of the operator",
            "on the right of the operator",
        ),
    };
    let a = runtime::expect_number(left, context.0).map_err(EmError::new)?;
    let b = runtime::expect_number(right, context.1).map_err(EmError::new)?;

    Ok(match op {
        Op::Sub => Value::Number(a - b),
        Op::Mul => Value::Number(a * b),
        Op::Div => {
            if b == 0.0 {
                return Err(EmError::new("Division by zero"));
            }
            Value::Number(a / b)
        }
        Op::Mod => {
            if b == 0.0 {
                return Err(EmError::new("Division by zero"));
            }
            Value::Number(a % b)
        }
        Op::FloorDiv => {
            if b == 0.0 {
                return Err(EmError::new("Division by zero"));
            }
            Value::Number((a / b).floor())
        }
        Op::Pow => Value::Number(a.powf(b)),
        Op::BitAnd => Value::Number(((a as i64) & (b as i64)) as f64),
        Op::BitOr => Value::Number(((a as i64) | (b as i64)) as f64),
        Op::BitXor => Value::Number(((a as i64) ^ (b as i64)) as f64),
        Op::Shl => Value::Number((a as i64).wrapping_shl((b as i64) as u32) as f64),
        Op::Shr => Value::Number((a as i64).wrapping_shr((b as i64) as u32) as f64),
        Op::Gt => Value::Bool(a > b),
        Op::Lt => Value::Bool(a < b),
        Op::GtEq => Value::Bool(a >= b),
        Op::LtEq => Value::Bool(a <= b),
        other => unreachable!("not a binary instruction: {other:?}"),
    })
}

/// Match the compiler's constant-folding limit for string repetition.
fn repeat_count(n: f64) -> usize {
    if n.is_finite() && n > 0.0 {
        (n as usize).min(1_000_000)
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::{deserialize, serialize};
    use crate::compiler::compile;
    use crate::interpreter::Interpreter;
    use crate::lexer::tokenize;
    use crate::parser::parse;

    fn run(src: &str) -> Result<Vm, EmError> {
        let program = parse(tokenize(src).unwrap()).unwrap();
        let chunk = compile(&program).unwrap();
        let mut vm = Vm::new();
        vm.run(chunk)?;
        Ok(vm)
    }

    fn eval_var(src: &str, var: &str) -> Value {
        run(src)
            .unwrap()
            .globals
            .get(var)
            .expect("variable to exist")
    }

    fn run_err(src: &str) -> EmError {
        match run(src) {
            Err(e) => e,
            Ok(_) => panic!("expected an error from: {src}"),
        }
    }

    /// Both backends must agree, so every error case is checked against the
    /// interpreter's wording rather than against a hard-coded string.
    fn assert_matches_interpreter(src: &str) {
        let program = parse(tokenize(src).unwrap()).unwrap();
        let interpreted = Interpreter::new().run(&program).unwrap_err();
        let compiled = run_err(src);
        assert_eq!(
            compiled.message, interpreted.message,
            "message differs for: {src}"
        );
        assert_eq!(compiled.hint, interpreted.hint, "hint differs for: {src}");
    }

    /// Run the same source through both backends and check every named
    /// variable against the same expected display value.
    fn assert_both(src: &str, expectations: &[(&str, &str)]) {
        let program = parse(tokenize(src).unwrap()).unwrap();
        let mut interpreted = Interpreter::new();
        interpreted.run(&program).unwrap();
        let compiled = run(src).unwrap();
        for (var, expected) in expectations {
            let from_tree = interpreted
                .globals
                .get(var)
                .unwrap_or_else(|| panic!("interpreter has no '{var}'"))
                .display();
            let from_vm = compiled
                .globals
                .get(var)
                .unwrap_or_else(|| panic!("VM has no '{var}'"))
                .display();
            assert_eq!(from_tree, *expected, "interpreter value of '{var}'");
            assert_eq!(from_vm, from_tree, "VM value of '{var}'");
        }
    }

    #[test]
    fn arithmetic_precedence() {
        assert!(
            matches!(eval_var("result = 2 + 3 * 4\n", "result"), Value::Number(n) if n == 14.0)
        );
        assert!(
            matches!(eval_var("a = 2\nresult = (a + 3) * 4\n", "result"), Value::Number(n) if n == 20.0)
        );
    }

    #[test]
    fn variables_and_reassignment() {
        assert!(
            matches!(eval_var("age = 18\nage = age + 1\n", "age"), Value::Number(n) if n == 19.0)
        );
    }

    #[test]
    fn object_property_assignment_and_nesting() {
        let value = eval_var("person.address.city = \"London\"\n", "person");
        let Value::Object(obj) = value else {
            panic!("expected an object");
        };
        let address = obj.borrow().get("address").cloned().unwrap();
        let Value::Object(address) = address else {
            panic!("expected a nested object");
        };
        assert_eq!(address.borrow().get("city").unwrap().display(), "London");
    }

    #[test]
    fn array_indexing_and_methods() {
        let src = "people = [\"Alex\", \"Sam\"]\npeople.add(\"Zoe\")\nn = people.length()\nfirst = people[0]\n";
        assert!(matches!(eval_var(src, "n"), Value::Number(n) if n == 3.0));
        assert_eq!(eval_var(src, "first").display(), "Alex");
    }

    #[test]
    fn classes_match_between_the_interpreter_and_the_vm() {
        let src = "class Box\n    field n = 3\n    function add(self, extra)\n        self.n = self.n + extra\n        return self.n\n    end\nend\na = Box()\nb = Box(10)\nr = a.add(2)\nf = b.add\nr2 = f(5)\nt = type(a)\n";
        assert_both(
            src,
            &[
                ("a", "{add: <bound method Box.add>, n: 5}"),
                ("b", "{add: <bound method Box.add>, n: 15}"),
                ("r", "5"),
                ("r2", "15"),
                ("t", "object"),
            ],
        );
    }

    #[test]
    fn conditions_pick_the_first_true_branch() {
        let src = "age = 15\nif age >= 18\n  result = \"adult\"\nelse if age >= 13\n  result = \"teen\"\nelse\n  result = \"child\"\nend\n";
        assert_eq!(eval_var(src, "result").display(), "teen");
    }

    #[test]
    fn and_or_short_circuit_to_booleans() {
        assert_eq!(eval_var("x = true and 5\n", "x").display(), "true");
        assert_eq!(eval_var("x = false and 5\n", "x").display(), "false");
        assert_eq!(eval_var("x = false or \"\"\n", "x").display(), "false");
        // The right-hand side must not run when the left already decides it.
        let src = "hits = 0\nfunction bump()\n  hits = hits + 1\n  return true\nend\nx = false and bump()\n";
        assert!(matches!(eval_var(src, "hits"), Value::Number(n) if n == 0.0));
    }

    #[test]
    fn functions_calls_returns_and_recursion() {
        let src = "function fib(n)\n  if n < 2\n    return n\n  end\n  return fib(n - 1) + fib(n - 2)\nend\nresult = fib(10)\n";
        assert!(matches!(eval_var(src, "result"), Value::Number(n) if n == 55.0));
    }

    #[test]
    fn functions_close_over_their_scope() {
        let src = "factor = 3\nfunction scale(n)\n  return n * factor\nend\nresult = scale(5)\n";
        assert!(matches!(eval_var(src, "result"), Value::Number(n) if n == 15.0));
    }

    #[test]
    fn function_without_return_yields_null() {
        let src = "function noop()\n  x = 1\nend\nresult = noop()\n";
        assert_eq!(eval_var(src, "result").display(), "null");
    }

    #[test]
    fn repeat_loop_runs_n_times() {
        assert!(
            matches!(eval_var("count = 0\nrepeat 5\n  count = count + 1\nend\n", "count"), Value::Number(n) if n == 5.0)
        );
        assert!(
            matches!(eval_var("count = 0\nrepeat 0\n  count = count + 1\nend\n", "count"), Value::Number(n) if n == 0.0)
        );
    }

    #[test]
    fn for_in_loop_over_array() {
        assert!(
            matches!(eval_var("total = 0\nfor n in [1, 2, 3]\n  total = total + n\nend\n", "total"), Value::Number(n) if n == 6.0)
        );
    }

    #[test]
    fn return_leaves_a_loop_and_the_function() {
        let src = "function first_big(items)\n  for n in items\n    if n > 2\n      return n\n    end\n  end\n  return 0\nend\nresult = first_big([1, 2, 5, 9])\n";
        assert!(matches!(eval_var(src, "result"), Value::Number(n) if n == 5.0));
    }

    #[test]
    fn imports_bind_standard_modules() {
        assert!(
            matches!(eval_var("import math\nresult = math.sqrt(25)\n", "result"), Value::Number(n) if n == 5.0)
        );
    }

    #[test]
    fn runaway_recursion_is_reported_not_crashed() {
        let err =
            run_err("function loop_forever()\n  return loop_forever()\nend\nx = loop_forever()\n");
        assert!(err.message.contains("Too many nested calls"));
    }

    #[test]
    fn interpolation_concatenates_values() {
        let src = "name = \"Alex\"\nage = 18\ntext = \"Hello, {name}! Next year: {age + 1}.\"\n";
        assert_eq!(
            eval_var(src, "text").display(),
            "Hello, Alex! Next year: 19."
        );
        assert_eq!(eval_var("x = \"{1}{2}\"\n", "x").display(), "12");
        assert_eq!(
            eval_var("x = \"Braces {{ }} \\{ \\}\"\n", "x").display(),
            "Braces { } { }"
        );
    }

    #[test]
    fn errors_match_the_interpreter() {
        for src in [
            "x = 1 / 0\n",
            "x = 5 % 0\n",
            "age = 18\nsay(agee)\n",
            "people = [\"Alex\"]\nsay(people[5])\n",
            "x = \"a\" - 1\n",
            "x = 1 + true\n",
            "for x in 5\n  say(x)\nend\n",
            "repeat -1\n  say(1)\nend\n",
            "import maths\n",
            "person = 5\nperson.name = \"x\"\n",
            "x = 5\nsay(x.length())\n",
            "person = { name: \"Alex\" }\nsay(person.nme)\n",
            "function f(a)\n  return a\nend\nsay(f(1, 2))\n",
            "x = 5\nx()\n",
        ] {
            assert_matches_interpreter(src);
        }
    }

    #[test]
    fn runtime_errors_carry_a_source_position() {
        let err = run_err("x = 1\ny = x / 0\n");
        assert_eq!(err.span.map(|s| s.line), Some(2));
    }

    #[test]
    fn corrupt_stack_use_is_an_error_not_a_panic() {
        // None of these can come out of the compiler, but a hand-edited
        // `.emb` file passes validation and reaches the VM with them.
        let text = |chunk: &mut Chunk| chunk.add_const(Const::String("x".to_string()));
        let cases: Vec<Box<dyn Fn(&mut Chunk) -> Vec<Op>>> = vec![
            Box::new(|_| vec![Op::Pop]),
            Box::new(|_| vec![Op::Say(999)]),
            Box::new(|_| vec![Op::MakeObject(u32::MAX)]),
            Box::new(move |c| vec![Op::LoadConst(text(c)), Op::RepeatNext(2)]),
            Box::new(move |c| vec![Op::LoadConst(text(c)), Op::IterNext(text(c), 2)]),
        ];
        for build in cases {
            let mut chunk = Chunk::new();
            for op in build(&mut chunk) {
                chunk.emit(op, Span::new(1, 1));
            }
            let err = Vm::new().run(chunk).unwrap_err();
            assert!(err.message.contains("Corrupt bytecode"), "{}", err.message);
        }
    }

    #[test]
    fn globals_persist_across_runs_for_the_repl() {
        let mut vm = Vm::new();
        for src in ["age = 18\n", "age = age + 1\n"] {
            let program = parse(tokenize(src).unwrap()).unwrap();
            vm.run(compile(&program).unwrap()).unwrap();
        }
        assert!(matches!(vm.globals.get("age"), Some(Value::Number(n)) if n == 19.0));
    }

    // ---- cross-backend syntax tests -------------------------------------

    #[test]
    fn while_break_and_continue_agree_across_backends() {
        let src = r#"
n = 0
total = 0
while n < 10
  n = n + 1
  if n == 3
    continue
  end
  if n == 6
    break
  end
  total = total + n
end
"#;
        assert_both(src, &[("n", "6"), ("total", "12")]);
    }

    #[test]
    fn break_and_continue_unwind_repeat_and_for_loops() {
        let src = r#"
i = 0
total = 0
repeat 5
  i = i + 1
  if i == 2
    continue
  end
  if i == 4
    break
  end
  total = total + i
end
for n in [1, 2, 3, 4, 5]
  if n == 2
    continue
  end
  if n == 4
    break
  end
  total = total + n
end
"#;
        assert_both(src, &[("i", "4"), ("total", "8")]);
    }

    #[test]
    fn compound_assignment_agrees_for_every_target() {
        let src = r#"
x = 10
x += 5
x **= 2
x //= 3
x &= 7
o = { a: 3 }
o.a *= 4
a = [1, 2, 3]
a[1] -= 1
a[2] <<= 2
"#;
        assert_both(src, &[("x", "3"), ("o", "{a: 12}"), ("a", "[1, 1, 12]")]);
    }

    #[test]
    fn postfix_operators_return_the_old_value_in_both_backends() {
        let src = r#"
x = 5
y = x++
z = x--
o = { a: 1 }
p = o.a++
a = [7]
q = a[0]--
"#;
        assert_both(
            src,
            &[
                ("x", "5"),
                ("y", "5"),
                ("z", "6"),
                ("p", "1"),
                ("o", "{a: 2}"),
                ("q", "7"),
                ("a", "[6]"),
            ],
        );
    }

    #[test]
    fn new_operators_literals_and_escapes_agree_across_backends() {
        let src = r#"
p = 2 ** 8
f = -7 // 2
b = 5 & 3 | 8 ^ 1
s = 1 << 4 >> 2
n = ~0
t = true ? "yes" : "no"
c = null ?? "fallback"
r = "ab" * 3
h = 0xFF + 0b1010 + 1e2
e = "a\tb\u{1F600}"
"#;
        assert_both(
            src,
            &[
                ("p", "256"),
                ("f", "-4"),
                ("b", "9"),
                ("s", "4"),
                ("n", "-1"),
                ("t", "yes"),
                ("c", "fallback"),
                ("r", "ababab"),
                ("h", "365"),
                ("e", "a\tb\u{1F600}"),
            ],
        );
    }

    #[test]
    fn lazy_operators_skip_their_unused_branch_in_both_backends() {
        let src = r#"
hits = 0
function bump()
  hits = hits + 1
  return true
end
a = false && bump()
b = true || bump()
c = true ? 1 : bump()
d = "value" ?? bump()
"#;
        assert_both(
            src,
            &[
                ("hits", "0"),
                ("a", "false"),
                ("b", "true"),
                ("c", "1"),
                ("d", "value"),
            ],
        );
    }

    #[test]
    fn optional_chains_agree_across_backends() {
        let src = r#"
obj = {a: 7, list: [4, 5]}
p = obj?.a
nums = [4, 5]
q = nums?[0]
r = obj?.list?[1]
function twice(n)
  return n * 2
end
f = twice
s = f?.(3)
t = obj?.list.length()
function inc(n)
  return n + 1
end
obj.m = inc
u = obj?.m(4)
missing = null
v = missing?.a
w = missing?[0]
x = missing?.(1)
y = missing?.m(2)
"#;
        assert_both(
            src,
            &[
                ("p", "7"),
                ("q", "4"),
                ("r", "5"),
                ("s", "6"),
                ("t", "2"),
                ("u", "5"),
                ("v", "null"),
                ("w", "null"),
                ("x", "null"),
                ("y", "null"),
            ],
        );
    }

    #[test]
    fn optional_chains_skip_index_and_argument_evaluation_in_both_backends() {
        let src = r#"
hits = 0
function bump()
  hits = hits + 1
  return 0
end
missing = null
a = missing?[bump()]
b = missing?.m(bump())
c = missing?.(bump())
"#;
        assert_both(
            src,
            &[("hits", "0"), ("a", "null"), ("b", "null"), ("c", "null")],
        );
    }

    #[test]
    fn optional_chain_errors_match_the_interpreter() {
        for src in [
            "o = 5\nx = o?.a\n",
            "o = 5\nx = o?[0]\n",
            "f = 5\nx = f?.(1)\n",
            "o = {}\nx = o?.m(1)\n",
        ] {
            assert_matches_interpreter(src);
        }
    }

    #[test]
    fn optional_chains_survive_bytecode_serialisation() {
        let src = "obj = {a: 7}\nnums = [4, 5]\np = obj?.a\nq = nums?[0]\nmissing = null\nr = missing?.a\n";
        let program = parse(tokenize(src).unwrap()).unwrap();
        let bytes = serialize(&compile(&program).unwrap());
        let restored = deserialize(&bytes).expect("optional-chain opcodes to round-trip");
        let mut vm = Vm::new();
        vm.run(restored).unwrap();
        assert_eq!(vm.globals.get("p").unwrap().display(), "7");
        assert_eq!(vm.globals.get("q").unwrap().display(), "4");
        assert_eq!(vm.globals.get("r").unwrap().display(), "null");
    }

    #[test]
    fn new_instructions_survive_bytecode_serialisation() {
        let src = r#"
x = 2 ** 8
y = x // 3
if y > 10
  z = y & 7
else
  z = 0
end
t = true ? "a" : "b"
"#;
        let program = parse(tokenize(src).unwrap()).unwrap();
        let bytes = serialize(&compile(&program).unwrap());
        let restored = deserialize(&bytes).expect("new opcodes to round-trip");
        let mut vm = Vm::new();
        vm.run(restored).unwrap();
        assert_eq!(vm.globals.get("x").unwrap().display(), "256");
        assert_eq!(vm.globals.get("y").unwrap().display(), "85");
        assert_eq!(vm.globals.get("z").unwrap().display(), "5");
        assert_eq!(vm.globals.get("t").unwrap().display(), "a");
    }

    #[test]
    fn new_operator_errors_match_the_interpreter() {
        for src in [
            "x = 7 // 0\n",
            "x = \"a\" & 1\n",
            "x = ~\"a\"\n",
            "x = 5 << \"a\"\n",
            "x = \"a\" ** 2\n",
        ] {
            assert_matches_interpreter(src);
        }
    }

    #[test]
    fn try_catch_exposes_the_error_in_both_backends() {
        let src = r#"
try
  raise error("boom", "E400")
catch err
  caught = isError(err)
  message = err.message
  code = err.code
  line = err.span.line
  kind = type(err)
end
"#;
        assert_both(
            src,
            &[
                ("caught", "true"),
                ("message", "boom"),
                ("code", "E400"),
                ("line", "3"),
                ("kind", "error"),
            ],
        );
    }

    #[test]
    fn runtime_errors_are_catchable_in_both_backends() {
        let src = r#"
try
  x = 1 / 0
catch err
  message = err.message
  code = err.code
end
"#;
        assert_both(src, &[("message", "Division by zero"), ("code", "E008")]);
    }

    #[test]
    fn errors_unwind_out_of_functions_to_the_callers_handler() {
        let src = r#"
function explode()
  raise error("deep", "E500")
end
try
  explode()
catch err
  message = err.message
  code = err.code
end
"#;
        assert_both(src, &[("message", "deep"), ("code", "E500")]);
    }

    #[test]
    fn break_does_not_leave_a_stale_try_handler() {
        let src = r#"
try
  repeat 2
    try
      break
    catch inner
      surprise = "inner"
    end
  end
  raise error("outer", "E600")
catch outer
  message = outer.message
end
"#;
        assert_both(src, &[("message", "outer")]);
    }

    #[test]
    fn uncaught_raise_keeps_its_message_code_and_span() {
        let err = run_err("say(\"before\")\nraise error(\"boom\", \"E400\")\n");
        assert_eq!(err.message, "boom");
        assert_eq!(err.resolved_code(), "E400");
        assert_eq!(err.span, Some(Span::new(2, 1)));
        assert_matches_interpreter("say(\"before\")\nraise error(\"boom\", \"E400\")\n");
    }
}
