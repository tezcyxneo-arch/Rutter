//! Native backend. Rust performs machine-code generation.
use crate::ast::*;
use std::collections::HashSet;
use std::fs;

struct Context {
    enums: HashSet<String>,
    enum_names: Vec<String>,
}
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const RUNTIME: &str = r#"
#![allow(unused, unused_mut, unreachable_code)]
trait Show { fn show(&self) -> String; fn show_nested(&self) -> String { self.show() } }
impl Show for i64 { fn show(&self) -> String { self.to_string() } }
impl Show for f64 { fn show(&self) -> String { format!("{:?}", self) } }
impl Show for bool { fn show(&self) -> String { self.to_string() } }
impl Show for String { fn show(&self) -> String { self.clone() } fn show_nested(&self) -> String { format!("{:?}", self) } }
impl Show for () { fn show(&self) -> String { "()".into() } }
impl<T: Show> Show for Vec<T> { fn show(&self) -> String {
    format!("[{}]", self.iter().map(|v| v.show_nested()).collect::<Vec<_>>().join(", "))
} }
trait Length { fn length(&self) -> i64; }
impl Length for String { fn length(&self) -> i64 { self.chars().count() as i64 } }
impl<T> Length for Vec<T> { fn length(&self) -> i64 { self.len() as i64 } }
trait ToInt { fn convert(self) -> i64; }
impl ToInt for i64 { fn convert(self) -> i64 { self } }
impl ToInt for f64 { fn convert(self) -> i64 {
    assert!(self.is_finite() && self >= i64::MIN as f64 && self < -(i64::MIN as f64), "Int conversion out of range");
    self as i64
} }
impl ToInt for String { fn convert(self) -> i64 { self.parse().expect("Invalid Int") } }
trait ToFloat { fn convert_float(self) -> f64; }
impl ToFloat for i64 { fn convert_float(self) -> f64 { self as f64 } }
impl ToFloat for f64 { fn convert_float(self) -> f64 { self } }
impl ToFloat for String { fn convert_float(self) -> f64 { self.parse().expect("Invalid Float") } }
trait Absolute { fn absolute(self) -> Self; }
impl Absolute for i64 { fn absolute(self) -> Self { self.checked_abs().expect("Integer overflow") } }
impl Absolute for f64 { fn absolute(self) -> Self { self.abs() } }

trait RtMin { fn rt_min(self, other: Self) -> Self; }
impl RtMin for i64 { fn rt_min(self, other: Self) -> Self { self.min(other) } }
impl RtMin for f64 { fn rt_min(self, other: Self) -> Self { self.min(other) } }
trait RtMax { fn rt_max(self, other: Self) -> Self; }
impl RtMax for i64 { fn rt_max(self, other: Self) -> Self { self.max(other) } }
impl RtMax for f64 { fn rt_max(self, other: Self) -> Self { self.max(other) } }
trait RAdd { fn radd(self, rhs: Self) -> Self; }
impl RAdd for i64 { fn radd(self, rhs: Self) -> Self { self + rhs } }
impl RAdd for f64 { fn radd(self, rhs: Self) -> Self { self + rhs } }
impl RAdd for String { fn radd(mut self, rhs: Self) -> Self { self.push_str(&rhs); self } }
"#;

const FFI_RUNTIME: &str = r#"
fn python_call(module: &str, symbol: &str, args: &str) -> String {
    let script = "import sys,json,importlib,contextlib\nwith contextlib.redirect_stdout(sys.stderr):\n m=importlib.import_module(sys.argv[1]); r=getattr(m,sys.argv[2])(*json.loads(sys.argv[3]))\nprint(json.dumps(r))";
    let executable = std::env::var("RUTTER_PYTHON").unwrap_or_else(|_| if cfg!(windows) { "python".into() } else { "python3".into() });
    let output = std::process::Command::new(executable).args(["-c", script, module, symbol, args])
        .output().expect("Could not start Python");
    assert!(output.status.success(), "Python call failed: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).expect("Invalid Python response").trim().to_string()
}
#[cfg(windows)]
fn load_symbol(library: &str, symbol: &str) -> usize {
    use std::ffi::{c_void, CString};
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const i8) -> *mut c_void;
    }
    let path: Vec<u16> = library.encode_utf16().chain(Some(0)).collect();
    let symbol = CString::new(symbol).expect("Invalid symbol");
    unsafe {
        let handle = LoadLibraryW(path.as_ptr());
        assert!(!handle.is_null(), "Could not load library: {}", library);
        let address = GetProcAddress(handle, symbol.as_ptr());
        assert!(!address.is_null(), "Symbol not found: {:?}", symbol);
        address as usize
    }
}
#[cfg(unix)]
fn load_symbol(library: &str, symbol: &str) -> usize {
    use std::ffi::{c_void, CString};
    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    extern "C" {
        fn dlopen(name: *const i8, flags: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const i8) -> *mut c_void;
    }
    let path = CString::new(library).expect("Invalid library path");
    let symbol = CString::new(symbol).expect("Invalid symbol");
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null(), "Could not load library: {}", library);
        let address = dlsym(handle, symbol.as_ptr());
        assert!(!address.is_null(), "Symbol not found: {:?}", symbol);
        address as usize
    }
}
"#;

fn ty(t: &Type) -> Result<String, String> {
    match t {
        Type::Int => Ok("i64".into()),
        Type::Float => Ok("f64".into()),
        Type::Bool => Ok("bool".into()),
        Type::Str => Ok("String".into()),
        Type::Unit => Ok("()".into()),
        Type::Named(n) => {
            if crate::check::ProgramInfo::is_map_name(n) {
                let (k, v) = crate::check::ProgramInfo::map_args(n)
                    .ok_or_else(|| format!("Invalid HashMap type: {}", n))?;
                return Ok(format!(
                    "std::collections::HashMap<{}, {}>",
                    ty(&k)?,
                    ty(&v)?
                ));
            }
            Ok(format!("t_{}", n))
        }
        Type::List(inner) => Ok(format!("Vec<{}>", ty(inner)?)),
        Type::Boxed(inner) => Ok(format!("Box<{}>", ty(inner)?)),
        Type::Tuple(items) => {
            let mut out = Vec::new();
            for it in items {
                out.push(ty(it)?);
            }
            Ok(format!("({})", out.join(", ")))
        }
        Type::Ref(inner) => Ok(format!("&{}", ty(inner)?)),
        Type::RefMut(inner) => Ok(format!("&mut {}", ty(inner)?)),
        Type::Func(params, ret) => {
            let ps: Result<Vec<String>, String> = params.iter().map(ty).collect();
            Ok(format!("fn({}) -> {}", ps?.join(", "), ty(ret)?))
        }
    }
}

