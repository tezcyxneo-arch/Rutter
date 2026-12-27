//! Source module loading and Rutter package metadata.
pub use crate::rut_api::{
    add, dependencies, dependency_root, init, install, lock, manifest, publish, remove, update,
    valid_name, versions,
};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Source {
    pub text: String,
    pub origins: Vec<(PathBuf, usize)>,
}

fn package_root(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| p.join("Rutter.toml").is_file())
}

fn builtin(name: &str) -> Option<&'static str> {
    match name {
        "math" => Some(include_str!("../stdlib/math.rt")),
        "stats" => Some(include_str!("../stdlib/stats.rt")),
        "fs" => Some(include_str!("../stdlib/fs.rt")),
        "time" => Some(include_str!("../stdlib/time.rt")),
        "json" => Some("# json_field is a runtime builtin.\n"),
        "net" => Some(include_str!("../stdlib/net.rt")),
        _ => None,
    }
}

fn load_builtin(name: &str, source: &str, seen: &mut HashSet<PathBuf>, result: &mut Source) {
    let key = PathBuf::from(format!("<std:{}>", name));
    if !seen.insert(key.clone()) {
        return;
    }
    for (i, line) in source.lines().enumerate() {
        result.text.push_str(line);
        result.text.push('\n');
        result.origins.push((key.clone(), i + 1));
    }
}

/// Canonicalize for module identity while keeping paths readable in diagnostics.
fn normalize(path: &Path) -> Result<PathBuf, std::io::Error> {
    let canonical = path.canonicalize()?;
    #[cfg(windows)]
    {
        if let Some(s) = canonical.to_str() {
            if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
                return Ok(PathBuf::from(format!(r"\\{}", rest)));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return Ok(PathBuf::from(rest));
            }
        }
    }
    Ok(canonical)
}

fn load_file(
    path: &Path,
    active: &mut HashSet<PathBuf>,
    seen: &mut HashSet<PathBuf>,
    result: &mut Source,
    is_root: bool,
) -> Result<(), String> {
    let path = normalize(path).map_err(|e| format!("{}: {}", path.display(), e))?;
    if active.contains(&path) {
        return Err(format!("Module cycle: {}", path.display()));
    }
    if seen.contains(&path) {
        return Ok(());
    }
    active.insert(path.clone());
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    let mut skip_main = false;
    for (i, line) in raw.trim_start_matches('\u{feff}').lines().enumerate() {
        if let Some(rest) = line.strip_prefix("use ") {
            skip_main = false;
            let name = rest.split('#').next().unwrap_or("").trim();
            if !valid_name(name) {
                return Err(format!("{}:{}: Invalid module name", path.display(), i + 1));
            }
            let local = path.parent().unwrap().join(format!("{}.rt", name));
            let mut module = if local.is_file() { Some(local) } else { None };
            if module.is_none() {
                if let Some(root) = package_root(&path) {
                    let m = manifest(root)?;
                    if let Some(dep) = m.dependencies.get(name) {
                        module = Some(dependency_root(root, name, dep)?.join("src/lib.rt"));
                    }
                }
            }
            let Some(module) = module else {
                if let Some(source) = builtin(name) {
                    load_builtin(name, source, seen, result);
                    continue;
                }
                return Err(format!(
                    "{}:{}: Module not found: {}",
                    path.display(),
                    i + 1,
                    name
                ));
            };
            load_file(&module, active, seen, result, false)?;
        } else {
            if !is_root {
                let trimmed = line.trim_start();
                let indent = line.len() - trimmed.len();
                if indent == 0 && (trimmed.starts_with("fn main(") || trimmed == "fn main():") {
                    skip_main = true;
                    continue;
                }
                if skip_main {
                    if indent == 0 && trimmed.starts_with('}') {
                        // Closing brace of a Rust-style `fn main() { ... }`.
                        skip_main = false;
                        continue;
                    }
                    if indent == 0 && !trimmed.is_empty() && !trimmed.starts_with('#') {
                        skip_main = false;
                    } else {
                        continue;
                    }
                }
            }
            body.push((i + 1, line.to_string()));
        }
    }
    for (line, text) in body {
        result.text.push_str(&text);
        result.text.push('\n');
        result.origins.push((path.clone(), line));
    }
    active.remove(&path);
    seen.insert(path);
    Ok(())
}

pub fn load(path: &Path) -> Result<Source, String> {
    let mut result = Source {
        text: String::new(),
        origins: Vec::new(),
    };
    load_file(
        path,
        &mut HashSet::new(),
        &mut HashSet::new(),
        &mut result,
        true,
    )?;
    Ok(result)
}

pub fn load_tests(path: &Path) -> Result<Source, String> {
    let mut source = load(path)?;
    if path.file_name().is_none_or(|n| n != "main.rt") {
        return Ok(source);
    }
    let Some(root) = path.parent().and_then(Path::parent) else {
        return Ok(source);
    };
    let dir = root.join("tests");
    if !dir.is_dir() {
        return Ok(source);
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_file() && path.extension().is_some_and(|e| e == "rt") {
            files.push(path);
        }
    }
    files.sort();
    let mut seen: HashSet<_> = source.origins.iter().cloned().collect();
    for file in files {
        let extra = load(&file)?;
        for (line, origin) in extra.text.lines().zip(extra.origins) {
            if seen.insert(origin.clone()) {
                source.text.push_str(line);
                source.text.push('\n');
                source.origins.push(origin);
            }
        }
    }
    Ok(source)
}
