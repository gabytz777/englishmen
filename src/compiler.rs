//! The Englishmen compiler: lowers the AST into bytecode chunks.
//!
//! This is the second backend for the shared front end — the interpreter walks
//! the AST directly, while the compiler translates it once into a flat
//! instruction stream that the VM (or a saved `.emb` file) executes. Control
//! flow becomes jumps, literals are interned into a constant pool, and
//! constant subexpressions are folded away at compile time.

use crate::ast::{
    expr_to_assignable, Assignable, BinOp, ClassField, ClassMethod, Expr, Stmt, UnOp,
};
use crate::bytecode::{Chunk, Const, FunctionProto, Op};
use crate::error::{EmError, Span};
use std::rc::Rc;

/// Compile a whole program into a top-level chunk.
pub fn compile(program: &[Stmt]) -> Result<Chunk, EmError> {
    let mut compiler = Compiler::new();
    compiler.block(program)?;
    let span = compiler.span;
    compiler.chunk.emit(Op::ReturnNull, span);
    Ok(compiler.chunk)
}

/// Which loop state a `break` must unwind before leaving the body.
#[derive(Debug, Clone, Copy, PartialEq)]
enum LoopKind {
    While,
    /// One counter sits on the stack.
    Repeat,
    /// The iterator snapshot and cursor sit on the stack.
    ForIn,
}

struct LoopCtx {
    kind: LoopKind,
    /// Address of the loop's condition/step instruction; `continue` jumps here.
    head: usize,
    /// Unpatched `break` jumps, collected until the loop's exit is known.
    breaks: Vec<usize>,
    /// Number of active `try` blocks when the loop began. `break`/`continue`
    /// must leave any try blocks entered inside the loop.
    try_depth: usize,
}

struct Compiler {
    chunk: Chunk,
    /// Span of the construct currently being compiled, attached to every
    /// instruction so runtime errors can point back at the source.
    span: Span,
    /// Enclosing loops, innermost last. Functions get a fresh compiler, so a
    /// function body never sees the surrounding loop stack.
    loops: Vec<LoopCtx>,
    /// Number of `try` blocks whose guarded body is currently being compiled.
    try_depth: usize,
}

impl Compiler {
    fn new() -> Self {
        Compiler {
            chunk: Chunk::new(),
            span: Span::default(),
            loops: Vec::new(),
            try_depth: 0,
        }
    }

    fn emit(&mut self, op: Op) -> usize {
        let span = self.span;
        self.chunk.emit(op, span)
    }