// Read a variable in place when the operation only needs to borrow it.
fn read_expr(ctx: &Context, e: &Expr) -> Result<String, String> {
    match e {
        Expr::Var(n, _) => Ok(format!("v_{}", n)),
        _ => expr(ctx, e),
    }
}

// Build a variable or struct-field place expression without cloning.
fn place_expr_opt(e: &Expr) -> Option<String> {
    match e {
        Expr::Var(n, _) => Some(format!("v_{}", n)),
        Expr::Dot {
            target,
            name,
            args: None,
            ..
        } => {
            if name.chars().all(|c| c.is_ascii_digit()) {
                Some(format!("{}.{}", place_expr_opt(target)?, name))
            } else {
                Some(format!("{}.f_{}", place_expr_opt(target)?, name))
            }
        }
        _ => None,
    }
}

fn place_expr(e: &Expr) -> Result<String, String> {
    place_expr_opt(e)
        .ok_or_else(|| "Borrowing or list mutation requires a variable or struct field".into())
}

// Mutating list builtins accept a mutable place or an explicit `&mut place`.
fn mutable_list_place(arg: &Expr) -> Result<String, String> {
    match arg {
        Expr::Ref {
            mutable, target, ..
        } => {
            if *mutable {
                place_expr(target)
            } else {
                Err("List mutation requires a mutable borrow (`&mut`)".into())
            }
        }
        other => place_expr(other),
    }
}

// Borrow an argument for a read-only operation, keeping variables in place.
fn borrow_expr(ctx: &Context, e: &Expr) -> Result<String, String> {
    match e {
        Expr::Var(n, _) => Ok(format!("&v_{}", n)),
        _ => Ok(format!("&({})", expr(ctx, e)?)),
    }
}

