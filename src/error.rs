use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Self {
        Pos { line, col }
    }
}

/// Compilation errors from lexing, parsing, type checking, and ownership checking.
#[derive(Debug, Clone)]
pub struct Error {
    pub message: String,
    pub pos: Option<Pos>,
}

impl Error {
    pub fn at(message: impl Into<String>, pos: Pos) -> Self {
        Error {
            message: message.into(),
            pos: Some(pos),
        }
    }

    pub fn global(message: impl Into<String>) -> Self {
        Error {
            message: message.into(),
            pos: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(p) = self.pos {
            write!(f, " (line {}, column {})", p.line, p.col)?;
        }
        Ok(())
    }
}

fn hint(message: &str) -> Option<&'static str> {
    if message.contains("was moved (ownership transferred)") {
        return Some("use the value before moving it, or pass a borrow (`&x` / `&mut x`) when you only need access");
    }
    if message.contains("cannot move") && message.contains("borrowed") {
        return Some("finish the borrow before moving the value");
    }
    if message.contains("mutable and shared borrows") {
        return Some("use only one `&mut` borrow, or only shared `&` borrows, at a time");
    }
    if message.contains("immutable variable") {
        return Some("declare the variable with `let mut` if it needs to change");
    }
    if message.contains("Unknown variable") {
        return Some("check the spelling, or define it with `let name = ...` before use");
    }
    if message.contains("Unknown function") {
        return Some("check the function name or import/module path");
    }
    if message.contains("Type mismatch") {
        return Some("make both sides use the same type, or convert the value explicitly");
    }
    if message.contains("Missing newline") {
        return Some("add a line break at the end of the file");
    }
    if message.contains("Indentation") {
        return Some("use consistent spaces/tabs for the block indentation");
    }
    None
}

/// Renders an error with its source context.
pub fn render_error(err: &Error, source: &str, filename: &str) -> String {
    let mut out = format!("error: {}\n", err.message);
    if let Some(p) = err.pos {
        out.push_str(&format!("  --> {}:{}:{}\n", filename, p.line, p.col));
        if let Some(line) = source.lines().nth(p.line.saturating_sub(1)) {
            let num = p.line.to_string();
            let pad = " ".repeat(num.len());
            out.push_str(&format!("{} |\n", pad));
            out.push_str(&format!("{} | {}\n", num, line));
            out.push_str(&format!(
                "{} | {}^\n",
                pad,
                " ".repeat(p.col.saturating_sub(1))
            ));
        }
    }
    if let Some(help) = hint(&err.message) {
        out.push_str(&format!("help: {}\n", help));
    }
    out
}
