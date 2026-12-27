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
    generate_impl(program, false)
}

pub fn generate_library(program: &Program) -> Result<String, String> {
    generate_impl(program, true)
}

fn generate_impl(program: &Program, library: bool) -> Result<String, String> {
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
    if library {
        let mut exports = 0;
        out.push_str(
            "#ifdef _WIN32\n#define RTR_EXPORT __declspec(dllexport)\n#else\n#define RTR_EXPORT __attribute__((visibility(\"default\")))\n#endif\n",
        );
        for (id, f) in program.fns.iter().enumerate() {
            if f.name == "main" || f.params.iter().any(|p| p.name == "self") {
                continue;
            }
            let ret = f.ret.as_ref().unwrap_or(&Type::Unit);
            if c_type(ret).is_err() {
                continue;
            }
            if f.params
                .iter()
                .any(|p| p.ty == Type::Unit || c_type(&p.ty).is_err())
            {
                continue;
            }
            let abi_type = |t: &Type| -> &'static str {
                match t {
                    Type::Int => "int64_t",
                    Type::Bool => "uint8_t",
                    Type::Str => "const char *",
                    _ => "int64_t",
                }
            };
            let params = f
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| format!("{} a{}", abi_type(&p.ty), i))
                .collect::<Vec<_>>()
                .join(", ");
            let args = f
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if p.ty == Type::Bool {
                        format!("a{} != 0", i)
                    } else {
                        format!("a{}", i)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let call = format!("rf_{id}({args})");
            let ret_abi = match ret {
                Type::Int => "int64_t",
                Type::Bool => "uint8_t",
                Type::Str => "const char *",
                _ => "void",
            };
            let body = match ret {
                Type::Unit => format!("{call};"),
                Type::Bool => format!("return {call} ? 1 : 0;"),
                _ => format!("return {call};"),
            };
            out.push_str(&format!(
                "RTR_EXPORT {ret_abi} rutter_{}({}) {{ {body} }}\n",
                f.name,
                if params.is_empty() {
                    "void".into()
                } else {
                    params
                }
            ));
            exports += 1;
        }
        if exports == 0 {
            return Err(
                "disari aktarilabilir Int, Float, Bool veya Unit imzali Function not found".into(),
            );
        }
        return Ok(out);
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

fn find_vcvars() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RUTTER_VCVARS") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = Vec::new();
    if let Some(pf) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(pf)
                .join("Microsoft Visual Studio")
                .join("Installer")
                .join("vswhere.exe"),
        );
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.push(
            PathBuf::from(pf)
                .join("Microsoft Visual Studio")
                .join("Installer")
                .join("vswhere.exe"),
        );
    }
    for vswhere in candidates {
        if !vswhere.is_file() {
            continue;
        }
        let output = Command::new(&vswhere)
            .args([
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property",
                "installationPath",
            ])
            .output()
            .ok()?;
        let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if root.is_empty() {
            continue;
        }
        let vcvars = Path::new(&root)
            .join("VC")
            .join("Auxiliary")
            .join("Build")
            .join("vcvars64.bat");
        if vcvars.is_file() {
            return Some(vcvars);
        }
    }
    None
}

fn msvc_compile(file: &Path, absolute: &Path, library: bool) -> Result<(), String> {
    let vcvars = find_vcvars().ok_or(
        "No C compiler found. Set CC to a C11 compiler or use a developer command prompt.",
    )?;
    let shared = if library { "/LD " } else { "" };
    let script = format!(
        "call \"{}\" >nul && cl /nologo /std:c11 /O2 {} \"{}\" /Fe:\"{}\"",
        vcvars.display(),
        shared,
        file.display(),
        absolute.display()
    );
    #[cfg(windows)]
    let result = {
        use std::os::windows::process::CommandExt;
        Command::new("cmd")
            .arg("/C")
            .raw_arg(&script)
            .current_dir(file.parent().unwrap_or_else(|| Path::new(".")))
            .output()
    };
    #[cfg(not(windows))]
    let result = Command::new("cmd")
        .arg("/C")
        .arg(&script)
        .current_dir(file.parent().unwrap_or_else(|| Path::new(".")))
        .output();
    let result = result.map_err(|e| format!("Could not start MSVC: {e}"))?;
    if result.status.success() {
        Ok(())
    } else {
        Err(format!(
            "C compiler failed:\n{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        ))
    }
}

fn compile_c(file: &Path, absolute: &Path, library: bool) -> Result<(), String> {
    let temp_dir = file.parent().unwrap_or_else(|| Path::new("."));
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
        command.current_dir(temp_dir);
        if name.eq_ignore_ascii_case("cl") {
            command.arg("/nologo").arg("/std:c11").arg("/O2");
            if library {
                command.arg("/LD");
            }
            command.arg(file).arg(format!("/Fe:{}", absolute.display()));
        } else {
            command.arg("-std=c11").arg("-O2");
            if library {
                command.arg("-shared").arg("-fPIC");
            }
            command.arg(file).arg("-o").arg(absolute);
        }
        match command.output() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Could not start C compiler: {e}")),
            Ok(result) if result.status.success() => return Ok(()),
            Ok(result) => {
                return Err(format!(
                    "C compiler failed:\n{}{}",
                    String::from_utf8_lossy(&result.stdout),
                    String::from_utf8_lossy(&result.stderr)
                ))
            }
        }
    }
    msvc_compile(file, absolute, library)
}

fn temp_c_file(code: &str) -> Result<(TempDir, PathBuf), String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rutter-c-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let temp = TempDir(dir);
    let file = temp.0.join("program.c");
    std::fs::write(&file, code).map_err(|e| e.to_string())?;
    Ok((temp, file))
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
    let (_temp, file) = temp_c_file(&code)?;
    let absolute = if output.is_absolute() {
        output.clone()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(&output)
    };
    compile_c(&file, &absolute, false)?;
    Ok(output)
}

pub fn build_library(
    program: &Program,
    source: &str,
    output: Option<&str>,
) -> Result<PathBuf, String> {
    let code = generate_library(program)?;
    let output = output.map(PathBuf::from).unwrap_or_else(|| {
        let stem = Path::new(source)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        Path::new(source).with_file_name(format!(
            "{}{}{}",
            std::env::consts::DLL_PREFIX,
            stem,
            std::env::consts::DLL_SUFFIX
        ))
    });
    if output.exists() {
        return Err(format!("Output already exists: {}", output.display()));
    }
    let (_temp, file) = temp_c_file(&code)?;
    let absolute = if output.is_absolute() {
        output.clone()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(&output)
    };
    compile_c(&file, &absolute, true)?;
    Ok(output)
}
