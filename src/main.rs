mod ast;
mod bundle;
mod c_backend;
mod check;
mod compile;
mod contracts;
mod error;
mod ffi;
mod generics;
mod js;
mod json_runtime;
mod lexer;
mod lsp;
mod native;
mod net_runtime;
mod optimize;
mod package;
mod parser;
mod prove;
mod rut_api;
mod test_runner;
mod verify;
mod vm;

use std::fs;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        r#"Rutter {VERSION} — programming language compiler

USAGE
  rutter run <file.rt>                      Check and run a program
  rutter check <file.rt>                    Check types and ownership
  rutter verify <file.rt> <fn> [min max]      Prove contracts (or check a range)
  rutter build <file.rt> [output]           Build a standalone bundled executable
  rutter emit-c <file.rt> [output.c]         Generate standalone C11 source
  rutter build-c <file.rt> [output]         Build with a C11 compiler
  rutter build-js <file.rt> [output]         Generate JavaScript
  rutter build-lib <file.rt> [output]       Build a C ABI library
  rutter pkg init|init-lib <directory>      Create a project
  rutter pkg add|install <name@version|path> [dir]  Add a dependency
  rutter pkg remove|uninstall <name> [dir]  Remove a dependency
  rutter pkg update [dir]                  Update registry dependencies
  rutter pkg list [dir]                    List direct dependencies
  rutter pkg info <name>                   Show available package versions
  rutter pkg publish [dir]                 Publish to the registry
  rutter pkg run|check|build|test|lock [dir]  Manage a project
  rutter version                           Show the version
  rutter help                              Show this help
"#
    )
}

fn load_mods(
    program: &mut ast::Program,
    base_path: &std::path::Path,
    seen: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    let base_dir = base_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let mut i = 0;
    while i < program.mods.len() {
        let (name, pos) = program.mods[i].clone();
        i += 1;
        let key = name.clone();
        if !seen.insert(key.clone()) {
            continue;
        }
        let file = base_dir.join(format!("{}.rt", name));
        let alt = base_dir.join(&name).join("mod.rt");
        let path = if file.exists() { file } else { alt };
        let text = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "{}:{}: failed to load module `{}`: {}",
                pos.line, pos.col, name, e
            )
        })?;
        let tokens = lexer::lex(&text).map_err(|e| match e.pos {
            Some(p) => format!("{}:{}: {}", p.line, p.col, e.message),
            None => e.message.clone(),
        })?;
        let mut sub = parser::parse(tokens).map_err(|e| match e.pos {
            Some(p) => format!("{}:{}: {}", p.line, p.col, e.message),
            None => e.message.clone(),
        })?;
        // recursively load nested modules relative to the module file
        let sub_base = path.clone();
        // merge nested mods into queue (resolve relative to sub_base)
        // load nested modules now
        let mut nested_seen = seen.clone();
        // handle nested by temporarily swapping
        let mut nested_program = ast::Program {
            fns: vec![],
            structs: vec![],
            enums: vec![],
            traits: vec![],
            impls: vec![],
            mods: sub.mods.clone(),
            tests: vec![],
        };
        // load nested modules relative to sub file
        // simple: just resolve sub.mods by reading relative to sub_base
        let mut j = 0;
        while j < nested_program.mods.len() {
            let (n2, p2) = nested_program.mods[j].clone();
            j += 1;
            if !seen.insert(n2.clone()) {
                continue;
            }
            let f2 = sub_base
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join(format!("{}.rt", n2));
            let a2 = sub_base
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join(&n2)
                .join("mod.rt");
            let pth2 = if f2.exists() { f2 } else { a2 };
            let t2 = std::fs::read_to_string(&pth2).map_err(|e| {
                format!(
                    "{}:{}: failed to load module `{}`: {}",
                    p2.line, p2.col, n2, e
                )
            })?;
            let tok2 = lexer::lex(&t2).map_err(|e| match e.pos {
                Some(p) => format!("{}:{}: {}", p.line, p.col, e.message),
                None => e.message.clone(),
            })?;
            let sub2 = parser::parse(tok2).map_err(|e| match e.pos {
                Some(p) => format!("{}:{}: {}", p.line, p.col, e.message),
                None => e.message.clone(),
            })?;
            program.fns.extend(sub2.fns);
            program.structs.extend(sub2.structs);
            program.enums.extend(sub2.enums);
            program.traits.extend(sub2.traits);
            program.impls.extend(sub2.impls);
            // ignore deeper nesting for now
        }
        // qualify-free merge: prefix top-level names with module name? no, keep simple merge
        program.fns.extend(sub.fns);
        program.structs.extend(sub.structs);
        program.enums.extend(sub.enums);
        program.traits.extend(sub.traits);
        program.impls.extend(sub.impls);
    }
    Ok(())
}

