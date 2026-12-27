use crate::error::{Error, Pos};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    // Values
    Int(i64),
    Float(f64),
    Str(String),
    Ident(String),

    // Keywords
    Fn,
    Let,
    Mut,
    If,
    Elif,
    Else,
    While,
    For,
    In,
    Return,
    Break,
    Continue,
    Pass,
    True,
    False,
    Struct,
    Enum,
    Match,
    And,
    Or,
    Not,
    Pub,
    Impl,
    Trait,

    // Operators and punctuation
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    EqEq,
    NotEq,
    Bang,
    Lt,
    Le,
    Gt,
    Ge,
    Assign,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    Caret,
    CaretEq,
    Shl,
    Shr,
    ShlEq,
    ShrEq,
    Arrow,
    FatArrow,
    DotDot,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Colon,
    ColonColon,
    Semicolon,
    Question,
    Dot,
    Amp,
    AmpAmp,
    Pipe,
    PipePipe,
    LBrace,
    RBrace,

    // Struct
    Newline,
    Indent,
    Dedent,
    Eof,
}

impl Tok {
    pub fn describe(&self) -> String {
        match self {
            Tok::Int(v) => format!("integer `{}`", v),
            Tok::Float(v) => format!("decimal number `{}`", v),
            Tok::Str(_) => "metin".to_string(),
            Tok::Ident(s) => format!("`{}`", s),
            Tok::Fn => "`fn`".into(),
            Tok::Let => "`let`".into(),
            Tok::Mut => "`mut`".into(),
            Tok::If => "`if`".into(),
            Tok::Elif => "`elif`".into(),
            Tok::Else => "`else`".into(),
            Tok::While => "`while`".into(),
            Tok::For => "`for`".into(),
            Tok::In => "`in`".into(),
            Tok::Return => "`return`".into(),
            Tok::Break => "`break`".into(),
            Tok::Continue => "`continue`".into(),
            Tok::Pass => "`pass`".into(),
            Tok::True => "`true`".into(),
            Tok::False => "`false`".into(),
            Tok::Struct => "`struct`".into(),
            Tok::Enum => "`enum`".into(),
            Tok::Match => "`match`".into(),
            Tok::And => "`and`".into(),
            Tok::Or => "`or`".into(),
            Tok::Not => "`not`".into(),
            Tok::Pub => "`pub`".into(),
            Tok::Impl => "`impl`".into(),
            Tok::Trait => "`trait`".into(),
            Tok::Plus => "`+`".into(),
            Tok::Minus => "`-`".into(),
            Tok::Star => "`*`".into(),
            Tok::Slash => "`/`".into(),
            Tok::Percent => "`%`".into(),
            Tok::EqEq => "`==`".into(),
            Tok::NotEq => "`!=`".into(),
            Tok::Bang => "`!`".into(),
            Tok::Lt => "`<`".into(),
            Tok::Le => "`<=`".into(),
            Tok::Gt => "`>`".into(),
            Tok::Ge => "`>=`".into(),
            Tok::Assign => "`=`".into(),
            Tok::PlusEq => "`+=`".into(),
            Tok::MinusEq => "`-=`".into(),
            Tok::StarEq => "`*=`".into(),
            Tok::SlashEq => "`/=`".into(),
            Tok::PercentEq => "`%=`".into(),
            Tok::AmpEq => "`&=`".into(),
            Tok::PipeEq => "`|=`".into(),
            Tok::Caret => "`^`".into(),
            Tok::CaretEq => "`^=`".into(),
            Tok::Shl => "`<<`".into(),
            Tok::Shr => "`>>`".into(),
            Tok::ShlEq => "`<<=`".into(),
            Tok::ShrEq => "`>>=`".into(),
            Tok::Arrow => "`->`".into(),
            Tok::FatArrow => "`=>`".into(),
            Tok::DotDot => "`..`".into(),
            Tok::LParen => "`(`".into(),
            Tok::RParen => "`)`".into(),
            Tok::LBracket => "`[`".into(),
            Tok::RBracket => "`]`".into(),
            Tok::Comma => "`,`".into(),
            Tok::Colon => "`:`".into(),
            Tok::ColonColon => "`::`".into(),
            Tok::Semicolon => "`;`".into(),
            Tok::Question => "`?`".into(),
            Tok::Dot => "`.`".into(),
            Tok::Amp => "`&`".into(),
            Tok::AmpAmp => "`&&`".into(),
            Tok::Pipe => "`|`".into(),
            Tok::PipePipe => "`||`".into(),
            Tok::LBrace => "`{`".into(),
            Tok::RBrace => "`}`".into(),
            Tok::Newline => "end of line".into(),
            Tok::Indent => "girinti".into(),
            Tok::Dedent => "girinti sonu".into(),
            Tok::Eof => "end of file".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub pos: Pos,
}

fn keyword(word: &str) -> Option<Tok> {
    Some(match word {
        "fn" => Tok::Fn,
        "let" => Tok::Let,
        "mut" => Tok::Mut,
        "if" => Tok::If,
        "elif" => Tok::Elif,
        "else" => Tok::Else,
        "while" => Tok::While,
        "for" => Tok::For,
        "in" => Tok::In,
        "return" => Tok::Return,
        "break" => Tok::Break,
        "continue" => Tok::Continue,
        "pass" => Tok::Pass,
        "true" => Tok::True,
        "false" => Tok::False,
        "struct" => Tok::Struct,
        "enum" => Tok::Enum,
        "match" => Tok::Match,
        "and" => Tok::And,
        "or" => Tok::Or,
        "not" => Tok::Not,
        "pub" => Tok::Pub,
        "impl" => Tok::Impl,
        "trait" => Tok::Trait,
        _ => return None,
    })
}

/// Converts source code to tokens. Indentation levels become Indent/Dedent
/// tokens, Python-style. Tabs count as four spaces.
pub fn lex(source: &str) -> Result<Vec<Token>, Error> {
    // Skip the UTF-8 BOM that Windows editors may insert.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut tokens: Vec<Token> = Vec::new();
    let mut indents: Vec<usize> = vec![0];
    // While parenthesis, bracket, or brace depth is greater than zero,
    // Line endings and indentation are ignored inside multiline expressions.
    let mut depth: usize = 0;
    let mut last_line_no = 1;

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        last_line_no = line_no;
        let line: Vec<char> = raw_line.replace('\t', "    ").chars().collect();

        // Blank or comment line?
        let first_non_space = line.iter().position(|c| *c != ' ');
        let is_blank = match first_non_space {
            None => true,
            Some(i) => line[i] == '#',
        };
        if is_blank {
            continue;
        }

        let start;
        if depth == 0 {
            let indent = first_non_space.unwrap();
            let top = *indents.last().unwrap();
            if indent > top {
                indents.push(indent);
                tokens.push(Token {
                    tok: Tok::Indent,
                    pos: Pos::new(line_no, 1),
                });
            } else if indent < top {
                while indent < *indents.last().unwrap() {
                    indents.pop();
                    tokens.push(Token {
                        tok: Tok::Dedent,
                        pos: Pos::new(line_no, 1),
                    });
                }
                if indent != *indents.last().unwrap() {
                    return Err(Error::at(
                        "Indentation error: this line does not match any open block",
                        Pos::new(line_no, 1),
                    ));
                }
            }
            start = indent;
        } else {
            start = first_non_space.unwrap();
        }

        lex_line(&line, line_no, start, &mut tokens, &mut depth)?;
        if depth == 0 {
            tokens.push(Token {
                tok: Tok::Newline,
                pos: Pos::new(line_no, line.len() + 1),
            });
        }
    }

    if depth > 0 {
        return Err(Error::at(
            "Unclosed delimiter: missing `)`, `]`, or `}`",
            Pos::new(last_line_no, 1),
        ));
    }

    let last_line = source.lines().count().max(1);
    while indents.len() > 1 {
        indents.pop();
        tokens.push(Token {
            tok: Tok::Dedent,
            pos: Pos::new(last_line, 1),
        });
    }
    tokens.push(Token {
        tok: Tok::Eof,
        pos: Pos::new(last_line, 1),
    });
    Ok(tokens)
}

fn lex_line(
    chars: &[char],
    line_no: usize,
    start: usize,
    out: &mut Vec<Token>,
    depth: &mut usize,
) -> Result<(), Error> {
    let n = chars.len();
    let mut i = start;
    while i < n {
        let c = chars[i];
        if c == ' ' {
            i += 1;
            continue;
        }
        if c == '#' {
            break;
        }
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
            break;
        }
        let pos = Pos::new(line_no, i + 1);

        // Identifier / keyword
        if c.is_ascii_alphabetic() || c == '_' {
            let s = i;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[s..i].iter().collect();
            if word.starts_with("__rutter_") {
                return Err(Error::at("ayrilmis derleyici adi", pos));
            }
            let tok = keyword(&word).unwrap_or(Tok::Ident(word));
            out.push(Token { tok, pos });
            continue;
        }

        // Number
        if c.is_ascii_digit() {
            let s = i;
            while i < n && (chars[i].is_ascii_digit() || chars[i] == '_') {
                i += 1;
            }
            let is_float = i < n && chars[i] == '.' && i + 1 < n && chars[i + 1].is_ascii_digit();
            if is_float {
                i += 1;
                while i < n && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    i += 1;
                }
                let text: String = chars[s..i].iter().filter(|c| **c != '_').collect();
                let v: f64 = text
                    .parse()
                    .map_err(|_| Error::at(format!("Invalid decimal number: `{}`", text), pos))?;
                out.push(Token {
                    tok: Tok::Float(v),
                    pos,
                });
            } else {
                let text: String = chars[s..i].iter().filter(|c| **c != '_').collect();
                let v: i64 = text
                    .parse()
                    .map_err(|_| Error::at(format!("Number too large: `{}`", text), pos))?;
                out.push(Token {
                    tok: Tok::Int(v),
                    pos,
                });
            }
            continue;
        }

