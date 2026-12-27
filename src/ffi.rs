//! Runtime foreign-function calls used by the bytecode VM.
use crate::ast::External;
use crate::vm::Value;
use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const i8) -> *mut c_void;
}

#[cfg(unix)]
#[cfg_attr(target_os = "linux", link(name = "dl"))]
extern "C" {
    fn dlopen(name: *const i8, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const i8) -> *mut c_void;
}

fn load_symbol(library: &str, symbol: &str) -> Result<usize, String> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), usize>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(address) = guard.get(&(library.to_string(), symbol.to_string())) {
            return Ok(*address);
        }
    }
    let address = unsafe {
        #[cfg(windows)]
        {
            let path: Vec<u16> = library.encode_utf16().chain(Some(0)).collect();
            let symbol_c = CString::new(symbol).map_err(|_| "Invalid symbol name".to_string())?;
            let handle = LoadLibraryW(path.as_ptr());
            if handle.is_null() {
                return Err(format!("Could not load library: {}", library));
            }
            let address = GetProcAddress(handle, symbol_c.as_ptr());
            if address.is_null() {
                return Err(format!("Symbol not found: {}", symbol));
            }
            address as usize
        }
        #[cfg(unix)]
        {
            let path = CString::new(library).map_err(|_| "Invalid library path".to_string())?;
            let symbol_c = CString::new(symbol).map_err(|_| "Invalid symbol name".to_string())?;
            let handle = dlopen(path.as_ptr(), 2);
            if handle.is_null() {
                return Err(format!("Could not load library: {}", library));
            }
            let address = dlsym(handle, symbol_c.as_ptr());
            if address.is_null() {
                return Err(format!("Symbol not found: {}", symbol));
            }
            address as usize
        }
        #[cfg(not(any(windows, unix)))]
        {
            return Err("Dynamic libraries are not supported on this platform".into());
        }
    };
    if let Ok(mut guard) = cache.lock() {
        guard.insert((library.to_string(), symbol.to_string()), address);
    }
    Ok(address)
}

enum CallVal {
    I(i64),
    F(f64),
}

impl CallVal {
    fn i(&self) -> i64 {
        match self {
            CallVal::I(v) => *v,
            CallVal::F(v) => *v as i64,
        }
    }
    fn f(&self) -> f64 {
        match self {
            CallVal::F(v) => *v,
            CallVal::I(v) => *v as f64,
        }
    }
}

fn as_float(v: &Value, what: &str) -> Result<f64, String> {
    match v {
        Value::Float(f) => Ok(*f),
        Value::Int(i) => Ok(*i as f64),
        _ => Err(format!("{} expects Float", what)),
    }
}

fn as_int(v: &Value, what: &str) -> Result<i64, String> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Bool(b) => Ok(i64::from(*b)),
        _ => Err(format!("{} expects Int", what)),
    }
}

macro_rules! arm {
    ($addr:expr, $ret:ty, [$($t:ty),*], [$($e:expr),*]) => {{
        let f: unsafe extern "C" fn($($t),*) -> $ret = unsafe { std::mem::transmute($addr) };
        unsafe { f($($e),*) }
    }};
}

