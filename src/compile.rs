use std::collections::HashMap;

use crate::ast::*;
use crate::error::{Error, Pos};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    Assert,
    ReadText,
    WriteText,
    UnixMs,
    JsonField,
    HttpGet,
    Print,
    Len,
    Push,
    Pop,
    ListInsert,
    ListRemove,
    ListReverse,
    ListClear,
    ListExtend,
    ListSlice,
    ListContains,
    ListIndexOf,
    ListSwap,
    StrJoin,
    CloneVal,
    BoxNew,
    Unbox,
    MapNew,
    MapPut,
    MapGet,
    MapHas,
    MapRemove,
    MapLen,
    MapKeys,
    MapValues,
    MapClear,
    MapGetOr,
    Str,
    ToInt,
    ToFloat,
    Abs,
    Sqrt,
    Exp,
    Ln,
    Sin,
    Cos,
    Floor,
    Ceil,
    Round,
    Pow,
    Min,
    Max,
    Relu,
    Sigmoid,
    Tanh,
    Dot,
    Argmax,
    Softmax,
    StrContains,
    StrStartsWith,
    StrEndsWith,
    StrReplace,
    StrTrim,
    StrSplit,
    StrLower,
    StrUpper,
    StrSlice,
    StrRepeat,
    StrChars,
    Panic,
}

/// A numeric constant embedded in an optimized superinstruction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Const {
    Int(i64),
    Float(f64),
}

/// One step of a fused straight-line local update chain.
#[derive(Debug, Clone, PartialEq)]
pub enum ChainStep {
    Const(BinOp, Const),
    Local(BinOp, usize),
}

/// A straight-line operation inside a fused counted loop.
#[derive(Debug, Clone, PartialEq)]
pub enum LoopBodyOp {
    Chain(usize, Vec<ChainStep>),
    /// Applies a chain starting from `base` and stores into `dst`.
    SetChain(usize, usize, Vec<ChainStep>),
    /// `locals[dst] = locals[src]`.
    Copy(usize, usize),
    /// `locals[dst] = locals[src] <op> k`.
    SetConst(usize, usize, BinOp, Const),
    /// `locals[dst] = locals[a] <op> locals[b]`.
    SetLocal(usize, BinOp, usize, usize),
}

#[derive(Debug, Clone)]
pub enum Op {
    ConstInt(i64),
    ConstFloat(f64),
    ConstBool(bool),
    ConstStr(String),
    Unit,
    Load(usize),
    Store(usize),
    /// `locals[slot] = locals[slot] <op> k` (fused load/const/op/store).
    LocalAssignConst(usize, BinOp, Const),
    /// `locals[slot] = locals[slot] <op> locals[src]`.
    LocalAssignLocal(usize, BinOp, usize),
    /// `locals[dst] = locals[src] <op> k`.
    LocalSetConst(usize, usize, BinOp, Const),
    /// `locals[dst] = locals[a] <op> locals[b]`.
    LocalSetLocal(usize, BinOp, usize, usize),
    /// `locals[dst] = locals[src]`.
    LocalCopy(usize, usize),
    /// Applies a straight-line chain of operations to a local and stores it.
    LocalChain(usize, Vec<ChainStep>),
    /// Applies a chain starting from a different local and stores the result.
    LocalSetChain(usize, usize, Vec<ChainStep>),
    /// Pushes `locals[slot] <op> k`.
    LocalConstOp(usize, BinOp, Const),
    /// Pushes `top <op> k`.
    ConstOp(BinOp, Const),
    /// Pushes `locals[a] <op> locals[b]`.
    LocalLocalOp(usize, BinOp, usize),
    Pop,
    Dup,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Neg,
    Not,
    Eq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Jump(usize),
    JumpIfFalse(usize),
    JumpIfTrue(usize),
    /// Fused comparison and branch: jump when `locals[a] <op> locals[b]` is false.
    JumpIfCmpFalseLocal(usize, BinOp, usize, usize),
    /// Fused comparison and branch: jump when `locals[a] <op> k` is false.
    JumpIfCmpFalseConst(usize, BinOp, Const, usize),
    /// A canonical counted `for` loop: `while iv < end { body; iv += 1 }`.
    LocalCountedLoop(usize, usize, Vec<LoopBodyOp>),
    MakeList(usize),
    MakeTuple(usize),
    Index,
    SetIndex,
    MakeStruct(String, Vec<String>),
    GetField(String),
    SetField(String),
    MakeVariant(String, String, usize),
    IsVariant(String, String),
    VariantField(usize),
    CallMethod(usize, Vec<(String, usize)>),
    Call(usize, usize),
    CallIndirect(usize),
    ConstFunc(usize),
    CallBuiltin(Builtin, usize),
    Return,
    /// If top is Option.None/Result.Err, return it; else unwrap payload.
    TryPropagate,
}

