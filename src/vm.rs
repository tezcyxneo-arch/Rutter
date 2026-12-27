use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::BinOp;
use crate::compile::{Builtin, ChainStep, Compiled, Const, LoopBodyOp, Op};

#[derive(Debug, Clone, PartialEq)]
pub struct StructValue {
    pub name: String,
    pub fields: Rc<RefCell<HashMap<String, Value>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VariantValue {
    pub enum_name: String,
    pub variant: String,
    pub fields: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Rc<String>),
    List(Rc<RefCell<Vec<Value>>>),
    Struct(Rc<StructValue>),
    Variant(Rc<VariantValue>),
    Boxed(Rc<RefCell<Value>>),
    Tuple(Rc<Vec<Value>>),
    Map(Rc<RefCell<Vec<(Value, Value)>>>),
    Func(usize),
    Unit,
}

// Structs containing only copyable values have value semantics.
fn vm_key_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Func(x), Value::Func(y)) => x == y,
        _ => false,
    }
}

fn copy_value(value: &Value) -> Option<Value> {
    match value {
        Value::List(_) | Value::Boxed(_) | Value::Map(_) => None,
        Value::Tuple(items) => {
            let copied: Option<Vec<_>> = items.iter().map(copy_value).collect();
            Some(Value::Tuple(Rc::new(copied?)))
        }
        Value::Struct(s) => {
            let copied: Option<HashMap<_, _>> = s
                .fields
                .borrow()
                .iter()
                .map(|(key, value)| Some((key.clone(), copy_value(value)?)))
                .collect();
            Some(Value::Struct(Rc::new(StructValue {
                name: s.name.clone(),
                fields: Rc::new(RefCell::new(copied?)),
            })))
        }
        Value::Variant(v) => {
            let copied: Option<Vec<_>> = v.fields.iter().map(copy_value).collect();
            Some(Value::Variant(Rc::new(VariantValue {
                enum_name: v.enum_name.clone(),
                variant: v.variant.clone(),
                fields: copied?,
            })))
        }
        other => Some(other.clone()),
    }
}

/// Copy value-semantics payloads; scalars and lists pass through unchanged.
fn copy_if_owned(value: Value) -> Value {
    match value {
        Value::List(_) | Value::Struct(_) | Value::Variant(_) => {
            copy_value(&value).unwrap_or(value)
        }
        other => other,
    }
}

#[inline]
fn const_value(k: Const) -> Value {
    match k {
        Const::Int(i) => Value::Int(i),
        Const::Float(f) => Value::Float(f),
    }
}

#[inline]
fn const_int(k: Const) -> Option<i64> {
    match k {
        Const::Int(i) => Some(i),
        Const::Float(_) => None,
    }
}

#[derive(Clone, Copy)]
enum FastOperand {
    Const(i64),
    Slot(usize),
}

#[derive(Clone, Copy)]
struct FastChainStep {
    op: BinOp,
    rhs: FastOperand,
}

#[derive(Clone, Copy)]
enum SingleOperand {
    /// Value of the target slot before this iteration's chain starts.
    Prev,
    /// Intermediate result of the current chain.
    Cur,
    /// Current loop counter (`iv`) whenever the body reads it.
    Iter,
    Const(i64),
}

impl SingleOperand {
    #[inline(always)]
    fn value(self, prev: i64, cur: i64, i: i64) -> i64 {
        match self {
            SingleOperand::Prev => prev,
            SingleOperand::Cur => cur,
            SingleOperand::Iter => i,
            SingleOperand::Const(v) => v,
        }
    }
}

#[derive(Clone, Copy)]
struct SingleStep {
    op: BinOp,
    lhs: SingleOperand,
    rhs: SingleOperand,
}

#[inline(always)]
fn run_single_binary<F>(
    lhs: SingleOperand,
    rhs: SingleOperand,
    mut acc: i64,
    start: i64,
    stop: i64,
    step: F,
) -> Result<(i64, i64), &'static str>
where
    F: Fn(i64, i64) -> Result<i64, &'static str>,
{
    let mut i = start;
    while i < stop {
        let a = lhs.value(acc, acc, i);
        let b = rhs.value(acc, acc, i);
        acc = step(a, b)?;
        i += 1;
    }
    Ok((acc, i))
}

enum FastLoopOp {
    Binary {
        target: usize,
        op: BinOp,
        lhs: FastOperand,
        rhs: FastOperand,
    },
    Chain {
        target: usize,
        base: usize,
        steps: Vec<FastChainStep>,
    },
}

fn parse_fast_chain(
    builder: &mut FastLoopBuilder<'_>,
    steps: &[ChainStep],
) -> Option<Vec<FastChainStep>> {
    if steps.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        match step {
            ChainStep::Const(op, k) => {
                if !is_arith(*op) {
                    return None;
                }
                let value = const_int(*k)?;
                out.push(FastChainStep {
                    op: *op,
                    rhs: FastOperand::Const(value),
                });
            }
            ChainStep::Local(op, src) => {
                if !is_arith(*op) {
                    return None;
                }
                let pos = builder.int_source(*src)?;
                out.push(FastChainStep {
                    op: *op,
                    rhs: FastOperand::Slot(pos),
                });
            }
        }
    }
    Some(out)
}

/// Compacts the locals used by a counted loop into a small dense vector so
/// the hot loop only touches primitive `i64`s instead of boxed `Value`s.
#[inline(always)]
fn apply_fast_loop_ops(ops: &[FastLoopOp], values: &mut [i64]) -> Result<(), String> {
    // Every slot index stored in `ops` was assigned by `FastLoopBuilder`
    // from `slots`, whose length matches `values.len()`.
    for op in ops {
        match op {
            FastLoopOp::Binary {
                target,
                op,
                lhs,
                rhs,
            } => {
                let a = match *lhs {
                    FastOperand::Const(v) => v,
                    FastOperand::Slot(pos) => unsafe { *values.get_unchecked(pos) },
                };
                let b = match *rhs {
                    FastOperand::Const(v) => v,
                    FastOperand::Slot(pos) => unsafe { *values.get_unchecked(pos) },
                };
                let result = checked_int_bin_fast(*op, a, b)?;
                unsafe { *values.get_unchecked_mut(*target) = result };
            }
            FastLoopOp::Chain {
                target,
                base,
                steps,
            } => {
                let mut cur = unsafe { *values.get_unchecked(*base) };
                for step in steps {
                    let rhs = match step.rhs {
                        FastOperand::Const(v) => v,
                        FastOperand::Slot(pos) => unsafe { *values.get_unchecked(pos) },
                    };
                    cur = checked_int_bin_fast(step.op, cur, rhs)?;
                }
                unsafe { *values.get_unchecked_mut(*target) = cur };
            }
        }
    }
    Ok(())
}

struct FastLoopBuilder<'a> {
    stack: &'a [Value],
    base: usize,
    slots: Vec<usize>,
    values: Vec<i64>,
    initial_int: Vec<bool>,
    targets: Vec<bool>,
}

impl<'a> FastLoopBuilder<'a> {
    fn position(&mut self, slot: usize) -> usize {
        if let Some(pos) = self.slots.iter().position(|&s| s == slot) {
            return pos;
        }
        let initial_int = match self.stack.get(self.base + slot) {
            Some(Value::Int(value)) => {
                self.values.push(*value);
                true
            }
            _ => {
                self.values.push(0);
                false
            }
        };
        self.initial_int.push(initial_int);
        self.targets.push(false);
        self.slots.push(slot);
        self.slots.len() - 1
    }

    fn int_source(&mut self, slot: usize) -> Option<usize> {
        let pos = self.position(slot);
        (self.initial_int[pos] || self.targets[pos]).then_some(pos)
    }

    fn target(&mut self, slot: usize) -> usize {
        let pos = self.position(slot);
        self.targets[pos] = true;
        pos
    }
}

#[inline]
fn compare_refs(op: BinOp, a: &Value, b: &Value) -> Result<bool, String> {
    if let (Value::Int(x), Value::Int(y)) = (a, b) {
        return Ok(match op {
            BinOp::Eq => x == y,
            BinOp::NotEq => x != y,
            BinOp::Lt => x < y,
            BinOp::Le => x <= y,
            BinOp::Gt => x > y,
            BinOp::Ge => x >= y,
            _ => return Err("Internal error: expected comparison operator".into()),
        });
    }
    match apply_binop(op, a.clone(), b.clone())? {
        Value::Bool(v) => Ok(v),
        _ => Err("Internal error: invalid comparison result".into()),
    }
}

#[inline]
fn is_arith(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Mod
            | BinOp::BitAnd
            | BinOp::BitOr
            | BinOp::BitXor
            | BinOp::Shl
            | BinOp::Shr
    )
}

#[inline(always)]
fn checked_int_bin_fast(op: BinOp, x: i64, y: i64) -> Result<i64, &'static str> {
    match op {
        BinOp::Add => x.checked_add(y).ok_or("Integer overflow (+)"),
        BinOp::Sub => x.checked_sub(y).ok_or("Integer overflow (-)"),
        BinOp::Mul => x.checked_mul(y).ok_or("Integer overflow (*)"),
        BinOp::Div => {
            if y == 0 {
                return Err("Division by zero");
            }
            x.checked_div(y).ok_or("Integer overflow (/)")
        }
        BinOp::Mod => {
            if y == 0 {
                return Err("Division by zero (%)");
            }
            x.checked_rem(y).ok_or("Integer overflow (%)")
        }
        BinOp::BitAnd => Ok(x & y),
        BinOp::BitOr => Ok(x | y),
        BinOp::BitXor => Ok(x ^ y),
        BinOp::Shl => {
            if !(0..64).contains(&y) {
                return Err("Shift amount out of range (expected 0..63)");
            }
            Ok(x.wrapping_shl(y as u32))
        }
        BinOp::Shr => {
            if !(0..64).contains(&y) {
                return Err("Shift amount out of range (expected 0..63)");
            }
            Ok(x.wrapping_shr(y as u32))
        }
        _ => Err("Internal error: invalid integer arithmetic op"),
    }
}

#[inline]
fn checked_int_bin(op: BinOp, x: i64, y: i64) -> Result<i64, String> {
    checked_int_bin_fast(op, x, y).map_err(str::to_string)
}

#[inline]
fn int_arith(op: BinOp, x: i64, y: i64) -> Result<Value, String> {
    checked_int_bin(op, x, y).map(Value::Int)
}

