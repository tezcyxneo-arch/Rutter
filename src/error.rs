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
    out
}