fn main() -> ExitCode {
    if let Some(embedded) = bundle::load_embedded() {
        return match embedded {
            Ok(compiled) => match vm::run(&compiled) {
                Ok(()) => ExitCode::SUCCESS,
                Err(msg) => {
                    eprintln!("Runtime error: {}", msg);
                    ExitCode::FAILURE
                }
            },
            Err(msg) => {
                eprintln!("Error: {}", msg);
                ExitCode::FAILURE
            }
        };
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print!("{}", usage());
        return ExitCode::SUCCESS;
    }
    if matches!(
        args[0].as_str(),
        "init"
            | "init-lib"
            | "add"
            | "install"
            | "remove"
            | "uninstall"
            | "update"
            | "list"
            | "info"
            | "publish"
            | "lock"
    ) {
        let command = args.clone();
        return package_command(&command);
    }
    if matches!(args[0].as_str(), "run" | "check" | "build" | "test")
        && (args.len() == 1
            || args.get(1).is_some_and(|p| {
                p == "--release" || std::path::Path::new(p).join("Rutter.toml").is_file()
            }))
    {
        return package_command(&args);
    }
    match args[0].as_str() {
        "emit-c" | "build-c" => {
            let Some(path) = args.get(1) else {
                eprintln!("Usage: rutter {} <file.rt> [output]", args[0]);
                return ExitCode::FAILURE;
            };
            run_pipeline(
                path,
                false,
                Some((
                    args.get(2).map(String::as_str),
                    args[0] == "emit-c",
                    false,
                    254,
                )),
                false,
                None,
            )
        }
        "build-js" => {
            let Some(path) = args.get(1) else {
                eprintln!("Usage: rutter build-js <file.rt> [output.js]");
                return ExitCode::FAILURE;
            };
            run_pipeline(
                path,
                false,
                Some((args.get(2).map(String::as_str), false, false, 255)),
                false,
                None,
            )
        }
        "verify" => {
            let request = match verify::request(&args[1..]) {
                Ok(request) => request,
                Err(error) => {
                    eprintln!("{}", error);
                    return ExitCode::FAILURE;
                }
            };
            run_pipeline(&args[1], false, None, false, Some(request))
        }
        "lsp" => match lsp::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("LSP: {}", e);
                ExitCode::FAILURE
            }
        },
        "pkg" => package_command(&args[1..]),
        "run" | "check" | "build" | "build-lib" | "test" => {
            let Some(path) = args.get(1) else {
                eprintln!(
                    "error: a file path is required (e.g. `rutter {} file.rt`)",
                    args[0]
                );
                return ExitCode::FAILURE;
            };
            run_pipeline(
                path,
                args[0] == "run" || args[0] == "test",
                if args[0] == "build" {
                    Some((args.get(2).map(String::as_str), false, false, 3))
                } else if args[0] == "build-lib" {
                    Some((args.get(2).map(String::as_str), true, false, 3))
                } else {
                    None
                },
                args[0] == "test",
                None,
            )
        }
        "version" | "--version" | "-V" => {
            println!("rutter {}", VERSION);
            ExitCode::SUCCESS
        }
        "help" | "--help" | "-h" => {
            print!("{}", usage());
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("error: unknown command: `{}`\n", other);
            eprint!("{}", usage());
            ExitCode::FAILURE
        }
    }
}

fn fail(err: &error::Error, source: &str, path: &str) -> ExitCode {
    eprint!("{}", error::render_error(err, source, path));
    ExitCode::FAILURE
}

fn fail_source(err: &error::Error, source: &package::Source, path: &str) -> ExitCode {
    if let Some(pos) = err.pos {
        if let Some((file, line)) = source.origins.get(pos.line.saturating_sub(1)) {
            if let Ok(original) = fs::read_to_string(file) {
                let mut mapped = err.clone();
                mapped.pos = Some(error::Pos::new(*line, pos.col));
                return fail(
                    &mapped,
                    original.trim_start_matches('\u{feff}'),
                    &file.display().to_string(),
                );
            }
        }
    }
    fail(err, &source.text, path)
}

