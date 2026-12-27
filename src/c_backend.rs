//! C11 code generation for the scalar subset of Rutter.
use crate::ast::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const HEADER: &str = include_str!("../runtime/c/rutter_runtime.h");
const RUNTIME: &str = include_str!("../runtime/c/rutter_runtime.c");
type Env = HashMap<String, (String, Type)>;

struct Generator<'a> {
    functions: HashMap<&'a str, (usize, &'a FnDecl)>,
    next: usize,
    in_main: bool,
}

fn c_type(ty: &Type) -> Result<&'static str, String> {
    match ty {
        Type::Int => Ok("int64_t"),
        Type::Bool => Ok("bool"),
        Type::Str => Ok("const char *"),
        Type::Unit => Ok("void"),
        _ => Err(format!("C backend does not support type {ty}")),
    }
}

fn literal(s: &str) -> Result<String, String> {
    if s.as_bytes().contains(&0) {
        return Err("C backend does not support strings containing NUL".into());
    }
    let mut out = String::from("\"");
    for byte in s.bytes() {
        out.push_str(&format!("\\{byte:03o}"));
    }
    out.push('"');
    Ok(out)
}

impl<'a> Generator<'a> {
    fn fresh(&mut self) -> String {
        let id = self.next;
        self.next += 1;
        format!("rv_{id}")
    }