#[inline]
fn apply_binop(op: BinOp, a: Value, b: Value) -> Result<Value, String> {
    match op {
        BinOp::Add => match (a, b) {
            (Value::Int(x), Value::Int(y)) => Ok(Value::Int(
                x.checked_add(y)
                    .ok_or_else(|| "Integer overflow (+)".to_string())?,
            )),
            (Value::Float(x), Value::Float(y)) => Ok(Value::Float(x + y)),
            (Value::Str(x), Value::Str(y)) => {
                Ok(Value::Str(Rc::new(format!("{}{}", x.as_str(), y.as_str()))))
            }
            _ => Err("Internal error: invalid `+` operation".to_string()),
        },
        BinOp::Sub => match (a, b) {
            (Value::Int(x), Value::Int(y)) => Ok(Value::Int(
                x.checked_sub(y)
                    .ok_or_else(|| "Integer overflow (-)".to_string())?,
            )),
            (Value::Float(x), Value::Float(y)) => Ok(Value::Float(x - y)),
            _ => Err("Internal error: invalid `-` operation".to_string()),
        },
        BinOp::Mul => match (a, b) {
            (Value::Int(x), Value::Int(y)) => Ok(Value::Int(
                x.checked_mul(y)
                    .ok_or_else(|| "Integer overflow (*)".to_string())?,
            )),
            (Value::Float(x), Value::Float(y)) => Ok(Value::Float(x * y)),
            _ => Err("Internal error: invalid `*` operation".to_string()),
        },
        BinOp::Div => match (a, b) {
            (Value::Int(x), Value::Int(y)) => {
                if y == 0 {
                    return Err("Division by zero".to_string());
                }
                x.checked_div(y)
                    .map(Value::Int)
                    .ok_or_else(|| "Integer overflow (/)".to_string())
            }
            (Value::Float(x), Value::Float(y)) => {
                if y == 0.0 {
                    return Err("Division by zero".to_string());
                }
                Ok(Value::Float(x / y))
            }
            _ => Err("Internal error: invalid `/` operation".to_string()),
        },
        BinOp::Mod => match (a, b) {
            (Value::Int(x), Value::Int(y)) => {
                if y == 0 {
                    return Err("Division by zero (%)".to_string());
                }
                x.checked_rem(y)
                    .map(Value::Int)
                    .ok_or_else(|| "Integer overflow (%)".to_string())
            }
            _ => Err("Internal error: expected Int".to_string()),
        },
        BinOp::BitAnd => match (a, b) {
            (Value::Int(x), Value::Int(y)) => Ok(Value::Int(x & y)),
            _ => Err("Internal error: expected Int".to_string()),
        },
        BinOp::BitOr => match (a, b) {
            (Value::Int(x), Value::Int(y)) => Ok(Value::Int(x | y)),
            _ => Err("Internal error: expected Int".to_string()),
        },
        BinOp::BitXor => match (a, b) {
            (Value::Int(x), Value::Int(y)) => Ok(Value::Int(x ^ y)),
            _ => Err("Internal error: expected Int".to_string()),
        },
        BinOp::Shl => match (a, b) {
            (Value::Int(x), Value::Int(y)) => checked_int_bin(BinOp::Shl, x, y).map(Value::Int),
            _ => Err("Internal error: expected Int".to_string()),
        },
        BinOp::Shr => match (a, b) {
            (Value::Int(x), Value::Int(y)) => checked_int_bin(BinOp::Shr, x, y).map(Value::Int),
            _ => Err("Internal error: expected Int".to_string()),
        },
        BinOp::Eq => Ok(Value::Bool(a == b)),
        BinOp::NotEq => Ok(Value::Bool(a != b)),
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            let res = match (&a, &b) {
                (Value::Int(x), Value::Int(y)) => match op {
                    BinOp::Lt => x < y,
                    BinOp::Le => x <= y,
                    BinOp::Gt => x > y,
                    _ => x >= y,
                },
                (Value::Float(x), Value::Float(y)) => match op {
                    BinOp::Lt => x < y,
                    BinOp::Le => x <= y,
                    BinOp::Gt => x > y,
                    _ => x >= y,
                },
                (Value::Str(x), Value::Str(y)) => {
                    let (x, y) = (x.as_str(), y.as_str());
                    match op {
                        BinOp::Lt => x < y,
                        BinOp::Le => x <= y,
                        BinOp::Gt => x > y,
                        _ => x >= y,
                    }
                }
                _ => return Err("Internal error: invalid comparison".to_string()),
            };
            Ok(Value::Bool(res))
        }
        BinOp::And | BinOp::Or => unreachable!("short-circuit operators are not bytecode ops"),
    }
}

fn fmt_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".to_string();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "inf".to_string()
        } else {
            "-inf".to_string()
        };
    }
    let s = format!("{}", f);
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{}.0", s)
    }
}

/// Top-level printing: strings are unquoted.
pub fn display_top(v: &Value) -> String {
    match v {
        Value::Str(s) => (**s).clone(),
        other => fmt_nested(other),
    }
}