pub struct Chunk {
    pub name: String,
    pub code: Vec<Op>,
    pub nlocals: usize,
    pub nparams: usize,
    pub param_refs: Vec<bool>,
    pub external: Option<External>,
}

pub struct Compiled {
    pub chunks: Vec<Chunk>,
    pub main: usize,
}

fn lift_lambdas(prog: &mut Program) {
    let mut counter: usize = 0;
    let mut new_fns: Vec<FnDecl> = Vec::new();
    for f in prog.fns.iter_mut() {
        lift_stmts(&mut f.body, &mut counter, &mut new_fns);
    }
    prog.fns.extend(new_fns);
}

fn lift_stmts(stmts: &mut Vec<Stmt>, counter: &mut usize, new_fns: &mut Vec<FnDecl>) {
    for s in stmts.iter_mut() {
        lift_stmt(s, counter, new_fns);
    }
}

fn lift_stmt(stmt: &mut Stmt, counter: &mut usize, new_fns: &mut Vec<FnDecl>) {
    match stmt {
        Stmt::Let { init, .. } => lift_expr(init, counter, new_fns),
        Stmt::Assign { target, value, .. } => {
            lift_lvalue(target, counter, new_fns);
            lift_expr(value, counter, new_fns);
        }
        Stmt::Expr(e) => lift_expr(e, counter, new_fns),
        Stmt::If {
            cond,
            then_body,
            elifs,
            else_body,
            ..
        } => {
            lift_expr(cond, counter, new_fns);
            lift_stmts(then_body, counter, new_fns);
            for (c, b) in elifs {
                lift_expr(c, counter, new_fns);
                lift_stmts(b, counter, new_fns);
            }
            if let Some(eb) = else_body {
                lift_stmts(eb, counter, new_fns);
            }
        }
        Stmt::While { cond, body, .. } => {
            lift_expr(cond, counter, new_fns);
            lift_stmts(body, counter, new_fns);
        }
        Stmt::For {
            start, end, body, ..
        } => {
            lift_expr(start, counter, new_fns);
            lift_expr(end, counter, new_fns);
            lift_stmts(body, counter, new_fns);
        }
        Stmt::ForIn { iter, body, .. } => {
            lift_expr(iter, counter, new_fns);
            lift_stmts(body, counter, new_fns);
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            lift_expr(scrutinee, counter, new_fns);
            for a in arms {
                lift_stmts(&mut a.body, counter, new_fns);
            }
        }
        Stmt::Return { value: Some(e), .. } => lift_expr(e, counter, new_fns),
        Stmt::Return { value: None, .. }
        | Stmt::Break { .. }
        | Stmt::Continue { .. }
        | Stmt::Pass { .. } => {}
    }
}

fn lift_lvalue(lv: &mut LValue, counter: &mut usize, new_fns: &mut Vec<FnDecl>) {
    match lv {
        LValue::Var { .. } | LValue::Field { .. } => {}
        LValue::Index { index, .. } => {
            lift_expr(index, counter, new_fns);
        }
    }
}