    fn expr(&mut self, expr: &Expr, env: &Env) -> Result<(String, Type), String> {
        Ok(match expr {
            Expr::Int(n, _) => {
                let code = if *n == i64::MIN {
                    "INT64_MIN".into()
                } else if *n < 0 {
                    format!("(-INT64_C({}))", -n)
                } else {
                    format!("INT64_C({n})")
                };
                (code, Type::Int)
            }
            Expr::Bool(b, _) => (b.to_string(), Type::Bool),
            Expr::Str(s, _) => (literal(s)?, Type::Str),
            Expr::Var(name, _) => env
                .get(name)
                .cloned()
                .ok_or_else(|| format!("C backend: unknown variable {name}"))?,
            Expr::Unary { op, expr, .. } => {
                let (value, ty) = self.expr(expr, env)?;
                match (op, ty) {
                    (UnOp::Neg, Type::Int) => (format!("rtr_sub(0, {value})"), Type::Int),
                    (UnOp::Not, Type::Bool) => (format!("(!({value}))"), Type::Bool),
                    _ => return Err("C backend does not support this unary operation".into()),
                }
            }
            Expr::Binary {
                op, left, right, ..
            } => {
                let (a, ta) = self.expr(left, env)?;
                let (b, tb) = self.expr(right, env)?;
                if ta != tb {
                    return Err("C backend: mixed operand types are unsupported".into());
                }
                let arithmetic = match op {
                    BinOp::Add => Some("rtr_add"),
                    BinOp::Sub => Some("rtr_sub"),
                    BinOp::Mul => Some("rtr_mul"),
                    BinOp::Div => Some("rtr_div"),
                    BinOp::Mod => Some("rtr_mod"),
                    BinOp::Shl => Some("rtr_shl"),
                    BinOp::Shr => Some("rtr_shr"),
                    _ => None,
                };
                if let Some(name) = arithmetic {
                    if ta != Type::Int {
                        return Err("C backend supports integer arithmetic only".into());
                    }
                    (format!("{name}({a}, {b})"), Type::Int)
                } else {
                    let symbol = match op {
                        BinOp::And => "&&",
                        BinOp::Or => "||",
                        _ => op.symbol(),
                    };
                    let code = if ta == Type::Str {
                        format!("(strcmp({a}, {b}) {symbol} 0)")
                    } else {
                        format!("(({a}) {symbol} ({b}))")
                    };
                    (code, Type::Bool)
                }
            }
            Expr::Call { name, args, .. } => {
                let values = args
                    .iter()
                    .map(|arg| self.expr(arg, env))
                    .collect::<Result<Vec<_>, _>>()?;
                match name.as_str() {
                    "len" if values.len() == 1 && values[0].1 == Type::Str => {
                        (format!("rtr_length({})", values[0].0), Type::Int)
                    }
                    "abs" if values.len() == 1 && values[0].1 == Type::Int => {
                        (format!("rtr_abs({})", values[0].0), Type::Int)
                    }
                    "to_int" if values.len() == 1 && values[0].1 == Type::Int => values[0].clone(),
                    _ => {
                        if name == "main" {
                            return Err("C backend does not support calling main".into());
                        }
                        let (id, function) = self
                            .functions
                            .get(name.as_str())
                            .ok_or_else(|| format!("C backend does not support call to {name}"))?;
                        let args = values
                            .iter()
                            .map(|v| v.0.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        (
                            format!("rf_{id}({args})"),
                            function.ret.clone().unwrap_or(Type::Unit),
                        )
                    }
                }
            }
            _ => return Err("C backend does not support this expression".into()),
        })
    }

    fn block(&mut self, body: &[Stmt], env: &mut Env, out: &mut String) -> Result<(), String> {
        for stmt in body {
            match stmt {
                Stmt::Let { name, ty, init, .. } => {
                    let (value, inferred) = self.expr(init, env)?;
                    let ty = ty.clone().unwrap_or(inferred);
                    if ty == Type::Unit {
                        return Err("C backend cannot store Unit".into());
                    }
                    let variable = self.fresh();
                    out.push_str(&format!("{} {variable} = {value};\n", c_type(&ty)?));
                    env.insert(name.clone(), (variable, ty));
                }
                Stmt::Assign {
                    target: LValue::Var { name },
                    op,
                    value,
                    ..
                } => {
                    let (variable, ty) = env
                        .get(name)
                        .cloned()
                        .ok_or_else(|| format!("C backend: unknown variable {name}"))?;
                    let (value, _) = self.expr(value, env)?;
                    let value = match op {
                        AssignOp::Set => value,
                        _ if ty != Type::Int => {
                            return Err(
                                "C backend supports integer compound assignments only".into()
                            )
                        }
                        AssignOp::Add => format!("rtr_add({variable}, {value})"),
                        AssignOp::Sub => format!("rtr_sub({variable}, {value})"),
                        AssignOp::Mul => format!("rtr_mul({variable}, {value})"),
                        AssignOp::Div => format!("rtr_div({variable}, {value})"),
                        AssignOp::Mod => format!("rtr_mod({variable}, {value})"),
                        AssignOp::BitAnd => format!("(({variable}) & ({value}))"),
                        AssignOp::BitOr => format!("(({variable}) | ({value}))"),
                        AssignOp::BitXor => format!("(({variable}) ^ ({value}))"),
                        AssignOp::Shl => format!("rtr_shl({variable}, {value})"),
                        AssignOp::Shr => format!("rtr_shr({variable}, {value})"),
                    };
                    out.push_str(&format!("{variable} = {value};\n"));
                }
                Stmt::Expr(Expr::Call { name, args, .. }) if name == "print" => {
                    if !self.in_main {
                        return Err("C backend currently supports print only in main".into());
                    }
                    for (i, arg) in args.iter().enumerate() {
                        let (value, ty) = self.expr(arg, env)?;
                        let printer = match ty {
                            Type::Int => "rtr_print_int",
                            Type::Bool => "rtr_print_bool",
                            Type::Str => "rtr_print_str",
                            _ => return Err("C backend cannot print this type".into()),
                        };
                        if i != 0 {
                            out.push_str("fputc(' ', stdout);\n");
                        }
                        out.push_str(&format!("{printer}({value});\n"));
                    }
                    out.push_str("fputc('\\n', stdout);\n");
                }
                Stmt::Expr(Expr::Call { name, args, .. })
                    if name == "assert" && args.len() == 1 =>
                {
                    let (condition, _) = self.expr(&args[0], env)?;
                    out.push_str(&format!(
                        "if (!({condition})) rtr_fail(\"Assertion failed\");\n"
                    ));
                }
                Stmt::Expr(Expr::Call { name, args, .. }) if name == "panic" && args.len() == 1 => {
                    let (message, _) = self.expr(&args[0], env)?;
                    out.push_str(&format!("rtr_fail({message});\n"));
                }
                Stmt::Expr(expr) => {
                    let (value, _) = self.expr(expr, env)?;
                    out.push_str(&format!("(void)({value});\n"));
                }
                Stmt::Return { value, .. } => {
                    let value = value.as_ref().map(|e| self.expr(e, env)).transpose()?;
                    match value {
                        Some((v, _)) => out.push_str(&format!("return {v};\n")),
                        None => out.push_str("return;\n"),
                    }
                }
                Stmt::If {
                    cond,
                    then_body,
                    elifs,
                    else_body,
                    ..
                } => {
                    let (cond, _) = self.expr(cond, env)?;
                    out.push_str(&format!("if ({cond}) {{\n"));
                    self.block(then_body, &mut env.clone(), out)?;
                    for (cond, body) in elifs {
                        let (cond, _) = self.expr(cond, env)?;
                        out.push_str(&format!("}} else if ({cond}) {{\n"));
                        self.block(body, &mut env.clone(), out)?;
                    }
                    if let Some(body) = else_body {
                        out.push_str("} else {\n");
                        self.block(body, &mut env.clone(), out)?;
                    }
                    out.push_str("}\n");
                }
                Stmt::While { cond, body, .. } => {
                    let (cond, _) = self.expr(cond, env)?;
                    out.push_str(&format!("while ({cond}) {{\n"));
                    self.block(body, &mut env.clone(), out)?;
                    out.push_str("}\n");
                }
                Stmt::For {
                    var,
                    start,
                    end,
                    body,
                    ..
                } => {
                    let (start, _) = self.expr(start, env)?;
                    let (end, _) = self.expr(end, env)?;
                    let limit = self.fresh();
                    let index = self.fresh();
                    out.push_str(&format!("{{ int64_t {index} = {start}; int64_t {limit} = {end};\nfor (; {index} < {limit}; ++{index}) {{\n"));
                    let mut inner = env.clone();
                    inner.insert(var.clone(), (index, Type::Int));
                    self.block(body, &mut inner, out)?;
                    out.push_str("} }\n");
                }
                Stmt::Break { .. } => out.push_str("break;\n"),
                Stmt::Continue { .. } => out.push_str("continue;\n"),
                Stmt::Pass { .. } => out.push_str(";\n"),
                _ => return Err("C backend does not support this statement".into()),
            }
        }
        Ok(())
    }
}

pub fn generate(program: &Program) -> Result<String, String> {
    if !program.structs.is_empty() || !program.enums.is_empty() {
        return Err("C backend does not support structs or enums yet".into());
    }
    let mut generator = Generator {
        functions: program
            .fns
            .iter()
            .enumerate()
            .map(|(id, f)| (f.name.as_str(), (id, f)))
            .collect(),
        next: 0,
        in_main: false,
    };
    let mut out = String::from("/* Generated by Rutter. C11 backend. */\n");
    out.push_str(HEADER);
    out.push_str(&RUNTIME.replace("#include \"rutter_runtime.h\"", ""));
    out.push_str("\n#include <string.h>\n");
    for (id, f) in program.fns.iter().enumerate() {
        if f.external.is_some() || !f.type_params.is_empty() {
            return Err(format!(
                "C backend does not support external or generic function {}",
                f.name
            ));
        }
        let ret = c_type(f.ret.as_ref().unwrap_or(&Type::Unit))?;
        let params = f
            .params
            .iter()
            .map(|p| {
                if p.ty == Type::Unit {
                    return Err("Unit parameter is unsupported".into());
                }
                c_type(&p.ty)
            })
            .collect::<Result<Vec<_>, String>>()?;
        out.push_str(&format!(
            "{ret} rf_{id}({});\n",
            if params.is_empty() {
                "void".into()
            } else {
                params.join(", ")
            }
        ));
    }
    for (id, f) in program.fns.iter().enumerate() {
        generator.in_main = f.name == "main";
        let mut env = Env::new();
        let mut params = Vec::new();
        for p in &f.params {
            let variable = generator.fresh();
            params.push(format!("{} {variable}", c_type(&p.ty)?));
            env.insert(p.name.clone(), (variable, p.ty.clone()));
        }
        let ret = c_type(f.ret.as_ref().unwrap_or(&Type::Unit))?;
        out.push_str(&format!(
            "{ret} rf_{id}({}) {{\n",
            if params.is_empty() {
                "void".into()
            } else {
                params.join(", ")
            }
        ));
        generator.block(&f.body, &mut env, &mut out)?;
        out.push_str("}\n");
    }
    let (main, _) = generator
        .functions
        .get("main")
        .ok_or("Missing main function")?;
    out.push_str(&format!("int main(void) {{ rf_{main}(); return 0; }}\n"));
    Ok(out)
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn build(
    program: &Program,
    source: &str,
    output: Option<&str>,
    emit_only: bool,
) -> Result<PathBuf, String> {
    let code = generate(program)?;
    let output = output.map(PathBuf::from).unwrap_or_else(|| {
        Path::new(source).with_extension(if emit_only {
            "c"
        } else {
            std::env::consts::EXE_EXTENSION
        })
    });
    if output.exists() {
        return Err(format!("Output already exists: {}", output.display()));
    }
    if emit_only {
        std::fs::write(&output, code).map_err(|e| e.to_string())?;
        return Ok(output);
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rutter-c-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let temp = TempDir(dir);
    let file = temp.0.join("program.c");
    std::fs::write(&file, code).map_err(|e| e.to_string())?;
    let absolute = if output.is_absolute() {
        output.clone()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(&output)
    };
    let candidates = if let Some(cc) = std::env::var_os("CC") {
        vec![cc]
    } else {
        ["cc", "clang", "gcc", "cl"]
            .into_iter()
            .map(Into::into)
            .collect()
    };
    for compiler in candidates {
        let name = Path::new(&compiler)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let mut command = Command::new(&compiler);
        command.current_dir(&temp.0);
        if name.eq_ignore_ascii_case("cl") {
            command
                .arg("/nologo")
                .arg("/std:c11")
                .arg("/O2")
                .arg(&file)
                .arg(format!("/Fe:{}", absolute.display()));
        } else {
            command
                .arg("-std=c11")
                .arg("-O2")
                .arg(&file)
                .arg("-o")
                .arg(&absolute);
        }
        match command.output() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Could not start C compiler: {e}")),
            Ok(result) if result.status.success() => return Ok(output),
            Ok(result) => {
                return Err(format!(
                    "C compiler failed:\n{}{}",
                    String::from_utf8_lossy(&result.stdout),
                    String::from_utf8_lossy(&result.stderr)
                ))
            }
        }
    }
    Err("No C compiler found. Set CC to a C11 compiler or use a developer command prompt.".into())
}