fn invoke_abi(
    address: usize,
    args: &[CallVal],
    floats: &[bool],
    ret_float: bool,
) -> Result<u64, String> {
    let bits = match (floats, ret_float) {
        ([], true) => arm!(address, f64, [], []).to_bits(),
        ([], false) => arm!(address, i64, [], []) as u64,
        ([false], false) => arm!(address, i64, [i64], [args[0].i()]) as u64,
        ([false], true) => arm!(address, f64, [i64], [args[0].i()]).to_bits(),
        ([true], false) => arm!(address, i64, [f64], [args[0].f()]) as u64,
        ([true], true) => arm!(address, f64, [f64], [args[0].f()]).to_bits(),
        ([false, false], false) => {
            arm!(address, i64, [i64, i64], [args[0].i(), args[1].i()]) as u64
        }
        ([false, false], true) => {
            arm!(address, f64, [i64, i64], [args[0].i(), args[1].i()]).to_bits()
        }
        ([false, true], false) => arm!(address, i64, [i64, f64], [args[0].i(), args[1].f()]) as u64,
        ([false, true], true) => {
            arm!(address, f64, [i64, f64], [args[0].i(), args[1].f()]).to_bits()
        }
        ([true, false], false) => arm!(address, i64, [f64, i64], [args[0].f(), args[1].i()]) as u64,
        ([true, false], true) => {
            arm!(address, f64, [f64, i64], [args[0].f(), args[1].i()]).to_bits()
        }
        ([true, true], false) => arm!(address, i64, [f64, f64], [args[0].f(), args[1].f()]) as u64,
        ([true, true], true) => {
            arm!(address, f64, [f64, f64], [args[0].f(), args[1].f()]).to_bits()
        }
        ([false, false, false], false) => arm!(
            address,
            i64,
            [i64, i64, i64],
            [args[0].i(), args[1].i(), args[2].i()]
        ) as u64,
        ([false, false, false], true) => arm!(
            address,
            f64,
            [i64, i64, i64],
            [args[0].i(), args[1].i(), args[2].i()]
        )
        .to_bits(),
        ([false, false, true], false) => arm!(
            address,
            i64,
            [i64, i64, f64],
            [args[0].i(), args[1].i(), args[2].f()]
        ) as u64,
        ([false, false, true], true) => arm!(
            address,
            f64,
            [i64, i64, f64],
            [args[0].i(), args[1].i(), args[2].f()]
        )
        .to_bits(),
        ([false, true, false], false) => arm!(
            address,
            i64,
            [i64, f64, i64],
            [args[0].i(), args[1].f(), args[2].i()]
        ) as u64,
        ([false, true, false], true) => arm!(
            address,
            f64,
            [i64, f64, i64],
            [args[0].i(), args[1].f(), args[2].i()]
        )
        .to_bits(),
        ([false, true, true], false) => arm!(
            address,
            i64,
            [i64, f64, f64],
            [args[0].i(), args[1].f(), args[2].f()]
        ) as u64,
        ([false, true, true], true) => arm!(
            address,
            f64,
            [i64, f64, f64],
            [args[0].i(), args[1].f(), args[2].f()]
        )
        .to_bits(),
        ([true, false, false], false) => arm!(
            address,
            i64,
            [f64, i64, i64],
            [args[0].f(), args[1].i(), args[2].i()]
        ) as u64,
        ([true, false, false], true) => arm!(
            address,
            f64,
            [f64, i64, i64],
            [args[0].f(), args[1].i(), args[2].i()]
        )
        .to_bits(),
        ([true, false, true], false) => arm!(
            address,
            i64,
            [f64, i64, f64],
            [args[0].f(), args[1].i(), args[2].f()]
        ) as u64,
        ([true, false, true], true) => arm!(
            address,
            f64,
            [f64, i64, f64],
            [args[0].f(), args[1].i(), args[2].f()]
        )
        .to_bits(),
        ([true, true, false], false) => arm!(
            address,
            i64,
            [f64, f64, i64],
            [args[0].f(), args[1].f(), args[2].i()]
        ) as u64,
        ([true, true, false], true) => arm!(
            address,
            f64,
            [f64, f64, i64],
            [args[0].f(), args[1].f(), args[2].i()]
        )
        .to_bits(),
        ([true, true, true], false) => arm!(
            address,
            i64,
            [f64, f64, f64],
            [args[0].f(), args[1].f(), args[2].f()]
        ) as u64,
        ([true, true, true], true) => arm!(
            address,
            f64,
            [f64, f64, f64],
            [args[0].f(), args[1].f(), args[2].f()]
        )
        .to_bits(),
        _ => {
            return Err(format!(
                "C ABI call supports at most 3 parameters (got {})",
                args.len()
            ))
        }
    };
    Ok(bits)
}

