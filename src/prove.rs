//! Formal contract verification for one-parameter integer functions.
//!
//! The verifier symbolically executes the body, collecting obligations for
//! postconditions, asserts, and arithmetic safety. Obligations are checked
//! over the complete `i64` input domain with sound interval reasoning and
//! branch-and-bound. Counterexamples are validated by the VM.

use crate::ast::*;
use crate::compile::Compiled;
use crate::vm::{self, Value};
use std::collections::HashMap;

const MAX_NODES: usize = 4096;
const PROBE_BUDGET: usize = 2_000_000;

#[derive(Debug, Clone)]
pub struct Task {
    pub param: String,
    pub requires: Vec<Expr>,
    pub ensures: Vec<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
pub enum Outcome {
    Proved {
        paths: usize,
        obligations: usize,
    },
    Failed {
        input: i64,
        message: String,
        obligation: String,
    },
    Unknown {
        reason: String,
    },
}

#[derive(Debug, Clone)]
enum IntExpr {
    Const(i64),
    Input,
    Neg(Box<IntExpr>),
    Add(Box<IntExpr>, Box<IntExpr>),
    Sub(Box<IntExpr>, Box<IntExpr>),
    Mul(Box<IntExpr>, Box<IntExpr>),
    Div(Box<IntExpr>, Box<IntExpr>),
    Mod(Box<IntExpr>, Box<IntExpr>),
    Abs(Box<IntExpr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CmpOp {
    Eq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CmpOp {
    fn negate(self) -> Self {
        match self {
            CmpOp::Eq => CmpOp::NotEq,
            CmpOp::NotEq => CmpOp::Eq,
            CmpOp::Lt => CmpOp::Ge,
            CmpOp::Le => CmpOp::Gt,
            CmpOp::Gt => CmpOp::Le,
            CmpOp::Ge => CmpOp::Lt,
        }
    }
}

#[derive(Debug, Clone)]
enum BoolExpr {
    Const(bool),
    Cmp(CmpOp, Box<IntExpr>, Box<IntExpr>),
    Not(Box<BoolExpr>),
    And(Box<BoolExpr>, Box<BoolExpr>),
    Or(Box<BoolExpr>, Box<BoolExpr>),
    InBounds(Box<IntExpr>),
    NonZero(Box<IntExpr>),
}

#[derive(Debug, Clone)]
enum SymVal {
    Int(IntExpr),
    Bool(BoolExpr),
}

struct CompiledExpr {
    val: SymVal,
    safety: Vec<BoolExpr>,
}

fn err<T>(reason: impl Into<String>) -> Result<T, String> {
    Err(reason.into())
}

fn cmp_op(op: BinOp) -> Option<CmpOp> {
    Some(match op {
        BinOp::Eq => CmpOp::Eq,
        BinOp::NotEq => CmpOp::NotEq,
        BinOp::Lt => CmpOp::Lt,
        BinOp::Le => CmpOp::Le,
        BinOp::Gt => CmpOp::Gt,
        BinOp::Ge => CmpOp::Ge,
        _ => return None,
    })
}

fn int_val(v: SymVal, what: &str) -> Result<IntExpr, String> {
    match v {
        SymVal::Int(e) => Ok(e),
        _ => err(format!("{what} requires an Int expression")),
    }
}

fn bool_val(v: SymVal, what: &str) -> Result<BoolExpr, String> {
    match v {
        SymVal::Bool(b) => Ok(b),
        _ => err(format!("{what} requires a Bool expression")),
    }
}

fn bool_eq(a: BoolExpr, b: BoolExpr) -> BoolExpr {
    BoolExpr::Or(
        Box::new(BoolExpr::And(Box::new(a.clone()), Box::new(b.clone()))),
        Box::new(BoolExpr::And(
            Box::new(BoolExpr::Not(Box::new(a))),
            Box::new(BoolExpr::Not(Box::new(b))),
        )),
    )
}

fn build_binary(op: BinOp, left: SymVal, right: SymVal) -> Result<CompiledExpr, String> {
    let mut safety = Vec::new();
    if let Some(cop) = cmp_op(op) {
        match (left, right) {
            (SymVal::Int(a), SymVal::Int(b)) => {
                return Ok(CompiledExpr {
                    val: SymVal::Bool(BoolExpr::Cmp(cop, Box::new(a), Box::new(b))),
                    safety,
                });
            }
            (SymVal::Bool(a), SymVal::Bool(b)) => {
                let eq = bool_eq(a, b);
                let expr = if cop == CmpOp::Eq {
                    eq
                } else if cop == CmpOp::NotEq {
                    BoolExpr::Not(Box::new(eq))
                } else {
                    return err("ordering comparisons require Int values");
                };
                return Ok(CompiledExpr {
                    val: SymVal::Bool(expr),
                    safety,
                });
            }
            _ => return err("comparison operands have different kinds"),
        }
    }
    let (a, b) = match (left, right) {
        (SymVal::Int(a), SymVal::Int(b)) => (a, b),
        _ => return err("arithmetic requires Int operands"),
    };
    let (expr, extra) = match op {
        BinOp::Add => (IntExpr::Add(Box::new(a), Box::new(b)), true),
        BinOp::Sub => (IntExpr::Sub(Box::new(a), Box::new(b)), true),
        BinOp::Mul => (IntExpr::Mul(Box::new(a), Box::new(b)), true),
        BinOp::Div | BinOp::Mod => {
            let rhs = b.clone();
            safety.push(BoolExpr::NonZero(Box::new(rhs.clone())));
            let min_cmp = BoolExpr::Cmp(
                CmpOp::Eq,
                Box::new(a.clone()),
                Box::new(IntExpr::Const(i64::MIN)),
            );
            let neg_cmp = BoolExpr::Cmp(CmpOp::Eq, Box::new(rhs), Box::new(IntExpr::Const(-1)));
            safety.push(BoolExpr::Not(Box::new(BoolExpr::And(
                Box::new(min_cmp),
                Box::new(neg_cmp),
            ))));
            if op == BinOp::Div {
                (IntExpr::Div(Box::new(a), Box::new(b)), false)
            } else {
                (IntExpr::Mod(Box::new(a), Box::new(b)), false)
            }
        }
        _ => return err("unsupported binary operator"),
    };
    if extra {
        safety.push(BoolExpr::InBounds(Box::new(expr.clone())));
    }
    Ok(CompiledExpr {
        val: SymVal::Int(expr),
        safety,
    })
}

fn compile_expr(expr: &Expr, env: &HashMap<String, SymVal>) -> Result<CompiledExpr, String> {
    match expr {
        Expr::Int(v, _) => Ok(CompiledExpr {
            val: SymVal::Int(IntExpr::Const(*v)),
            safety: vec![],
        }),
        Expr::Bool(v, _) => Ok(CompiledExpr {
            val: SymVal::Bool(BoolExpr::Const(*v)),
            safety: vec![],
        }),
        Expr::Var(name, _) => env
            .get(name)
            .cloned()
            .map(|val| CompiledExpr {
                val,
                safety: vec![],
            })
            .ok_or_else(|| format!("unknown variable `{name}` in symbolic execution")),
        Expr::Unary { op, expr, .. } => {
            let inner = compile_expr(expr, env)?;
            match op {
                UnOp::Neg => {
                    let a = int_val(inner.val, "unary `-`")?;
                    let e = IntExpr::Neg(Box::new(a));
                    let mut safety = inner.safety;
                    safety.push(BoolExpr::InBounds(Box::new(e.clone())));
                    Ok(CompiledExpr {
                        val: SymVal::Int(e),
                        safety,
                    })
                }
                UnOp::Not => {
                    let b = bool_val(inner.val, "`not`")?;
                    Ok(CompiledExpr {
                        val: SymVal::Bool(BoolExpr::Not(Box::new(b))),
                        safety: inner.safety,
                    })
                }
            }
        }
        Expr::Binary {
            op, left, right, ..
        } => {
            let l = compile_expr(left, env)?;
            let r = compile_expr(right, env)?;
            if *op == BinOp::And || *op == BinOp::Or {
                let a = bool_val(l.val, "logical operator")?;
                let b = bool_val(r.val, "logical operator")?;
                let mut safety = l.safety;
                for s in r.safety {
                    let checked = if *op == BinOp::And {
                        BoolExpr::Or(Box::new(BoolExpr::Not(Box::new(a.clone()))), Box::new(s))
                    } else {
                        BoolExpr::Or(Box::new(a.clone()), Box::new(s))
                    };
                    safety.push(checked);
                }
                let val = if *op == BinOp::And {
                    SymVal::Bool(BoolExpr::And(Box::new(a), Box::new(b)))
                } else {
                    SymVal::Bool(BoolExpr::Or(Box::new(a), Box::new(b)))
                };
                return Ok(CompiledExpr { val, safety });
            }
            let mut out = build_binary(*op, l.val, r.val)?;
            let mut safety = l.safety;
            safety.extend(r.safety);
            safety.append(&mut out.safety);
            out.safety = safety;
            Ok(out)
        }
        Expr::Call { name, args, .. } => {
            if name == "abs" && args.len() == 1 {
                let a = compile_expr(&args[0], env)?;
                let v = int_val(a.val, "`abs`")?;
                let e = IntExpr::Abs(Box::new(v));
                let mut safety = a.safety;
                safety.push(BoolExpr::InBounds(Box::new(e.clone())));
                return Ok(CompiledExpr {
                    val: SymVal::Int(e),
                    safety,
                });
            }
            err(format!(
                "function call `{name}` is not supported by formal verification"
            ))
        }
        Expr::Float(..) | Expr::Str(..) => {
            err("only Int and Bool expressions are supported in formal proofs")
        }
        Expr::List(..)
        | Expr::Index { .. }
        | Expr::Dot { .. }
        | Expr::StructLit { .. }
        | Expr::Try { .. }
        | Expr::TupleLit { .. }
        | Expr::Lambda { .. }
        | Expr::Ref { .. } => {
            err("lists, strings, structs, enums, and references are not supported in formal proofs")
        }
    }
}

#[derive(Clone)]
struct Obligation {
    pc: BoolExpr,
    goal: BoolExpr,
    kind: String,
}

struct State {
    pc: BoolExpr,
    env: HashMap<String, SymVal>,
    obligations: Vec<Obligation>,
    returned: bool,
}

impl State {
    fn add_safety(&mut self, safety: Vec<BoolExpr>, kind: &str) {
        for goal in safety {
            self.obligations.push(Obligation {
                pc: self.pc.clone(),
                goal,
                kind: kind.into(),
            });
        }
    }
    fn assume(&mut self, cond: BoolExpr) {
        self.pc = BoolExpr::And(Box::new(self.pc.clone()), Box::new(cond));
    }
}

fn exec_block(stmts: &[Stmt], mut states: Vec<State>) -> Result<Vec<State>, String> {
    for stmt in stmts {
        let mut next = Vec::new();
        for st in states {
            if st.returned {
                next.push(st);
            } else {
                exec_stmt(stmt, st, &mut next)?;
            }
        }
        states = next;
    }
    Ok(states)
}

fn exec_stmt(stmt: &Stmt, mut st: State, out: &mut Vec<State>) -> Result<(), String> {
    match stmt {
        Stmt::Let { name, init, .. } => {
            let init = compile_expr(init, &st.env)?;
            st.add_safety(init.safety, "let expression");
            st.env.insert(name.clone(), init.val);
            out.push(st);
        }
        Stmt::Assign {
            target, op, value, ..
        } => {
            let LValue::Var { name } = target else {
                return err("only scalar variable assignments are supported in formal proofs");
            };
            let old = st
                .env
                .get(name)
                .cloned()
                .ok_or_else(|| format!("unknown assigned variable `{name}`"))?;
            let rhs = compile_expr(value, &st.env)?;
            if !matches!(old, SymVal::Int(_)) || !matches!(rhs.val, SymVal::Int(_)) {
                return err("only Int assignments are supported in formal proofs");
            }
            let bin = match op {
                AssignOp::Set => None,
                AssignOp::Add => Some(BinOp::Add),
                AssignOp::Sub => Some(BinOp::Sub),
                AssignOp::Mul => Some(BinOp::Mul),
                AssignOp::Div => Some(BinOp::Div),
                AssignOp::Mod => Some(BinOp::Mod),
                _ => {
                    return err(
                        "compound bitwise assignment is not supported in symbolic verification",
                    )
                }
            };
            st.add_safety(rhs.safety, "assignment expression");
            let new_val = match bin {
                None => rhs.val,
                Some(op) => {
                    let computed = build_binary(op, old, rhs.val)?;
                    st.add_safety(computed.safety, "assignment arithmetic");
                    computed.val
                }
            };
            st.env.insert(name.clone(), new_val);
            out.push(st);
        }
        Stmt::Expr(expr) => {
            if let Expr::Call { name, args, .. } = expr {
                if name == "assert" && args.len() == 1 {
                    let c = compile_expr(&args[0], &st.env)?;
                    let b = bool_val(c.val, "`assert`")?;
                    st.add_safety(c.safety, "assert expression");
                    st.obligations.push(Obligation {
                        pc: st.pc.clone(),
                        goal: b,
                        kind: "assert".into(),
                    });
                    out.push(st);
                    return Ok(());
                }
            }
            return err("side-effecting statements are not supported in formal proofs");
        }
        Stmt::If {
            cond,
            then_body,
            elifs,
            else_body,
            ..
        } => {
            let c = compile_expr(cond, &st.env)?;
            let b = bool_val(c.val, "`if` condition")?;
            st.add_safety(c.safety, "if condition");
            let mut then_state = State {
                pc: st.pc.clone(),
                env: st.env.clone(),
                obligations: st.obligations.clone(),
                returned: false,
            };
            then_state.assume(b.clone());
            out.extend(exec_block(then_body, vec![then_state])?);

            let mut else_states = vec![State {
                pc: st.pc.clone(),
                env: st.env.clone(),
                obligations: st.obligations.clone(),
                returned: false,
            }];
            for state in &mut else_states {
                state.assume(BoolExpr::Not(Box::new(b.clone())));
            }
            for (ec, eb) in elifs {
                let mut next_else = Vec::new();
                for mut state in else_states {
                    let ec_c = compile_expr(ec, &state.env)?;
                    let ec_b = bool_val(ec_c.val, "`elif` condition")?;
                    state.add_safety(ec_c.safety, "elif condition");
                    let mut branch = State {
                        pc: state.pc.clone(),
                        env: state.env.clone(),
                        obligations: state.obligations.clone(),
                        returned: false,
                    };
                    branch.assume(ec_b.clone());
                    out.extend(exec_block(eb, vec![branch])?);
                    let mut rest = state;
                    rest.assume(BoolExpr::Not(Box::new(ec_b)));
                    next_else.push(rest);
                }
                else_states = next_else;
            }
            if let Some(eb) = else_body {
                out.extend(exec_block(eb, else_states)?);
            } else {
                out.extend(else_states);
            }
        }
        Stmt::Return {
            value: Some(expr), ..
        } => {
            let result = compile_expr(expr, &st.env)?;
            st.add_safety(result.safety, "return expression");
            let ret = result.val;
            out.push(finish_return(st, ret));
        }
        Stmt::Return { value: None, .. } => {
            return err("unit returns are not supported in formal proofs")
        }
        Stmt::Pass { .. } => out.push(st),
        Stmt::While { .. } | Stmt::For { .. } | Stmt::ForIn { .. } => {
            return err("loops are not supported by formal verification; use bounded `verify`")
        }
        Stmt::Match { .. } => return err("`match` is not supported by formal proofs yet"),
        Stmt::Break { .. } | Stmt::Continue { .. } => {
            return err("`break`/`continue` require a loop")
        }
    }
    Ok(())
}

fn finish_return(mut st: State, ret: SymVal) -> State {
    // Caller fills postconditions after collecting them into the environment
    // marker; this function is wrapped by the driver below.
    st.env.insert("result".into(), ret);
    st.returned = true;
    st
}

fn with_ensures(mut st: State, ensures: &[Expr]) -> Result<State, String> {
    if !st.env.contains_key("result") {
        return err("internal return value missing");
    }
    for e in ensures {
        let c = compile_expr(e, &st.env)?;
        let b = bool_val(c.val, "`ensures` contract")?;
        st.add_safety(c.safety, "ensures expression");
        st.obligations.push(Obligation {
            pc: st.pc.clone(),
            goal: b,
            kind: "ensures".into(),
        });
    }
    Ok(st)
}

fn initial_states(task: &Task) -> Result<(Vec<State>, Vec<Obligation>), String> {
    let mut env = HashMap::new();
    env.insert(task.param.clone(), SymVal::Int(IntExpr::Input));
    let mut pre = BoolExpr::Const(true);
    let mut req_obs = Vec::new();
    for e in &task.requires {
        let c = compile_expr(e, &env)?;
        let b = bool_val(c.val, "`requires` contract")?;
        for s in c.safety {
            req_obs.push(Obligation {
                pc: BoolExpr::Const(true),
                goal: s,
                kind: "requires expression".into(),
            });
        }
        pre = BoolExpr::And(Box::new(pre), Box::new(b));
    }
    let state = State {
        pc: pre,
        env,
        obligations: Vec::new(),
        returned: false,
    };
    Ok((vec![state], req_obs))
}

#[derive(Debug, Clone, Copy)]
struct Interval {
    lo: i128,
    hi: i128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tri {
    True,
    False,
    Unknown,
}

fn tri_not(t: Tri) -> Tri {
    match t {
        Tri::True => Tri::False,
        Tri::False => Tri::True,
        Tri::Unknown => Tri::Unknown,
    }
}

fn eval_int(expr: &IntExpr, iv: Interval) -> Option<Interval> {
    match expr {
        IntExpr::Const(c) => Some(Interval {
            lo: i128::from(*c),
            hi: i128::from(*c),
        }),
        IntExpr::Input => Some(iv),
        IntExpr::Neg(a) => {
            let a = eval_int(a, iv)?;
            Some(Interval {
                lo: a.hi.checked_neg()?,
                hi: a.lo.checked_neg()?,
            })
        }
        IntExpr::Abs(a) => {
            let a = eval_int(a, iv)?;
            if a.lo >= 0 {
                Some(a)
            } else if a.hi <= 0 {
                Some(Interval {
                    lo: a.hi.checked_neg()?,
                    hi: a.lo.checked_neg()?,
                })
            } else {
                Some(Interval {
                    lo: 0,
                    hi: a.lo.checked_neg()?.max(a.hi),
                })
            }
        }
        IntExpr::Add(a, b) => {
            let a = eval_int(a, iv)?;
            let b = eval_int(b, iv)?;
            Some(Interval {
                lo: a.lo.checked_add(b.lo)?,
                hi: a.hi.checked_add(b.hi)?,
            })
        }
        IntExpr::Sub(a, b) => {
            let a = eval_int(a, iv)?;
            let b = eval_int(b, iv)?;
            Some(Interval {
                lo: a.lo.checked_sub(b.hi)?,
                hi: a.hi.checked_sub(b.lo)?,
            })
        }
        IntExpr::Mul(a, b) => {
            let a = eval_int(a, iv)?;
            let b = eval_int(b, iv)?;
            let p1 = a.lo.checked_mul(b.lo)?;
            let p2 = a.lo.checked_mul(b.hi)?;
            let p3 = a.hi.checked_mul(b.lo)?;
            let p4 = a.hi.checked_mul(b.hi)?;
            Some(Interval {
                lo: p1.min(p2).min(p3).min(p4),
                hi: p1.max(p2).max(p3).max(p4),
            })
        }
        IntExpr::Div(a, b) => {
            let a = eval_int(a, iv)?;
            let IntExpr::Const(c) = **b else {
                return None;
            };
            if c == 0 {
                return None;
            }
            let c = i128::from(c);
            let q1 = a.lo.checked_div(c)?;
            let q2 = a.hi.checked_div(c)?;
            Some(Interval {
                lo: q1.min(q2),
                hi: q1.max(q2),
            })
        }
        IntExpr::Mod(a, b) => {
            let _ = eval_int(a, iv)?;
            let IntExpr::Const(c) = **b else {
                return None;
            };
            if c == 0 {
                return None;
            }
            let bound = i128::from(c).checked_abs()?.checked_sub(1)?;
            Some(Interval {
                lo: -bound,
                hi: bound,
            })
        }
    }
}

fn eval_bool(formula: &BoolExpr, iv: Interval) -> Tri {
    match formula {
        BoolExpr::Const(v) => {
            if *v {
                Tri::True
            } else {
                Tri::False
            }
        }
        BoolExpr::Not(a) => tri_not(eval_bool(a, iv)),
        BoolExpr::And(a, b) => match (eval_bool(a, iv), eval_bool(b, iv)) {
            (Tri::False, _) | (_, Tri::False) => Tri::False,
            (Tri::True, Tri::True) => Tri::True,
            _ => Tri::Unknown,
        },
        BoolExpr::Or(a, b) => match (eval_bool(a, iv), eval_bool(b, iv)) {
            (Tri::True, _) | (_, Tri::True) => Tri::True,
            (Tri::False, Tri::False) => Tri::False,
            _ => Tri::Unknown,
        },
        BoolExpr::InBounds(e) => {
            let Some(r) = eval_int(e, iv) else {
                return Tri::Unknown;
            };
            if r.lo >= i128::from(i64::MIN) && r.hi <= i128::from(i64::MAX) {
                Tri::True
            } else if r.hi < i128::from(i64::MIN) || r.lo > i128::from(i64::MAX) {
                Tri::False
            } else {
                Tri::Unknown
            }
        }
        BoolExpr::NonZero(e) => {
            let Some(r) = eval_int(e, iv) else {
                return Tri::Unknown;
            };
            if r.lo == 0 && r.hi == 0 {
                Tri::False
            } else if r.lo > 0 || r.hi < 0 {
                Tri::True
            } else {
                Tri::Unknown
            }
        }
        BoolExpr::Cmp(op, a, b) => {
            let (Some(x), Some(y)) = (eval_int(a, iv), eval_int(b, iv)) else {
                return Tri::Unknown;
            };
            let true_val = match op {
                CmpOp::Eq => x.lo == x.hi && y.lo == y.hi && x.lo == y.lo,
                CmpOp::NotEq => x.hi < y.lo || y.hi < x.lo,
                CmpOp::Lt => x.hi < y.lo,
                CmpOp::Le => x.hi <= y.lo,
                CmpOp::Gt => x.lo > y.hi,
                CmpOp::Ge => x.lo >= y.hi,
            };
            let false_val = match op {
                CmpOp::Eq => x.hi < y.lo || y.hi < x.lo,
                CmpOp::NotEq => x.lo == x.hi && y.lo == y.hi && x.lo == y.lo,
                CmpOp::Lt => x.lo >= y.hi,
                CmpOp::Le => x.lo > y.hi,
                CmpOp::Gt => x.hi <= y.lo,
                CmpOp::Ge => x.hi < y.lo,
            };
            if true_val {
                Tri::True
            } else if false_val {
                Tri::False
            } else {
                Tri::Unknown
            }
        }
    }
}

fn eval_int_exact(expr: &IntExpr, x: i128) -> Option<i128> {
    match expr {
        IntExpr::Const(c) => Some(i128::from(*c)),
        IntExpr::Input => Some(x),
        IntExpr::Neg(a) => eval_int_exact(a, x)?.checked_neg(),
        IntExpr::Abs(a) => eval_int_exact(a, x)?.checked_abs(),
        IntExpr::Add(a, b) => eval_int_exact(a, x)?.checked_add(eval_int_exact(b, x)?),
        IntExpr::Sub(a, b) => eval_int_exact(a, x)?.checked_sub(eval_int_exact(b, x)?),
        IntExpr::Mul(a, b) => eval_int_exact(a, x)?.checked_mul(eval_int_exact(b, x)?),
        IntExpr::Div(a, b) => {
            let y = eval_int_exact(b, x)?;
            if y == 0 {
                return None;
            }
            eval_int_exact(a, x)?.checked_div(y)
        }
        IntExpr::Mod(a, b) => {
            let y = eval_int_exact(b, x)?;
            if y == 0 {
                return None;
            }
            eval_int_exact(a, x)?.checked_rem(y)
        }
    }
}

fn eval_bool_exact(formula: &BoolExpr, x: i128) -> Option<bool> {
    match formula {
        BoolExpr::Const(v) => Some(*v),
        BoolExpr::Not(a) => Some(!eval_bool_exact(a, x)?),
        BoolExpr::And(a, b) => Some(eval_bool_exact(a, x)? && eval_bool_exact(b, x)?),
        BoolExpr::Or(a, b) => Some(eval_bool_exact(a, x)? || eval_bool_exact(b, x)?),
        BoolExpr::InBounds(e) => {
            let v = eval_int_exact(e, x)?;
            Some(v >= i128::from(i64::MIN) && v <= i128::from(i64::MAX))
        }
        BoolExpr::NonZero(e) => Some(eval_int_exact(e, x)? != 0),
        BoolExpr::Cmp(op, a, b) => {
            let (x1, y1) = (eval_int_exact(a, x)?, eval_int_exact(b, x)?);
            Some(match op {
                CmpOp::Eq => x1 == y1,
                CmpOp::NotEq => x1 != y1,
                CmpOp::Lt => x1 < y1,
                CmpOp::Le => x1 <= y1,
                CmpOp::Gt => x1 > y1,
                CmpOp::Ge => x1 >= y1,
            })
        }
    }
}

fn floor_div(a: i128, b: i128) -> Option<i128> {
    if b == 0 {
        return None;
    }
    let (a, b) = if b < 0 {
        (a.checked_neg()?, b.checked_neg()?)
    } else {
        (a, b)
    };
    Some(a.div_euclid(b))
}

fn ceil_div(a: i128, b: i128) -> Option<i128> {
    let q = floor_div(a, b)?;
    let (a, b) = if b < 0 {
        (a.checked_neg()?, b.checked_neg()?)
    } else {
        (a, b)
    };
    if a.rem_euclid(b) == 0 {
        Some(q)
    } else {
        q.checked_add(1)
    }
}

fn as_affine(expr: &IntExpr) -> Option<(i128, i128)> {
    match expr {
        IntExpr::Const(c) => Some((0, i128::from(*c))),
        IntExpr::Input => Some((1, 0)),
        IntExpr::Neg(a) => {
            let (k, b) = as_affine(a)?;
            Some((k.checked_neg()?, b.checked_neg()?))
        }
        IntExpr::Add(a, b) => {
            let (k1, c1) = as_affine(a)?;
            let (k2, c2) = as_affine(b)?;
            Some((k1.checked_add(k2)?, c1.checked_add(c2)?))
        }
        IntExpr::Sub(a, b) => {
            let (k1, c1) = as_affine(a)?;
            let (k2, c2) = as_affine(b)?;
            Some((k1.checked_sub(k2)?, c1.checked_sub(c2)?))
        }
        IntExpr::Mul(a, b) => {
            let (k1, c1) = as_affine(a)?;
            let (k2, c2) = as_affine(b)?;
            let (k, c) = if k1 == 0 {
                (k2.checked_mul(c1)?, c2.checked_mul(c1)?)
            } else if k2 == 0 {
                (k1.checked_mul(c2)?, c1.checked_mul(c2)?)
            } else {
                return None;
            };
            Some((k, c))
        }
        IntExpr::Div(..) | IntExpr::Mod(..) | IntExpr::Abs(..) => None,
    }
}

fn apply_constraint(
    op: CmpOp,
    left: &IntExpr,
    right: &IntExpr,
    lo: &mut i128,
    hi: &mut i128,
) -> Result<(), ()> {
    let Some((lk, lb)) = as_affine(left) else {
        return Ok(());
    };
    let Some((rk, rb)) = as_affine(right) else {
        return Ok(());
    };
    let Some(mut a) = lk.checked_sub(rk) else {
        return Ok(());
    };
    let Some(b) = lb.checked_sub(rb) else {
        return Ok(());
    };
    let Some(mut c) = b.checked_neg() else {
        return Ok(());
    };
    let mut op = op;
    if a == 0 {
        let sat = match op {
            CmpOp::Eq => c == 0,
            CmpOp::NotEq => c != 0,
            CmpOp::Lt => 0 < c,
            CmpOp::Le => 0 <= c,
            CmpOp::Gt => 0 > c,
            CmpOp::Ge => 0 >= c,
        };
        return if sat { Ok(()) } else { Err(()) };
    }
    if a < 0 {
        let Some(na) = a.checked_neg() else {
            return Ok(());
        };
        let Some(nc) = c.checked_neg() else {
            return Ok(());
        };
        a = na;
        c = nc;
        op = match op {
            CmpOp::Lt => CmpOp::Gt,
            CmpOp::Le => CmpOp::Ge,
            CmpOp::Gt => CmpOp::Lt,
            CmpOp::Ge => CmpOp::Le,
            other => other,
        };
    }
    match op {
        CmpOp::Eq => {
            if c % a != 0 {
                return Err(());
            }
            let x = c / a;
            *lo = (*lo).max(x);
            *hi = (*hi).min(x);
        }
        CmpOp::NotEq => {
            if *lo == *hi && *lo == c / a && c % a == 0 {
                return Err(());
            }
        }
        CmpOp::Lt => {
            let Some(top) = c.checked_sub(1).and_then(|v| floor_div(v, a)) else {
                return Ok(());
            };
            *hi = (*hi).min(top);
        }
        CmpOp::Le => {
            let Some(top) = floor_div(c, a) else {
                return Ok(());
            };
            *hi = (*hi).min(top);
        }
        CmpOp::Gt => {
            let Some(bottom) = c.checked_add(1).and_then(|v| ceil_div(v, a)) else {
                return Ok(());
            };
            *lo = (*lo).max(bottom);
        }
        CmpOp::Ge => {
            let Some(bottom) = ceil_div(c, a) else {
                return Ok(());
            };
            *lo = (*lo).max(bottom);
        }
    }
    if *lo <= *hi {
        Ok(())
    } else {
        Err(())
    }
}

fn visit_constraints(f: &BoolExpr, positive: bool, lo: &mut i128, hi: &mut i128) -> Result<(), ()> {
    match f {
        BoolExpr::Const(v) => {
            if *v == positive {
                Ok(())
            } else {
                Err(())
            }
        }
        BoolExpr::Not(a) => visit_constraints(a, !positive, lo, hi),
        BoolExpr::And(a, b) => {
            if positive {
                visit_constraints(a, true, lo, hi)?;
                visit_constraints(b, true, lo, hi)
            } else {
                Ok(())
            }
        }
        BoolExpr::Or(a, b) => {
            if !positive {
                visit_constraints(a, false, lo, hi)?;
                visit_constraints(b, false, lo, hi)
            } else {
                Ok(())
            }
        }
        BoolExpr::Cmp(op, a, b) => {
            let op = if positive { *op } else { op.negate() };
            apply_constraint(op, a, b, lo, hi)
        }
        BoolExpr::InBounds(_) | BoolExpr::NonZero(_) => Ok(()),
    }
}

fn tighten(formula: &BoolExpr, lo: &mut i128, hi: &mut i128) -> bool {
    visit_constraints(formula, true, lo, hi).is_ok() && *lo <= *hi
}

enum Solve {
    Unsat,
    Sat(i64),
    Unknown(String),
}

#[derive(Default)]
struct Solver {
    nodes: usize,
}

fn collect_int_constants(e: &IntExpr, out: &mut Vec<i128>) {
    if out.len() >= 64 {
        return;
    }
    match e {
        IntExpr::Const(c) => out.push(i128::from(*c)),
        IntExpr::Input => (),
        IntExpr::Neg(a) | IntExpr::Abs(a) => collect_int_constants(a, out),
        IntExpr::Add(a, b)
        | IntExpr::Sub(a, b)
        | IntExpr::Mul(a, b)
        | IntExpr::Div(a, b)
        | IntExpr::Mod(a, b) => {
            collect_int_constants(a, out);
            collect_int_constants(b, out);
        }
    }
}

fn collect_constants(f: &BoolExpr, out: &mut Vec<i128>) {
    if out.len() >= 64 {
        return;
    }
    match f {
        BoolExpr::Const(_) => (),
        BoolExpr::Not(a) => collect_constants(a, out),
        BoolExpr::InBounds(e) | BoolExpr::NonZero(e) => collect_int_constants(e, out),
        BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
            collect_constants(a, out);
            collect_constants(b, out);
        }
        BoolExpr::Cmp(_, a, b) => {
            collect_int_constants(a, out);
            collect_int_constants(b, out);
        }
    }
}

fn collect_affine_roots(f: &BoolExpr, out: &mut Vec<i128>) {
    if out.len() >= 64 {
        return;
    }
    match f {
        BoolExpr::Const(_) | BoolExpr::InBounds(_) | BoolExpr::NonZero(_) => (),
        BoolExpr::Not(a) => collect_affine_roots(a, out),
        BoolExpr::And(a, b) | BoolExpr::Or(a, b) => {
            collect_affine_roots(a, out);
            collect_affine_roots(b, out);
        }
        BoolExpr::Cmp(_, a, b) => {
            if let (Some((ak, ab)), Some((bk, bb))) = (as_affine(a), as_affine(b)) {
                let k = ak.checked_sub(bk);
                let c = ab.checked_sub(bb);
                if let (Some(k), Some(c)) = (k, c) {
                    if k != 0 {
                        if let Some(root) = floor_div(c.checked_neg().unwrap_or(c), k) {
                            out.push(root);
                            out.push(root.saturating_add(1));
                        }
                    }
                }
            }
        }
    }
}

fn probe_values(f: &BoolExpr, lo: i128, hi: i128) -> Vec<i128> {
    let mut v = vec![lo, hi, 0, 1, -1];
    if let Some(mid) = lo.checked_add(hi).map(|s| s / 2) {
        v.push(mid);
    }
    let mut constants = Vec::new();
    collect_constants(f, &mut constants);
    collect_affine_roots(f, &mut constants);
    v.extend(constants);
    v.sort_unstable();
    v.dedup();
    v.retain(|x| *x >= lo && *x <= hi);
    v
}

fn choose_cut(f: &BoolExpr, lo: i128, hi: i128) -> i128 {
    let mid = lo + (hi - lo) / 2;
    let mut points = Vec::new();
    collect_constants(f, &mut points);
    collect_affine_roots(f, &mut points);
    points.retain(|p| *p > lo && *p <= hi);
    points
        .into_iter()
        .min_by_key(|p| (*p - mid).abs())
        .unwrap_or(mid)
        .clamp(lo, hi - 1)
}

impl Solver {
    fn unsat(&mut self, formula: &BoolExpr) -> Solve {
        self.search(formula, i128::from(i64::MIN), i128::from(i64::MAX), 0)
    }

    fn search(&mut self, f: &BoolExpr, lo: i128, hi: i128, depth: usize) -> Solve {
        if self.nodes >= MAX_NODES || depth > 64 {
            return Solve::Unknown("solver budget exhausted".into());
        }
        self.nodes += 1;
        let (mut tlo, mut thi) = (lo, hi);
        if !tighten(f, &mut tlo, &mut thi) {
            return Solve::Unsat;
        }
        let iv = Interval { lo: tlo, hi: thi };
        match eval_bool(f, iv) {
            Tri::False => return Solve::Unsat,
            Tri::True => return Solve::Sat(tlo as i64),
            Tri::Unknown => (),
        }
        for p in probe_values(f, tlo, thi) {
            if eval_bool_exact(f, p) == Some(true) {
                return Solve::Sat(p as i64);
            }
        }
        if tlo == thi {
            return match eval_bool_exact(f, tlo) {
                Some(false) => Solve::Unsat,
                Some(true) => Solve::Sat(tlo as i64),
                None => Solve::Unknown("could not evaluate formula at point".into()),
            };
        }
        let cut = choose_cut(f, tlo, thi);
        let left = self.search(f, tlo, cut, depth + 1);
        if let Solve::Sat(x) = left {
            return Solve::Sat(x);
        }
        let right = self.search(f, cut + 1, thi, depth + 1);
        match (left, right) {
            (Solve::Unsat, Solve::Unsat) => Solve::Unsat,
            (Solve::Sat(x), _) | (_, Solve::Sat(x)) => Solve::Sat(x),
            _ => Solve::Unknown("solver subproblem was inconclusive".into()),
        }
    }
}

fn check_obligation(
    formula: &BoolExpr,
    compiled: &Compiled,
    probe: &str,
) -> Result<(), (Option<i64>, String)> {
    let mut solver = Solver::default();
    match solver.unsat(formula) {
        Solve::Unsat => Ok(()),
        Solve::Unknown(reason) => Err((None, reason)),
        Solve::Sat(input) => {
            match vm::evaluate(compiled, probe, vec![Value::Int(input)], PROBE_BUDGET) {
                Err(message) => Err((Some(input), message)),
                Ok(Value::Bool(true)) | Ok(Value::Bool(false)) => Err((
                    None,
                    format!("solver candidate {input} did not reproduce a contract failure"),
                )),
                Ok(_) => Err((None, "unexpected verification probe result".into())),
            }
        }
    }
}

fn verify_inner(task: &Task, compiled: &Compiled, probe: &str) -> Result<Outcome, String> {
    let (states, mut obligations) = initial_states(task)?;
    let mut states = exec_block(&task.body, states)?;
    let mut paths = 0usize;
    for st in states.drain(..) {
        if !st.returned {
            return err("a function path falls through without returning");
        }
        paths += 1;
        let st = with_ensures(st, &task.ensures)?;
        obligations.extend(st.obligations.into_iter());
    }
    if paths == 0 {
        return err("function has no return paths");
    }
    let total = obligations.len();
    for ob in &obligations {
        let bad = BoolExpr::And(
            Box::new(ob.pc.clone()),
            Box::new(BoolExpr::Not(Box::new(ob.goal.clone()))),
        );
        match check_obligation(&bad, compiled, probe) {
            Ok(()) => (),
            Err((Some(input), message)) => {
                return Ok(Outcome::Failed {
                    input,
                    message,
                    obligation: ob.kind.clone(),
                })
            }
            Err((None, reason)) => {
                return Ok(Outcome::Unknown {
                    reason: format!("{}: {}", ob.kind, reason),
                })
            }
        }
    }
    Ok(Outcome::Proved {
        paths,
        obligations: total,
    })
}

pub fn verify(task: &Task, compiled: &Compiled, probe: &str) -> Outcome {
    match verify_inner(task, compiled, probe) {
        Ok(outcome) => outcome,
        Err(reason) => Outcome::Unknown { reason },
    }
}