fn lift_expr(expr: &mut Expr, counter: &mut usize, new_fns: &mut Vec<FnDecl>) {
    match expr {
        Expr::Lambda {
            params,
            ret,
            body,
            pos,
        } => {
            lift_stmts(body, counter, new_fns);
            let name = format!("__lambda_{}", *counter);
            *counter += 1;
            let ret_ty = ret.clone().unwrap_or(Type::Unit);
            let f = FnDecl {
                name: name.clone(),
                type_params: Vec::new(),
                external: None,
                params: params.clone(),
                ret: Some(ret_ty),
                body: body.clone(),
                pos: *pos,
            };
            new_fns.push(f);
            *expr = Expr::Var(name, *pos);
        }
        Expr::Binary { left, right, .. } => {
            lift_expr(left, counter, new_fns);
            lift_expr(right, counter, new_fns);
        }
        Expr::Unary { expr: inner, .. } => lift_expr(inner, counter, new_fns),
        Expr::Call { args, .. } => {
            for a in args {
                lift_expr(a, counter, new_fns);
            }
        }
        Expr::List(items, _) | Expr::TupleLit { items, .. } => {
            for it in items {
                lift_expr(it, counter, new_fns);
            }
        }
        Expr::Index { target, index, .. } => {
            lift_expr(target, counter, new_fns);
            lift_expr(index, counter, new_fns);
        }
        Expr::Dot { target, args, .. } => {
            lift_expr(target, counter, new_fns);
            if let Some(as_) = args {
                for a in as_ {
                    lift_expr(a, counter, new_fns);
                }
            }
        }
        Expr::StructLit { fields, .. } => {
            for (_, v, _) in fields {
                lift_expr(v, counter, new_fns);
            }
        }
        Expr::Ref { target, .. } => lift_expr(target, counter, new_fns),
        Expr::Try { expr: inner, .. } => lift_expr(inner, counter, new_fns),
        Expr::Int(_, _)
        | Expr::Float(_, _)
        | Expr::Bool(_, _)
        | Expr::Str(_, _)
        | Expr::Var(_, _) => {}
    }
}

pub fn compile(prog: &Program) -> Result<Compiled, Error> {
    let mut prog = prog.clone();
    lift_lambdas(&mut prog);
    let prog = &prog;
    let mut fns: HashMap<String, usize> = HashMap::new();
    for (i, f) in prog.fns.iter().enumerate() {
        fns.insert(f.name.clone(), i);
    }
    let main = *fns
        .get("main")
        .ok_or_else(|| Error::global("Missing `main` function"))?;
    let mut chunks = Vec::with_capacity(prog.fns.len());
    let enums = prog.enums.iter().map(|e| e.name.clone()).collect();
    let mut methods: HashMap<String, Vec<(String, usize)>> = HashMap::new();
    for (i, f) in prog.fns.iter().enumerate() {
        if let Some(p) = f.params.first().filter(|p| p.name == "self") {
            if let Type::Named(name) = p.ty.deref() {
                methods
                    .entry(f.name.clone())
                    .or_default()
                    .push((name.clone(), i));
            }
        }
    }
    for f in &prog.fns {
        chunks.push(compile_fn(f, &fns, &enums, &methods)?);
    }
    Ok(Compiled { chunks, main })
}

fn assign_binop(op: AssignOp) -> Op {
    match op {
        AssignOp::Add => Op::Add,
        AssignOp::Sub => Op::Sub,
        AssignOp::Mul => Op::Mul,
        AssignOp::Div => Op::Div,
        AssignOp::Mod => Op::Mod,
        AssignOp::BitAnd => Op::BitAnd,
        AssignOp::BitOr => Op::BitOr,
        AssignOp::BitXor => Op::BitXor,
        AssignOp::Shl => Op::Shl,
        AssignOp::Shr => Op::Shr,
        AssignOp::Set => unreachable!("No binary operation for Set"),
    }
}

struct LoopCtx {
    break_jumps: Vec<usize>,
    continue_jumps: Vec<usize>,
}

struct FnCompiler<'a> {
    fns: &'a HashMap<String, usize>,
    enums: &'a std::collections::HashSet<String>,
    methods: &'a HashMap<String, Vec<(String, usize)>>,
    code: Vec<Op>,
    scopes: Vec<HashMap<String, usize>>,
    next_slot: usize,
    max_slots: usize,
    loops: Vec<LoopCtx>,
}

fn compile_fn(
    f: &FnDecl,
    fns: &HashMap<String, usize>,
    enums: &std::collections::HashSet<String>,
    methods: &HashMap<String, Vec<(String, usize)>>,
) -> Result<Chunk, Error> {
    let mut c = FnCompiler {
        fns,
        enums,
        methods,
        code: Vec::new(),
        scopes: vec![HashMap::new()],
        next_slot: 0,
        max_slots: 0,
        loops: Vec::new(),
    };
    for p in &f.params {
        let slot = c.alloc_slot();
        c.define(&p.name, slot);
    }
    c.compile_stmts(&f.body)?;
    c.emit(Op::Unit);
    c.emit(Op::Return);
    let mut code = c.code;
    crate::optimize::optimize(&mut code);
    Ok(Chunk {
        name: f.name.clone(),
        code,
        nlocals: c.max_slots,
        nparams: f.params.len(),
        param_refs: f.params.iter().map(|p| p.ty.is_ref()).collect(),
        external: f.external.clone(),
    })
}