fn call_python(
    module: &str,
    symbol: &str,
    ext: &External,
    args: &[Value],
) -> Result<Value, String> {
    let script = "import sys,json,importlib,contextlib\nwith contextlib.redirect_stdout(sys.stderr):\n m=importlib.import_module(sys.argv[1]); r=getattr(m,sys.argv[2])(*json.loads(sys.argv[3]))\nprint(json.dumps(r))";
    let executable = std::env::var("RUTTER_PYTHON").unwrap_or_else(|_| {
        if cfg!(windows) {
            "python".into()
        } else {
            "python3".into()
        }
    });
    let mut parts = Vec::new();
    for arg in args {
        parts.push(match arg {
            Value::Int(i) => i.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Unit => "null".to_string(),
            Value::Str(s) => {
                let mut out = String::from("\"");
                for ch in s.chars() {
                    match ch {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                        c => out.push(c),
                    }
                }
                out.push('"');
                out
            }
            _ => return Err("Unsupported argument type for Python bridge".into()),
        });
    }
    let json_args = format!("[{}]", parts.join(","));
    let output = std::process::Command::new(executable)
        .args(["-c", script, module, symbol, &json_args])
        .output()
        .map_err(|e| format!("Could not start Python: {}", e))?;
    if !output.status.success() {
        return Err(format!(
            "Python call failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let response = String::from_utf8(output.stdout)
        .map_err(|_| "Invalid Python response".to_string())?
        .trim()
        .to_string();
    match ext.ret.as_str() {
        "i64" | "i32" | "u32" => response
            .parse::<i64>()
            .map(Value::Int)
            .map_err(|_| format!("Invalid Python integer: {}", response)),
        "u8" => match response.as_str() {
            "true" | "True" => Ok(Value::Bool(true)),
            "false" | "False" => Ok(Value::Bool(false)),
            _ => response
                .parse::<i64>()
                .map(|v| Value::Bool(v != 0))
                .map_err(|_| format!("Invalid Python boolean: {}", response)),
        },
        "f64" | "f32" => response
            .parse::<f64>()
            .map(Value::Float)
            .map_err(|_| format!("Invalid Python float: {}", response)),
        "()" => Ok(Value::Unit),
        other => Err(format!("Unsupported Python return type: {}", other)),
    }
}

pub fn call_external(ext: &External, symbol: &str, args: Vec<Value>) -> Result<Value, String> {
    if let Some(module) = ext.library.strip_prefix("python:") {
        return call_python(module, symbol, ext, &args);
    }
    if args.len() != ext.params.len() {
        return Err(format!(
            "External function {} expects {} arguments, got {}",
            symbol,
            ext.params.len(),
            args.len()
        ));
    }
    let mut c_strings: Vec<CString> = Vec::new();
    let mut vals: Vec<CallVal> = Vec::new();
    let mut floats: Vec<bool> = Vec::new();
    for (i, (abi, arg)) in ext.params.iter().zip(&args).enumerate() {
        floats.push(abi == "f32" || abi == "f64");
        vals.push(match abi.as_str() {
            "i64" => CallVal::I(as_int(arg, "C ABI")?),
            "i32" => {
                let v = i32::try_from(as_int(arg, "C ABI")?)
                    .map_err(|_| "C integer out of range".to_string())?;
                CallVal::I(v as i64)
            }
            "u32" => {
                let v = u32::try_from(as_int(arg, "C ABI")?)
                    .map_err(|_| "C integer out of range".to_string())?;
                CallVal::I(v as i64)
            }
            "u8" => match arg {
                Value::Bool(b) => CallVal::I(i64::from(*b)),
                Value::Int(v) => {
                    let b = u8::try_from(*v).map_err(|_| "C integer out of range".to_string())?;
                    CallVal::I(i64::from(b))
                }
                _ => return Err("C ABI u8 expects Bool or Int".into()),
            },
            "f64" => CallVal::F(as_float(arg, "C ABI")?),
            "f32" => {
                let v = as_float(arg, "C ABI")? as f32;
                CallVal::F(f64::from_bits(u64::from(v.to_bits())))
            }
            "*const i8" => match arg {
                Value::Str(s) => {
                    let c = CString::new(s.as_str())
                        .map_err(|_| format!("C string contains NUL at parameter {}", i))?;
                    let ptr = c.as_ptr() as usize as i64;
                    c_strings.push(c);
                    CallVal::I(ptr)
                }
                Value::Int(p) => CallVal::I(*p),
                _ => return Err("C ABI CStr expects Str".into()),
            },
            other => return Err(format!("Unsupported C ABI parameter type: {}", other)),
        });
    }
    let address = load_symbol(&ext.library, symbol)?;
    let ret_float = ext.ret == "f64" || ext.ret == "f32";
    let bits = invoke_abi(address, &vals, &floats, ret_float)?;
    let ret = match ext.ret.as_str() {
        "()" => Value::Unit,
        "i64" => Value::Int(bits as i64),
        "i32" => Value::Int((bits as i32) as i64),
        "u32" => Value::Int((bits as u32) as i64),
        "u8" => Value::Bool((bits as u8) != 0),
        "f32" => Value::Float(f32::from_bits(bits as u32) as f64),
        "f64" => Value::Float(f64::from_bits(bits)),
        "*const i8" => {
            let ptr = bits as usize as *const i8;
            if ptr.is_null() {
                return Err("C string is null".into());
            }
            let text = unsafe { CStr::from_ptr(ptr) }
                .to_str()
                .map_err(|_| "C string is not valid UTF-8".to_string())?;
            Value::Str(std::rc::Rc::new(text.to_string()))
        }
        other => return Err(format!("Unsupported C ABI return type: {}", other)),
    };
    Ok(ret)
}
