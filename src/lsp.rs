//! Minimal stdio Language Server Protocol implementation.
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufRead, Write};

fn send(out: &mut impl Write, value: Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(&value)?;
    write!(out, "Content-Length: {}\r\n\r\n", bytes.len())?;
    out.write_all(&bytes)?;
    out.flush()
}

fn receive(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("Content-Length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let n = length
        .filter(|n| *n <= 16 * 1024 * 1024)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid Content-Length"))?;
    let mut bytes = vec![0; n];
    input.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn diagnose(text: &str) -> Value {
    let has_import = text.lines().any(|line| line.starts_with("use "));
    let source = text
        .lines()
        .map(|line| if line.starts_with("use ") { "" } else { line })
        .collect::<Vec<_>>()
        .join("\n");
    let result = (|| {
        let mut program = crate::parser::parse(crate::lexer::lex(&source)?)?;
        if !program.fns.iter().any(|f| f.name == "main") {
            program.fns.push(crate::ast::FnDecl {
                name: "main".into(),
                type_params: vec![],
                external: None,
                params: vec![],
                ret: None,
                body: vec![],
                pos: crate::error::Pos::new(1, 1),
            });
        }
        crate::generics::expand(&mut program)?;
        crate::contracts::lower(&mut program)?;
        if !has_import {
            crate::check::check_program(&program)?;
        }
        Ok::<_, crate::error::Error>(())
    })();
    match result {
        Ok(()) => json!([]),
        Err(e) => {
            let pos = e.pos.unwrap_or(crate::error::Pos::new(1, 1));
            let line = pos.line.saturating_sub(1);
            let col = pos.col.saturating_sub(1);
            json!([{"range":{"start":{"line":line,"character":col},"end":{"line":line,"character":col+1}},
                "severity":1,"source":"rutter","message":e.message}])
        }
    }
}

fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|s| !s.is_empty() && !s.starts_with("__rutter_"))
        .map(str::to_string)
        .collect()
}

fn definition(text: &str, line: usize, character: usize) -> Option<(usize, usize, usize)> {
    let current = text.lines().nth(line)?;
    let chars: Vec<char> = current.chars().collect();
    let mut start = character.min(chars.len());
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    while start > 0 && ident(chars[start - 1]) {
        start -= 1;
    }
    let mut end = character.min(chars.len());
    while end < chars.len() && ident(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    if word.is_empty() {
        return None;
    }
    for (i, line) in text.lines().enumerate() {
        for prefix in ["fn ", "struct ", "enum ", "let mut ", "let "] {
            if let Some(offset) = line.find(prefix) {
                let after = &line[offset + prefix.len()..];
                let name: String = after.chars().take_while(|c| ident(*c)).collect();
                if name == word {
                    return Some((
                        i,
                        line[..offset + prefix.len()].encode_utf16().count(),
                        word.encode_utf16().count(),
                    ));
                }
            }
        }
    }
    None
}

pub fn serve() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    let mut documents: HashMap<String, String> = HashMap::new();
    while let Some(message) = receive(&mut input)? {
        let method = message["method"].as_str().unwrap_or("");
        let id = message.get("id").cloned();
        let params = &message["params"];
        let mut response = Value::Null;
        let mut reply = true;
        match method {
            "initialize" => {
                response = json!({"capabilities":{
                "textDocumentSync":1,"completionProvider":{},"definitionProvider":true
            }, "serverInfo":{"name":"Rutter"}})
            }
            "shutdown" => (),
            "exit" => break,
            "textDocument/didOpen" | "textDocument/didChange" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    let text = if method.ends_with("didOpen") {
                        params["textDocument"]["text"].as_str()
                    } else {
                        params["contentChanges"]
                            .as_array()
                            .and_then(|v| v.last())
                            .and_then(|v| v["text"].as_str())
                    };
                    if let Some(text) = text {
                        documents.insert(uri.into(), text.into());
                        send(
                            &mut output,
                            json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics",
                            "params":{"uri":uri,"diagnostics":diagnose(text)}}),
                        )?;
                    }
                }
                reply = false;
            }
            "textDocument/didClose" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    documents.remove(uri);
                    send(
                        &mut output,
                        json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics",
                        "params":{"uri":uri,"diagnostics":[]}}),
                    )?;
                }
                reply = false;
            }
            "textDocument/completion" => {
                let mut names = words("fn let mut if elif else while for in return struct enum match break continue pass not Int Float Bool Str List Option Result requires ensures print len push pop list_insert list_remove list_reverse list_clear list_extend list_slice list_contains list_index_of list_swap str_join");
                if let Some(text) = params["textDocument"]["uri"]
                    .as_str()
                    .and_then(|u| documents.get(u))
                {
                    names.extend(words(text));
                }
                response = json!({"isIncomplete":false,"items":names.into_iter().map(|n| json!({"label":n})).collect::<Vec<_>>()});
            }
            "textDocument/definition" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    if let Some(text) = documents.get(uri) {
                        let line = params["position"]["line"].as_u64().unwrap_or(0) as usize;
                        let ch = params["position"]["character"].as_u64().unwrap_or(0) as usize;
                        if let Some((l, c, len)) = definition(text, line, ch) {
                            response = json!({"uri":uri,"range":{"start":{"line":l,"character":c},"end":{"line":l,"character":c+len}}});
                        }
                    }
                }
            }
            _ => {
                if id.is_some() {
                    send(
                        &mut output,
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
                    )?;
                }
                reply = false;
            }
        }
        if reply {
            if let Some(id) = id {
                send(
                    &mut output,
                    json!({"jsonrpc":"2.0","id":id,"result":response}),
                )?;
            }
        }
    }
    Ok(())
}