/// When printing lists, strings are quoted.
fn fmt_nested(v: &Value) -> String {
    match v {
        Value::Int(i) => i.to_string(),
        Value::Float(f) => fmt_float(*f),
        Value::Bool(b) => b.to_string(),
        Value::Str(s) => format!("{:?}", s.as_str()),
        Value::List(l) => {
            let parts: Vec<String> = l.borrow().iter().map(fmt_nested).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Unit => "()".to_string(),
        Value::Func(i) => format!("<fn#{}>", i),
        Value::Struct(s) => {
            let fields = s.fields.borrow();
            let mut names: Vec<_> = fields.keys().collect();
            names.sort();
            format!(
                "{} {{ {} }}",
                s.name,
                names
                    .iter()
                    .map(|n| format!("{}: {}", n, fmt_nested(&fields[*n])))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        Value::Variant(v) => {
            if v.fields.is_empty() {
                format!("{}.{}", v.enum_name, v.variant)
            } else {
                format!(
                    "{}.{}({})",
                    v.enum_name,
                    v.variant,
                    v.fields
                        .iter()
                        .map(fmt_nested)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        Value::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(fmt_nested).collect();
            format!("({})", parts.join(", "))
        }
        Value::Map(m) => {
            let inner = m
                .try_borrow()
                .map(|v| {
                    v.iter()
                        .map(|(k, val)| format!("{}: {}", fmt_nested(k), fmt_nested(val)))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|_| "<map>".into());
            format!("{{{}}}", inner)
        }
        Value::Boxed(b) => {
            let inner = b
                .try_borrow()
                .map(|v| fmt_nested(&v))
                .unwrap_or_else(|_| "<box>".into());
            format!("Box({})", inner)
        }
    }
}

struct Frame {
    func: usize,
    ip: usize,
    /// Index of this frame's first local in the shared value stack.
    base: usize,
}

const MAX_FRAMES: usize = 10_000;

pub fn run(compiled: &Compiled) -> Result<(), String> {
    let main_chunk = &compiled.chunks[compiled.main];
    let mut vm = Vm {
        chunks: &compiled.chunks,
        stack: vec![Value::Unit; main_chunk.nlocals],
        frames: vec![Frame {
            func: compiled.main,
            ip: 0,
            base: 0,
        }],
        remaining: None,
    };
    vm.execute()
}

struct Vm<'a> {
    chunks: &'a [crate::compile::Chunk],
    stack: Vec<Value>,
    frames: Vec<Frame>,
    remaining: Option<usize>,
}

/// Evaluate a function with an instruction budget and without side-effecting builtins.
pub fn evaluate(
    compiled: &Compiled,
    name: &str,
    args: Vec<Value>,
    budget: usize,
) -> Result<Value, String> {
    let (func, chunk) = compiled
        .chunks
        .iter()
        .enumerate()
        .find(|(_, c)| c.name == name)
        .ok_or("Function not found")?;
    if args.len() != chunk.nparams {
        return Err("Parameter count mismatch".into());
    }
    let mut stack = vec![Value::Unit; chunk.nlocals];
    for (slot, arg) in stack.iter_mut().zip(args) {
        *slot = arg;
    }
    let mut vm = Vm {
        chunks: &compiled.chunks,
        stack,
        frames: vec![Frame {
            func,
            ip: 0,
            base: 0,
        }],
        remaining: Some(budget),
    };
    vm.execute()?;
    vm.pop()
}

impl<'a> Vm<'a> {
    fn push(&mut self, v: Value) {
        self.stack.push(v);
    }

    fn pop(&mut self) -> Result<Value, String> {
        self.stack
            .pop()
            .ok_or_else(|| "Internal error: empty stack".to_string())
    }

    fn pop_n(&mut self, n: usize) -> Result<Vec<Value>, String> {
        if self.stack.len() < n {
            return Err("Internal error: stack underflow".to_string());
        }
        Ok(self.stack.split_off(self.stack.len() - n))
    }

    fn pop_int(&mut self) -> Result<i64, String> {
        match self.pop()? {
            Value::Int(i) => Ok(i),
            _ => Err("Internal error: expected Int".to_string()),
        }
    }

    fn pop_bool(&mut self) -> Result<bool, String> {
        match self.pop()? {
            Value::Bool(b) => Ok(b),
            _ => Err("Internal error: expected Bool".to_string()),
        }
    }

    /// Runs an all-Int straight-line counted loop over compact `i64` locals.
    /// Returns `Ok(None)` when the loop needs the general `Value` path.
    fn try_fast_counted_loop(
        &mut self,
        base: usize,
        iv: usize,
        end_slot: usize,
        body_ops: &[LoopBodyOp],
        start: i64,
        stop: i64,
    ) -> Result<bool, String> {
        if body_ops.is_empty() {
            return Ok(false);
        }
        let mut builder = FastLoopBuilder {
            stack: &self.stack,
            base,
            slots: Vec::new(),
            values: Vec::new(),
            initial_int: Vec::new(),
            targets: Vec::new(),
        };
        let mut ops = Vec::with_capacity(body_ops.len());
        for body_op in body_ops {
            match body_op {
                LoopBodyOp::Chain(slot, steps) => {
                    if *slot == iv || *slot == end_slot {
                        return Ok(false);
                    }
                    let Some(target) = builder.int_source(*slot) else {
                        return Ok(false);
                    };
                    let Some(steps) = parse_fast_chain(&mut builder, steps) else {
                        return Ok(false);
                    };
                    builder.targets[target] = true;
                    if steps.len() == 1 {
                        let step = steps[0];
                        ops.push(FastLoopOp::Binary {
                            target,
                            op: step.op,
                            lhs: FastOperand::Slot(target),
                            rhs: step.rhs,
                        });
                    } else {
                        ops.push(FastLoopOp::Chain {
                            target,
                            base: target,
                            steps,
                        });
                    }
                }
                LoopBodyOp::SetChain(dst, base, steps) => {
                    if *dst == iv || *dst == end_slot {
                        return Ok(false);
                    }
                    let Some(base) = builder.int_source(*base) else {
                        return Ok(false);
                    };
                    let Some(steps) = parse_fast_chain(&mut builder, steps) else {
                        return Ok(false);
                    };
                    let target = builder.target(*dst);
                    if steps.len() == 1 {
                        let step = steps[0];
                        ops.push(FastLoopOp::Binary {
                            target,
                            op: step.op,
                            lhs: FastOperand::Slot(base),
                            rhs: step.rhs,
                        });
                    } else {
                        ops.push(FastLoopOp::Chain {
                            target,
                            base,
                            steps,
                        });
                    }
                }
                LoopBodyOp::Copy(dst, src) => {
                    if *dst == iv || *dst == end_slot {
                        return Ok(false);
                    }
                    let Some(source) = builder.int_source(*src) else {
                        return Ok(false);
                    };
                    let target = builder.target(*dst);
                    ops.push(FastLoopOp::Binary {
                        target,
                        op: BinOp::Add,
                        lhs: FastOperand::Slot(source),
                        rhs: FastOperand::Const(0),
                    });
                }
                LoopBodyOp::SetConst(dst, src, op, k) => {
                    if *dst == iv || *dst == end_slot || !is_arith(*op) {
                        return Ok(false);
                    }
                    let Some(k) = const_int(*k) else {
                        return Ok(false);
                    };
                    let Some(source) = builder.int_source(*src) else {
                        return Ok(false);
                    };
                    let target = builder.target(*dst);
                    ops.push(FastLoopOp::Binary {
                        target,
                        op: *op,
                        lhs: FastOperand::Slot(source),
                        rhs: FastOperand::Const(k),
                    });
                }
                LoopBodyOp::SetLocal(dst, op, a, b) => {
                    if *dst == iv || *dst == end_slot || !is_arith(*op) {
                        return Ok(false);
                    }
                    let Some(left) = builder.int_source(*a) else {
                        return Ok(false);
                    };
                    let Some(right) = builder.int_source(*b) else {
                        return Ok(false);
                    };
                    let target = builder.target(*dst);
                    ops.push(FastLoopOp::Binary {
                        target,
                        op: *op,
                        lhs: FastOperand::Slot(left),
                        rhs: FastOperand::Slot(right),
                    });
                }
            }
        }

        let FastLoopBuilder {
            slots,
            mut values,
            targets,
            ..
        } = builder;
        let iv_pos = slots.iter().position(|&slot| slot == iv);
        let cost = 2 + body_ops.len() * 2;
        let mut i = start;
        if self.remaining.is_none() {
            let single_binary = if ops.len() == 1 {
                match &ops[0] {
                    FastLoopOp::Binary {
                        target,
                        op,
                        lhs,
                        rhs,
                    } => Some((*target, *op, *lhs, *rhs)),
                    FastLoopOp::Chain { .. } => None,
                }
            } else {
                None
            };
            let single_chain = if ops.len() == 1 && single_binary.is_none() {
                match &ops[0] {
                    FastLoopOp::Chain {
                        target,
                        base,
                        steps,
                    } => Some((*target, *base, steps)),
                    FastLoopOp::Binary { .. } => None,
                }
            } else {
                None
            };
            if let Some((target, op, lhs, rhs)) = single_binary {
                let operand = |operand: FastOperand| -> SingleOperand {
                    match operand {
                        FastOperand::Const(v) => SingleOperand::Const(v),
                        FastOperand::Slot(pos) if pos == target => SingleOperand::Prev,
                        FastOperand::Slot(pos) if Some(pos) == iv_pos => SingleOperand::Iter,
                        FastOperand::Slot(pos) => {
                            SingleOperand::Const(unsafe { *values.get_unchecked(pos) })
                        }
                    }
                };
                let lhs = operand(lhs);
                let rhs = operand(rhs);
                let acc = values[target];
                let (result, end) = match op {
                    BinOp::Add => run_single_binary(lhs, rhs, acc, i, stop, |a, b| {
                        a.checked_add(b).ok_or("Integer overflow (+)")
                    })?,
                    BinOp::Sub => run_single_binary(lhs, rhs, acc, i, stop, |a, b| {
                        a.checked_sub(b).ok_or("Integer overflow (-)")
                    })?,
                    BinOp::Mul => run_single_binary(lhs, rhs, acc, i, stop, |a, b| {
                        a.checked_mul(b).ok_or("Integer overflow (*)")
                    })?,
                    BinOp::Div => run_single_binary(lhs, rhs, acc, i, stop, |a, b| {
                        if b == 0 {
                            return Err("Division by zero");
                        }
                        a.checked_div(b).ok_or("Integer overflow (/)")
                    })?,
                    _ => run_single_binary(lhs, rhs, acc, i, stop, |a, b| {
                        if b == 0 {
                            return Err("Division by zero (%)");
                        }
                        a.checked_rem(b).ok_or("Integer overflow (%)")
                    })?,
                };
                values[target] = result;
                i = end;
            } else if let Some((target, base, chain_steps)) = single_chain {
                let operand = |operand: FastOperand| -> SingleOperand {
                    match operand {
                        FastOperand::Const(v) => SingleOperand::Const(v),
                        FastOperand::Slot(pos) if pos == target => SingleOperand::Prev,
                        FastOperand::Slot(pos) if Some(pos) == iv_pos => SingleOperand::Iter,
                        FastOperand::Slot(pos) => {
                            SingleOperand::Const(unsafe { *values.get_unchecked(pos) })
                        }
                    }
                };
                let mut steps = Vec::with_capacity(chain_steps.len());
                for (index, step) in chain_steps.iter().enumerate() {
                    let lhs = if index == 0 {
                        operand(FastOperand::Slot(base))
                    } else {
                        SingleOperand::Cur
                    };
                    steps.push(SingleStep {
                        op: step.op,
                        lhs,
                        rhs: operand(step.rhs),
                    });
                }
                let first = steps[0];
                let rest = &steps[1..];
                let mut acc = values[target];
                while i < stop {
                    let prev = acc;
                    let a = first.lhs.value(prev, prev, i);
                    let b = first.rhs.value(prev, prev, i);
                    let mut cur = checked_int_bin_fast(first.op, a, b)?;
                    for step in rest {
                        let b = step.rhs.value(prev, cur, i);
                        cur = checked_int_bin_fast(step.op, cur, b)?;
                    }
                    acc = cur;
                    i += 1;
                }
                values[target] = acc;
            } else {
                while i < stop {
                    apply_fast_loop_ops(&ops, &mut values)?;
                    i += 1;
                    if let Some(pos) = iv_pos {
                        values[pos] = i;
                    }
                }
            }
        } else {
            while i < stop {
                if let Some(remaining) = self.remaining.as_mut() {
                    if *remaining <= cost {
                        return Err(
                            "Instruction limit exceeded; verification could not complete".into(),
                        );
                    }
                    *remaining -= cost;
                }
                apply_fast_loop_ops(&ops, &mut values)?;
                i += 1;
                if let Some(pos) = iv_pos {
                    values[pos] = i;
                }
            }
        }
        if start < stop {
            for pos in 0..slots.len() {
                let slot = slots[pos];
                if slot != iv && targets[pos] {
                    self.stack[base + slot] = Value::Int(values[pos]);
                }
            }
            self.stack[base + iv] = Value::Int(i);
        }
        Ok(true)
    }

    fn execute(&mut self) -> Result<(), String> {
        let chunks = self.chunks;
        let first = self.frames.pop().expect("execute requires a frame");
        let (mut func, mut ip, mut base) = (first.func, first.ip, first.base);
        loop {
            if let Some(remaining) = self.remaining.as_mut() {
                if *remaining == 0 {
                    return Err(
                        "Instruction limit exceeded; verification could not complete".into(),
                    );
                }
                *remaining -= 1;
            }
            let code = &chunks[func].code;
            let Some(op) = code.get(ip) else {
                return Err("Internal error: unexpected end of instructions".to_string());
            };
            ip += 1;

            match op {
                Op::ConstInt(i) => self.push(Value::Int(*i)),
                Op::ConstFloat(f) => self.push(Value::Float(*f)),
                Op::ConstBool(b) => self.push(Value::Bool(*b)),
                Op::ConstStr(s) => self.push(Value::Str(Rc::new(s.clone()))),
                Op::Unit => self.push(Value::Unit),

                Op::Load(slot) => {
                    let v = self
                        .stack
                        .get(base + slot)
                        .cloned()
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    self.push(v);
                }
                Op::Store(slot) => {
                    let v = copy_if_owned(self.pop()?);
                    let slot = base + slot;
                    let local = self
                        .stack
                        .get_mut(slot)
                        .ok_or_else(|| "Internal error: invalid local slot (write)".to_string())?;
                    *local = v;
                }
                Op::Pop => {
                    self.pop()?;
                }
                Op::Dup => {
                    let v = self
                        .stack
                        .last()
                        .cloned()
                        .ok_or_else(|| "Internal error: Dup on an empty stack".to_string())?;
                    self.push(v);
                }

                Op::Add
                | Op::Sub
                | Op::Mul
                | Op::Div
                | Op::Mod
                | Op::Eq
                | Op::NotEq
                | Op::Lt
                | Op::Le
                | Op::Gt
                | Op::Ge
                | Op::BitAnd
                | Op::BitOr
                | Op::BitXor
                | Op::Shl
                | Op::Shr => {
                    let op = match op {
                        Op::Add => BinOp::Add,
                        Op::Sub => BinOp::Sub,
                        Op::Mul => BinOp::Mul,
                        Op::Div => BinOp::Div,
                        Op::Mod => BinOp::Mod,
                        Op::Eq => BinOp::Eq,
                        Op::NotEq => BinOp::NotEq,
                        Op::Lt => BinOp::Lt,
                        Op::Le => BinOp::Le,
                        Op::Gt => BinOp::Gt,
                        Op::Ge => BinOp::Ge,
                        Op::BitAnd => BinOp::BitAnd,
                        Op::BitOr => BinOp::BitOr,
                        Op::BitXor => BinOp::BitXor,
                        Op::Shl => BinOp::Shl,
                        _ => BinOp::Shr,
                    };
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let out = apply_binop(op, a, b)?;
                    self.push(out);
                }
                Op::LocalAssignConst(slot, op, k) => {
                    let idx = base + *slot;
                    let current = self
                        .stack
                        .get(idx)
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    if let (Value::Int(x), Some(y), true) = (current, const_int(*k), is_arith(*op))
                    {
                        let value = Value::Int(checked_int_bin(*op, *x, y)?);
                        self.stack[idx] = value;
                    } else {
                        let a = current.clone();
                        let out = apply_binop(*op, a, const_value(*k))?;
                        let v = copy_if_owned(out);
                        *self
                            .stack
                            .get_mut(idx)
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())? = v;
                    }
                }
                Op::LocalAssignLocal(slot, op, src) => {
                    let dst = base + *slot;
                    let source = base + *src;
                    if let (Some(Value::Int(x)), Some(Value::Int(y)), true) =
                        (self.stack.get(dst), self.stack.get(source), is_arith(*op))
                    {
                        let value = Value::Int(checked_int_bin(*op, *x, *y)?);
                        self.stack[dst] = value;
                    } else {
                        let a = self
                            .stack
                            .get(dst)
                            .cloned()
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                        let b = self
                            .stack
                            .get(source)
                            .cloned()
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                        let out = apply_binop(*op, a, b)?;
                        let v = copy_if_owned(out);
                        *self
                            .stack
                            .get_mut(dst)
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())? = v;
                    }
                }
                Op::LocalSetConst(dst, src, op, k) => {
                    let source = base + *src;
                    let target = base + *dst;
                    if let (Some(Value::Int(x)), Some(y), true) =
                        (self.stack.get(source), const_int(*k), is_arith(*op))
                    {
                        let value = Value::Int(checked_int_bin(*op, *x, y)?);
                        self.stack[target] = value;
                    } else {
                        let a = self
                            .stack
                            .get(source)
                            .cloned()
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                        let out = apply_binop(*op, a, const_value(*k))?;
                        let v = copy_if_owned(out);
                        *self
                            .stack
                            .get_mut(target)
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())? = v;
                    }
                }
                Op::LocalSetLocal(dst, op, a_slot, b_slot) => {
                    let target = base + *dst;
                    let left_slot = base + *a_slot;
                    let right_slot = base + *b_slot;
                    if let (Some(Value::Int(x)), Some(Value::Int(y)), true) = (
                        self.stack.get(left_slot),
                        self.stack.get(right_slot),
                        is_arith(*op),
                    ) {
                        let value = Value::Int(checked_int_bin(*op, *x, *y)?);
                        self.stack[target] = value;
                    } else {
                        let a = self
                            .stack
                            .get(left_slot)
                            .cloned()
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                        let b = self
                            .stack
                            .get(right_slot)
                            .cloned()
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                        let out = apply_binop(*op, a, b)?;
                        let v = copy_if_owned(out);
                        *self
                            .stack
                            .get_mut(target)
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())? = v;
                    }
                }
                Op::LocalCopy(dst, src) => {
                    let source = base + *src;
                    let target = base + *dst;
                    if let Some(value @ Value::Int(_)) = self.stack.get(source) {
                        let value = value.clone();
                        self.stack[target] = value;
                    } else {
                        let value = self
                            .stack
                            .get(source)
                            .cloned()
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                        let value = copy_if_owned(value);
                        *self
                            .stack
                            .get_mut(target)
                            .ok_or_else(|| "Internal error: invalid local slot".to_string())? =
                            value;
                    }
                }
                Op::LocalCountedLoop(iv, end_slot, body_ops) => {
                    let (start, stop) =
                        match (self.stack.get(base + *iv), self.stack.get(base + *end_slot)) {
                            (Some(Value::Int(a)), Some(Value::Int(b))) => (*a, *b),
                            _ => {
                                return Err(
                                    "Internal error: counted loop bounds must be Int".to_string()
                                )
                            }
                        };
                    if self.try_fast_counted_loop(base, *iv, *end_slot, body_ops, start, stop)? {
                        continue;
                    }
                    let cost = 2 + body_ops.len() * 2;
                    let mut i = start;
                    while i < stop {
                        if let Some(remaining) = self.remaining.as_mut() {
                            if *remaining <= cost {
                                return Err(
                                    "Instruction limit exceeded; verification could not complete"
                                        .into(),
                                );
                            }
                            *remaining -= cost;
                        }
                        self.stack[base + *iv] = Value::Int(i);
                        for body_op in body_ops {
                            match body_op {
                                LoopBodyOp::Copy(dst, src) => {
                                    let value =
                                        self.stack.get(base + *src).cloned().ok_or_else(|| {
                                            "Internal error: invalid local slot".to_string()
                                        })?;
                                    let value = copy_if_owned(value);
                                    *self.stack.get_mut(base + *dst).ok_or_else(|| {
                                        "Internal error: invalid local slot (write)".to_string()
                                    })? = value;
                                }
                                LoopBodyOp::SetConst(dst, src, op, k) => {
                                    let left =
                                        self.stack.get(base + *src).cloned().ok_or_else(|| {
                                            "Internal error: invalid local slot".to_string()
                                        })?;
                                    let out = match (&left, k) {
                                        (Value::Int(x), Const::Int(y)) if is_arith(*op) => {
                                            int_arith(*op, *x, *y)?
                                        }
                                        _ => apply_binop(*op, left, const_value(*k))?,
                                    };
                                    let value = copy_if_owned(out);
                                    *self.stack.get_mut(base + *dst).ok_or_else(|| {
                                        "Internal error: invalid local slot (write)".to_string()
                                    })? = value;
                                }
                                LoopBodyOp::SetLocal(dst, op, a, b) => {
                                    let left =
                                        self.stack.get(base + *a).cloned().ok_or_else(|| {
                                            "Internal error: invalid local slot".to_string()
                                        })?;
                                    let right =
                                        self.stack.get(base + *b).cloned().ok_or_else(|| {
                                            "Internal error: invalid local slot".to_string()
                                        })?;
                                    let out = match (&left, &right) {
                                        (Value::Int(x), Value::Int(y)) if is_arith(*op) => {
                                            int_arith(*op, *x, *y)?
                                        }
                                        _ => apply_binop(*op, left, right)?,
                                    };
                                    let value = copy_if_owned(out);
                                    *self.stack.get_mut(base + *dst).ok_or_else(|| {
                                        "Internal error: invalid local slot (write)".to_string()
                                    })? = value;
                                }
                                LoopBodyOp::Chain(slot, steps) => {
                                    let idx = base + *slot;
                                    let mut cur =
                                        self.stack.get(idx).cloned().ok_or_else(|| {
                                            "Internal error: invalid local slot".to_string()
                                        })?;
                                    for step in steps {
                                        let (op, rhs) = match step {
                                            ChainStep::Const(op, k) => {
                                                if let (Value::Int(x), Const::Int(y)) = (&cur, k) {
                                                    if is_arith(*op) {
                                                        cur = int_arith(*op, *x, *y)?;
                                                        continue;
                                                    }
                                                }
                                                (*op, const_value(*k))
                                            }
                                            ChainStep::Local(op, src) => {
                                                let rhs = self
                                                    .stack
                                                    .get(base + *src)
                                                    .cloned()
                                                    .ok_or_else(|| {
                                                        "Internal error: invalid local slot"
                                                            .to_string()
                                                    })?;
                                                if let (Value::Int(x), Value::Int(y)) = (&cur, &rhs)
                                                {
                                                    if is_arith(*op) {
                                                        cur = int_arith(*op, *x, *y)?;
                                                        continue;
                                                    }
                                                }
                                                (*op, rhs)
                                            }
                                        };
                                        cur = apply_binop(op, cur, rhs)?;
                                    }
                                    let v = copy_if_owned(cur);
                                    *self.stack.get_mut(idx).ok_or_else(|| {
                                        "Internal error: invalid local slot".to_string()
                                    })? = v;
                                }
                                LoopBodyOp::SetChain(dst, base_slot, steps) => {
                                    let mut cur =
                                        self.stack.get(base + *base_slot).cloned().ok_or_else(
                                            || "Internal error: invalid local slot".to_string(),
                                        )?;
                                    for step in steps {
                                        let (op, rhs) = match step {
                                            ChainStep::Const(op, k) => {
                                                if let (Value::Int(x), Const::Int(y)) = (&cur, k) {
                                                    if is_arith(*op) {
                                                        cur = int_arith(*op, *x, *y)?;
                                                        continue;
                                                    }
                                                }
                                                (*op, const_value(*k))
                                            }
                                            ChainStep::Local(op, src) => {
                                                let rhs = self
                                                    .stack
                                                    .get(base + *src)
                                                    .cloned()
                                                    .ok_or_else(|| {
                                                        "Internal error: invalid local slot"
                                                            .to_string()
                                                    })?;
                                                if let (Value::Int(x), Value::Int(y)) = (&cur, &rhs)
                                                {
                                                    if is_arith(*op) {
                                                        cur = int_arith(*op, *x, *y)?;
                                                        continue;
                                                    }
                                                }
                                                (*op, rhs)
                                            }
                                        };
                                        cur = apply_binop(op, cur, rhs)?;
                                    }
                                    let v = copy_if_owned(cur);
                                    *self.stack.get_mut(base + *dst).ok_or_else(|| {
                                        "Internal error: invalid local slot (write)".to_string()
                                    })? = v;
                                }
                            }
                        }
                        i = i
                            .checked_add(1)
                            .ok_or_else(|| "Integer overflow (+)".to_string())?;
                    }
                    self.stack[base + *iv] = Value::Int(i);
                }
                Op::LocalChain(slot, steps) => {
                    let idx = base + *slot;
                    let mut cur = self
                        .stack
                        .get(idx)
                        .cloned()
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    for step in steps {
                        let (op, rhs) = match step {
                            ChainStep::Const(op, k) => (*op, const_value(*k)),
                            ChainStep::Local(op, src) => {
                                let rhs =
                                    self.stack.get(base + *src).cloned().ok_or_else(|| {
                                        "Internal error: invalid local slot".to_string()
                                    })?;
                                (*op, rhs)
                            }
                        };
                        cur = apply_binop(op, cur, rhs)?;
                    }
                    let v = copy_if_owned(cur);
                    *self
                        .stack
                        .get_mut(idx)
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())? = v;
                }
                Op::LocalSetChain(dst, base_slot, steps) => {
                    let mut cur = self
                        .stack
                        .get(base + *base_slot)
                        .cloned()
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    for step in steps {
                        let (op, rhs) = match step {
                            ChainStep::Const(op, k) => (*op, const_value(*k)),
                            ChainStep::Local(op, src) => {
                                let rhs =
                                    self.stack.get(base + *src).cloned().ok_or_else(|| {
                                        "Internal error: invalid local slot".to_string()
                                    })?;
                                (*op, rhs)
                            }
                        };
                        cur = apply_binop(op, cur, rhs)?;
                    }
                    let v = copy_if_owned(cur);
                    *self.stack.get_mut(base + *dst).ok_or_else(|| {
                        "Internal error: invalid local slot (write)".to_string()
                    })? = v;
                }
                Op::LocalConstOp(slot, op, k) => {
                    let a = self
                        .stack
                        .get(base + *slot)
                        .cloned()
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    let out = apply_binop(*op, a, const_value(*k))?;
                    self.push(out);
                }
                Op::ConstOp(op, k) => {
                    let a = self.pop()?;
                    let out = apply_binop(*op, a, const_value(*k))?;
                    self.push(out);
                }
                Op::LocalLocalOp(a_slot, op, b_slot) => {
                    let a = self
                        .stack
                        .get(base + *a_slot)
                        .cloned()
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    let b = self
                        .stack
                        .get(base + *b_slot)
                        .cloned()
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    let out = apply_binop(*op, a, b)?;
                    self.push(out);
                }
                Op::Neg => {
                    let a = self.pop()?;
                    let out = match a {
                        Value::Int(x) => Value::Int(
                            x.checked_neg()
                                .ok_or_else(|| "Integer overflow (-)".to_string())?,
                        ),
                        Value::Float(x) => Value::Float(-x),
                        _ => return Err("Internal error: invalid unary `-`".to_string()),
                    };
                    self.push(out);
                }
                Op::Not => {
                    let a = self.pop_bool()?;
                    self.push(Value::Bool(!a));
                }

                Op::Jump(target) => {
                    ip = *target;
                }
                Op::JumpIfFalse(target) => {
                    if !self.pop_bool()? {
                        ip = *target;
                    }
                }
                Op::JumpIfTrue(target) => {
                    if self.pop_bool()? {
                        ip = *target;
                    }
                }
                Op::JumpIfCmpFalseLocal(a, op, b, target) => {
                    let left = self
                        .stack
                        .get(base + *a)
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    let right = self
                        .stack
                        .get(base + *b)
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    if !compare_refs(*op, left, right)? {
                        ip = *target;
                    }
                }
                Op::JumpIfCmpFalseConst(a, op, k, target) => {
                    let left = self
                        .stack
                        .get(base + *a)
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    let right = const_value(*k);
                    if !compare_refs(*op, left, &right)? {
                        ip = *target;
                    }
                }

                Op::MakeList(n) => {
                    let items = self.pop_n(*n)?;
                    self.push(Value::List(Rc::new(RefCell::new(items))));
                }
                Op::MakeTuple(n) => {
                    let items = self.pop_n(*n)?;
                    self.push(Value::Tuple(Rc::new(items)));
                }
                Op::MakeStruct(name, fields) => {
                    let values = self.pop_n(fields.len())?;
                    self.push(Value::Struct(Rc::new(StructValue {
                        name: name.clone(),
                        fields: Rc::new(RefCell::new(fields.iter().cloned().zip(values).collect())),
                    })));
                }
                Op::GetField(name) => {
                    let target = self.pop()?;
                    match target {
                        Value::Struct(s) => {
                            let value = s
                                .fields
                                .borrow()
                                .get(name)
                                .cloned()
                                .ok_or("Internal error: field not found")?;
                            self.push(value);
                        }
                        Value::Tuple(items) => {
                            let idx: usize = name
                                .parse()
                                .map_err(|_| "Internal error: tuple field must be numeric")?;
                            let value = items
                                .get(idx)
                                .cloned()
                                .ok_or("Internal error: tuple index out of range")?;
                            self.push(value);
                        }
                        _ => return Err("Internal error: expected a struct or tuple".into()),
                    }
                }
                Op::SetField(name) => {
                    let value = self.pop()?;
                    let target = self.pop()?;
                    let Value::Struct(s) = target else {
                        return Err("Internal error: expected a struct".into());
                    };
                    let mut fields = s
                        .fields
                        .try_borrow_mut()
                        .map_err(|_| "Internal error: conflicting field borrow")?;
                    let field = fields
                        .get_mut(name)
                        .ok_or("Internal error: field not found")?;
                    *field = value;
                }
                Op::MakeVariant(name, variant, n) => {
                    let values = self.pop_n(*n)?;
                    self.push(Value::Variant(Rc::new(VariantValue {
                        enum_name: name.clone(),
                        variant: variant.clone(),
                        fields: values,
                    })));
                }
                Op::IsVariant(name, variant) => {
                    let value = self.pop()?;
                    let b = match &value {
                        Value::Variant(v) => {
                            let name_ok = &v.enum_name == name
                                || (name == "Option"
                                    && (v.variant == "Some" || v.variant == "None"))
                                || (name == "Result" && (v.variant == "Ok" || v.variant == "Err"));
                            name_ok && &v.variant == variant
                        }
                        _ => false,
                    };
                    self.push(Value::Bool(b));
                }
                Op::VariantField(i) => {
                    let value = self.pop()?;
                    let Value::Variant(v) = value else {
                        return Err("Internal error: expected a variant".into());
                    };
                    self.push(
                        v.fields
                            .get(*i)
                            .cloned()
                            .ok_or("Internal error: variant field not found")?,
                    );
                }
                Op::CallMethod(argc, candidates) => {
                    let argc = *argc;
                    let new_base = self.stack.len() - argc - 1;
                    let idx = {
                        let Some(Value::Struct(s)) = self.stack.get(new_base) else {
                            return Err("Internal error: expected a struct".into());
                        };
                        *candidates
                            .iter()
                            .find(|(n, _)| n == &s.name)
                            .map(|(_, i)| i)
                            .ok_or("Internal error: Method not found")?
                    };
                    if self.frames.len() >= MAX_FRAMES {
                        return Err("Stack overflow".into());
                    }
                    let chunk = &chunks[idx];
                    if chunk.nparams != argc + 1 {
                        return Err("Internal error: incorrect method parameter count".into());
                    }
                    for i in 0..=argc {
                        if !chunk.param_refs[i] {
                            let slot = new_base + i;
                            if matches!(
                                self.stack[slot],
                                Value::List(_) | Value::Struct(_) | Value::Variant(_)
                            ) {
                                let v = std::mem::replace(&mut self.stack[slot], Value::Unit);
                                self.stack[slot] = copy_if_owned(v);
                            }
                        }
                    }
                    self.stack.resize(new_base + chunk.nlocals, Value::Unit);
                    self.frames.push(Frame { func, ip, base });
                    func = idx;
                    base = new_base;
                    ip = 0;
                }
                Op::Index => {
                    let idx = self.pop_int()?;
                    let target = self.pop()?;
                    match target {
                        Value::List(l) => {
                            let items = l.borrow();
                            if idx < 0 || (idx as usize) >= items.len() {
                                return Err(format!(
                                    "List index out of bounds: index {}, length {}",
                                    idx,
                                    items.len()
                                ));
                            }
                            let v = items[idx as usize].clone();
                            drop(items);
                            self.push(v);
                        }
                        _ => return Err("Internal error: value to index is not a list".to_string()),
                    }
                }
                Op::SetIndex => {
                    let val = self.pop()?;
                    let idx = self.pop_int()?;
                    let target = self.pop()?;
                    match target {
                        Value::List(l) => {
                            let mut items = l.try_borrow_mut().map_err(|_| {
                                "Internal error: conflicting list borrow".to_string()
                            })?;
                            if idx < 0 || (idx as usize) >= items.len() {
                                return Err(format!(
                                    "List index out of bounds: index {}, length {}",
                                    idx,
                                    items.len()
                                ));
                            }
                            items[idx as usize] = val;
                        }
                        _ => {
                            return Err(
                                "Internal error: assignment target is not a list".to_string()
                            )
                        }
                    }
                }

                Op::Call(func_idx, argc) => {
                    let argc = *argc;
                    if self.frames.len() >= MAX_FRAMES {
                        return Err("Stack overflow: too much recursion".to_string());
                    }
                    let chunk = &chunks[*func_idx];
                    if chunk.nparams != argc {
                        return Err(format!(
                            "Internal error: incorrect parameter count for `{}`",
                            chunk.name
                        ));
                    }
                    if let Some(ext) = &chunk.external {
                        let ext = ext.clone();
                        let name = chunk.name.clone();
                        let arg_start = self.stack.len() - argc;
                        let args = self.stack.split_off(arg_start);
                        let result = crate::ffi::call_external(&ext, &name, args)?;
                        self.stack.push(result);
                        continue;
                    }
                    let new_base = self.stack.len() - argc;
                    for i in 0..argc {
                        if !chunk.param_refs[i] {
                            let slot = new_base + i;
                            if matches!(
                                self.stack[slot],
                                Value::List(_) | Value::Struct(_) | Value::Variant(_)
                            ) {
                                let v = std::mem::replace(&mut self.stack[slot], Value::Unit);
                                self.stack[slot] = copy_if_owned(v);
                            }
                        }
                    }
                    self.stack.resize(new_base + chunk.nlocals, Value::Unit);
                    self.frames.push(Frame { func, ip, base });
                    func = *func_idx;
                    base = new_base;
                    ip = 0;
                }

                Op::ConstFunc(idx) => {
                    self.stack.push(Value::Func(*idx));
                }

                Op::CallIndirect(argc) => {
                    let argc = *argc;
                    let callee = self.pop()?;
                    let func_idx = match callee {
                        Value::Func(i) => i,
                        _ => {
                            return Err("Internal error: indirect call target is not a function"
                                .to_string())
                        }
                    };
                    if self.frames.len() >= MAX_FRAMES {
                        return Err("Stack overflow: too much recursion".to_string());
                    }
                    let chunk = &chunks[func_idx];
                    if chunk.nparams != argc {
                        return Err(format!(
                            "Internal error: incorrect parameter count for `{}`",
                            chunk.name
                        ));
                    }
                    if let Some(ext) = &chunk.external {
                        let ext = ext.clone();
                        let name = chunk.name.clone();
                        let arg_start = self.stack.len() - argc;
                        let args = self.stack.split_off(arg_start);
                        let result = crate::ffi::call_external(&ext, &name, args)?;
                        self.stack.push(result);
                        continue;
                    }
                    let new_base = self.stack.len() - argc;
                    for i in 0..argc {
                        if !chunk.param_refs[i] {
                            let slot = new_base + i;
                            if matches!(
                                self.stack[slot],
                                Value::List(_) | Value::Struct(_) | Value::Variant(_)
                            ) {
                                let v = std::mem::replace(&mut self.stack[slot], Value::Unit);
                                self.stack[slot] = copy_if_owned(v);
                            }
                        }
                    }
                    self.stack.resize(new_base + chunk.nlocals, Value::Unit);
                    self.frames.push(Frame { func, ip, base });
                    func = func_idx;
                    base = new_base;
                    ip = 0;
                }

                Op::CallBuiltin(b, argc) => {
                    if self.remaining.is_some()
                        && !matches!(
                            b,
                            Builtin::Assert
                                | Builtin::Panic
                                | Builtin::Len
                                | Builtin::Str
                                | Builtin::ToInt
                                | Builtin::ToFloat
                                | Builtin::Abs
                                | Builtin::Sqrt
                                | Builtin::Exp
                                | Builtin::Ln
                                | Builtin::Sin
                                | Builtin::Cos
                                | Builtin::JsonField
                                | Builtin::ListSlice
                                | Builtin::ListContains
                                | Builtin::ListIndexOf
                                | Builtin::StrJoin
                                | Builtin::StrRepeat
                                | Builtin::StrChars
                                | Builtin::MapValues
                                | Builtin::MapGetOr
                                | Builtin::CloneVal
                        )
                    {
                        return Err(
                            "Side-effecting built-ins cannot be used in verification".into()
                        );
                    }
                    let args = self.pop_n(*argc)?;
                    let result = self.call_builtin(*b, args)?;
                    self.push(result);
                }

                Op::Return => {
                    let v = self.pop()?;
                    self.stack.truncate(base);
                    self.push(v);
                    match self.frames.pop() {
                        Some(caller) => {
                            func = caller.func;
                            ip = caller.ip;
                            base = caller.base;
                        }
                        None => return Ok(()),
                    }
                }
                Op::TryPropagate => {
                    let v = self.pop()?;
                    match &v {
                        Value::Variant(rv) if rv.variant == "Some" || rv.variant == "Ok" => {
                            let inner = rv
                                .fields
                                .first()
                                .cloned()
                                .ok_or_else(|| "? unwrap on empty variant".to_string())?;
                            self.push(inner);
                        }
                        Value::Variant(rv) if rv.variant == "None" || rv.variant == "Err" => {
                            self.stack.truncate(base);
                            self.push(v);
                            match self.frames.pop() {
                                Some(caller) => {
                                    func = caller.func;
                                    ip = caller.ip;
                                    base = caller.base;
                                }
                                None => return Ok(()),
                            }
                        }
                        _ => return Err("? expects Option or Result".into()),
                    }
                }
            }
        }
    }

    fn call_builtin(&mut self, b: Builtin, mut args: Vec<Value>) -> Result<Value, String> {
        match b {
            Builtin::HttpGet => match args.pop() {
                Some(Value::Str(url)) => {
                    crate::net_runtime::http_get(&url).map(|s| Value::Str(Rc::new(s)))
                }
                _ => Err("http_get expects Str".into()),
            },
            Builtin::JsonField => {
                let Some(Value::Str(key)) = args.pop() else {
                    return Err("json_field expects Str".into());
                };
                let Some(Value::Str(input)) = args.pop() else {
                    return Err("json_field expects Str".into());
                };
                crate::json_runtime::json_field(&input, &key).map(|s| Value::Str(Rc::new(s)))
            }
            Builtin::ReadText => match args.pop() {
                Some(Value::Str(path)) => std::fs::read_to_string(path.as_str())
                    .map(|s| Value::Str(Rc::new(s)))
                    .map_err(|e| e.to_string()),
                _ => Err("read_text expects Str".into()),
            },
            Builtin::WriteText => {
                let Some(Value::Str(text)) = args.pop() else {
                    return Err("write_text expects Str".into());
                };
                let Some(Value::Str(path)) = args.pop() else {
                    return Err("write_text expects Str".into());
                };
                std::fs::write(path.as_str(), text.as_str()).map_err(|e| e.to_string())?;
                Ok(Value::Unit)
            }
            Builtin::UnixMs => {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| e.to_string())?
                    .as_millis();
                Ok(Value::Int(i64::try_from(ms).map_err(|e| e.to_string())?))
            }
            Builtin::Assert => match args.pop() {
                Some(Value::Bool(true)) => Ok(Value::Unit),
                Some(Value::Bool(false)) => Err("Assertion failed".into()),
                _ => Err("Internal error: assert expects Bool".into()),
            },
            Builtin::ToInt => match args.pop() {
                Some(Value::Int(i)) => Ok(Value::Int(i)),
                Some(Value::Float(f))
                    if f.is_finite() && f >= i64::MIN as f64 && f < -(i64::MIN as f64) =>
                {
                    Ok(Value::Int(f as i64))
                }
                Some(Value::Str(s)) => s
                    .parse::<i64>()
                    .map(Value::Int)
                    .map_err(|_| "Invalid Int".into()),
                _ => Err("Int conversion out of range".into()),
            },
            Builtin::ToFloat => match args.pop() {
                Some(Value::Int(i)) => Ok(Value::Float(i as f64)),
                Some(Value::Float(f)) => Ok(Value::Float(f)),
                Some(Value::Str(s)) => s
                    .parse::<f64>()
                    .map(Value::Float)
                    .map_err(|_| "Invalid Float".into()),
                _ => Err("Invalid Float conversion".into()),
            },
            Builtin::Abs => match args.pop() {
                Some(Value::Int(i)) => i
                    .checked_abs()
                    .map(Value::Int)
                    .ok_or_else(|| "Integer overflow (abs)".into()),
                Some(Value::Float(f)) => Ok(Value::Float(f.abs())),
                _ => Err("Invalid abs".into()),
            },
            Builtin::Sqrt => match args.pop() {
                Some(Value::Float(f)) if f >= 0.0 => Ok(Value::Float(f.sqrt())),
                _ => Err("Negative or invalid value for sqrt".into()),
            },
            Builtin::Exp => match args.pop() {
                Some(Value::Float(f)) => Ok(Value::Float(f.exp())),
                _ => Err("exp expects Float".into()),
            },
            Builtin::Ln => match args.pop() {
                Some(Value::Float(f)) => Ok(Value::Float(f.ln())),
                _ => Err("ln expects Float".into()),
            },
            Builtin::Sin => match args.pop() {
                Some(Value::Float(f)) => Ok(Value::Float(f.sin())),
                _ => Err("sin expects Float".into()),
            },
            Builtin::Cos => match args.pop() {
                Some(Value::Float(f)) => Ok(Value::Float(f.cos())),
                _ => Err("cos expects Float".into()),
            },
            Builtin::Floor => match args.pop() {
                Some(Value::Float(x)) => Ok(Value::Int(x.floor() as i64)),
                _ => Err("floor expects Float".into()),
            },
            Builtin::Ceil => match args.pop() {
                Some(Value::Float(x)) => Ok(Value::Int(x.ceil() as i64)),
                _ => Err("ceil expects Float".into()),
            },
            Builtin::Round => match args.pop() {
                Some(Value::Float(x)) => Ok(Value::Int(x.round() as i64)),
                _ => Err("round expects Float".into()),
            },
            Builtin::Pow => {
                if args.len() != 2 {
                    return Err("pow expects 2 arguments".into());
                }
                let b = args.pop().unwrap();
                let a = args.pop().unwrap();
                match (a, b) {
                    (Value::Float(a), Value::Float(b)) => Ok(Value::Float(a.powf(b))),
                    _ => Err("pow expects (Float, Float)".into()),
                }
            }
            Builtin::Min => {
                if args.len() != 2 {
                    return Err("min expects 2 arguments".into());
                }
                let b = args.pop().unwrap();
                let a = args.pop().unwrap();
                match (a, b) {
                    (Value::Int(a), Value::Int(b)) => Ok(Value::Int(a.min(b))),
                    (Value::Float(a), Value::Float(b)) => {
                        Ok(Value::Float(if a < b { a } else { b }))
                    }
                    _ => Err("min expects (Int,Int) or (Float,Float)".into()),
                }
            }
            Builtin::Max => {
                if args.len() != 2 {
                    return Err("max expects 2 arguments".into());
                }
                let b = args.pop().unwrap();
                let a = args.pop().unwrap();
                match (a, b) {
                    (Value::Int(a), Value::Int(b)) => Ok(Value::Int(a.max(b))),
                    (Value::Float(a), Value::Float(b)) => {
                        Ok(Value::Float(if a > b { a } else { b }))
                    }
                    _ => Err("max expects (Int,Int) or (Float,Float)".into()),
                }
            }
            Builtin::Relu => match args.pop() {
                Some(Value::Float(f)) => Ok(Value::Float(if f < 0.0 { 0.0 } else { f })),
                _ => Err("relu expects Float".into()),
            },
            Builtin::Sigmoid => match args.pop() {
                Some(Value::Float(f)) => Ok(Value::Float(1.0 / (1.0 + (-f).exp()))),
                _ => Err("sigmoid expects Float".into()),
            },
            Builtin::Tanh => match args.pop() {
                Some(Value::Float(f)) => Ok(Value::Float(f.tanh())),
                _ => Err("tanh expects Float".into()),
            },
            Builtin::Dot => {
                if args.len() != 2 {
                    return Err("dot expects two lists".into());
                }
                let b = args.pop().unwrap();
                let a = args.pop().unwrap();
                match (a, b) {
                    (Value::List(a), Value::List(b)) => {
                        let a = a
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                        let b = b
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                        if a.len() != b.len() {
                            return Err("dot expects lists of the same length".into());
                        }
                        let mut total = 0.0f64;
                        for (x, y) in a.iter().zip(b.iter()) {
                            match (x, y) {
                                (Value::Float(x), Value::Float(y)) => total += x * y,
                                _ => return Err("dot expects List[Float]".into()),
                            }
                        }
                        Ok(Value::Float(total))
                    }
                    _ => Err("dot expects List[Float]".into()),
                }
            }
            Builtin::Argmax => match args.pop() {
                Some(Value::List(xs)) => {
                    let xs = xs
                        .try_borrow()
                        .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                    if xs.is_empty() {
                        return Err("argmax expects a non-empty list".into());
                    }
                    let mut best_i: i64 = 0;
                    let mut best_v: f64 = match &xs[0] {
                        Value::Float(v) => *v,
                        _ => return Err("argmax expects List[Float]".into()),
                    };
                    for (i, v) in xs.iter().enumerate().skip(1) {
                        let v = match v {
                            Value::Float(v) => *v,
                            _ => return Err("argmax expects List[Float]".into()),
                        };
                        if v > best_v {
                            best_v = v;
                            best_i = i as i64;
                        }
                    }
                    Ok(Value::Int(best_i))
                }
                _ => Err("argmax expects List[Float]".into()),
            },
            Builtin::Softmax => match args.pop() {
                Some(Value::List(xs)) => {
                    let xs = xs
                        .try_borrow()
                        .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                    if xs.is_empty() {
                        return Err("softmax expects a non-empty list".into());
                    }
                    let mut vals = Vec::with_capacity(xs.len());
                    let mut max_v = f64::NEG_INFINITY;
                    for v in xs.iter() {
                        let v = match v {
                            Value::Float(v) => *v,
                            _ => return Err("softmax expects List[Float]".into()),
                        };
                        if v > max_v {
                            max_v = v;
                        }
                        vals.push(v);
                    }
                    let mut sum = 0.0f64;
                    let mut exps = Vec::with_capacity(vals.len());
                    for v in vals {
                        let e = (v - max_v).exp();
                        sum += e;
                        exps.push(e);
                    }
                    let out = exps
                        .into_iter()
                        .map(|e| Value::Float(e / sum))
                        .collect::<Vec<_>>();
                    Ok(Value::List(Rc::new(RefCell::new(out))))
                }
                _ => Err("softmax expects List[Float]".into()),
            },
            Builtin::StrContains => {
                if args.len() != 2 {
                    return Err("str_contains expects 2 arguments".into());
                }
                let needle = args.pop().unwrap();
                let hay = args.pop().unwrap();
                match (hay, needle) {
                    (Value::Str(h), Value::Str(n)) => Ok(Value::Bool(h.contains(n.as_str()))),
                    _ => Err("str_contains expects Str arguments".into()),
                }
            }
            Builtin::StrStartsWith => {
                if args.len() != 2 {
                    return Err("str_starts_with expects 2 arguments".into());
                }
                let needle = args.pop().unwrap();
                let hay = args.pop().unwrap();
                match (hay, needle) {
                    (Value::Str(h), Value::Str(n)) => Ok(Value::Bool(h.starts_with(n.as_str()))),
                    _ => Err("str_starts_with expects Str arguments".into()),
                }
            }
            Builtin::StrEndsWith => {
                if args.len() != 2 {
                    return Err("str_ends_with expects 2 arguments".into());
                }
                let needle = args.pop().unwrap();
                let hay = args.pop().unwrap();
                match (hay, needle) {
                    (Value::Str(h), Value::Str(n)) => Ok(Value::Bool(h.ends_with(n.as_str()))),
                    _ => Err("str_ends_with expects Str arguments".into()),
                }
            }
            Builtin::StrReplace => {
                if args.len() != 3 {
                    return Err("str_replace expects 3 arguments".into());
                }
                let newv = args.pop().unwrap();
                let old = args.pop().unwrap();
                let s = args.pop().unwrap();
                match (s, old, newv) {
                    (Value::Str(s), Value::Str(old), Value::Str(newv)) => {
                        Ok(Value::Str(Rc::new(s.replace(old.as_str(), newv.as_str()))))
                    }
                    _ => Err("str_replace expects Str arguments".into()),
                }
            }
            Builtin::StrTrim => match args.pop() {
                Some(Value::Str(s)) => Ok(Value::Str(Rc::new(s.trim().to_string()))),
                _ => Err("str_trim expects Str".into()),
            },
            Builtin::StrLower => match args.pop() {
                Some(Value::Str(s)) => Ok(Value::Str(Rc::new(s.to_lowercase()))),
                _ => Err("str_lower expects Str".into()),
            },
            Builtin::StrUpper => match args.pop() {
                Some(Value::Str(s)) => Ok(Value::Str(Rc::new(s.to_uppercase()))),
                _ => Err("str_upper expects Str".into()),
            },
            Builtin::StrSplit => {
                if args.len() != 2 {
                    return Err("str_split expects 2 arguments".into());
                }
                let sep = args.pop().unwrap();
                let s = args.pop().unwrap();
                match (s, sep) {
                    (Value::Str(s), Value::Str(sep)) => {
                        let parts = if sep.is_empty() {
                            s.chars()
                                .map(|c| Value::Str(Rc::new(c.to_string())))
                                .collect()
                        } else {
                            s.split(sep.as_str())
                                .map(|p| Value::Str(Rc::new(p.to_string())))
                                .collect()
                        };
                        Ok(Value::List(Rc::new(RefCell::new(parts))))
                    }
                    _ => Err("str_split expects Str arguments".into()),
                }
            }
            Builtin::StrSlice => {
                if args.len() != 3 {
                    return Err("str_slice expects 3 arguments".into());
                }
                let end = args.pop().unwrap();
                let start = args.pop().unwrap();
                let s = args.pop().unwrap();
                match (s, start, end) {
                    (Value::Str(s), Value::Int(start), Value::Int(end)) => {
                        let chars: Vec<char> = s.chars().collect();
                        let len = chars.len() as i64;
                        let mut a = start;
                        let mut b = end;
                        if a < 0 {
                            a = len + a;
                        }
                        if b < 0 {
                            b = len + b;
                        }
                        if a < 0 {
                            a = 0;
                        }
                        if b < 0 {
                            b = 0;
                        }
                        if a > len {
                            a = len;
                        }
                        if b > len {
                            b = len;
                        }
                        if b < a {
                            b = a;
                        }
                        let out: String = chars[(a as usize)..(b as usize)].iter().collect();
                        Ok(Value::Str(Rc::new(out)))
                    }
                    _ => Err("str_slice expects (Str, Int, Int)".into()),
                }
            }
            Builtin::StrRepeat => {
                if args.len() != 2 {
                    return Err("str_repeat expects 2 arguments".into());
                }
                let n = args.pop().unwrap();
                let s = args.pop().unwrap();
                match (s, n) {
                    (Value::Str(s), Value::Int(n)) => {
                        if n < 0 {
                            return Err("str_repeat expects a non-negative count".into());
                        }
                        let n = usize::try_from(n)
                            .map_err(|_| "str_repeat count is too large".to_string())?;
                        Ok(Value::Str(Rc::new(s.repeat(n))))
                    }
                    _ => Err("str_repeat expects (Str, Int)".into()),
                }
            }
            Builtin::StrChars => match args.pop() {
                Some(Value::Str(s)) => Ok(Value::List(Rc::new(RefCell::new(
                    s.chars()
                        .map(|c| Value::Str(Rc::new(c.to_string())))
                        .collect(),
                )))),
                _ => Err("str_chars expects Str".into()),
            },
            Builtin::Panic => Err(args
                .pop()
                .map(|v| display_top(&v))
                .unwrap_or_else(|| "panic".into())),
            Builtin::Print => {
                fn fmt_rutter(template: &str, rest: &[Value]) -> Option<String> {
                    if !template.contains('{') {
                        return None;
                    }
                    let mut out = String::new();
                    let mut chars = template.chars().peekable();
                    let mut arg_i = 0usize;
                    while let Some(c) = chars.next() {
                        if c == '{' {
                            if chars.peek() == Some(&'{') {
                                chars.next();
                                out.push('{');
                                continue;
                            }
                            // read until }
                            let mut spec = String::new();
                            let mut closed = false;
                            while let Some(&nc) = chars.peek() {
                                chars.next();
                                if nc == '}' {
                                    closed = true;
                                    break;
                                }
                                spec.push(nc);
                            }
                            if !closed {
                                return None;
                            }
                            let val = rest.get(arg_i);
                            arg_i += 1;
                            if let Some(v) = val {
                                if spec == ":?" || spec == "#?" {
                                    out.push_str(&fmt_nested(v));
                                } else {
                                    out.push_str(&display_top(v));
                                }
                            } else {
                                out.push_str("{}");
                            }
                        } else if c == '}' {
                            if chars.peek() == Some(&'}') {
                                chars.next();
                                out.push('}');
                                continue;
                            }
                            out.push('}');
                        } else {
                            out.push(c);
                        }
                    }
                    // append extra args space-separated if any remain
                    while arg_i < rest.len() {
                        out.push(' ');
                        out.push_str(&display_top(&rest[arg_i]));
                        arg_i += 1;
                    }
                    Some(out)
                }
                if let Some(Value::Str(tpl)) = args.first() {
                    let tpl = (**tpl).clone();
                    if let Some(formatted) = fmt_rutter(&tpl, &args[1..]) {
                        println!("{}", formatted);
                        return Ok(Value::Unit);
                    }
                }
                let parts: Vec<String> = args.iter().map(display_top).collect();
                println!("{}", parts.join(" "));
                Ok(Value::Unit)
            }
            Builtin::Len => {
                let v = args
                    .pop()
                    .ok_or_else(|| "Internal error: missing len argument".to_string())?;
                match v {
                    Value::Str(s) => Ok(Value::Int(s.chars().count() as i64)),
                    Value::List(l) => {
                        let n = l
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?
                            .len();
                        Ok(Value::Int(n as i64))
                    }
                    _ => Err("Internal error: invalid type for len".to_string()),
                }
            }
            Builtin::Push => {
                if args.len() != 2 {
                    return Err("Internal error: incorrect push argument count".to_string());
                }
                let val = args.pop().unwrap();
                let list = args.pop().unwrap();
                match list {
                    Value::List(l) => {
                        l.try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?
                            .push(val);
                        Ok(Value::Unit)
                    }
                    _ => Err("Internal error: expected a list for push".to_string()),
                }
            }
            Builtin::Pop => {
                let list = args
                    .pop()
                    .ok_or_else(|| "Internal error: missing pop argument".to_string())?;
                match list {
                    Value::List(l) => {
                        let v = l
                            .try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?
                            .pop();
                        match v {
                            Some(v) => Ok(v),
                            None => Err("Cannot pop from an empty list".to_string()),
                        }
                    }
                    _ => Err("Internal error: expected a list for pop".to_string()),
                }
            }
            Builtin::ListInsert => {
                if args.len() != 3 {
                    return Err("list_insert expects 3 arguments".into());
                }
                let value = args.pop().unwrap();
                let index = args.pop().unwrap();
                let list = args.pop().unwrap();
                let (Value::List(l), Value::Int(index)) = (list, index) else {
                    return Err("list_insert expects (List, Int, value)".into());
                };
                let mut items = l
                    .try_borrow_mut()
                    .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                let len = items.len() as i64;
                if index < 0 || index > len {
                    return Err(format!(
                        "List index out of bounds: insert index {}, length {}",
                        index, len
                    ));
                }
                items.insert(index as usize, value);
                Ok(Value::Unit)
            }
            Builtin::ListRemove => {
                if args.len() != 2 {
                    return Err("list_remove expects 2 arguments".into());
                }
                let index = args.pop().unwrap();
                let list = args.pop().unwrap();
                let (Value::List(l), Value::Int(index)) = (list, index) else {
                    return Err("list_remove expects (List, Int)".into());
                };
                let mut items = l
                    .try_borrow_mut()
                    .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                let len = items.len() as i64;
                if index < 0 || index >= len {
                    return Err(format!(
                        "List index out of bounds: index {}, length {}",
                        index, len
                    ));
                }
                Ok(items.remove(index as usize))
            }
            Builtin::ListReverse => {
                let list = args
                    .pop()
                    .ok_or_else(|| "Internal error: missing list_reverse argument".to_string())?;
                match list {
                    Value::List(l) => {
                        l.try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?
                            .reverse();
                        Ok(Value::Unit)
                    }
                    _ => Err("list_reverse expects a list".into()),
                }
            }
            Builtin::ListClear => {
                let list = args
                    .pop()
                    .ok_or_else(|| "Internal error: missing list_clear argument".to_string())?;
                match list {
                    Value::List(l) => {
                        l.try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?
                            .clear();
                        Ok(Value::Unit)
                    }
                    _ => Err("list_clear expects a list".into()),
                }
            }
            Builtin::ListExtend => {
                if args.len() != 2 {
                    return Err("list_extend expects 2 arguments".into());
                }
                let other = args.pop().unwrap();
                let list = args.pop().unwrap();
                let (Value::List(dst), Value::List(src)) = (list, other) else {
                    return Err("list_extend expects two lists".into());
                };
                // Snapshot first so `list_extend(xs, xs)` works without aliasing a
                // mutable and shared RefCell borrow at the same time.
                let snapshot = {
                    let src_items = src
                        .try_borrow()
                        .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                    src_items.clone()
                };
                dst.try_borrow_mut()
                    .map_err(|_| "Internal error: conflicting list borrow".to_string())?
                    .extend(snapshot);
                Ok(Value::Unit)
            }
            Builtin::ListSlice => {
                if args.len() != 3 {
                    return Err("list_slice expects 3 arguments".into());
                }
                let end = args.pop().unwrap();
                let start = args.pop().unwrap();
                let list = args.pop().unwrap();
                match (list, start, end) {
                    (Value::List(l), Value::Int(start), Value::Int(end)) => {
                        let items = l
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                        let len = items.len() as i64;
                        let mut a = start;
                        let mut b = end;
                        if a < 0 {
                            a = len + a;
                        }
                        if b < 0 {
                            b = len + b;
                        }
                        if a < 0 {
                            a = 0;
                        }
                        if b < 0 {
                            b = 0;
                        }
                        if a > len {
                            a = len;
                        }
                        if b > len {
                            b = len;
                        }
                        if b < a {
                            b = a;
                        }
                        let out = items[(a as usize)..(b as usize)].to_vec();
                        Ok(Value::List(Rc::new(RefCell::new(out))))
                    }
                    _ => Err("list_slice expects (List, Int, Int)".into()),
                }
            }
            Builtin::ListContains => {
                if args.len() != 2 {
                    return Err("list_contains expects 2 arguments".into());
                }
                let needle = args.pop().unwrap();
                let list = args.pop().unwrap();
                match list {
                    Value::List(l) => {
                        let items = l
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                        Ok(Value::Bool(items.iter().any(|v| v == &needle)))
                    }
                    _ => Err("list_contains expects a list and a value".into()),
                }
            }
            Builtin::ListIndexOf => {
                if args.len() != 2 {
                    return Err("list_index_of expects 2 arguments".into());
                }
                let needle = args.pop().unwrap();
                let list = args.pop().unwrap();
                match list {
                    Value::List(l) => {
                        let items = l
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                        let mut found: i64 = -1;
                        for (i, v) in items.iter().enumerate() {
                            if v == &needle {
                                found = i as i64;
                                break;
                            }
                        }
                        Ok(Value::Int(found))
                    }
                    _ => Err("list_index_of expects a list and a value".into()),
                }
            }
            Builtin::ListSwap => {
                if args.len() != 3 {
                    return Err("list_swap expects 3 arguments".into());
                }
                let j = args.pop().unwrap();
                let i = args.pop().unwrap();
                let list = args.pop().unwrap();
                let (Value::List(l), Value::Int(i), Value::Int(j)) = (list, i, j) else {
                    return Err("list_swap expects (List, Int, Int)".into());
                };
                let mut items = l
                    .try_borrow_mut()
                    .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                let len = items.len() as i64;
                if i < 0 || i >= len {
                    return Err(format!(
                        "List index out of bounds: index {}, length {}",
                        i, len
                    ));
                }
                if j < 0 || j >= len {
                    return Err(format!(
                        "List index out of bounds: index {}, length {}",
                        j, len
                    ));
                }
                items.swap(i as usize, j as usize);
                Ok(Value::Unit)
            }
            Builtin::CloneVal => {
                if args.len() != 1 {
                    return Err("clone expects 1 argument".into());
                }
                Ok(args.pop().unwrap())
            }
            Builtin::BoxNew => {
                if args.len() != 1 {
                    return Err("box_new expects 1 argument".into());
                }
                Ok(Value::Boxed(Rc::new(RefCell::new(args.pop().unwrap()))))
            }
            Builtin::Unbox => {
                if args.len() != 1 {
                    return Err("unbox expects 1 argument".into());
                }
                match args.pop().unwrap() {
                    Value::Boxed(b) => {
                        let mut v = b
                            .try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting box borrow".to_string())?;
                        Ok(std::mem::replace(&mut *v, Value::Unit))
                    }
                    _ => Err("unbox expects Box".into()),
                }
            }
            Builtin::MapNew => {
                if !args.is_empty() {
                    return Err("map_new expects 0 arguments".into());
                }
                Ok(Value::Map(Rc::new(RefCell::new(Vec::new()))))
            }
            Builtin::MapPut => {
                if args.len() != 3 {
                    return Err("map_put expects 3 arguments".into());
                }
                let val = args.pop().unwrap();
                let key = args.pop().unwrap();
                let map = args.pop().unwrap();
                match map {
                    Value::Map(m) => {
                        let mut m = m
                            .try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        if let Some((_, slot)) = m.iter_mut().find(|(k, _)| vm_key_eq(k, &key)) {
                            *slot = val;
                        } else {
                            m.push((key, val));
                        }
                        Ok(Value::Unit)
                    }
                    _ => Err("map_put expects HashMap".into()),
                }
            }
            Builtin::MapGet => {
                if args.len() != 2 {
                    return Err("map_get expects 2 arguments".into());
                }
                let key = args.pop().unwrap();
                let map = args.pop().unwrap();
                match map {
                    Value::Map(m) => {
                        let m = m
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        for (k, v) in m.iter() {
                            if vm_key_eq(k, &key) {
                                return Ok(v.clone());
                            }
                        }
                        Err("map_get: key not found".into())
                    }
                    _ => Err("map_get expects HashMap".into()),
                }
            }
            Builtin::MapHas => {
                if args.len() != 2 {
                    return Err("map_has expects 2 arguments".into());
                }
                let key = args.pop().unwrap();
                let map = args.pop().unwrap();
                match map {
                    Value::Map(m) => {
                        let m = m
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        Ok(Value::Bool(m.iter().any(|(k, _)| vm_key_eq(k, &key))))
                    }
                    _ => Err("map_has expects HashMap".into()),
                }
            }
            Builtin::MapRemove => {
                if args.len() != 2 {
                    return Err("map_remove expects 2 arguments".into());
                }
                let key = args.pop().unwrap();
                let map = args.pop().unwrap();
                match map {
                    Value::Map(m) => {
                        let mut m = m
                            .try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        if let Some(i) = m.iter().position(|(k, _)| vm_key_eq(k, &key)) {
                            m.remove(i);
                        }
                        Ok(Value::Unit)
                    }
                    _ => Err("map_remove expects HashMap".into()),
                }
            }
            Builtin::MapLen => {
                if args.len() != 1 {
                    return Err("map_len expects 1 argument".into());
                }
                match args.pop().unwrap() {
                    Value::Map(m) => {
                        let m = m
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        Ok(Value::Int(m.len() as i64))
                    }
                    _ => Err("map_len expects HashMap".into()),
                }
            }
            Builtin::MapKeys => {
                if args.len() != 1 {
                    return Err("map_keys expects 1 argument".into());
                }
                match args.pop().unwrap() {
                    Value::Map(m) => {
                        let m = m
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        Ok(Value::List(Rc::new(RefCell::new(
                            m.iter().map(|(k, _)| k.clone()).collect(),
                        ))))
                    }
                    _ => Err("map_keys expects HashMap".into()),
                }
            }
            Builtin::MapValues => {
                if args.len() != 1 {
                    return Err("map_values expects 1 argument".into());
                }
                match args.pop().unwrap() {
                    Value::Map(m) => {
                        let m = m
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        Ok(Value::List(Rc::new(RefCell::new(
                            m.iter().map(|(_, v)| v.clone()).collect(),
                        ))))
                    }
                    _ => Err("map_values expects HashMap".into()),
                }
            }
            Builtin::MapClear => {
                if args.len() != 1 {
                    return Err("map_clear expects 1 argument".into());
                }
                match args.pop().unwrap() {
                    Value::Map(m) => {
                        m.try_borrow_mut()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?
                            .clear();
                        Ok(Value::Unit)
                    }
                    _ => Err("map_clear expects HashMap".into()),
                }
            }
            Builtin::MapGetOr => {
                if args.len() != 3 {
                    return Err("map_get_or expects 3 arguments".into());
                }
                let default = args.pop().unwrap();
                let key = args.pop().unwrap();
                let map = args.pop().unwrap();
                match map {
                    Value::Map(m) => {
                        let m = m
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting map borrow".to_string())?;
                        Ok(m.iter()
                            .find(|(k, _)| vm_key_eq(k, &key))
                            .map(|(_, v)| v.clone())
                            .unwrap_or(default))
                    }
                    _ => Err("map_get_or expects HashMap".into()),
                }
            }
            Builtin::StrJoin => {
                if args.len() != 2 {
                    return Err("str_join expects 2 arguments".into());
                }
                let sep = args.pop().unwrap();
                let list = args.pop().unwrap();
                match (list, sep) {
                    (Value::List(l), Value::Str(sep)) => {
                        let items = l
                            .try_borrow()
                            .map_err(|_| "Internal error: conflicting list borrow".to_string())?;
                        let mut parts: Vec<&str> = Vec::with_capacity(items.len());
                        for item in items.iter() {
                            match item {
                                Value::Str(s) => parts.push(s.as_str()),
                                _ => {
                                    return Err(
                                        "str_join expects List[Str] and a Str separator".into()
                                    )
                                }
                            }
                        }
                        Ok(Value::Str(Rc::new(parts.join(sep.as_str()))))
                    }
                    _ => Err("str_join expects List[Str] and a Str separator".into()),
                }
            }
            Builtin::Str => {
                let v = args
                    .pop()
                    .ok_or_else(|| "Internal error: missing str argument".to_string())?;
                Ok(Value::Str(Rc::new(display_top(&v))))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_stays_compact() {
        assert!(
            std::mem::size_of::<Value>() <= 16,
            "Value grew to {} bytes; runtime values are moved on every stack operation",
            std::mem::size_of::<Value>()
        );
    }
}