impl<'a> FnCompiler<'a> {
    fn alloc_slot(&mut self) -> usize {
        let s = self.next_slot;
        self.next_slot += 1;
        if self.next_slot > self.max_slots {
            self.max_slots = self.next_slot;
        }
        s
    }

    fn define(&mut self, name: &str, slot: usize) {
        self.scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), slot);
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn resolve(&self, name: &str) -> Option<usize> {
        for s in self.scopes.iter().rev() {
            if let Some(slot) = s.get(name) {
                return Some(*slot);
            }
        }
        None
    }

    fn require_slot(&self, name: &str, pos: Pos) -> Result<usize, Error> {
        self.resolve(name).ok_or_else(|| {
            Error::at(
                format!("Internal compiler error: no slot for `{}`", name),
                pos,
            )
        })
    }

    fn emit(&mut self, op: Op) -> usize {
        let i = self.code.len();
        self.code.push(op);
        i
    }

    fn here(&self) -> usize {
        self.code.len()
    }

    fn patch(&mut self, at: usize, target: usize) {
        match &mut self.code[at] {
            Op::Jump(t) | Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => *t = target,
            _ => unreachable!("patch is only called on jump instructions"),
        }
    }

    fn compile_stmts(&mut self, stmts: &[Stmt]) -> Result<(), Error> {
        for s in stmts {
            self.compile_stmt(s)?;
        }
        Ok(())
    }

    fn compile_stmt(&mut self, stmt: &Stmt) -> Result<(), Error> {
        match stmt {
            Stmt::Let { name, init, .. } => {
                self.compile_expr(init)?;
                if name == "_" {
                    self.emit(Op::Pop);
                    return Ok(());
                }
                let slot = self.alloc_slot();
                self.define(name, slot);
                self.emit(Op::Store(slot));
                Ok(())
            }

            Stmt::Assign {
                target,
                op,
                value,
                pos,
            } => match target {
                LValue::Var { name } => {
                    let slot = self.require_slot(name, *pos)?;
                    match op {
                        AssignOp::Set => {
                            self.compile_expr(value)?;
                            self.emit(Op::Store(slot));
                        }
                        other => {
                            self.emit(Op::Load(slot));
                            self.compile_expr(value)?;
                            self.emit(assign_binop(*other));
                            self.emit(Op::Store(slot));
                        }
                    }
                    Ok(())
                }
                LValue::Field { name, fields } => {
                    let slot = self.require_slot(name, *pos)?;
                    self.emit(Op::Load(slot));
                    for f in &fields[..fields.len() - 1] {
                        self.emit(Op::GetField(f.clone()));
                    }
                    let field = fields.last().unwrap().clone();
                    if *op != AssignOp::Set {
                        self.emit(Op::Dup);
                        self.emit(Op::GetField(field.clone()));
                    }
                    self.compile_expr(value)?;
                    if *op != AssignOp::Set {
                        self.emit(assign_binop(*op));
                    }
                    self.emit(Op::SetField(field));
                    Ok(())
                }
                LValue::Index { name, index } => {
                    let slot = self.require_slot(name, *pos)?;
                    match op {
                        AssignOp::Set => {
                            self.emit(Op::Load(slot));
                            self.compile_expr(index)?;
                            self.compile_expr(value)?;
                            self.emit(Op::SetIndex);
                        }
                        other => {
                            // xs[i] op= v  ==>  xs[i] = xs[i] op v
                            let idx_slot = self.alloc_slot();
                            let val_slot = self.alloc_slot();
                            self.compile_expr(index)?;
                            self.emit(Op::Store(idx_slot));
                            self.compile_expr(value)?;
                            self.emit(Op::Store(val_slot));
                            // new value
                            self.emit(Op::Load(slot));
                            self.emit(Op::Load(idx_slot));
                            self.emit(Op::Index);
                            self.emit(Op::Load(val_slot));
                            self.emit(assign_binop(*other));
                            self.emit(Op::Store(val_slot));
                            // write back
                            self.emit(Op::Load(slot));
                            self.emit(Op::Load(idx_slot));
                            self.emit(Op::Load(val_slot));
                            self.emit(Op::SetIndex);
                        }
                    }
                    Ok(())
                }
            },

            Stmt::Expr(e) => {
                self.compile_expr(e)?;
                self.emit(Op::Pop);
                Ok(())
            }

            Stmt::If {
                cond,
                then_body,
                elifs,
                else_body,
                ..
            } => {
                let mut end_jumps: Vec<usize> = Vec::new();
                self.compile_expr(cond)?;
                let mut jf = self.emit(Op::JumpIfFalse(0));
                self.push_scope();
                self.compile_stmts(then_body)?;
                self.pop_scope();
                end_jumps.push(self.emit(Op::Jump(0)));
                self.patch(jf, self.here());
                for (c, b) in elifs {
                    self.compile_expr(c)?;
                    jf = self.emit(Op::JumpIfFalse(0));
                    self.push_scope();
                    self.compile_stmts(b)?;
                    self.pop_scope();
                    end_jumps.push(self.emit(Op::Jump(0)));
                    self.patch(jf, self.here());
                }
                if let Some(eb) = else_body {
                    self.push_scope();
                    self.compile_stmts(eb)?;
                    self.pop_scope();
                }
                let end = self.here();
                for j in end_jumps {
                    self.patch(j, end);
                }
                Ok(())
            }

            Stmt::While { cond, body, .. } => {
                let start = self.here();
                self.compile_expr(cond)?;
                let jf = self.emit(Op::JumpIfFalse(0));
                self.loops.push(LoopCtx {
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                });
                self.push_scope();
                self.compile_stmts(body)?;
                self.pop_scope();
                self.emit(Op::Jump(start));
                let end = self.here();
                self.patch(jf, end);
                let ctx = self.loops.pop().unwrap();
                for j in ctx.break_jumps {
                    self.patch(j, end);
                }
                for j in ctx.continue_jumps {
                    self.patch(j, start);
                }
                Ok(())
            }

            Stmt::For {
                var,
                start,
                end,
                body,
                ..
            } => {
                self.push_scope();
                let var_slot = self.alloc_slot();
                let end_slot = self.alloc_slot();

                self.compile_expr(start)?;
                self.emit(Op::Store(var_slot));
                self.compile_expr(end)?;
                self.emit(Op::Store(end_slot));
                self.define(var, var_slot);

                let cond_ip = self.here();
                self.emit(Op::Load(var_slot));
                self.emit(Op::Load(end_slot));
                self.emit(Op::Lt);
                let jf = self.emit(Op::JumpIfFalse(0));

                self.loops.push(LoopCtx {
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                });
                self.compile_stmts(body)?;

                // continue jumps here: i = i + 1
                let inc_ip = self.here();
                self.emit(Op::Load(var_slot));
                self.emit(Op::ConstInt(1));
                self.emit(Op::Add);
                self.emit(Op::Store(var_slot));
                self.emit(Op::Jump(cond_ip));

                let after = self.here();
                self.patch(jf, after);
                let ctx = self.loops.pop().unwrap();
                for j in ctx.break_jumps {
                    self.patch(j, after);
                }
                for j in ctx.continue_jumps {
                    self.patch(j, inc_ip);
                }
                self.pop_scope();
                Ok(())
            }

            Stmt::ForIn {
                var, iter, body, ..
            } => {
                self.push_scope();
                let list = self.alloc_slot();
                let idx = self.alloc_slot();
                let item = self.alloc_slot();
                self.compile_expr(iter)?;
                self.emit(Op::Store(list));
                self.emit(Op::ConstInt(0));
                self.emit(Op::Store(idx));
                self.define(var, item);
                let start = self.here();
                self.emit(Op::Load(idx));
                self.emit(Op::Load(list));
                self.emit(Op::CallBuiltin(Builtin::Len, 1));
                self.emit(Op::Lt);
                let exit = self.emit(Op::JumpIfFalse(0));
                self.emit(Op::Load(list));
                self.emit(Op::Load(idx));
                self.emit(Op::Index);
                self.emit(Op::Store(item));
                self.loops.push(LoopCtx {
                    break_jumps: vec![],
                    continue_jumps: vec![],
                });
                self.push_scope();
                self.compile_stmts(body)?;
                self.pop_scope();
                let inc = self.here();
                self.emit(Op::Load(idx));
                self.emit(Op::ConstInt(1));
                self.emit(Op::Add);
                self.emit(Op::Store(idx));
                self.emit(Op::Jump(start));
                let end = self.here();
                self.patch(exit, end);
                let ctx = self.loops.pop().unwrap();
                for j in ctx.break_jumps {
                    self.patch(j, end);
                }
                for j in ctx.continue_jumps {
                    self.patch(j, inc);
                }
                self.pop_scope();
                Ok(())
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let slot = self.alloc_slot();
                self.compile_expr(scrutinee)?;
                self.emit(Op::Store(slot));
                let mut ends = Vec::new();
                for arm in arms {
                    self.push_scope();
                    let skip = match &arm.pattern {
                        Pattern::Wildcard => None,
                        Pattern::Binding(name, _) => {
                            if name != "_" {
                                let local = self.alloc_slot();
                                self.emit(Op::Load(slot));
                                self.emit(Op::Store(local));
                                self.define(name, local);
                            }
                            None
                        }
                        Pattern::Literal(lit, _) => {
                            self.emit(Op::Load(slot));
                            match lit {
                                PatternLit::Int(v) => self.emit(Op::ConstInt(*v)),
                                PatternLit::Float(v) => self.emit(Op::ConstFloat(*v)),
                                PatternLit::Bool(v) => self.emit(Op::ConstBool(*v)),
                                PatternLit::Str(v) => self.emit(Op::ConstStr(v.clone())),
                            };
                            self.emit(Op::Eq);
                            Some(self.emit(Op::JumpIfFalse(0)))
                        }
                        Pattern::Variant {
                            enum_name,
                            variant,
                            bindings,
                            ..
                        } => {
                            self.emit(Op::Load(slot));
                            self.emit(Op::IsVariant(enum_name.clone(), variant.clone()));
                            let skip = self.emit(Op::JumpIfFalse(0));
                            for (i, name) in bindings.iter().enumerate() {
                                let local = self.alloc_slot();
                                self.emit(Op::Load(slot));
                                self.emit(Op::VariantField(i));
                                self.emit(Op::Store(local));
                                if name != "_" {
                                    self.define(name, local);
                                }
                            }
                            Some(skip)
                        }
                    };
                    self.compile_stmts(&arm.body)?;
                    ends.push(self.emit(Op::Jump(0)));
                    if let Some(j) = skip {
                        self.patch(j, self.here());
                    }
                    self.pop_scope();
                }
                let end = self.here();
                for j in ends {
                    self.patch(j, end);
                }
                Ok(())
            }
            Stmt::Return { value, .. } => {
                match value {
                    Some(e) => self.compile_expr(e)?,
                    None => {
                        self.emit(Op::Unit);
                    }
                }
                self.emit(Op::Return);
                Ok(())
            }

            Stmt::Break { pos } => {
                let j = self.emit(Op::Jump(0));
                match self.loops.last_mut() {
                    Some(ctx) => {
                        ctx.break_jumps.push(j);
                        Ok(())
                    }
                    None => Err(Error::at("`break` outside a loop", *pos)),
                }
            }

            Stmt::Continue { pos } => {
                let j = self.emit(Op::Jump(0));
                match self.loops.last_mut() {
                    Some(ctx) => {
                        ctx.continue_jumps.push(j);
                        Ok(())
                    }
                    None => Err(Error::at("`continue` outside a loop", *pos)),
                }
            }

            Stmt::Pass { .. } => Ok(()),
        }
    }

    /// Pushes call arguments onto the stack. For `&x` / `&mut x`, loads
    /// the variable itself (the Rc handle) instead of the referenced value.
    fn compile_arg(&mut self, arg: &Expr) -> Result<(), Error> {
        match arg {
            Expr::Ref { target, .. } => self.compile_expr(target),
            other => self.compile_expr(other),
        }
    }

    fn compile_expr(&mut self, expr: &Expr) -> Result<(), Error> {
        match expr {
            Expr::Int(v, _) => {
                self.emit(Op::ConstInt(*v));
            }
            Expr::Float(v, _) => {
                self.emit(Op::ConstFloat(*v));
            }
            Expr::Bool(v, _) => {
                self.emit(Op::ConstBool(*v));
            }
            Expr::Str(s, _) => {
                self.emit(Op::ConstStr(s.clone()));
            }
            Expr::Var(name, pos) => {
                if let Some(slot) = self.resolve(name) {
                    self.emit(Op::Load(slot));
                } else if let Some(idx) = self.fns.get(name) {
                    self.emit(Op::ConstFunc(*idx));
                } else {
                    let _ = self.require_slot(name, *pos)?;
                }
            }
            Expr::Ref { target, .. } => {
                self.compile_expr(target)?;
            }
            Expr::List(items, _) => {
                for it in items {
                    self.compile_expr(it)?;
                }
                self.emit(Op::MakeList(items.len()));
            }
            Expr::TupleLit { items, .. } => {
                for it in items {
                    self.compile_expr(it)?;
                }
                self.emit(Op::MakeTuple(items.len()));
            }
            Expr::Unary {
                op, expr: inner, ..
            } => {
                self.compile_expr(inner)?;
                match op {
                    UnOp::Neg => {
                        self.emit(Op::Neg);
                    }
                    UnOp::Not => {
                        self.emit(Op::Not);
                    }
                }
            }
            Expr::Binary {
                op, left, right, ..
            } => match op {
                BinOp::And => {
                    self.compile_expr(left)?;
                    self.emit(Op::Dup);
                    let jf = self.emit(Op::JumpIfFalse(0));
                    self.emit(Op::Pop);
                    self.compile_expr(right)?;
                    self.patch(jf, self.here());
                }
                BinOp::Or => {
                    self.compile_expr(left)?;
                    self.emit(Op::Dup);
                    let jt = self.emit(Op::JumpIfTrue(0));
                    self.emit(Op::Pop);
                    self.compile_expr(right)?;
                    self.patch(jt, self.here());
                }
                other => {
                    self.compile_expr(left)?;
                    self.compile_expr(right)?;
                    let op_code = match other {
                        BinOp::Add => Op::Add,
                        BinOp::Sub => Op::Sub,
                        BinOp::Mul => Op::Mul,
                        BinOp::Div => Op::Div,
                        BinOp::Mod => Op::Mod,
                        BinOp::Eq => Op::Eq,
                        BinOp::NotEq => Op::NotEq,
                        BinOp::Lt => Op::Lt,
                        BinOp::Le => Op::Le,
                        BinOp::Gt => Op::Gt,
                        BinOp::Ge => Op::Ge,
                        BinOp::BitAnd => Op::BitAnd,
                        BinOp::BitOr => Op::BitOr,
                        BinOp::BitXor => Op::BitXor,
                        BinOp::Shl => Op::Shl,
                        BinOp::Shr => Op::Shr,
                        BinOp::And | BinOp::Or => unreachable!(),
                    };
                    self.emit(op_code);
                }
            },
            Expr::Call { name, args, pos } => {
                for a in args {
                    self.compile_arg(a)?;
                }
                let builtin = match name.as_str() {
                    "assert" => Some(Builtin::Assert),
                    "read_text" => Some(Builtin::ReadText),
                    "write_text" => Some(Builtin::WriteText),
                    "unix_ms" => Some(Builtin::UnixMs),
                    "json_field" => Some(Builtin::JsonField),
                    "http_get" => Some(Builtin::HttpGet),
                    "print" | "println" => Some(Builtin::Print),
                    "len" => Some(Builtin::Len),
                    "push" => Some(Builtin::Push),
                    "pop" => Some(Builtin::Pop),
                    "list_insert" => Some(Builtin::ListInsert),
                    "list_remove" => Some(Builtin::ListRemove),
                    "list_reverse" => Some(Builtin::ListReverse),
                    "list_clear" => Some(Builtin::ListClear),
                    "list_extend" => Some(Builtin::ListExtend),
                    "list_slice" => Some(Builtin::ListSlice),
                    "list_contains" => Some(Builtin::ListContains),
                    "list_index_of" => Some(Builtin::ListIndexOf),
                    "list_swap" => Some(Builtin::ListSwap),
                    "str_join" => Some(Builtin::StrJoin),
                    "clone" => Some(Builtin::CloneVal),
                    "box_new" => Some(Builtin::BoxNew),
                    "unbox" => Some(Builtin::Unbox),
                    "map_new" => Some(Builtin::MapNew),
                    "map_put" => Some(Builtin::MapPut),
                    "map_get" => Some(Builtin::MapGet),
                    "map_has" => Some(Builtin::MapHas),
                    "map_remove" => Some(Builtin::MapRemove),
                    "map_len" => Some(Builtin::MapLen),
                    "map_keys" => Some(Builtin::MapKeys),
                    "map_values" => Some(Builtin::MapValues),
                    "map_clear" => Some(Builtin::MapClear),
                    "map_get_or" => Some(Builtin::MapGetOr),
                    "str" => Some(Builtin::Str),
                    "to_int" => Some(Builtin::ToInt),
                    "to_float" => Some(Builtin::ToFloat),
                    "abs" => Some(Builtin::Abs),
                    "sqrt" => Some(Builtin::Sqrt),
                    "exp" => Some(Builtin::Exp),
                    "ln" => Some(Builtin::Ln),
                    "sin" => Some(Builtin::Sin),
                    "cos" => Some(Builtin::Cos),
                    "floor" => Some(Builtin::Floor),
                    "ceil" => Some(Builtin::Ceil),
                    "round" => Some(Builtin::Round),
                    "pow" => Some(Builtin::Pow),
                    "min" => Some(Builtin::Min),
                    "max" => Some(Builtin::Max),
                    "relu" => Some(Builtin::Relu),
                    "sigmoid" => Some(Builtin::Sigmoid),
                    "tanh" => Some(Builtin::Tanh),
                    "dot" => Some(Builtin::Dot),
                    "argmax" => Some(Builtin::Argmax),
                    "softmax" => Some(Builtin::Softmax),
                    "str_contains" => Some(Builtin::StrContains),
                    "str_starts_with" => Some(Builtin::StrStartsWith),
                    "str_ends_with" => Some(Builtin::StrEndsWith),
                    "str_replace" => Some(Builtin::StrReplace),
                    "str_trim" => Some(Builtin::StrTrim),
                    "str_split" => Some(Builtin::StrSplit),
                    "str_lower" => Some(Builtin::StrLower),
                    "str_upper" => Some(Builtin::StrUpper),
                    "str_slice" => Some(Builtin::StrSlice),
                    "str_repeat" => Some(Builtin::StrRepeat),
                    "str_chars" => Some(Builtin::StrChars),
                    "panic" => Some(Builtin::Panic),
                    _ => None,
                };
                if let Some(b) = builtin {
                    self.emit(Op::CallBuiltin(b, args.len()));
                } else if let Some(idx) = self.fns.get(name) {
                    self.emit(Op::Call(*idx, args.len()));
                } else if let Some(slot) = self.resolve(name) {
                    self.emit(Op::Load(slot));
                    self.emit(Op::CallIndirect(args.len()));
                } else {
                    return Err(Error::at(
                        format!("Internal compiler error: function `{}` not found", name),
                        *pos,
                    ));
                }
            }
            Expr::StructLit { name, fields, .. } => {
                for (_, value, _) in fields {
                    self.compile_expr(value)?;
                }
                self.emit(Op::MakeStruct(
                    name.clone(),
                    fields.iter().map(|(n, _, _)| n.clone()).collect(),
                ));
            }
            Expr::Dot {
                target,
                name,
                args,
                pos,
            } => {
                if let Expr::Var(ename, _) = &**target {
                    if self.resolve(ename).is_none() && self.enums.contains(ename) {
                        let values = args.as_deref().unwrap_or(&[]);
                        for a in values {
                            self.compile_expr(a)?;
                        }
                        self.emit(Op::MakeVariant(ename.clone(), name.clone(), values.len()));
                        return Ok(());
                    }
                }
                self.compile_expr(target)?;
                if let Some(args) = args {
                    for a in args {
                        self.compile_arg(a)?;
                    }
                    let candidates = self
                        .methods
                        .get(name)
                        .cloned()
                        .ok_or_else(|| Error::at("Method not found", *pos))?;
                    self.emit(Op::CallMethod(args.len(), candidates));
                } else {
                    self.emit(Op::GetField(name.clone()));
                }
            }
            Expr::Index { target, index, .. } => {
                self.compile_expr(target)?;
                self.compile_expr(index)?;
                self.emit(Op::Index);
            }
            Expr::Try { expr, .. } => {
                self.compile_expr(expr)?;
                self.emit(Op::TryPropagate);
            }
            Expr::Lambda { .. } => {
                // lowered later; placeholder keeps build green
                self.emit(Op::Unit);
            }
        }
        Ok(())
    }
}
