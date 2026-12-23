//! Contract verification: formal proof by default, or bounded exhaustive VM runs.
use crate::ast::*;
use crate::compile::Compiled;
use crate::error::Error;
use crate::prove;
use crate::vm::{self, Value};
use serde_json::json;
use std::process::ExitCode;

const PROBE: &str = "__rutter_verify_probe";
const MAX_CASES: i128 = 10_000;
const BUDGET: usize = 100_000;

#[derive(Debug, Clone)]
pub enum Mode {
    Formal,
    Bounded { min: i64, max: i64 },
}

pub struct Request {
    pub function: String,
    pub mode: Mode,
    pub formal: Option<prove::Task>,
}

pub fn request(args: &[String]) -> Result<Request, String> {
    if args.len() != 2 && args.len() != 4 {
        return Err("Usage: rutter verify <file.rt> <function> [<min> <max>]".into());
    }
    let function = args[1].clone();
    let mode = if args.len() == 2 {
        Mode::Formal
    } else {
        let min: i64 = args[2].parse().map_err(|_| "Invalid minimum")?;
        let max: i64 = args[3].parse().map_err(|_| "Invalid maximum")?;
        let count = i128::from(max) - i128::from(min) + 1;
        if !(1..=MAX_CASES).contains(&count) {
            return Err("Range must contain between 1 and 10000 values".into());
        }
        Mode::Bounded { min, max }
    };
    Ok(Request {
        function,
        mode,
        formal: None,
    })
}

pub fn prepare(program: &mut Program, request: &mut Request) -> Result<(), Error> {
    if program
        .fns
        .iter()
        .any(|f| f.name == PROBE || f.external.is_some())
    {
        return Err(Error::global(
            "External functions and reserved names cannot be used in verification",
        ));
    }
    let target = program
        .fns
        .iter()
        .find(|f| f.name == request.function)
        .cloned()
        .ok_or_else(|| Error::global("Function to verify was not found"))?;
    if !target.type_params.is_empty()
        || target.params.len() != 1
        || target.params[0].ty != Type::Int
    {
        return Err(Error::at(
            "Verification requires a non-generic function with one Int parameter",
            target.pos,
        ));
    }
    let mut requires = Vec::new();
    let mut ensures = Vec::new();
    let mut header = 0usize;
    for stmt in &target.body {
        let Stmt::Expr(Expr::Call { name, args, pos }) = stmt else {
            break;
        };
        if name != "requires" && name != "ensures" {
            break;
        }
        if args.len() != 1 {
            return Err(Error::at("A contract expects one expression", *pos));
        }
        if name == "requires" {
            requires.push(args[0].clone());
        } else {
            ensures.push(args[0].clone());
        }
        header += 1;
    }
    if ensures.is_empty() {
        return Err(Error::at("Verification requires ensures", target.pos));
    }
    if matches!(request.mode, Mode::Formal) {
        request.formal = Some(prove::Task {
            param: target.params[0].name.clone(),
            requires: requires.clone(),
            ensures,
            body: target.body[header..].to_vec(),
        });
    }
    let pos = target.pos;
    let param = target.params[0].clone();
    let mut body = Vec::new();
    for cond in requires {
        body.push(Stmt::If {
            cond: Expr::Unary {
                op: UnOp::Not,
                expr: Box::new(cond),
                pos,
            },
            then_body: vec![Stmt::Return {
                value: Some(Expr::Bool(false, pos)),
                pos,
            }],
            elifs: vec![],
            else_body: None,
            pos,
        });
    }
    body.push(Stmt::Expr(Expr::Call {
        name: target.name.clone(),
        args: vec![Expr::Var(param.name.clone(), pos)],
        pos,
    }));
    body.push(Stmt::Return {
        value: Some(Expr::Bool(true, pos)),
        pos,
    });
    program.fns.push(FnDecl {
        name: PROBE.into(),
        type_params: vec![],
        external: None,
        params: vec![param],
        ret: Some(Type::Bool),
        body,
        pos,
    });
    Ok(())
}

pub fn run(compiled: &Compiled, request: &Request) -> ExitCode {
    match &request.mode {
        Mode::Formal => run_formal(compiled, request),
        Mode::Bounded { min, max } => run_bounded(compiled, request, *min, *max),
    }
}

fn run_formal(compiled: &Compiled, request: &Request) -> ExitCode {
    let Some(task) = &request.formal else {
        println!(
            "{}",
            json!({
                "status": "incomplete",
                "function": request.function,
                "method": "formal_symbolic",
                "reason": "missing formal verification task"
            })
        );
        return ExitCode::FAILURE;
    };
    match prove::verify(task, compiled, PROBE) {
        prove::Outcome::Proved { paths, obligations } => {
            println!(
                "{}",
                json!({
                    "status": "passed",
                    "proved": true,
                    "function": request.function,
                    "domain": "all_i64",
                    "method": "formal_symbolic",
                    "paths": paths,
                    "obligations": obligations
                })
            );
            ExitCode::SUCCESS
        }
        prove::Outcome::Failed {
            input,
            message,
            obligation,
        } => {
            println!(
                "{}",
                json!({
                    "status": "failed",
                    "proved": false,
                    "function": request.function,
                    "input": input,
                    "obligation": obligation,
                    "error": message,
                    "method": "formal_symbolic"
                })
            );
            ExitCode::FAILURE
        }
        prove::Outcome::Unknown { reason } => {
            println!(
                "{}",
                json!({
                    "status": "incomplete",
                    "proved": false,
                    "function": request.function,
                    "method": "formal_symbolic",
                    "reason": reason
                })
            );
            ExitCode::FAILURE
        }
    }
}

fn run_bounded(compiled: &Compiled, request: &Request, min: i64, max: i64) -> ExitCode {
    let mut checked = 0usize;
    let mut skipped = 0usize;
    for input in min..=max {
        match vm::evaluate(compiled, PROBE, vec![Value::Int(input)], BUDGET) {
            Ok(Value::Bool(true)) => checked += 1,
            Ok(Value::Bool(false)) => skipped += 1,
            result => {
                let error = match result {
                    Err(e) => e,
                    _ => "Unexpected verification result".into(),
                };
                let incomplete =
                    error.contains("Instruction limit") || error.contains("Side-effecting");
                println!(
                    "{}",
                    json!({
                        "status": if incomplete { "incomplete" } else { "failed" },
                        "function": request.function, "input": input, "error": error,
                        "checked": checked, "skipped": skipped
                    })
                );
                return ExitCode::FAILURE;
            }
        }
    }
    println!(
        "{}",
        json!({
            "status": if checked == 0 { "incomplete" } else { "passed" },
            "function": request.function, "min": min, "max": max,
            "checked": checked, "skipped": skipped, "method": "bounded_exhaustive_vm"
        })
    );
    if checked == 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
