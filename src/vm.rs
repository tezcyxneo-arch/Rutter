use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::compile::{Builtin, Compiled, Op};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Rc<String>),
    List(Rc<RefCell<Vec<Value>>>),
    Struct(String, Rc<RefCell<HashMap<String, Value>>>),
    Variant(String, String, Vec<Value>),
    Unit,
}

// Structs containing only copyable values have value semantics.
fn copy_value(value: &Value) -> Option<Value> {
    match value {
        Value::List(_) => None,
        Value::Struct(name, fields) => {
            let copied: Option<HashMap<_, _>> = fields
                .borrow()
                .iter()
                .map(|(key, value)| Some((key.clone(), copy_value(value)?)))
                .collect();
            Some(Value::Struct(name.clone(), Rc::new(RefCell::new(copied?))))
        }
        Value::Variant(name, variant, fields) => {
            let copied: Option<Vec<_>> = fields.iter().map(copy_value).collect();
            Some(Value::Variant(name.clone(), variant.clone(), copied?))
        }
        other => Some(other.clone()),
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
        Value::Struct(name, fields) => {
            let fields = fields.borrow();
            let mut names: Vec<_> = fields.keys().collect();
            names.sort();
            format!(
                "{} {{ {} }}",
                name,
                names
                    .iter()
                    .map(|n| format!("{}: {}", n, fmt_nested(&fields[*n])))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        Value::Variant(name, variant, fields) => {
            if fields.is_empty() {
                format!("{}.{}", name, variant)
            } else {
                format!(
                    "{}.{}({})",
                    name,
                    variant,
                    fields.iter().map(fmt_nested).collect::<Vec<_>>().join(", ")
                )
            }
        }
    }
}

struct Frame {
    func: usize,
    ip: usize,
    locals: Vec<Value>,
}

const MAX_FRAMES: usize = 10_000;

pub fn run(compiled: &Compiled) -> Result<(), String> {
    let mut vm = Vm {
        chunks: &compiled.chunks,
        stack: Vec::new(),
        frames: Vec::new(),
        remaining: None,
    };
    let main_chunk = &vm.chunks[compiled.main];
    vm.frames.push(Frame {
        func: compiled.main,
        ip: 0,
        locals: vec![Value::Unit; main_chunk.nlocals],
    });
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
    let mut locals = vec![Value::Unit; chunk.nlocals];
    for (slot, arg) in locals.iter_mut().zip(args) {
        *slot = arg;
    }
    let mut vm = Vm {
        chunks: &compiled.chunks,
        stack: Vec::new(),
        frames: vec![Frame {
            func,
            ip: 0,
            locals,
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
        let start = self.stack.len() - n;
        Ok(self.stack.drain(start..).collect())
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

    fn execute(&mut self) -> Result<(), String> {
        while !self.frames.is_empty() {
            if let Some(remaining) = self.remaining.as_mut() {
                if *remaining == 0 {
                    return Err(
                        "Instruction limit exceeded; verification could not complete".into(),
                    );
                }
                *remaining -= 1;
            }
            let (func, ip) = {
                let f = self.frames.last().unwrap();
                (f.func, f.ip)
            };
            let code = &self.chunks[func].code;
            if ip >= code.len() {
                return Err("Internal error: unexpected end of instructions".to_string());
            }
            let op = code[ip].clone();
            self.frames.last_mut().unwrap().ip = ip + 1;

            match op {
                Op::ConstInt(i) => self.push(Value::Int(i)),
                Op::ConstFloat(f) => self.push(Value::Float(f)),
                Op::ConstBool(b) => self.push(Value::Bool(b)),
                Op::ConstStr(s) => self.push(Value::Str(Rc::new(s))),
                Op::Unit => self.push(Value::Unit),

                Op::Load(slot) => {
                    let v = self
                        .frames
                        .last()
                        .and_then(|f| f.locals.get(slot))
                        .cloned()
                        .ok_or_else(|| "Internal error: invalid local slot".to_string())?;
                    self.push(v);
                }
                Op::Store(slot) => {
                    let v = self.pop()?;
                    let v = copy_value(&v).unwrap_or(v);
                    let frame = self.frames.last_mut().unwrap();
                    if slot >= frame.locals.len() {
                        return Err("Internal error: invalid local slot (write)".to_string());
                    }
                    frame.locals[slot] = v;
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

                Op::Add => {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let out = match (a, b) {
                        (Value::Int(x), Value::Int(y)) => Value::Int(
                            x.checked_add(y)
                                .ok_or_else(|| "Integer overflow (+)".to_string())?,
                        ),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x + y),
                        (Value::Str(x), Value::Str(y)) => {
                            Value::Str(Rc::new(format!("{}{}", x.as_str(), y.as_str())))
                        }
                        _ => return Err("Internal error: invalid `+` operation".to_string()),
                    };
                    self.push(out);
                }
                Op::Sub => {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let out = match (a, b) {
                        (Value::Int(x), Value::Int(y)) => Value::Int(
                            x.checked_sub(y)
                                .ok_or_else(|| "Integer overflow (-)".to_string())?,
                        ),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x - y),
                        _ => return Err("Internal error: invalid `-` operation".to_string()),
                    };
                    self.push(out);
                }
                Op::Mul => {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let out = match (a, b) {
                        (Value::Int(x), Value::Int(y)) => Value::Int(
                            x.checked_mul(y)
                                .ok_or_else(|| "Integer overflow (*)".to_string())?,
                        ),
                        (Value::Float(x), Value::Float(y)) => Value::Float(x * y),
                        _ => return Err("Internal error: invalid `*` operation".to_string()),
                    };
                    self.push(out);
                }
                Op::Div => {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let out = match (a, b) {
                        (Value::Int(x), Value::Int(y)) => {
                            if y == 0 {
                                return Err("Division by zero".to_string());
                            }
                            Value::Int(
                                x.checked_div(y)
                                    .ok_or_else(|| "Integer overflow (/)".to_string())?,
                            )
                        }
                        (Value::Float(x), Value::Float(y)) => {
                            if y == 0.0 {
                                return Err("Division by zero".to_string());
                            }
                            Value::Float(x / y)
                        }
                        _ => return Err("Internal error: invalid `/` operation".to_string()),
                    };
                    self.push(out);
                }
                Op::Mod => {
                    let b = self.pop_int()?;
                    let a = self.pop_int()?;
                    if b == 0 {
                        return Err("Division by zero (%)".to_string());
                    }
                    let r = a
                        .checked_rem(b)
                        .ok_or_else(|| "Integer overflow (%)".to_string())?;
                    self.push(Value::Int(r));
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

                Op::Eq => {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    self.push(Value::Bool(a == b));
                }
                Op::NotEq => {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    self.push(Value::Bool(a != b));
                }
                Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                    let b = self.pop()?;
                    let a = self.pop()?;
                    let res = match (&a, &b) {
                        (Value::Int(x), Value::Int(y)) => match op {
                            Op::Lt => x < y,
                            Op::Le => x <= y,
                            Op::Gt => x > y,
                            _ => x >= y,
                        },
                        (Value::Float(x), Value::Float(y)) => match op {
                            Op::Lt => x < y,
                            Op::Le => x <= y,
                            Op::Gt => x > y,
                            _ => x >= y,
                        },
                        (Value::Str(x), Value::Str(y)) => {
                            let (x, y) = (x.as_str(), y.as_str());
                            match op {
                                Op::Lt => x < y,
                                Op::Le => x <= y,
                                Op::Gt => x > y,
                                _ => x >= y,
                            }
                        }
                        _ => return Err("Internal error: invalid comparison".to_string()),
                    };
                    self.push(Value::Bool(res));
                }

                Op::Jump(target) => {
                    self.frames.last_mut().unwrap().ip = target;
                }
                Op::JumpIfFalse(target) => {
                    if !self.pop_bool()? {
                        self.frames.last_mut().unwrap().ip = target;
                    }
                }
                Op::JumpIfTrue(target) => {
                    if self.pop_bool()? {
                        self.frames.last_mut().unwrap().ip = target;
                    }
                }

                Op::MakeList(n) => {
                    let items = self.pop_n(n)?;
                    self.push(Value::List(Rc::new(RefCell::new(items))));
                }
                Op::MakeStruct(name, fields) => {
                    let values = self.pop_n(fields.len())?;
                    self.push(Value::Struct(
                        name,
                        Rc::new(RefCell::new(fields.into_iter().zip(values).collect())),
                    ));
                }
                Op::GetField(name) => {
                    let target = self.pop()?;
                    let Value::Struct(_, fields) = target else {
                        return Err("Internal error: expected a struct".into());
                    };
                    let value = fields
                        .borrow()
                        .get(&name)
                        .cloned()
                        .ok_or("Internal error: field not found")?;
                    self.push(value);
                }
                Op::SetField(name) => {
                    let value = self.pop()?;
                    let target = self.pop()?;
                    let Value::Struct(_, fields) = target else {
                        return Err("Internal error: expected a struct".into());
                    };
                    let mut fields = fields
                        .try_borrow_mut()
                        .map_err(|_| "Internal error: conflicting field borrow")?;
                    let field = fields
                        .get_mut(&name)
                        .ok_or("Internal error: field not found")?;
                    *field = value;
                }
                Op::MakeVariant(name, variant, n) => {
                    let values = self.pop_n(n)?;
                    self.push(Value::Variant(name, variant, values));
                }
                Op::IsVariant(name, variant) => {
                    let value = self.pop()?;
                    self.push(Value::Bool(
                        matches!(value, Value::Variant(n, v, _) if n == name && v == variant),
                    ));
                }
                Op::VariantField(i) => {
                    let value = self.pop()?;
                    let Value::Variant(_, _, fields) = value else {
                        return Err("Internal error: expected a variant".into());
                    };
                    self.push(
                        fields
                            .get(i)
                            .cloned()
                            .ok_or("Internal error: variant field not found")?,
                    );
                }
                Op::CallMethod(argc, candidates) => {
                    let args = self.pop_n(argc + 1)?;
                    let Some(Value::Struct(name, _)) = args.first() else {
                        return Err("Internal error: expected a struct".into());
                    };
                    let idx = candidates
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, i)| *i)
                        .ok_or("Internal error: Method not found")?;
                    if self.frames.len() >= MAX_FRAMES {
                        return Err("Stack overflow".into());
                    }
                    let chunk = &self.chunks[idx];
                    let mut locals = vec![Value::Unit; chunk.nlocals];
                    if chunk.nparams != args.len() {
                        return Err("Internal error: incorrect method parameter count".into());
                    }
                    for (i, value) in args.into_iter().enumerate() {
                        locals[i] = if chunk.param_refs[i] {
                            value
                        } else {
                            copy_value(&value).unwrap_or(value)
                        };
                    }
                    self.frames.push(Frame {
                        func: idx,
                        ip: 0,
                        locals,
                    });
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
                    let args = self.pop_n(argc)?;
                    if self.frames.len() >= MAX_FRAMES {
                        return Err("Stack overflow: too much recursion".to_string());
                    }
                    let chunk = &self.chunks[func_idx];
                    if chunk.nparams != argc {
                        return Err(format!(
                            "Internal error: incorrect parameter count for `{}`",
                            chunk.name
                        ));
                    }
                    let mut locals = vec![Value::Unit; chunk.nlocals];
                    for (i, a) in args.into_iter().enumerate() {
                        locals[i] = if chunk.param_refs[i] {
                            a
                        } else {
                            copy_value(&a).unwrap_or(a)
                        };
                    }
                    self.frames.push(Frame {
                        func: func_idx,
                        ip: 0,
                        locals,
                    });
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
                                | Builtin::JsonField
                        )
                    {
                        return Err(
                            "Side-effecting built-ins cannot be used in verification".into()
                        );
                    }
                    let args = self.pop_n(argc)?;
                    let result = self.call_builtin(b, args)?;
                    self.push(result);
                }

                Op::Return => {
                    let v = self.pop()?;
                    self.frames.pop();
                    self.push(v);
                }
            }
        }
        Ok(())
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
            Builtin::Panic => Err(args
                .pop()
                .map(|v| display_top(&v))
                .unwrap_or_else(|| "panic".into())),
            Builtin::Print => {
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
            Builtin::Str => {
                let v = args
                    .pop()
                    .ok_or_else(|| "Internal error: missing str argument".to_string())?;
                Ok(Value::Str(Rc::new(display_top(&v))))
            }
        }
    }
}