fn expr(ctx: &Context, e: &Expr) -> Result<String, String> {
    Ok(match e {
        Expr::Int(n, _) => format!("({}i64)", n),
        Expr::Float(n, _) => format!("({:?}f64)", n),
        Expr::Bool(b, _) => b.to_string(),
        Expr::Str(s, _) => format!("String::from({:?})", s),
        Expr::Var(n, _) => format!("v_{}.clone()", n),
        Expr::TupleLit { items, .. } => {
            let mut out = Vec::new();
            for it in items { out.push(expr(ctx, it)?); }
            if out.len() == 1 { format!("({},)", out[0]) } else { format!("({})", out.join(", ")) }
        }
        Expr::Ref {
            mutable, target, ..
        } => format!(
            "&{}{}",
            if *mutable { "mut " } else { "" },
            place_expr(target)?
        ),
        Expr::StructLit { name, fields, .. } => format!(
            "t_{} {{ {} }}",
            name,
            fields
                .iter()
                .map(|(n, e, _)| Ok(format!("f_{}: {}", n, expr(ctx, e)?)))
                .collect::<Result<Vec<_>, String>>()?
                .join(", ")
        ),
        Expr::Dot {
            target, name, args, ..
        } => {
            if let Expr::Var(en, _) = &**target {
                if ctx.enums.contains(en) {
                    let values = args
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .map(|e| expr(ctx, e))
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(if values.is_empty() {
                        format!("t_{}::v_{}", en, name)
                    } else {
                        format!("t_{}::v_{}({})", en, name, values.join(","))
                    });
                }
            }
            if let Some(args) = args {
                format!(
                    "({}).m_{}({})",
                    read_expr(ctx, target)?,
                    name,
                    args.iter()
                        .map(|e| expr(ctx, e))
                        .collect::<Result<Vec<_>, _>>()?
                        .join(",")
                )
            } else if name.chars().all(|c| c.is_ascii_digit()) {
                format!("({}).{}.clone()", read_expr(ctx, target)?, name)
            } else {
                format!("({}).f_{}.clone()", read_expr(ctx, target)?, name)
            }
        }
        Expr::List(items, _) => format!(
            "vec![{}]",
            items
                .iter()
                .map(|e| expr(ctx, e))
                .collect::<Result<Vec<_>, _>>()?
                .join(",")
        ),
        Expr::Index { target, index, .. } => format!(
            "({})[usize::try_from({}).expect(\"negatif indeks\")].clone()",
            read_expr(ctx, target)?,
            expr(ctx, index)?
        ),
        Expr::Try { expr: inner, .. } => format!(
            "{{ let __rt_tv = {}; match __rt_tv.__rt_unwrap() {{ Ok(__rt_v) => __rt_v, Err(__rt_e) => return __rt_e }} }}",
            expr(ctx, inner)?
        ),
        Expr::Lambda { .. } => return Err("Lambda/closure is not supported by the native backend yet".into()),
        Expr::Unary {
            op, expr: inner, ..
        } => {
            let op = match op {
                UnOp::Neg => "-",
                UnOp::Not => "!",
            };
            format!("({}({}))", op, expr(ctx, inner)?)
        }
        Expr::Binary {
            op, left, right, ..
        } => {
            let (l, r) = if matches!(
                op,
                BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
            ) {
                (read_expr(ctx, left)?, read_expr(ctx, right)?)
            } else {
                (expr(ctx, left)?, expr(ctx, right)?)
            };
            match op {
                BinOp::Add => format!("({}).radd({})", l, r),
                _ => {
                    let op = match op {
                        BinOp::And => "&&",
                        BinOp::Or => "||",
                        _ => op.symbol(),
                    };
                    format!("(({}) {} ({}))", l, op, r)
                }
            }
        }
        Expr::Call { name, args, .. } => {
            match name.as_str() {
                "push" => {
                    if args.len() != 2 {
                        return Err("push expects 2 arguments".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    return Ok(format!("{}.push({})", place, expr(ctx, &args[1])?));
                }
                "pop" => {
                    if args.len() != 1 {
                        return Err("pop expects 1 argument".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    return Ok(format!(
                        "{}.pop().expect(\"pop from an empty list\")",
                        place
                    ));
                }
                "list_insert" => {
                    if args.len() != 3 {
                        return Err("list_insert expects 3 arguments".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    let index = expr(ctx, &args[1])?;
                    let value = expr(ctx, &args[2])?;
                    return Ok(format!(
                        "{{ let __idx: i64 = {}; let __val = {}; let __len = {}.len() as i64; if __idx < 0 || __idx > __len {{ panic!(\"List index out of bounds: insert index {{}}, length {{}}\", __idx, __len); }} {}.insert(__idx as usize, __val); }}",
                        index, value, place, place
                    ));
                }
                "list_remove" => {
                    if args.len() != 2 {
                        return Err("list_remove expects 2 arguments".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    let index = expr(ctx, &args[1])?;
                    return Ok(format!(
                        "{{ let __idx: i64 = {}; let __len = {}.len() as i64; if __idx < 0 || __idx >= __len {{ panic!(\"List index out of bounds: index {{}}, length {{}}\", __idx, __len); }} {}.remove(__idx as usize) }}",
                        index, place, place
                    ));
                }
                "list_reverse" => {
                    if args.len() != 1 {
                        return Err("list_reverse expects 1 argument".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    return Ok(format!("{{ {}.reverse(); }}", place));
                }
                "list_clear" => {
                    if args.len() != 1 {
                        return Err("list_clear expects 1 argument".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    return Ok(format!("{{ {}.clear(); }}", place));
                }
                "list_swap" => {
                    if args.len() != 3 {
                        return Err("list_swap expects 3 arguments".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    let i = expr(ctx, &args[1])?;
                    let j = expr(ctx, &args[2])?;
                    return Ok(format!(
                        "{{ let __i: i64 = {}; let __j: i64 = {}; let __len = {}.len() as i64; if __i < 0 || __i >= __len {{ panic!(\"List index out of bounds: index {{}}, length {{}}\", __i, __len); }} if __j < 0 || __j >= __len {{ panic!(\"List index out of bounds: index {{}}, length {{}}\", __j, __len); }} {}.swap(__i as usize, __j as usize); }}",
                        i, j, place, place
                    ));
                }
                "list_extend" => {
                    if args.len() != 2 {
                        return Err("list_extend expects 2 arguments".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    let other = borrow_expr(ctx, &args[1])?;
                    return Ok(format!(
                        "{{ let __rutter_extend: Vec<_> = ({}).iter().cloned().collect(); {}.extend(__rutter_extend); }}",
                        other, place
                    ));
                }
                "list_slice" => {
                    if args.len() != 3 {
                        return Err("list_slice expects 3 arguments".into());
                    }
                    let start = expr(ctx, &args[1])?;
                    let end = expr(ctx, &args[2])?;
                    let prelude = match place_expr_opt(&args[0]) {
                        Some(place) => format!(
                            "let mut __a: i64 = {}; let mut __b: i64 = {}; let __src = &{}; ",
                            start, end, place
                        ),
                        None => {
                            let source = expr(ctx, &args[0])?;
                            format!(
                                "let __src_owned = {}; let mut __a: i64 = {}; let mut __b: i64 = {}; let __src = &__src_owned; ",
                                source, start, end
                            )
                        }
                    };
                    return Ok(format!(
                        "{{ {}let __len = __src.len() as i64; if __a < 0 {{ __a = __len + __a; }} if __b < 0 {{ __b = __len + __b; }} if __a < 0 {{ __a = 0; }} if __b < 0 {{ __b = 0; }} if __a > __len {{ __a = __len; }} if __b > __len {{ __b = __len; }} if __b < __a {{ __b = __a; }} __src.iter().skip(__a as usize).take((__b - __a) as usize).cloned().collect::<Vec<_>>() }}",
                        prelude
                    ));
                }
                "list_contains" => {
                    if args.len() != 2 {
                        return Err("list_contains expects 2 arguments".into());
                    }
                    let needle = expr(ctx, &args[1])?;
                    let prelude = match place_expr_opt(&args[0]) {
                        Some(place) => {
                            format!("let __needle = {}; let __src = &{}; ", needle, place)
                        }
                        None => {
                            let source = expr(ctx, &args[0])?;
                            format!(
                                "let __src_owned = {}; let __needle = {}; let __src = &__src_owned; ",
                                source, needle
                            )
                        }
                    };
                    return Ok(format!(
                        "{{ {}__src.iter().any(|__item| __item == &__needle) }}",
                        prelude
                    ));
                }
                "list_index_of" => {
                    if args.len() != 2 {
                        return Err("list_index_of expects 2 arguments".into());
                    }
                    let needle = expr(ctx, &args[1])?;
                    let prelude = match place_expr_opt(&args[0]) {
                        Some(place) => {
                            format!("let __needle = {}; let __src = &{}; ", needle, place)
                        }
                        None => {
                            let source = expr(ctx, &args[0])?;
                            format!(
                                "let __src_owned = {}; let __needle = {}; let __src = &__src_owned; ",
                                source, needle
                            )
                        }
                    };
                    return Ok(format!(
                        "{{ {}let mut __found: i64 = -1; for (__i, __item) in __src.iter().enumerate() {{ if __item == &__needle {{ __found = __i as i64; break; }} }} __found }}",
                        prelude
                    ));
                }
                "clone" => {
                    if args.len() != 1 {
                        return Err("clone expects 1 argument".into());
                    }
                    let v = expr(ctx, &args[0])?;
                    return Ok(format!("({}).clone()", v));
                }
                "box_new" => {
                    if args.len() != 1 {
                        return Err("box_new expects 1 argument".into());
                    }
                    let v = expr(ctx, &args[0])?;
                    return Ok(format!("Box::new({})", v));
                }
                "unbox" => {
                    if args.len() != 1 {
                        return Err("unbox expects 1 argument".into());
                    }
                    let v = expr(ctx, &args[0])?;
                    return Ok(format!("*{}", v));
                }
                "map_new" => {
                    if !args.is_empty() {
                        return Err("map_new expects 0 arguments".into());
                    }
                    return Ok("std::collections::HashMap::new()".into());
                }
                "map_put" => {
                    if args.len() != 3 {
                        return Err("map_put expects 3 arguments".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    let k = expr(ctx, &args[1])?;
                    let v = expr(ctx, &args[2])?;
                    return Ok(format!("{{ {}.insert({}, {}); }}", place, k, v));
                }
                "map_get" => {
                    if args.len() != 2 {
                        return Err("map_get expects 2 arguments".into());
                    }
                    let m = borrow_expr(ctx, &args[0])?;
                    let k = expr(ctx, &args[1])?;
                    return Ok(format!("({}.get(&{}).expect(\"map_get: key not found\").clone())", m, k));
                }
                "map_has" => {
                    if args.len() != 2 {
                        return Err("map_has expects 2 arguments".into());
                    }
                    let m = borrow_expr(ctx, &args[0])?;
                    let k = expr(ctx, &args[1])?;
                    return Ok(format!("{}.contains_key(&{})", m, k));
                }
                "map_remove" => {
                    if args.len() != 2 {
                        return Err("map_remove expects 2 arguments".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    let k = expr(ctx, &args[1])?;
                    return Ok(format!("{{ {}.remove(&{}); }}", place, k));
                }
                "map_len" => {
                    if args.len() != 1 {
                        return Err("map_len expects 1 argument".into());
                    }
                    let m = read_expr(ctx, &args[0])?;
                    return Ok(format!("({}.len() as i64)", m));
                }
                "map_keys" => {
                    if args.len() != 1 {
                        return Err("map_keys expects 1 argument".into());
                    }
                    let m = read_expr(ctx, &args[0])?;
                    return Ok(format!("{}.keys().cloned().collect::<Vec<_>>()", m));
                }
                "map_values" => {
                    if args.len() != 1 {
                        return Err("map_values expects 1 argument".into());
                    }
                    let m = read_expr(ctx, &args[0])?;
                    return Ok(format!("{}.values().cloned().collect::<Vec<_>>()", m));
                }
                "map_clear" => {
                    if args.len() != 1 {
                        return Err("map_clear expects 1 argument".into());
                    }
                    let place = mutable_list_place(&args[0])?;
                    return Ok(format!("{{ {}.clear(); }}", place));
                }
                "map_get_or" => {
                    if args.len() != 3 {
                        return Err("map_get_or expects 3 arguments".into());
                    }
                    let m = read_expr(ctx, &args[0])?;
                    let k = expr(ctx, &args[1])?;
                    let d = expr(ctx, &args[2])?;
                    return Ok(format!(
                        "{{ let __k = {}; {}.get(&__k).cloned().unwrap_or({}) }}",
                        k, m, d
                    ));
                }
                "str_join" => {
                    if args.len() != 2 {
                        return Err("str_join expects 2 arguments".into());
                    }
                    let sep = expr(ctx, &args[1])?;
                    let prelude = match place_expr_opt(&args[0]) {
                        Some(place) => format!("let __sep = {}; let __src = &{}; ", sep, place),
                        None => {
                            let source = expr(ctx, &args[0])?;
                            format!(
                                "let __src_owned = {}; let __sep = {}; let __src = &__src_owned; ",
                                source, sep
                            )
                        }
                    };
                    return Ok(format!(
                        "{{ {}__src.iter().map(|__item: &String| __item.as_str()).collect::<Vec<_>>().join(__sep.as_str()) }}",
                        prelude
                    ));
                }
                _ => {}
            }
            let args: Vec<String> = if matches!(name.as_str(), "print" | "println" | "len" | "str")
            {
                args.iter()
                    .map(|e| read_expr(ctx, e))
                    .collect::<Result<_, _>>()?
            } else {
                args.iter()
                    .map(|e| expr(ctx, e))
                    .collect::<Result<_, _>>()?
            };
            match name.as_str() {
                "assert" => format!("{{ assert!({}); }}", args[0]),
                "read_text" => format!("std::fs::read_to_string({}).expect(\"Failed to read file\")", args[0]),
                "json_field" => format!("json_field(&({}), &({})).expect(\"JSON error\")", args[0], args[1]),
                "http_get" => format!("http_get(&({})).expect(\"HTTP error\")", args[0]),
                "write_text" => format!("{{ std::fs::write({}, {}).expect(\"Failed to write file\"); }}", args[0], args[1]),
                "unix_ms" => "i64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect(\"Clock error\").as_millis()).expect(\"Time out of range\")".into(),
                "print" | "println" => {
                    // Rust-style formatting when first arg is a string literal containing '{'
                    if !args.is_empty() && args[0].starts_with('"') && args[0].contains('{') {
                        let rest = args[1..]
                            .iter()
                            .map(|a| format!("({}).show()", a))
                            .collect::<Vec<_>>()
                            .join(", ");
                        if rest.is_empty() {
                            format!("{{ println!({}); }}", args[0])
                        } else {
                            format!("{{ println!({}, {}); }}", args[0], rest)
                        }
                    } else {
                        let parts = args
                            .iter()
                            .map(|a| format!("({}).show()", a))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("{{ println!(\"{{}}\", vec![{}].join(\" \")); }}", parts)
                    }
                }
                "str" => format!("({}).show()", args[0]),
                "len" => format!("({}).length()", args[0]),
                "to_int" => format!("({}).convert()", args[0]),
                "to_float" => format!("({}).convert_float()", args[0]),
                "abs" => format!("({}).absolute()", args[0]),
                "sqrt" => format!(
                    "{{ let x = {}; assert!(x >= 0.0, \"Invalid sqrt\"); x.sqrt() }}",
                    args[0]
                ),
                "floor" => format!("({} as f64).floor() as i64", args[0]),
                "ceil" => format!("({} as f64).ceil() as i64", args[0]),
                "round" => format!("({} as f64).round() as i64", args[0]),
                "pow" => format!("({} as f64).powf({} as f64)", args[0], args[1]),
                "min" => format!("({}).rt_min({})", args[0], args[1]),
                "max" => format!("({}).rt_max({})", args[0], args[1]),
                "relu" => format!("{{ let x: f64 = {}; if x < 0.0 {{ 0.0 }} else {{ x }} }}", args[0]),
                "sigmoid" => format!("{{ let x: f64 = {}; 1.0 / (1.0 + (-x).exp()) }}", args[0]),
                "tanh" => format!("{{ let x: f64 = {}; x.tanh() }}", args[0]),
                "dot" => format!(
                    "{{ let a: Vec<f64> = {}; let b: Vec<f64> = {}; assert!(a.len() == b.len(), \"dot expects lists of the same length\"); let mut total = 0.0f64; for i in 0..a.len() {{ total += a[i] * b[i]; }} total }}",
                    args[0], args[1]
                ),
                "argmax" => format!(
                    "{{ let xs: Vec<f64> = {}; assert!(!xs.is_empty(), \"argmax expects a non-empty list\"); let mut best_i: i64 = 0; let mut best_v = xs[0]; let mut i: i64 = 1; while (i as usize) < xs.len() {{ let v = xs[i as usize]; if v > best_v {{ best_v = v; best_i = i; }} i += 1; }} best_i }}",
                    args[0]
                ),
                "softmax" => format!(
                    "{{ let xs: Vec<f64> = {}; assert!(!xs.is_empty(), \"softmax expects a non-empty list\"); let mut max_v = xs[0]; for v in xs.iter().copied() {{ if v > max_v {{ max_v = v; }} }} let mut sum = 0.0f64; let mut exps: Vec<f64> = Vec::new(); for v in xs.iter().copied() {{ let e = (v - max_v).exp(); sum += e; exps.push(e); }} exps.into_iter().map(|e| e / sum).collect::<Vec<f64>>() }}",
                    args[0]
                ),
                "str_contains" => format!("({}).contains(&({}) as &str)", args[0], args[1]),
                "str_starts_with" => format!("({}).starts_with(&({}) as &str)", args[0], args[1]),
                "str_ends_with" => format!("({}).ends_with(&({}) as &str)", args[0], args[1]),
                "str_replace" => format!("({}).replace(&({}) as &str, &({}) as &str)", args[0], args[1], args[2]),
                "str_trim" => format!("({}).trim().to_string()", args[0]),
                "str_lower" => format!("({}).to_lowercase()", args[0]),
                "str_upper" => format!("({}).to_uppercase()", args[0]),
                "str_split" => format!("{{ let s: String = {}; let sep: String = {}; if sep.is_empty() {{ s.chars().map(|c| c.to_string()).collect::<Vec<String>>() }} else {{ s.split(&sep).map(|p| p.to_string()).collect::<Vec<String>>() }} }}", args[0], args[1]),
                "str_slice" => format!("{{ let s: String = {}; let mut a: i64 = {}; let mut b: i64 = {}; let chars: Vec<char> = s.chars().collect(); let len: i64 = chars.len() as i64; if a < 0 {{ a = len + a; }} if b < 0 {{ b = len + b; }} if a < 0 {{ a = 0; }} if b < 0 {{ b = 0; }} if a > len {{ a = len; }} if b > len {{ b = len; }} if b < a {{ b = a; }} chars[(a as usize)..(b as usize)].iter().collect::<String>() }}", args[0], args[1], args[2]),
                "str_repeat" => format!("{{ let n: i64 = {}; assert!(n >= 0, \"str_repeat expects a non-negative count\"); ({}).repeat(n as usize) }}", args[1], args[0]),
                "str_chars" => format!("({}).chars().map(|c| c.to_string()).collect::<Vec<String>>()", args[0]),
                "panic" => format!("panic!(\"{{}}\", {})", args[0]),
                _ => format!("f_{}({})", name, args.join(",")),
            }
        }
    })
}

fn stmts(ctx: &Context, body: &[Stmt], out: &mut String) -> Result<(), String> {
    for s in body {
        match s {
            Stmt::Let {
                name,
                ty: annotation,
                init,
                ..
            } => {
                let t = match annotation {
                    Some(t) => format!(": {}", ty(t)?),
                    None => String::new(),
                };
                let name = if name == "_" {
                    "_".to_string()
                } else {
                    format!("v_{}", name)
                };
                out.push_str(&format!("let mut {}{} = {};\n", name, t, expr(ctx, init)?));
            }
            Stmt::Assign {
                target: LValue::Var { name },
                op,
                value,
                ..
            } => {
                let value = expr(ctx, value)?;
                if *op == AssignOp::Add {
                    out.push_str(&format!(
                        "v_{} = v_{}.clone().radd({});\n",
                        name, name, value
                    ));
                } else {
                    let op = match op {
                        AssignOp::Set => "=",
                        AssignOp::Sub => "-=",
                        AssignOp::Mul => "*=",
                        AssignOp::Div => "/=",
                        AssignOp::Mod => "%=",
                        AssignOp::BitAnd => "&=",
                        AssignOp::BitOr => "|=",
                        AssignOp::BitXor => "^=",
                        AssignOp::Shl => "<<=",
                        AssignOp::Shr => ">>=",
                        AssignOp::Add => unreachable!(),
                    };
                    out.push_str(&format!("v_{} {} {};\n", name, op, value));
                }
            }
            Stmt::Assign {
                target: LValue::Field { name, fields },
                op,
                value,
                ..
            } => {
                let value = expr(ctx, value)?;
                let path = {
                    let mut p = format!("v_{}", name);
                    for f in fields {
                        p.push_str(&format!(".f_{}", f));
                    }
                    p
                };
                if *op == AssignOp::Add {
                    out.push_str(&format!("{path} = {path}.clone().radd({value});\n"));
                } else {
                    let op = match op {
                        AssignOp::Set => "=",
                        AssignOp::Sub => "-=",
                        AssignOp::Mul => "*=",
                        AssignOp::Div => "/=",
                        AssignOp::Mod => "%=",
                        AssignOp::BitAnd => "&=",
                        AssignOp::BitOr => "|=",
                        AssignOp::BitXor => "^=",
                        AssignOp::Shl => "<<=",
                        AssignOp::Shr => ">>=",
                        AssignOp::Add => unreachable!(),
                    };
                    out.push_str(&format!("{path} {op} {value};\n"));
                }
            }
            Stmt::Assign {
                target: LValue::Index { name, index },
                op,
                value,
                ..
            } => {
                out.push_str(&format!(
                    "{{ let idx = usize::try_from({}).expect(\"negatif indeks\"); let val = {}; ",
                    expr(ctx, index)?,
                    expr(ctx, value)?
                ));
                match op {
                    AssignOp::Set => out.push_str(&format!("v_{}[idx] = val;", name)),
                    AssignOp::Add => out.push_str(&format!(
                        "v_{}[idx] = v_{}[idx].clone().radd(val);",
                        name, name
                    )),
                    _ => {
                        let op = match op {
                            AssignOp::Sub => "-=",
                            AssignOp::Mul => "*=",
                            AssignOp::Div => "/=",
                            AssignOp::Mod => "%=",
                            AssignOp::BitAnd => "&=",
                            AssignOp::BitOr => "|=",
                            AssignOp::BitXor => "^=",
                            AssignOp::Shl => "<<=",
                            AssignOp::Shr => ">>=",
                            _ => unreachable!(),
                        };
                        out.push_str(&format!("v_{}[idx] {} val;", name, op));
                    }
                }
                out.push_str(" }\n");
            }
            Stmt::Expr(e) => out.push_str(&format!("{};\n", expr(ctx, e)?)),
            Stmt::If {
                cond,
                then_body,
                elifs,
                else_body,
                ..
            } => {
                out.push_str(&format!("if {} {{\n", expr(ctx, cond)?));
                stmts(ctx, then_body, out)?;
                out.push('}');
                for (cond, body) in elifs {
                    out.push_str(&format!(" else if {} {{\n", expr(ctx, cond)?));
                    stmts(ctx, body, out)?;
                    out.push('}');
                }
                if let Some(body) = else_body {
                    out.push_str(" else {\n");
                    stmts(ctx, body, out)?;
                    out.push('}');
                }
                out.push('\n');
            }
            Stmt::While { cond, body, .. } => {
                out.push_str(&format!("while {} {{\n", expr(ctx, cond)?));
                stmts(ctx, body, out)?;
                out.push_str("}\n");
            }
            Stmt::For {
                var,
                start,
                end,
                body,
                ..
            } => {
                out.push_str(&format!(
                    "for v_{} in ({})..({}) {{\n",
                    var,
                    expr(ctx, start)?,
                    expr(ctx, end)?
                ));
                stmts(ctx, body, out)?;
                out.push_str("}\n");
            }
            Stmt::ForIn {
                var, iter, body, ..
            } => {
                out.push_str(&format!(
                    "for v_{} in ({}).iter().cloned() {{\n",
                    var,
                    read_expr(ctx, iter)?
                ));
                stmts(ctx, body, out)?;
                out.push_str("}\n");
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let has_literal = arms
                    .iter()
                    .any(|a| matches!(a.pattern, Pattern::Literal(..)));
                if has_literal {
                    // Scalar match: emit an if/else chain so string scrutinees can be
                    // compared without needing type information in the Rust backend.
                    let tmp = format!(
                        "__rutter_match_{}_{}",
                        scrutinee.pos().line,
                        scrutinee.pos().col
                    );
                    out.push_str(&format!("{{ let {tmp} = {};\n", expr(ctx, scrutinee)?));
                    let mut first = true;
                    let mut closed = false;
                    for arm in arms {
                        if closed {
                            break;
                        }
                        match &arm.pattern {
                            Pattern::Literal(lit, _) => {
                                let lit = match lit {
                                    PatternLit::Int(v) => format!("{}i64", v),
                                    PatternLit::Float(v) => format!("{:?}f64", v),
                                    PatternLit::Bool(v) => v.to_string(),
                                    PatternLit::Str(v) => {
                                        format!("{:?}", v)
                                    }
                                };
                                if first {
                                    out.push_str(&format!("if {tmp} == {lit} {{\n"));
                                    first = false;
                                } else {
                                    out.push_str(&format!("else if {tmp} == {lit} {{\n"));
                                }
                                stmts(ctx, &arm.body, out)?;
                                out.push_str("}\n");
                            }
                            Pattern::Binding(name, _) => {
                                if first {
                                    out.push_str("if true {\n");
                                    first = false;
                                } else {
                                    out.push_str("else {\n");
                                }
                                out.push_str(&format!("let v_{name} = {tmp}.clone();\n"));
                                stmts(ctx, &arm.body, out)?;
                                out.push_str("}\n");
                                closed = true;
                            }
                            Pattern::Wildcard => {
                                if first {
                                    out.push_str("if true {\n");
                                    first = false;
                                } else {
                                    out.push_str("else {\n");
                                }
                                stmts(ctx, &arm.body, out)?;
                                out.push_str("}\n");
                                closed = true;
                            }
                            Pattern::Variant { .. } => {
                                return Err("Mixed enum and literal match arms".into())
                            }
                        }
                    }
                    if !closed {
                        out.push_str("else { unreachable!(); }\n");
                    }
                    out.push_str("}\n");
                } else {
                    out.push_str(&format!("match {} {{\n", expr(ctx, scrutinee)?));
                    for arm in arms {
                        let pattern = match &arm.pattern {
                            Pattern::Wildcard => "_".to_string(),
                            Pattern::Binding(name, _) => format!("v_{}", name),
                            Pattern::Literal(..) => {
                                return Err("Literal pattern in enum match".into())
                            }
                            Pattern::Variant {
                                enum_name,
                                variant,
                                bindings,
                                ..
                            } => {
                                let resolved_enum = if ctx.enums.contains(enum_name) {
                                    enum_name.clone()
                                } else if enum_name == "Option" {
                                    ctx.enum_names
                                        .iter()
                                        .find(|n| n.contains("Option"))
                                        .cloned()
                                        .unwrap_or_else(|| enum_name.clone())
                                } else if enum_name == "Result" {
                                    ctx.enum_names
                                        .iter()
                                        .find(|n| n.contains("Result"))
                                        .cloned()
                                        .unwrap_or_else(|| enum_name.clone())
                                } else {
                                    enum_name.clone()
                                };
                                let base = format!("t_{}::v_{}", resolved_enum, variant);
                                if bindings.is_empty() {
                                    base
                                } else {
                                    format!(
                                        "{}({})",
                                        base,
                                        bindings
                                            .iter()
                                            .map(|n| if n == "_" {
                                                "_".into()
                                            } else {
                                                format!("v_{}", n)
                                            })
                                            .collect::<Vec<_>>()
                                            .join(",")
                                    )
                                }
                            }
                        };
                        out.push_str(&format!("{} => {{\n", pattern));
                        stmts(ctx, &arm.body, out)?;
                        out.push_str("},\n");
                    }
                    out.push_str("}\n");
                }
            }
            Stmt::Return { value, .. } => {
                out.push_str(&format!(
                    "return {};\n",
                    match value {
                        Some(e) => expr(ctx, e)?,
                        None => "()".into(),
                    }
                ));
            }
            Stmt::Break { .. } => out.push_str("break;\n"),
            Stmt::Continue { .. } => out.push_str("continue;\n"),
            Stmt::Pass { .. } => (),
        }
    }
    Ok(())
}

fn generate(program: &Program) -> Result<String, String> {
    let ctx = &Context {
        enums: program.enums.iter().map(|e| e.name.clone()).collect(),
        enum_names: program.enums.iter().map(|e| e.name.clone()).collect(),
    };
    let mut out = RUNTIME.to_string();
    out.push_str(include_str!("json_runtime.rs"));
    out.push_str(include_str!("net_runtime.rs"));
    out.push('\n');
    if program.fns.iter().any(|f| f.external.is_some()) {
        out.push_str(FFI_RUNTIME);
    }
    for st in &program.structs {
        out.push_str(&format!(
            "#[derive(Clone, Debug, PartialEq, PartialOrd)] struct t_{} {{",
            st.name
        ));
        for field in &st.fields {
            out.push_str(&format!("f_{}: {},", field.name, ty(&field.ty)?));
        }
        out.push_str("}\n");
        out.push_str(&format!("impl Show for t_{} {{ fn show(&self) -> String {{ let mut parts: Vec<String> = Vec::new();", st.name));
        let mut fields: Vec<_> = st.fields.iter().collect();
        fields.sort_by(|a, b| a.name.cmp(&b.name));
        for field in fields {
            out.push_str(&format!(
                "parts.push(format!(\"{}: {{}}\", self.f_{}.show_nested()));",
                field.name, field.name
            ));
        }
        out.push_str("format!(\"{} {{ {} }}\", ");
        out.push_str(&format!("{:?}, parts.join(\", \")) }} }}\n", st.name));
    }
    for en in &program.enums {
        out.push_str(&format!(
            "#[derive(Clone, Debug, PartialEq, PartialOrd)] enum t_{} {{",
            en.name
        ));
        for v in &en.variants {
            if v.fields.is_empty() {
                out.push_str(&format!("v_{},", v.name));
            } else {
                let fields = v.fields.iter().map(ty).collect::<Result<Vec<_>, _>>()?;
                out.push_str(&format!("v_{}({}),", v.name, fields.join(",")));
            }
        }
        out.push_str("}\n");
        out.push_str(&format!(
            "impl Show for t_{} {{ fn show(&self) -> String {{ match self {{",
            en.name
        ));
        for v in &en.variants {
            if v.fields.is_empty() {
                out.push_str(&format!(
                    "Self::v_{} => String::from({:?}),",
                    v.name,
                    format!("{}.{}", en.name, v.name)
                ));
            } else {
                let names = (0..v.fields.len())
                    .map(|i| format!("a{}", i))
                    .collect::<Vec<_>>();
                let parts = names
                    .iter()
                    .map(|n| format!("{}.show_nested()", n))
                    .collect::<Vec<_>>()
                    .join(",");
                out.push_str(&format!(
                    "Self::v_{}({}) => format!(\"{}.{}({{}})\", vec![{}].join(\", \")),",
                    v.name,
                    names.join(","),
                    en.name,
                    v.name,
                    parts
                ));
            }
        }
        out.push_str("} } }\n");
        // ? operator support for Option/Result-like enums
        let vnames: Vec<&str> = en.variants.iter().map(|v| v.name.as_str()).collect();
        let is_option = vnames.contains(&"Some") && vnames.contains(&"None");
        let is_result = vnames.contains(&"Ok") && vnames.contains(&"Err");
        if is_option {
            let some = en.variants.iter().find(|v| v.name == "Some").unwrap();
            let ok_ty = if some.fields.is_empty() {
                "()".to_string()
            } else {
                ty(&some.fields[0])?
            };
            out.push_str(&format!(
                "impl t_{} {{ fn __rt_unwrap(self) -> Result<{}, t_{}> {{ match self {{ Self::v_Some(v) => Ok(v), Self::v_None => Err(Self::v_None) }} }} }}\n",
                en.name, ok_ty, en.name
            ));
        } else if is_result {
            let okv = en.variants.iter().find(|v| v.name == "Ok").unwrap();
            let errv = en.variants.iter().find(|v| v.name == "Err").unwrap();
            let ok_ty = if okv.fields.is_empty() {
                "()".to_string()
            } else {
                ty(&okv.fields[0])?
            };
            let _err_ty = if errv.fields.is_empty() {
                "()".to_string()
            } else {
                ty(&errv.fields[0])?
            };
            out.push_str(&format!(
                "impl t_{} {{ fn __rt_unwrap(self) -> Result<{}, t_{}> {{ match self {{ Self::v_Ok(v) => Ok(v), e @ Self::v_Err(_) => Err(e) }} }} }}\n",
                en.name, ok_ty, en.name
            ));
        }
    }
    for f in &program.fns {
        let params = f
            .params
            .iter()
            .map(|p| Ok(format!("mut v_{}: {}", p.name, ty(&p.ty)?)))
            .collect::<Result<Vec<_>, String>>()?;
        let ret = ty(f.ret.as_ref().unwrap_or(&Type::Unit))?;
        out.push_str(&format!(
            "fn f_{}({}) -> {} {{\n",
            f.name,
            params.join(","),
            ret
        ));
        if let Some(ext) = &f.external {
            if let Some(module) = ext.library.strip_prefix("python:") {
                let args = f
                    .params
                    .iter()
                    .map(|p| format!("format!(\"{{:?}}\", v_{})", p.name))
                    .collect::<Vec<_>>()
                    .join(",");
                out.push_str(&format!(
                    "let args: Vec<String> = vec![{}]; let response = python_call({:?}, {:?}, &format!(\"[{{}}]\", args.join(\",\")));\n",
                    args, module, f.name
                ));
                out.push_str(match f.ret.as_ref().unwrap_or(&Type::Unit) {
                    Type::Int => "response.parse::<i64>().expect(\"Invalid Python Int\")\n",
                    Type::Float => "response.parse::<f64>().expect(\"Invalid Python Float\")\n",
                    Type::Bool => "response.parse::<bool>().expect(\"Invalid Python Bool\")\n",
                    Type::Unit => "()\n",
                    _ => return Err("Unsupported Python return type".into()),
                });
                out.push_str("}\n");
                continue;
            }
            let abi_args = ext.params.join(",");
            for (i, (p, abi)) in f.params.iter().zip(&ext.params).enumerate() {
                if abi == "*const i8" {
                    out.push_str(&format!("let c_arg_{} = std::ffi::CString::new(v_{}.as_str()).expect(\"C metninde NUL\");\n", i, p.name));
                }
            }
            let args = f
                .params
                .iter()
                .zip(&ext.params)
                .enumerate()
                .map(|(i, (p, abi))| {
                    let name = format!("v_{}", p.name);
                    match abi.as_str() {
                        "i32" | "u32" => format!(
                            "{}::try_from({}).expect(\"C integer out of range\")",
                            abi, name
                        ),
                        "u8" => format!("({} as u8)", name),
                        "f32" => format!("({} as f32)", name),
                        "*const i8" => format!("c_arg_{}.as_ptr()", i),
                        _ => name,
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(
                "static ADDRESS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();\nlet address = *ADDRESS.get_or_init(|| load_symbol({:?}, {:?}));\nlet call: unsafe extern \"C\" fn({}) -> {} = unsafe {{ std::mem::transmute(address) }};\nlet value = unsafe {{ call({}) }};\n",
                ext.library, f.name, abi_args, ext.ret, args
            ));
            out.push_str(match ext.ret.as_str() {
                "i32" | "u32" => "value as i64\n",
                "f32" => "value as f64\n",
                "u8" => "value != 0\n",
                "*const i8" => "assert!(!value.is_null(), \"C string is null\"); unsafe { std::ffi::CStr::from_ptr(value) }.to_str().expect(\"C string is not UTF-8\").to_string()\n",
                _ => "value\n",
            });
        } else {
            stmts(ctx, &f.body, &mut out)?;
        }
        out.push_str("}\n");
    }
    for f in &program.fns {
        if let Some(p) = f.params.first().filter(|p| p.name == "self") {
            let Type::Named(name) = p.ty.deref() else {
                return Err("Invalid self".into());
            };
            let recv = if matches!(p.ty, Type::RefMut(_)) {
                "&mut self"
            } else {
                "&self"
            };
            let params = f
                .params
                .iter()
                .skip(1)
                .map(|p| Ok(format!("v_{}: {}", p.name, ty(&p.ty)?)))
                .collect::<Result<Vec<_>, String>>()?;
            let args = f
                .params
                .iter()
                .skip(1)
                .map(|p| format!("v_{}", p.name))
                .collect::<Vec<_>>();
            let suffix = if params.is_empty() {
                String::new()
            } else {
                format!(",{}", params.join(","))
            };
            let arg_suffix = if args.is_empty() {
                String::new()
            } else {
                format!(",{}", args.join(","))
            };
            out.push_str(&format!(
                "impl t_{} {{ fn m_{}({}{}) -> {} {{ f_{}(self{}) }} }}\n",
                name,
                f.name,
                recv,
                suffix,
                ty(f.ret.as_ref().unwrap_or(&Type::Unit))?,
                f.name,
                arg_suffix
            ));
        }
    }
    out.push_str("fn main() { f_main(); }\n");
    Ok(out)
}

pub fn run_external(program: &Program, source: &str) -> Result<(), String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rutter-run-{}-{}", std::process::id(), stamp));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let temp = TempDir(dir);
    let binary = temp
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    build(
        program,
        source,
        Some(binary.to_str().ok_or("Invalid path")?),
        false,
        false,
        3,
    )?;
    let status = Command::new(binary).status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Program failed: {}", status))
    }
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn abi_type(t: &Type) -> Option<&'static str> {
    match t {
        Type::Int => Some("i64"),
        Type::Float => Some("f64"),
        Type::Bool => Some("u8"),
        Type::Unit => Some("()"),
        _ => None,
    }
}

fn add_exports(program: &Program, code: &mut String) -> Result<(), String> {
    let mut count = 0;
    for f in &program.fns {
        if f.name == "main" || f.params.iter().any(|p| p.name == "self") {
            continue;
        }
        let ret = f.ret.as_ref().unwrap_or(&Type::Unit);
        let Some(ret_abi) = abi_type(ret) else {
            continue;
        };
        if f.params
            .iter()
            .any(|p| abi_type(&p.ty).is_none() || p.ty == Type::Unit)
        {
            continue;
        }
        let params = f
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| format!("a{}: {}", i, abi_type(&p.ty).unwrap()))
            .collect::<Vec<_>>()
            .join(",");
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
            .join(",");
        let call = format!("f_{}({})", f.name, args);
        let result = if *ret == Type::Bool {
            format!("({} as u8)", call)
        } else {
            call
        };
        code.push_str(&format!(
            "#[no_mangle] pub extern \"C\" fn rutter_{}({}) -> {} {{ {} }}\n",
            f.name, params, ret_abi, result
        ));
        count += 1;
    }
    if count == 0 {
        return Err(
            "disari aktarilabilir Int, Float, Bool veya Unit imzali Function not found".into(),
        );
    }
    Ok(())
}

fn fingerprint(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

pub fn build(
    program: &Program,
    source: &str,
    output: Option<&str>,
    library: bool,
    overwrite: bool,
    opt_level: u8,
) -> Result<PathBuf, String> {
    let mut code = generate(program)?;
    if library {
        add_exports(program, &mut code)?;
    }
    let output = output.map(PathBuf::from).unwrap_or_else(|| {
        if library {
            let stem = Path::new(source)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            return Path::new(source).with_file_name(format!(
                "{}{}{}",
                std::env::consts::DLL_PREFIX,
                stem,
                std::env::consts::DLL_SUFFIX
            ));
        }
        let path = Path::new(source).with_extension(std::env::consts::EXE_EXTENSION);
        if path == Path::new(source) {
            path.with_extension("out")
        } else {
            path
        }
    });
    if output.exists() && !overwrite {
        return Err(format!("Output already exists: {}", output.display()));
    }
    // Project builds reuse the executable when generated code and toolchain match.
    let cache = if overwrite && !library {
        let version = Command::new("rustc")
            .arg("-vV")
            .output()
            .map_err(|e| format!("Could not start rustc: {}", e))?;
        if !version.status.success() {
            return Err("Could not read rustc version".into());
        }
        let mut inputs = code.as_bytes().to_vec();
        inputs.extend_from_slice(&version.stdout);
        inputs.extend_from_slice(b"rutter-native-overflow-debug-v2");
        inputs.push(opt_level);
        let key = fingerprint(&inputs);
        let stamp = output.with_extension("rutter-stamp");
        if let (Ok(saved), Ok(binary)) = (fs::read_to_string(&stamp), fs::read(&output)) {
            if saved == format!("{}:{}", key, fingerprint(&binary))
                && (opt_level != 0 || output.with_extension("rutter.rs").is_file())
            {
                println!("Cached: {}", output.display());
                return Ok(output);
            }
        }
        Some((stamp, key))
    } else {
        None
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rutter-native-{}-{}", std::process::id(), stamp));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let temp = TempDir(dir);
    let rs = if opt_level == 0 && overwrite {
        output.with_extension("rutter.rs")
    } else {
        temp.0.join("program.rs")
    };
    fs::write(&rs, code).map_err(|e| e.to_string())?;
    let mut command = Command::new("rustc");
    if opt_level == 0 {
        command.arg("-C").arg("debuginfo=2");
    }
    if library {
        command.arg("--crate-type=cdylib");
    }
    let result = command
        .arg("--edition=2021")
        .arg("-C")
        .arg(format!("opt-level={}", opt_level))
        .arg("-C")
        .arg("overflow-checks=yes")
        .arg("--crate-name")
        .arg("rutter_program")
        .arg(&rs)
        .arg("-o")
        .arg(&output)
        .output()
        .map_err(|e| format!("Could not start rustc: {}", e))?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into_owned());
    }
    if let Some((stamp, key)) = cache {
        let binary = fs::read(&output).map_err(|e| e.to_string())?;
        fs::write(stamp, format!("{}:{}", key, fingerprint(&binary))).map_err(|e| e.to_string())?;
    }
    Ok(output)
}