        // String
        if c == '"' {
            let open_pos = pos;
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < n {
                let ch = chars[i];
                if ch == '"' {
                    i += 1;
                    closed = true;
                    break;
                }
                if ch == '\\' {
                    i += 1;
                    if i >= n {
                        break;
                    }
                    let esc = chars[i];
                    let r = match esc {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        '\\' => '\\',
                        '"' => '"',
                        _ => {
                            return Err(Error::at(
                                format!("Unknown escape sequence: `\\{}`", esc),
                                Pos::new(line_no, i + 1),
                            ))
                        }
                    };
                    s.push(r);
                    i += 1;
                } else {
                    s.push(ch);
                    i += 1;
                }
            }
            if !closed {
                return Err(Error::at(
                    "Unterminated string: missing closing quote",
                    open_pos,
                ));
            }
            out.push(Token {
                tok: Tok::Str(s),
                pos,
            });
            continue;
        }

        // Three-character operators (checked before two-character ones)
        let next = if i + 1 < n { Some(chars[i + 1]) } else { None };
        let next2 = if i + 2 < n { Some(chars[i + 2]) } else { None };
        let three: Option<Tok> = match (c, next, next2) {
            ('<', Some('<'), Some('=')) => Some(Tok::ShlEq),
            ('>', Some('>'), Some('=')) => Some(Tok::ShrEq),
            _ => None,
        };
        if let Some(t) = three {
            out.push(Token { tok: t, pos });
            i += 3;
            continue;
        }