fn print_dependencies(dependencies: &[(String, String)]) {
    if dependencies.is_empty() {
        println!("No dependencies.");
        return;
    }
    for (name, spec) in dependencies {
        if let Some(version) = spec.strip_prefix("registry:") {
            println!("{} {} (registry)", name, version);
        } else {
            println!("{} {} (path)", name, spec);
        }
    }
}

fn print_versions(name: &str, versions: &[String]) {
    println!("package: {}", name);
    if let Some(latest) = versions.last() {
        println!("latest: {}", latest);
    }
    println!("versions: {}", versions.join(", "));
}

fn package_command(args: &[String]) -> ExitCode {
    use std::path::Path;
    let result = (|| -> Result<ExitCode, String> {
        let command = args
            .first()
            .map(String::as_str)
            .ok_or("A package command is required")?;
        match command {
            "publish" => {
                let root = Path::new(args.get(1).map(String::as_str).unwrap_or("."));
                package::publish(root)?;
            }
            "init" | "init-lib" => {
                let root = Path::new(args.get(1).ok_or("A project directory is required")?);
                if command == "init-lib" && root.join("src/lib.rt").exists() {
                    return Err("src/lib.rt already exists".into());
                }
                package::init(root)?;
                if command == "init-lib" {
                    fs::write(
                        root.join("src/lib.rt"),
                        "fn add(a: Int, b: Int) -> Int:\n    return a + b\n",
                    )
                    .map_err(|e| e.to_string())?;
                }
                package::lock(root)?;
            }
            "add" | "install" => {
                let dep = args.get(1).ok_or("A dependency is required")?;
                let root = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
                if command == "install" {
                    package::install(root, dep)?;
                } else {
                    package::add(root, dep)?;
                }
                package::lock(root)?;
            }
            "remove" | "uninstall" => {
                let dep = args.get(1).ok_or("A dependency name is required")?;
                let root = Path::new(args.get(2).map(String::as_str).unwrap_or("."));
                package::remove(root, dep)?;
                package::lock(root)?;
            }
            "update" => {
                let root = Path::new(args.get(1).map(String::as_str).unwrap_or("."));
                let updates = package::update(root)?;
                if updates.is_empty() {
                    println!("All dependencies are up to date.");
                } else {
                    for (name, from, to) in updates {
                        println!("Updated {}: {} -> {}", name, from, to);
                    }
                }
            }
            "list" => {
                let root = Path::new(args.get(1).map(String::as_str).unwrap_or("."));
                print_dependencies(&package::dependencies(root)?);
            }
            "info" => {
                let package = args.get(1).ok_or("A package name is required")?;
                let versions = package::versions(package)?;
                print_versions(package, &versions);
            }
            "run" | "check" | "build" | "lock" | "test" => {
                let release = command == "build" && args.iter().skip(1).any(|a| a == "--release");
                let root = Path::new(
                    args.iter()
                        .skip(1)
                        .find(|a| a.as_str() != "--release")
                        .map(String::as_str)
                        .unwrap_or("."),
                );
                package::lock(root)?;
                if command == "lock" {
                    return Ok(ExitCode::SUCCESS);
                }
                let entry = root.join("src/main.rt");
                let entry = entry.to_str().ok_or("Invalid file path")?;
                let manifest = package::manifest(root)?;
                if manifest.target.as_deref() == Some("browser")
                    && matches!(command, "run" | "build")
                {
                    let output = root.join("rules.js");
                    let output = output.to_str().ok_or("Invalid output path")?;
                    let status = run_pipeline(
                        entry,
                        false,
                        Some((Some(output), false, true, 255)),
                        false,
                        None,
                    );
                    if status == ExitCode::SUCCESS && command == "run" {
                        let page = root
                            .join("index.html")
                            .canonicalize()
                            .map_err(|e| e.to_string())?;
                        open_webview(&page, &manifest.name)?;
                    }
                    return Ok(status);
                }
                let build = if command == "build" {
                    let m = manifest;
                    let dir = root
                        .join("target")
                        .join(if release { "release" } else { "debug" });
                    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let out = dir.join(format!("{}{}", m.name, std::env::consts::EXE_SUFFIX));
                    Some((
                        Some(out.to_str().ok_or("Invalid output path")?.to_string()),
                        if release { 3 } else { 0 },
                    ))
                } else {
                    None
                };
                return Ok(run_pipeline(
                    entry,
                    command == "run" || command == "test",
                    build
                        .as_ref()
                        .map(|(p, opt)| (p.as_deref(), false, true, *opt)),
                    command == "test",
                    None,
                ));
            }
            _ => return Err("Unknown package command".into()),
        }
        Ok(ExitCode::SUCCESS)
    })();
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Package error: {}", e);
            ExitCode::FAILURE
        }
    }
}