    fn block(&mut self, stmts: &[Stmt]) -> Result<(), EmError> {
        for stmt in stmts {
            self.stmt(stmt)?;
        }
        Ok(())
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<(), EmError> {
        match stmt {
            Stmt::Assign(target, value, span) => {
                self.span = *span;
                self.expr(value)?;
                self.span = *span;
                self.assign(target)
            }
            Stmt::CompoundAssign(target, op, value, span) => {
                self.compound_assign(target, *op, value, *span)
            }
            Stmt::ExprStmt(expr, span) => {
                self.span = *span;
                self.expr(expr)?;
                self.span = *span;
                self.emit(Op::Pop);
                Ok(())
            }
            Stmt::If(branches, else_body, span) => {
                self.if_stmt(branches, else_body.as_deref(), *span)
            }
            Stmt::FunctionDef(name, params, body, span) => {
                self.span = *span;
                let proto = self.function(name, params, body, *span)?;
                self.chunk.functions.push(Rc::new(proto));
                let index = (self.chunk.functions.len() - 1) as u32;
                let name_idx = self.chunk.add_name(name);
                self.span = *span;
                self.emit(Op::MakeClosure(index));
                self.emit(Op::DefineVar(name_idx));
                Ok(())
            }
            Stmt::ClassDef(name, fields, methods, span) => {
                self.class_def(name, fields, methods, *span)
            }
            Stmt::Return(value, span) => {
                // A top-level `return` ends the program, matching the
                // interpreter, which unwinds out of the whole run.
                self.span = *span;
                match value {
                    Some(expr) => {
                        self.expr(expr)?;
                        self.span = *span;
                        self.emit(Op::Return);
                    }
                    None => {
                        self.emit(Op::ReturnNull);
                    }
                }
                Ok(())
            }
            Stmt::Repeat(count, body, span) => self.repeat(count, body, *span),
            Stmt::While(cond, body, span) => self.while_loop(cond, body, *span),
            Stmt::ForIn(var, iterable, body, span) => self.for_in(var, iterable, body, *span),
            Stmt::Break(span) => {
                self.span = *span;
                self.emit_break()
            }
            Stmt::Continue(span) => {
                self.span = *span;
                let target = self.loops.last().map(|ctx| (ctx.head, ctx.try_depth));
                match target {
                    Some((head, depth)) => {
                        self.leave_tries(depth);
                        self.emit(Op::Jump(head as u32));
                        Ok(())
                    }
                    None => Err(EmError::syntax("'continue' can only be used inside a loop")
                        .with_span(*span)),
                }
            }
            Stmt::Import(name, span) => {
                self.span = *span;
                let idx = self.chunk.add_name(name);
                self.emit(Op::Import(idx));
                Ok(())
            }
            // Test blocks are extracted and compiled separately by `em test`.
            // A normal program simply ignores them.
            Stmt::Test(_, _, _) => Ok(()),
            Stmt::Try(body, name, handler, span) => self.try_stmt(body, name, handler, *span),
            Stmt::Raise(expr, span) => {
                self.span = *span;
                self.expr(expr)?;
                self.span = *span;
                self.emit(Op::Raise);
                Ok(())
            }
        }
    }

    /// Emit the store for an assignment target. The value is already on the
    /// stack, matching the interpreter's "evaluate the right-hand side first"
    /// ordering.
    fn assign(&mut self, target: &Assignable) -> Result<(), EmError> {
        match target {
            Assignable::Variable(name) => {
                let idx = self.chunk.add_name(name);
                self.emit(Op::SetVar(idx));
                Ok(())
            }
            Assignable::Property(base, name) => {
                self.object_base(base)?;
                let idx = self.chunk.add_name(name);
                self.emit(Op::SetProp(idx));
                Ok(())
            }
            Assignable::Index(base, index) => {
                self.expr(base)?;
                self.expr(index)?;
                self.emit(Op::SetIndex);
                Ok(())
            }
        }
    }

    /// Push the base of a property assignment, auto-creating missing objects
    /// along the way so `person.address.city = "London"` works without any
    /// prior declaration.
    fn object_base(&mut self, expr: &Expr) -> Result<(), EmError> {
        match expr {
            Expr::Variable(name) => {
                let idx = self.chunk.add_name(name);
                self.emit(Op::GetVarOrObject(idx));
                Ok(())
            }
            Expr::PropertyAccess(inner, name) => {
                self.object_base(inner)?;
                let idx = self.chunk.add_name(name);
                self.emit(Op::GetPropOrObject(idx));
                Ok(())
            }
            other => self.expr(other),
        }
    }

    /// Emit a `break`, discarding any loop state the target loop keeps on the
    /// VM stack (one counter for `repeat`, two iterator values for `for`).
    fn emit_break(&mut self) -> Result<(), EmError> {
        let (pops, depth) = match self.loops.last() {
            Some(ctx) => (
                match ctx.kind {
                    LoopKind::While => 0,
                    LoopKind::Repeat => 1,
                    LoopKind::ForIn => 2,
                },
                ctx.try_depth,
            ),
            None => {
                return Err(
                    EmError::syntax("'break' can only be used inside a loop").with_span(self.span)
                )
            }
        };
        self.leave_tries(depth);
        for _ in 0..pops {
            self.emit(Op::Pop);
        }
        let jump = self.emit(Op::Jump(0));
        self.loops
            .last_mut()
            .expect("loop checked above")
            .breaks
            .push(jump);
        Ok(())
    }

    /// Close any `try` blocks entered since the target loop began, so jumps
    /// out of a loop do not leave stale handlers on the VM's frame.
    fn leave_tries(&mut self, target_depth: usize) {
        for _ in target_depth..self.try_depth {
            self.emit(Op::TryEnd);
        }
    }

    /// Compile `target op= value`. The target (including its base and index)
    /// is evaluated exactly once, matching the interpreter.
    fn compound_assign(
        &mut self,
        target: &Assignable,
        op: BinOp,
        value: &Expr,
        span: Span,
    ) -> Result<(), EmError> {
        self.span = span;
        let instruction = arithmetic_op(op)?;
        match target {
            Assignable::Variable(name) => {
                let idx = self.chunk.add_name(name);
                self.emit(Op::GetVar(idx));
                self.expr(value)?;
                self.span = span;
                self.emit(instruction);
                self.emit(Op::SetVar(idx));
            }
            Assignable::Property(base, name) => {
                self.object_base(base)?;
                let idx = self.chunk.add_name(&name);
                self.emit(Op::GetPropKeep(idx));
                self.expr(value)?;
                self.span = span;
                self.emit(instruction);
                // [base, new] -> [new, base] for SetProp.
                self.emit(Op::Rotate(1));
                self.emit(Op::SetProp(idx));
            }
            Assignable::Index(base, index) => {
                self.expr(base)?;
                self.expr(index)?;
                self.emit(Op::GetIndexKeep);
                self.expr(value)?;
                self.span = span;
                self.emit(instruction);
                // [base, index, new] -> [new, base, index] for SetIndex.
                self.emit(Op::Rotate(2));
                self.emit(Op::SetIndex);
            }
        }
        Ok(())
    }

    fn while_loop(&mut self, cond: &Expr, body: &[Stmt], span: Span) -> Result<(), EmError> {
        self.span = span;
        let head = self.chunk.here();
        self.expr(cond)?;
        self.span = span;
        let exit = self.emit(Op::JumpIfFalse(0));
        self.loops.push(LoopCtx {
            kind: LoopKind::While,
            head,
            breaks: Vec::new(),
            try_depth: self.try_depth,
        });
        self.block(body)?;
        let ctx = self.loops.pop().expect("the loop we just pushed");
        self.span = span;
        self.emit(Op::Jump(head as u32));
        let end = self.chunk.here();
        self.chunk.patch_jump(exit, end);
        for jump in ctx.breaks {
            self.chunk.patch_jump(jump, end);
        }
        Ok(())
    }

    fn if_stmt(
        &mut self,
        branches: &[(Expr, Vec<Stmt>)],
        else_body: Option<&[Stmt]>,
        span: Span,
    ) -> Result<(), EmError> {
        let mut end_jumps = Vec::new();
        for (cond, body) in branches {
            self.span = span;
            self.expr(cond)?;
            self.span = span;
            let skip = self.emit(Op::JumpIfFalse(0));
            self.block(body)?;
            self.span = span;
            end_jumps.push(self.emit(Op::Jump(0)));
            let next = self.chunk.here();
            self.chunk.patch_jump(skip, next);
        }
        if let Some(body) = else_body {
            self.block(body)?;
        }
        let end = self.chunk.here();
        for jump in end_jumps {
            self.chunk.patch_jump(jump, end);
        }
        Ok(())
    }

    fn repeat(&mut self, count: &Expr, body: &[Stmt], span: Span) -> Result<(), EmError> {
        self.span = span;
        self.expr(count)?;
        self.span = span;
        self.emit(Op::RepeatSetup);
        let head = self.chunk.here();
        let exit = self.emit(Op::RepeatNext(0));
        self.loops.push(LoopCtx {
            kind: LoopKind::Repeat,
            head,
            breaks: Vec::new(),
            try_depth: self.try_depth,
        });
        self.block(body)?;
        let ctx = self.loops.pop().expect("the loop we just pushed");
        self.span = span;
        self.emit(Op::Jump(head as u32));
        let end = self.chunk.here();
        self.chunk.patch_jump(exit, end);
        for jump in ctx.breaks {
            self.chunk.patch_jump(jump, end);
        }
        Ok(())
    }

    fn for_in(
        &mut self,
        var: &str,
        iterable: &Expr,
        body: &[Stmt],
        span: Span,
    ) -> Result<(), EmError> {
        self.span = span;
        self.expr(iterable)?;
        self.span = span;
        self.emit(Op::IterSetup);
        let name_idx = self.chunk.add_name(var);
        let head = self.chunk.here();
        let exit = self.emit(Op::IterNext(name_idx, 0));
        self.loops.push(LoopCtx {
            kind: LoopKind::ForIn,
            head,
            breaks: Vec::new(),
            try_depth: self.try_depth,
        });
        self.block(body)?;
        let ctx = self.loops.pop().expect("the loop we just pushed");
        self.span = span;
        self.emit(Op::Jump(head as u32));
        let end = self.chunk.here();
        self.chunk.patch_jump(exit, end);
        for jump in ctx.breaks {
            self.chunk.patch_jump(jump, end);
        }
        Ok(())
    }

    /// Compile `try ... catch ... end`. On the normal path the handler is
    /// skipped; on error the VM resets the stack to the entry height, pushes
    /// the error value and jumps here, where `DefineVar` binds the catch name.
    fn try_stmt(
        &mut self,
        body: &[Stmt],
        name: &str,
        handler: &[Stmt],
        span: Span,
    ) -> Result<(), EmError> {
        self.span = span;
        let start = self.emit(Op::TryStart(0));
        self.try_depth += 1;
        self.block(body)?;
        self.try_depth -= 1;
        self.span = span;
        self.emit(Op::TryEnd);
        let skip_handler = self.emit(Op::Jump(0));
        let handler_start = self.chunk.here();
        self.chunk.patch_jump(start, handler_start);
        let name_idx = self.chunk.add_name(name);
        self.span = span;
        self.emit(Op::DefineVar(name_idx));
        self.block(handler)?;
        self.span = span;
        let end = self.chunk.here();
        self.chunk.patch_jump(skip_handler, end);
        Ok(())
    }

    /// Compile a class into a descriptor object, then turn that descriptor into
    /// a constructor with `MakeClass`. Methods keep `self` as their first
    /// parameter; the runtime binds it to each instance it creates.
    fn class_def(
        &mut self,
        name: &str,
        fields: &[ClassField],
        methods: &[ClassMethod],
        span: Span,
    ) -> Result<(), EmError> {
        self.span = span;
        let name_idx = self.chunk.add_name(name);

        // "name": <class name>
        self.constant(Const::String("name".to_string()));
        self.emitted_name(name);

        // "fields": ["x", ...]
        self.constant(Const::String("fields".to_string()));
        for field in fields {
            self.constant(Const::String(field.name.clone()));
        }
        self.emit(Op::MakeArray(fields.len() as u32));

        // "defaults": [<field default>, ...] evaluated in the defining scope.
        self.constant(Const::String("defaults".to_string()));
        for field in fields {
            self.expr(&field.default)?;
        }
        self.span = span;
        self.emit(Op::MakeArray(fields.len() as u32));

        // "methods": { name: closure, ... }
        self.constant(Const::String("methods".to_string()));
        for method in methods {
            let proto = self.function(
                &format!("{name}.{}", method.name),
                &method.params,
                &method.body,
                span,
            )?;
            self.chunk.functions.push(Rc::new(proto));
            let index = (self.chunk.functions.len() - 1) as u32;
            self.constant(Const::String(method.name.clone()));
            self.emit(Op::MakeClosure(index));
        }
        self.emit(Op::MakeObject(methods.len() as u32));

        self.emit(Op::MakeObject(4));
        self.emit(Op::MakeClass(name_idx));
        self.emit(Op::DefineVar(name_idx));
        Ok(())
    }

    /// Push a string constant that is already interned under `name`.
    fn emitted_name(&mut self, name: &str) {
        let idx = self.chunk.add_name(name);
        self.emit(Op::LoadConst(idx));
    }

    /// Compile a function body into its own chunk.
    fn function(
        &mut self,
        name: &str,
        params: &[String],
        body: &[Stmt],
        span: Span,
    ) -> Result<FunctionProto, EmError> {
        if let Some(dup) = first_duplicate(params) {
            return Err(EmError::syntax(format!(
                "Function '{name}' has two parameters named '{dup}'"
            ))
            .with_span(span)
            .with_hint("Give each parameter a different name."));
        }

        let mut inner = Compiler::new();
        inner.span = span;
        inner.block(body)?;
        inner.span = span;
        inner.chunk.emit(Op::ReturnNull, span);

        Ok(FunctionProto {
            name: name.to_string(),
            params: params.to_vec(),
            chunk: inner.chunk,
        })
    }

    /// Evaluate the receiver of an optional operation, leaving it on the
    /// stack. The returned jump skips the whole operation when it is `null`,
    /// so the `null` receiver itself becomes the expression's value.
    fn optional_guard(&mut self, receiver: &Expr) -> Result<usize, EmError> {
        self.expr(receiver)?;
        Ok(self.emit(Op::JumpIfNullPeek(0)))
    }

    /// Point a pending optional-chain guard just past its operation.
    fn patch_to_here(&mut self, jump: usize) {
        let end = self.chunk.here();
        self.chunk.patch_jump(jump, end);
    }

    fn expr(&mut self, expr: &Expr) -> Result<(), EmError> {
        match expr {
            Expr::Number(n) => self.constant(Const::Number(*n)),
            Expr::String(s) => self.constant(Const::String(s.clone())),
            Expr::Bool(b) => self.constant(Const::Bool(*b)),
            Expr::Null => self.constant(Const::Null),
            Expr::Variable(name) => {
                let idx = self.chunk.add_name(name);
                self.emit(Op::GetVar(idx));
            }
            Expr::PropertyAccess(base, name) => {
                self.expr(base)?;
                let idx = self.chunk.add_name(name);
                self.emit(Op::GetProp(idx));
            }
            Expr::Index(base, index) => {
                self.expr(base)?;
                self.expr(index)?;
                self.emit(Op::GetIndex);
            }
            Expr::OptionalPropertyAccess(base, name) => {
                let jump = self.optional_guard(base)?;
                let idx = self.chunk.add_name(name);
                // `GetPropKeep` leaves the receiver below the value; rotate
                // and drop it so only the result remains on the stack.
                self.emit(Op::GetPropKeep(idx));
                self.emit(Op::Rotate(1));
                self.emit(Op::Pop);
                self.patch_to_here(jump);
            }
            Expr::OptionalIndex(base, index) => {
                let jump = self.optional_guard(base)?;
                self.expr(index)?;
                // Nothing between the guard and here runs when the receiver
                // is null, so the index expression is skipped as well.
                self.emit(Op::GetIndexKeep);
                self.emit(Op::Rotate(2));
                self.emit(Op::Pop);
                self.emit(Op::Pop);
                self.patch_to_here(jump);
            }
            Expr::Array(items) => {
                for item in items {
                    self.expr(item)?;
                }
                self.emit(Op::MakeArray(items.len() as u32));
            }
            Expr::Object(fields) => {
                for (key, value) in fields {
                    self.constant(Const::String(key.clone()));
                    self.expr(value)?;
                }
                self.emit(Op::MakeObject(fields.len() as u32));
            }
            Expr::Call(callee, args) => {
                // `say` is a builtin, not a variable, exactly as in the interpreter.
                if matches!(callee.as_ref(), Expr::Variable(name) if name == "say") {
                    for arg in args {
                        self.expr(arg)?;
                    }
                    self.emit(Op::Say(args.len() as u32));
                    return Ok(());
                }
                self.expr(callee)?;
                for arg in args {
                    self.expr(arg)?;
                }
                let name_idx = self.chunk.add_name(&describe_callee(callee));
                self.emit(Op::Call(args.len() as u32, name_idx));
            }
            Expr::MethodCall(base, method, args) => {
                self.expr(base)?;
                for arg in args {
                    self.expr(arg)?;
                }
                let idx = self.chunk.add_name(method);
                self.emit(Op::MethodCall(idx, args.len() as u32));
            }
            Expr::OptionalCall(callee, args) => {
                let jump = self.optional_guard(callee)?;
                for arg in args {
                    self.expr(arg)?;
                }
                let name_idx = self.chunk.add_name(&describe_callee(callee));
                self.emit(Op::Call(args.len() as u32, name_idx));
                self.patch_to_here(jump);
            }
            Expr::OptionalMethodCall(base, method, args) => {
                let jump = self.optional_guard(base)?;
                for arg in args {
                    self.expr(arg)?;
                }
                let idx = self.chunk.add_name(method);
                self.emit(Op::MethodCall(idx, args.len() as u32));
                self.patch_to_here(jump);
            }
            Expr::Binary(left, op, right, span) => self.binary(left, *op, right, *span)?,
            Expr::Unary(op, operand, span) => self.unary(*op, operand, *span)?,
            Expr::Ternary(cond, when_true, when_false, span) => {
                self.ternary(cond, when_true, when_false, *span)?
            }
            Expr::Postfix(target, increment, span) => self.postfix(target, *increment, *span)?,
        }
        Ok(())
    }

    /// Compile `condition ? a : b`, evaluating only the selected branch.
    fn ternary(
        &mut self,
        cond: &Expr,
        when_true: &Expr,
        when_false: &Expr,
        span: Span,
    ) -> Result<(), EmError> {
        self.span = span;
        self.expr(cond)?;
        self.span = span;
        let false_jump = self.emit(Op::JumpIfFalse(0));
        self.expr(when_true)?;
        self.span = span;
        let end_jump = self.emit(Op::Jump(0));
        let false_start = self.chunk.here();
        self.chunk.patch_jump(false_jump, false_start);
        self.expr(when_false)?;
        let end = self.chunk.here();
        self.chunk.patch_jump(end_jump, end);
        Ok(())
    }

    /// Postfix `++`/`--` leaves the original value on the stack and stores
    /// `old +/- 1` back into the target.
    fn postfix(&mut self, target: &Expr, increment: bool, span: Span) -> Result<(), EmError> {
        let assignable = expr_to_assignable(target.clone(), span)?;
        self.span = span;
        let instruction = if increment { Op::Add } else { Op::Sub };
        match assignable {
            Assignable::Variable(name) => {
                let idx = self.chunk.add_name(&name);
                self.emit(Op::GetVar(idx));
                self.emit(Op::Dup);
                self.constant(Const::Number(1.0));
                self.emit(instruction);
                self.emit(Op::SetVar(idx));
            }
            Assignable::Property(base, name) => {
                self.object_base(&base)?;
                let idx = self.chunk.add_name(&name);
                self.emit(Op::GetPropKeep(idx));
                self.emit(Op::Dup);
                self.constant(Const::Number(1.0));
                self.emit(instruction);
                // [base, old, new] -> [old, new, base], leaving the old value.
                self.emit(Op::Rotate(2));
                self.emit(Op::Rotate(2));
                self.emit(Op::SetProp(idx));
            }
            Assignable::Index(base, index) => {
                self.expr(&base)?;
                self.expr(&index)?;
                self.emit(Op::GetIndexKeep);
                self.emit(Op::Dup);
                self.constant(Const::Number(1.0));
                self.emit(instruction);
                // [base, index, old, new] -> [old, new, base, index].
                self.emit(Op::Rotate(3));
                self.emit(Op::Rotate(3));
                self.emit(Op::SetIndex);
            }
        }
        Ok(())
    }

    fn constant(&mut self, value: Const) {
        let idx = self.chunk.add_const(value);
        self.emit(Op::LoadConst(idx));
    }

    fn binary(&mut self, left: &Expr, op: BinOp, right: &Expr, span: Span) -> Result<(), EmError> {
        // `and`/`or` short-circuit and always yield a boolean, so they compile
        // to jumps rather than to an instruction.
        if op == BinOp::And || op == BinOp::Or {
            self.expr(left)?;
            self.span = span;
            self.emit(Op::ToBool);
            let jump = if op == BinOp::And {
                self.emit(Op::JumpIfFalsePeek(0))
            } else {
                self.emit(Op::JumpIfTruePeek(0))
            };
            self.emit(Op::Pop);
            self.expr(right)?;
            self.span = span;
            self.emit(Op::ToBool);
            let end = self.chunk.here();
            self.chunk.patch_jump(jump, end);
            return Ok(());
        }

        // `??` is lazy: keep the left value unless it is exactly null.
        if op == BinOp::Coalesce {
            self.expr(left)?;
            self.span = span;
            let null_jump = self.emit(Op::JumpIfNullPeek(0));
            let end_jump = self.emit(Op::Jump(0));
            let right_start = self.chunk.here();
            self.chunk.patch_jump(null_jump, right_start);
            self.emit(Op::Pop);
            self.expr(right)?;
            let end = self.chunk.here();
            self.chunk.patch_jump(end_jump, end);
            return Ok(());
        }

        if let (Some(l), Some(r)) = (fold(left), fold(right)) {
            if let Some(folded) = fold_binary(op, &l, &r) {
                self.span = span;
                self.constant(folded);
                return Ok(());
            }
        }

        self.expr(left)?;
        self.expr(right)?;
        self.span = span;
        self.emit(arithmetic_op(op)?);
        Ok(())
    }

    fn unary(&mut self, op: UnOp, operand: &Expr, span: Span) -> Result<(), EmError> {
        if let Some(folded) = fold(operand).and_then(|value| fold_unary(op, &value)) {
            self.span = span;
            self.constant(folded);
            return Ok(());
        }
        self.expr(operand)?;
        self.span = span;
        self.emit(match op {
            UnOp::Neg => Op::Neg,
            UnOp::Not => Op::Not,
            UnOp::BitNot => Op::BitNot,
        });
        Ok(())
    }
}

/// The instruction for an eager binary operator. Logical operators are
/// compiled as jumps and never reach this function.
fn arithmetic_op(op: BinOp) -> Result<Op, EmError> {
    Ok(match op {
        BinOp::Add => Op::Add,
        BinOp::Sub => Op::Sub,
        BinOp::Mul => Op::Mul,
        BinOp::Div => Op::Div,
        BinOp::Mod => Op::Mod,
        BinOp::FloorDiv => Op::FloorDiv,
        BinOp::Pow => Op::Pow,
        BinOp::BitAnd => Op::BitAnd,
        BinOp::BitOr => Op::BitOr,
        BinOp::BitXor => Op::BitXor,
        BinOp::Shl => Op::Shl,
        BinOp::Shr => Op::Shr,
        BinOp::Eq => Op::Eq,
        BinOp::NotEq => Op::NotEq,
        BinOp::Gt => Op::Gt,
        BinOp::Lt => Op::Lt,
        BinOp::GtEq => Op::GtEq,
        BinOp::LtEq => Op::LtEq,
        BinOp::And | BinOp::Or | BinOp::Coalesce => {
            return Err(EmError::syntax("Logical operators cannot be compiled here"))
        }
    })
}

/// Reduce an expression to a constant when it is made only of literals, so
/// nested arithmetic like `2 + 3 * 4` collapses to a single constant.
/// Anything that could fail or observe the program state stays a runtime
/// operation, so its error surfaces exactly as the interpreter's would.
fn fold(expr: &Expr) -> Option<Const> {
    match expr {
        Expr::Number(n) => Some(Const::Number(*n)),
        Expr::String(s) => Some(Const::String(s.clone())),
        Expr::Bool(b) => Some(Const::Bool(*b)),
        Expr::Null => Some(Const::Null),
        Expr::Binary(left, op, right, _) => fold_binary(*op, &fold(left)?, &fold(right)?),
        Expr::Unary(op, operand, _) => fold_unary(*op, &fold(operand)?),
        _ => None,
    }
}

/// Fold a binary operation over two constants. Division and modulo by zero are
/// deliberately left to the VM so the error keeps the interpreter's wording,
/// and `and`/`or` are never folded because they compile to jumps.
fn fold_binary(op: BinOp, left: &Const, right: &Const) -> Option<Const> {
    if let (Const::Number(a), Const::Number(b)) = (left, right) {
        let (a, b) = (*a, *b);
        return Some(match op {
            BinOp::Add => Const::Number(a + b),
            BinOp::Sub => Const::Number(a - b),
            BinOp::Mul => Const::Number(a * b),
            BinOp::Div if b != 0.0 => Const::Number(a / b),
            BinOp::Mod if b != 0.0 => Const::Number(a % b),
            BinOp::FloorDiv if b != 0.0 => Const::Number((a / b).floor()),
            BinOp::Pow => Const::Number(a.powf(b)),
            BinOp::BitAnd => Const::Number(((a as i64) & (b as i64)) as f64),
            BinOp::BitOr => Const::Number(((a as i64) | (b as i64)) as f64),
            BinOp::BitXor => Const::Number(((a as i64) ^ (b as i64)) as f64),
            BinOp::Shl => Const::Number((a as i64).wrapping_shl((b as i64) as u32) as f64),
            BinOp::Shr => Const::Number((a as i64).wrapping_shr((b as i64) as u32) as f64),
            BinOp::Eq => Const::Bool(a == b),
            BinOp::NotEq => Const::Bool(a != b),
            BinOp::Gt => Const::Bool(a > b),
            BinOp::Lt => Const::Bool(a < b),
            BinOp::GtEq => Const::Bool(a >= b),
            BinOp::LtEq => Const::Bool(a <= b),
            _ => return None,
        });
    }

    match op {
        // Adding anything to a string concatenates, exactly as at runtime.
        BinOp::Add => match (left, right) {
            (Const::String(a), b) => Some(Const::String(format!("{a}{}", const_display(b)))),
            (a, Const::String(b)) => Some(Const::String(format!("{}{b}", const_display(a)))),
            _ => None,
        },
        BinOp::Mul => match (left, right) {
            (Const::String(s), Const::Number(n)) | (Const::Number(n), Const::String(s)) => {
                Some(Const::String(s.repeat(repeat_count(*n))))
            }
            _ => None,
        },
        BinOp::Eq => Some(Const::Bool(const_equals(left, right))),
        BinOp::NotEq => Some(Const::Bool(!const_equals(left, right))),
        _ => None,
    }
}

fn fold_unary(op: UnOp, value: &Const) -> Option<Const> {
    match (op, value) {
        (UnOp::Neg, Const::Number(n)) => Some(Const::Number(-n)),
        (UnOp::Not, value) => Some(Const::Bool(!const_truthy(value))),
        (UnOp::BitNot, Const::Number(n)) => Some(Const::Number(!(*n as i64) as f64)),
        _ => None,
    }
}

/// Cap string repetition at compile time and at runtime so a literal such as
/// `"x" * 1e18` cannot exhaust memory. Both backends use the same limit.
fn repeat_count(n: f64) -> usize {
    if n.is_finite() && n > 0.0 {
        (n as usize).min(1_000_000)
    } else {
        0
    }
}

fn const_display(value: &Const) -> String {
    match value {
        Const::Number(n) => crate::value::format_number(*n),
        Const::String(s) => s.clone(),
        Const::Bool(b) => b.to_string(),
        Const::Null => "null".to_string(),
    }
}

/// Constant equality, matching `Value::equals` for the scalar cases.
fn const_equals(left: &Const, right: &Const) -> bool {
    match (left, right) {
        (Const::Number(a), Const::Number(b)) => a == b,
        (Const::String(a), Const::String(b)) => a == b,
        (Const::Bool(a), Const::Bool(b)) => a == b,
        (Const::Null, Const::Null) => true,
        _ => false,
    }
}

/// Constant truthiness, matching `Value::is_truthy` for the scalar cases.
fn const_truthy(value: &Const) -> bool {
    match value {
        Const::Number(n) => *n != 0.0,
        Const::String(s) => !s.is_empty(),
        Const::Bool(b) => *b,
        Const::Null => false,
    }
}

/// How a callee is referred to in error messages, matching the interpreter.
fn describe_callee(expr: &Expr) -> String {
    match expr {
        Expr::Variable(name) => name.clone(),
        Expr::PropertyAccess(_, name) | Expr::OptionalPropertyAccess(_, name) => name.clone(),
        Expr::MethodCall(_, name, _) | Expr::OptionalMethodCall(_, name, _) => name.clone(),
        _ => "value".to_string(),
    }
}

fn first_duplicate(names: &[String]) -> Option<&String> {
    for (i, name) in names.iter().enumerate() {
        if names[..i].contains(name) {
            return Some(name);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;
    use crate::parser::parse;

    fn compile_src(src: &str) -> Chunk {
        compile(&parse(tokenize(src).unwrap()).unwrap()).unwrap()
    }

    #[test]
    fn folds_constant_arithmetic() {
        let chunk = compile_src("x = 2 + 3 * 4\n");
        assert!(chunk.constants.contains(&Const::Number(14.0)));
        assert!(!chunk.code.iter().any(|op| matches!(op, Op::Add | Op::Mul)));
    }

    #[test]
    fn leaves_division_by_zero_to_the_vm() {
        let chunk = compile_src("x = 1 / 0\n");
        assert!(chunk.code.contains(&Op::Div));
    }

    #[test]
    fn say_compiles_to_the_builtin() {
        let chunk = compile_src("say(\"hi\")\n");
        assert!(chunk.code.contains(&Op::Say(1)));
    }

    #[test]
    fn functions_get_their_own_chunk() {
        let chunk = compile_src("function add(a, b)\n  return a + b\nend\n");
        assert_eq!(chunk.functions.len(), 1);
        let proto = &chunk.functions[0];
        assert_eq!(proto.params, vec!["a".to_string(), "b".to_string()]);
        assert!(proto.chunk.code.contains(&Op::Return));
    }

    #[test]
    fn classes_emit_a_descriptor_and_bound_method_prototypes() {
        let chunk = compile_src(
            "class C\n    field x = 1\n    function f(self, y)\n        return self.x + y\n    end\nend\np = C(2)\n",
        );
        assert_eq!(chunk.functions.len(), 1);
        assert_eq!(
            chunk.functions[0].params,
            vec!["self".to_string(), "y".to_string()]
        );
        assert!(chunk.code.iter().any(|op| matches!(op, Op::MakeClass(_))));
        assert!(chunk.code.iter().any(|op| matches!(op, Op::MakeObject(4))));
    }

    #[test]
    fn jumps_are_patched_within_bounds() {
        let chunk = compile_src("if true\n  x = 1\nelse\n  x = 2\nend\n");
        for op in &chunk.code {
            if let Op::Jump(t) | Op::JumpIfFalse(t) = op {
                assert!(
                    *t as usize <= chunk.code.len(),
                    "jump target {t} out of range"
                );
            }
        }
    }

    #[test]
    fn optional_chains_use_existing_null_guard_instructions() {
        let chunk = compile_src("a = x?.y\nb = x?[i]\nc = f?.(1)\nd = x?.m(2)\n");
        assert_eq!(
            chunk
                .code
                .iter()
                .filter(|op| matches!(op, Op::JumpIfNullPeek(_)))
                .count(),
            4
        );
        assert!(chunk.code.iter().any(|op| matches!(op, Op::GetPropKeep(_))));
        assert!(chunk.code.contains(&Op::GetIndexKeep));
        assert!(chunk.code.iter().any(|op| matches!(op, Op::Call(_, _))));
        assert!(chunk
            .code
            .iter()
            .any(|op| matches!(op, Op::MethodCall(_, _))));
        for op in &chunk.code {
            let target = match *op {
                Op::Jump(t)
                | Op::JumpIfFalse(t)
                | Op::JumpIfFalsePeek(t)
                | Op::JumpIfTruePeek(t)
                | Op::JumpIfNullPeek(t) => t as usize,
                _ => continue,
            };
            assert!(
                target <= chunk.code.len(),
                "jump target {target} out of range"
            );
        }
    }

    #[test]
    fn top_level_return_ends_the_program() {
        // The interpreter unwinds out of the whole run, so the compiled form
        // returns from the top-level chunk rather than rejecting the program.
        let chunk = compile_src("return 1\n");
        assert!(chunk.code.contains(&Op::Return));
    }

    #[test]
    fn duplicate_parameters_are_rejected() {
        let program = parse(tokenize("function f(a, a)\n  return a\nend\n").unwrap()).unwrap();
        let err = compile(&program).unwrap_err();
        assert!(err.message.contains("two parameters named"));
    }
}
