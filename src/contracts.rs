//! Lower function contracts to ordinary checked statements.
use crate::ast::*;
use crate::error::{Error, Pos};
use std::collections::HashSet;

const RESULT: &str = "__rutter_contract_result";

fn predicate(expr: &Expr, params: &HashSet<String>, post: bool) -> Result<Expr, Error> {
    let mut out = expr.clone();
    match &mut out {
        Expr::Int(..) | Expr::Float(..) | Expr::Bool(..) | Expr::Str(..) => (),
        Expr::Var(name, pos) => {
            if post && name == "result" {
                *name = RESULT.into();
            } else if !params.contains(name) {
                return Err(Error::at(
                    "Contracts may only use parameters and the result name",
                    *pos,
                ));
            }
        }
        Expr::Unary { expr, .. } => **expr = predicate(expr, params, post)?,
        Expr::Binary { left, right, .. } => {
            **left = predicate(left, params, post)?;
            **right = predicate(right, params, post)?;
        }
        Expr::Index { target, index, .. } => {
            **target = predicate(target, params, post)?;
            **index = predicate(index, params, post)?;
        }
        Expr::Dot {
            target, args: None, ..
        } => **target = predicate(target, params, post)?,
        Expr::Call { name, args, pos } => {
            if !matches!(
                name.as_str(),
                "len"
                    | "str"
                    | "abs"
                    | "sqrt"
                    | "exp"
                    | "ln"
                    | "sin"
                    | "cos"
                    | "to_int"
                    | "to_float"
            ) {
                return Err(Error::at(
                    "Contracts can only use side-effect-free built-in functions",
                    *pos,
                ));
            }
            for arg in args {
                *arg = predicate(arg, params, post)?;
            }
        }
        _ => return Err(Error::at("Unsupported expression in contract", expr.pos())),
    }
    Ok(out)
}

fn check(cond: Expr, message: &str, pos: Pos) -> Stmt {
    Stmt::If {
        cond: Expr::Unary {
            op: UnOp::Not,
            expr: Box::new(cond),
            pos,
        },
        then_body: vec![Stmt::Expr(Expr::Call {
            name: "panic".into(),
            args: vec![Expr::Str(message.into(), pos)],
            pos,
        })],
        elifs: vec![],
        else_body: None,
        pos,
    }
}

fn instrument(body: Vec<Stmt>, post: &[Stmt]) -> Vec<Stmt> {
    let mut out = Vec::new();
    for mut stmt in body {
        match &mut stmt {
            Stmt::Return { value, pos } => {
                let pos = *pos;
                let has_value = value.is_some();
                if let Some(value) = value.take() {
                    out.push(Stmt::Let {
                        name: RESULT.into(),
                        ty: None,
                        mutable: false,
                        init: value,
                        pos,
                    });
                }
                out.extend_from_slice(post);
                out.push(Stmt::Return {
                    value: if has_value {
                        Some(Expr::Var(RESULT.into(), pos))
                    } else {
                        None
                    },
                    pos,
                });
                continue;
            }
            Stmt::If {
                then_body,
                elifs,
                else_body,
                ..
            } => {
                *then_body = instrument(std::mem::take(then_body), post);
                for (_, body) in elifs {
                    *body = instrument(std::mem::take(body), post);
                }
                if let Some(body) = else_body {
                    *body = instrument(std::mem::take(body), post);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } | Stmt::ForIn { body, .. } => {
                *body = instrument(std::mem::take(body), post);
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    arm.body = instrument(std::mem::take(&mut arm.body), post);
                }
            }
            _ => (),
        }
        out.push(stmt);
    }
    out
}

fn check_shadowing(body: &[Stmt], params: &HashSet<String>) -> Result<(), Error> {
    for stmt in body {
        match stmt {
            Stmt::Let { name, pos, .. } if params.contains(name) => {
                return Err(Error::at(
                    "A contract function parameter cannot be shadowed",
                    *pos,
                ));
            }
            Stmt::For { var, body, pos, .. } | Stmt::ForIn { var, body, pos, .. } => {
                if params.contains(var) {
                    return Err(Error::at("A contract parameter cannot be shadowed", *pos));
                }
                check_shadowing(body, params)?;
            }
            Stmt::If {
                then_body,
                elifs,
                else_body,
                ..
            } => {
                check_shadowing(then_body, params)?;
                for (_, body) in elifs {
                    check_shadowing(body, params)?;
                }
                if let Some(body) = else_body {
                    check_shadowing(body, params)?;
                }
            }
            Stmt::While { body, .. } => check_shadowing(body, params)?,
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    match &arm.pattern {
                        Pattern::Variant { bindings, pos, .. } => {
                            if bindings.iter().any(|n| params.contains(n)) {
                                return Err(Error::at(
                                    "A contract parameter cannot be shadowed",
                                    *pos,
                                ));
                            }
                        }
                        Pattern::Binding(name, pos) => {
                            if params.contains(name) {
                                return Err(Error::at(
                                    "A contract parameter cannot be shadowed",
                                    *pos,
                                ));
                            }
                        }
                        _ => (),
                    }
                    check_shadowing(&arm.body, params)?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}

pub fn lower(program: &mut Program) -> Result<(), Error> {
    for f in &mut program.fns {
        let params: HashSet<_> = f.params.iter().map(|p| p.name.clone()).collect();
        let mut pre = Vec::new();
        let mut post = Vec::new();
        let mut count = 0;
        for stmt in &f.body {
            let Stmt::Expr(Expr::Call { name, args, pos }) = stmt else {
                break;
            };
            if name != "requires" && name != "ensures" {
                break;
            }
            if params.contains("result") {
                return Err(Error::at(
                    "The name result is reserved in a contract function",
                    *pos,
                ));
            }
            if args.len() != 1 {
                return Err(Error::at(
                    "A contract expects a single Bool expression",
                    *pos,
                ));
            }
            let is_post = name == "ensures";
            if !is_post && !post.is_empty() {
                return Err(Error::at("requires must precede ensures", *pos));
            }
            let has_result = f.ret.as_ref().is_some_and(|t| *t != Type::Unit);
            let cond = predicate(&args[0], &params, is_post && has_result)?;
            let message = format!("{} contract violated: {}", name, f.name);
            if is_post {
                post.push(check(cond, &message, *pos));
            } else {
                pre.push(check(cond, &message, *pos));
            }
            count += 1;
        }
        if count == 0 {
            continue;
        }
        let body = f.body.split_off(count);
        check_shadowing(&body, &params)?;
        f.body = pre;
        if post.is_empty() {
            f.body.extend(body);
        } else {
            f.body.extend(instrument(body, &post));
            if f.ret.is_none() || f.ret == Some(Type::Unit) {
                f.body.extend(post);
            }
        }
    }
    Ok(())
}