        // Two-character operators
        let two: Option<Tok> = match (c, next) {
            ('=', Some('=')) => Some(Tok::EqEq),
            ('=', Some('>')) => Some(Tok::FatArrow),
            ('!', Some('=')) => Some(Tok::NotEq),
            ('<', Some('=')) => Some(Tok::Le),
            ('>', Some('=')) => Some(Tok::Ge),
            ('-', Some('>')) => Some(Tok::Arrow),
            ('+', Some('=')) => Some(Tok::PlusEq),
            ('-', Some('=')) => Some(Tok::MinusEq),
            ('*', Some('=')) => Some(Tok::StarEq),
            ('/', Some('=')) => Some(Tok::SlashEq),
            ('%', Some('=')) => Some(Tok::PercentEq),
            ('<', Some('<')) => Some(Tok::Shl),
            ('>', Some('>')) => Some(Tok::Shr),
            ('&', Some('=')) => Some(Tok::AmpEq),
            ('|', Some('=')) => Some(Tok::PipeEq),
            ('^', Some('=')) => Some(Tok::CaretEq),
            ('.', Some('.')) => Some(Tok::DotDot),
            (':', Some(':')) => Some(Tok::ColonColon),
            ('&', Some('&')) => Some(Tok::AmpAmp),
            ('|', Some('|')) => Some(Tok::PipePipe),
            _ => None,
        };
        if let Some(t) = two {
            out.push(Token { tok: t, pos });
            i += 2;
            continue;
        }

        // Single-character operators
        let one: Option<Tok> = match c {
            '+' => Some(Tok::Plus),
            '-' => Some(Tok::Minus),
            '*' => Some(Tok::Star),
            '/' => Some(Tok::Slash),
            '%' => Some(Tok::Percent),
            '!' => Some(Tok::Bang),
            '=' => Some(Tok::Assign),
            '<' => Some(Tok::Lt),
            '|' => Some(Tok::Pipe),
            '>' => Some(Tok::Gt),
            ',' => Some(Tok::Comma),
            ':' => Some(Tok::Colon),
            ';' => Some(Tok::Semicolon),
            '?' => Some(Tok::Question),
            '.' => Some(Tok::Dot),
            '^' => Some(Tok::Caret),
            '&' => Some(Tok::Amp),
            '(' => {
                *depth += 1;
                Some(Tok::LParen)
            }
            '[' => {
                *depth += 1;
                Some(Tok::LBracket)
            }
            '{' => {
                *depth += 1;
                Some(Tok::LBrace)
            }
            ')' => {
                *depth = depth.saturating_sub(1);
                Some(Tok::RParen)
            }
            ']' => {
                *depth = depth.saturating_sub(1);
                Some(Tok::RBracket)
            }
            '}' => {
                *depth = depth.saturating_sub(1);
                Some(Tok::RBrace)
            }
            _ => None,
        };
        if let Some(t) = one {
            out.push(Token { tok: t, pos });
            i += 1;
            continue;
        }

        return Err(Error::at(format!("Unexpected character: `{}`", c), pos));
    }
    Ok(())
}