fn open_webview(page: &std::path::Path, title: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let mut command = {
        let sibling = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("rutter-webview.exe")));
        let host = std::env::var_os("RUTTER_WEBVIEW")
            .map(std::path::PathBuf::from)
            .or_else(|| sibling.filter(|p| p.is_file()))
            .unwrap_or_else(|| "rutter-webview.exe".into());
        std::process::Command::new(host)
    };
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(page);
    #[cfg(target_os = "windows")]
    command.arg(title);
    #[cfg(not(target_os = "windows"))]
    let _ = title;
    command.spawn().map_err(|e| {
        format!(
            "Could not open the WebView window: {}. rutter-webview.exe is required.",
            e
        )
    })?;
    Ok(())
}

fn run_pipeline(
    path: &str,
    execute: bool,
    build: Option<(Option<&str>, bool, bool, u8)>,
    testing: bool,
    mut verification: Option<verify::Request>,
) -> ExitCode {
    let loaded = match if testing {
        package::load_tests(std::path::Path::new(path))
    } else {
        package::load(std::path::Path::new(path))
    } {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Error reading file: {}", e);
            return ExitCode::FAILURE;
        }
    };
    let source = &loaded.text;

    let tokens = match lexer::lex(&source) {
        Ok(t) => t,
        Err(e) => return fail_source(&e, &loaded, path),
    };
    let mut program = match parser::parse(tokens) {
        Ok(p) => p,
        Err(e) => return fail_source(&e, &loaded, path),
    };
    {
        let base = std::path::Path::new(path);
        let mut mod_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        if let Err(e) = load_mods(&mut program, base, &mut mod_seen) {
            eprintln!("{}", e);
            return ExitCode::FAILURE;
        }
    }
    if let Some(request) = &mut verification {
        if let Err(e) = verify::prepare(&mut program, request) {
            return fail_source(&e, &loaded, path);
        }
    }
    if testing {
        if let Err(e) = test_runner::prepare(&mut program) {
            return fail_source(&e, &loaded, path);
        }
    }
    if let Err(e) = generics::expand(&mut program) {
        return fail_source(&e, &loaded, path);
    }
    if let Err(e) = contracts::lower(&mut program) {
        return fail_source(&e, &loaded, path);
    }
    if let Err(e) = check::check_program(&program) {
        return fail_source(&e, &loaded, path);
    }
    if let Some((output, library, overwrite, opt)) = build {
        if opt == 254 {
            return match c_backend::build(&program, path, output, library) {
                Ok(path) => {
                    println!("Created: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("C compilation error: {message}");
                    ExitCode::FAILURE
                }
            };
        }
        if opt == 255 {
            return match js::build(&program, path, output) {
                Ok(path) => {
                    println!("Created: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(msg) => {
                    eprintln!("JavaScript compilation error: {}", msg);
                    ExitCode::FAILURE
                }
            };
        }
        if library {
            return match c_backend::build_library(&program, path, output) {
                Ok(path) => {
                    println!("Created: {}", path.display());
                    ExitCode::SUCCESS
                }
                Err(msg) => {
                    eprintln!("Compilation error: {}", msg);
                    ExitCode::FAILURE
                }
            };
        }
        let compiled = match compile::compile(&program) {
            Ok(c) => c,
            Err(e) => return fail_source(&e, &loaded, path),
        };
        return match native::build(&compiled, path, output, overwrite, opt) {
            Ok(path) => {
                println!("Created: {}", path.display());
                ExitCode::SUCCESS
            }
            Err(msg) => {
                eprintln!("Compilation error: {}", msg);
                ExitCode::FAILURE
            }
        };
    }
    let compiled = match compile::compile(&program) {
        Ok(c) => c,
        Err(e) => return fail_source(&e, &loaded, path),
    };
    if let Some(request) = verification {
        return verify::run(&compiled, &request);
    }

    if execute {
        if let Err(msg) = vm::run(&compiled) {
            eprintln!("Runtime error: {}", msg);
            return ExitCode::FAILURE;
        }
    } else {
        println!("Type and ownership checks passed: `{}`", path);
    }
    ExitCode::SUCCESS
}
