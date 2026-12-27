use crate::ast::*;
use crate::error::{Error, Pos};
use crate::lexer::{Tok, Token};

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

pub fn parse(tokens: Vec<Token>) -> Result<Program, Error> {
    let mut p = Parser { tokens, pos: 0 };
    p.parse_program()
}

fn ffi_type(t: &Type, allow_unit: bool) -> Option<(Type, &'static str)> {
    match t {
        Type::Int => Some((Type::Int, "i64")),
        Type::Float => Some((Type::Float, "f64")),
        Type::Bool => Some((Type::Bool, "u8")),
        Type::Unit if allow_unit => Some((Type::Unit, "()")),
        Type::Named(n) => match n.as_str() {
            "CInt" => Some((Type::Int, "i32")),
            "CUInt" => Some((Type::Int, "u32")),
            "CFloat" => Some((Type::Float, "f32")),
            "CStr" => Some((Type::Str, "*const i8")),
            _ => None,
        },
        _ => None,
    }
}

fn is_type_name_word(w: &str) -> bool {
    matches!(w, "Int" | "Float" | "Bool" | "Str" | "Unit" | "List")
}

impl Parser {
    // ---- dusuk seviyeli yardimcilar ----

    fn peek(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    fn peek_tok(&self) -> &Tok {
        &self.peek().tok
    }

    fn peek_pos(&self) -> Pos {
        self.peek().pos
    }

    fn at(&self, t: &Tok) -> bool {
        self.peek_tok() == t
    }

    fn bump(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.at(t) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn err_here(&self, expected: &str) -> Error {
        Error::at(
            format!(
                "Expected {}, found {}",
                expected,
                self.peek_tok().describe()
            ),
            self.peek_pos(),
        )
    }

    fn expect(&mut self, t: &Tok, expected: &str) -> Result<Token, Error> {
        if self.at(t) {
            Ok(self.bump())
        } else {
            Err(self.err_here(expected))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Pos), Error> {
        let tok = self.peek().clone();
        match tok.tok {
            Tok::Ident(name) => {
                self.bump();
                Ok((name, tok.pos))
            }
            _ => Err(Error::at(
                format!("Expected {}, found {}", what, tok.tok.describe()),
                tok.pos,
            )),
        }
    }

    fn expect_newline(&mut self) -> Result<(), Error> {
        if self.at(&Tok::Newline)
            || self.at(&Tok::Eof)
            || self.at(&Tok::Dedent)
            || self.at(&Tok::RBrace)
            || self.at(&Tok::Comma)
        {
            self.eat(&Tok::Newline);
            Ok(())
        } else if self.at(&Tok::Semicolon) {
            while self.eat(&Tok::Semicolon) || self.eat(&Tok::Newline) {}
            Ok(())
        } else {
            let tok = self.peek();
            Err(Error::at(
                format!("Expected end of line, but found {}", tok.tok.describe()),
                tok.pos,
            ))
        }
    }

    fn eat_terminators(&mut self) {
        while self.eat(&Tok::Newline) || self.eat(&Tok::Semicolon) {}
    }

    // ---- program and functions ----

    fn parse_program(&mut self) -> Result<Program, Error> {
        let mut fns = Vec::new();
        let mut structs = Vec::new();
        let mut enums = Vec::new();
        let mut traits: Vec<TraitDecl> = Vec::new();
        let mut impls: Vec<ImplDecl> = Vec::new();
        let mut mods: Vec<(String, Pos)> = Vec::new();
        let mut tests = Vec::new();
        loop {
            while self.eat(&Tok::Newline) {}
            if self.at(&Tok::Eof) {
                break;
            }
            if self.at(&Tok::Fn) {
                fns.push(self.parse_fn(None)?);
            } else if matches!(self.peek_tok(), Tok::Ident(name) if name == "extern") {
                self.bump();
                let token = self.bump();
                let Tok::Str(library) = token.tok else {
                    return Err(Error::at(
                        "A library path is required for extern",
                        token.pos,
                    ));
                };
                fns.push(self.parse_fn(Some(library))?);
            } else if self.at(&Tok::Struct) {
                structs.push(self.parse_struct()?);
            } else if self.at(&Tok::Enum) {
                enums.push(self.parse_enum()?);
            } else if self.at(&Tok::Pub) {
                self.bump();
                if self.at(&Tok::Fn) {
                    fns.push(self.parse_fn(None)?);
                } else if self.at(&Tok::Struct) {
                    structs.push(self.parse_struct()?);
                } else if self.at(&Tok::Enum) {
                    enums.push(self.parse_enum()?);
                } else {
                    return Err(Error::at(
                        "`pub` can only be used before `fn`, `struct`, or `enum`",
                        self.peek_pos(),
                    ));
                }
            } else if self.at(&Tok::Impl) {
                let im = self.parse_impl()?;
                fns.extend(im.methods.clone());
                impls.push(im);
            } else if self.at(&Tok::Trait) {
                traits.push(self.parse_trait()?);
            } else if matches!(self.peek_tok(), Tok::Ident(name) if name == "mod") {
                let pos = self.peek_pos();
                self.bump();
                let (name, _) = self.expect_ident("module name")?;
                if self.eat(&Tok::Semicolon) {
                } else {
                    self.expect_newline()?;
                }
                mods.push((name, pos));
            } else if matches!(self.peek_tok(), Tok::Ident(name) if name == "test") {
                let pos = self.peek_pos();
                self.bump();
                let token = self.bump();
                let Tok::Str(name) = token.tok else {
                    return Err(Error::at("A test name must be a string", token.pos));
                };
                if tests.iter().any(|(n, _, _)| n == &name) {
                    return Err(Error::at("yinelenen test adi", pos));
                }
                if self.at(&Tok::Colon) {
                    self.bump();
                }
                let body = self.parse_block()?;
                let function = format!("__rutter_test_{}", tests.len());
                fns.push(FnDecl {
                    name: function.clone(),
                    type_params: vec![],
                    external: None,
                    params: vec![],
                    ret: None,
                    body,
                    pos,
                });
                tests.push((name, function, pos));
            } else {
                return Err(Error::at(
                    format!(
                        "Only `fn`, `struct`, or `enum` definitions are allowed at the top level, found {}",
                        self.peek_tok().describe()
                    ),
                    self.peek_pos(),
                ));
            }
        }
        Ok(Program {
            fns,
            structs,
            enums,
            traits,
            impls,
            mods,
            tests,
        })
    }

    fn parse_trait(&mut self) -> Result<TraitDecl, Error> {
        let kw = self.expect(&Tok::Trait, "`trait`")?;
        let (name, _) = self.expect_ident("trait name")?;
        let mut methods = Vec::new();
        if self.eat(&Tok::LBrace) {
            self.eat_terminators();
            while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
                if self.eat(&Tok::Newline) || self.eat(&Tok::Semicolon) {
                    continue;
                }
                let f = self.parse_fn(None)?;
                methods.push(TraitMethod {
                    name: f.name,
                    params: f.params,
                    ret: f.ret.unwrap_or(Type::Unit),
                    pos: f.pos,
                });
                self.eat_terminators();
            }
            self.expect(&Tok::RBrace, "`}`")?;
        } else {
            self.expect(&Tok::Colon, "`:`")?;
            self.expect_newline()?;
            if self.at(&Tok::Indent) {
                self.bump();
                while !self.at(&Tok::Dedent) && !self.at(&Tok::Eof) {
                    if self.eat(&Tok::Newline) {
                        continue;
                    }
                    let f = self.parse_fn(None)?;
                    methods.push(TraitMethod {
                        name: f.name,
                        params: f.params,
                        ret: f.ret.unwrap_or(Type::Unit),
                        pos: f.pos,
                    });
                }
                self.expect(&Tok::Dedent, "blok sonu")?;
            }
        }
        Ok(TraitDecl {
            name,
            methods,
            pos: kw.pos,
        })
    }

    fn parse_impl(&mut self) -> Result<ImplDecl, Error> {
        let kw = self.expect(&Tok::Impl, "`impl`")?;
        let (name, _) = self.expect_ident("impl target type")?;
        let mut trait_name = None;
        let mut target = name;
        if matches!(self.peek_tok(), Tok::For)
            || matches!(self.peek_tok(), Tok::Ident(s) if s == "for")
        {
            trait_name = Some(target.clone());
            self.bump();
            let (t, _) = self.expect_ident("impl target type")?;
            target = t;
        }
        let mut methods = Vec::new();
        if self.eat(&Tok::LBrace) {
            self.eat_terminators();
            while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
                if self.eat(&Tok::Newline) || self.eat(&Tok::Semicolon) {
                    continue;
                }
                let f = self.parse_fn(None)?;
                methods.push(f);
                self.eat_terminators();
            }
            self.expect(&Tok::RBrace, "`}`")?;
        } else {
            self.expect(&Tok::Colon, "`:`")?;
            self.expect_newline()?;
            if !self.at(&Tok::Indent) {
                return Err(Error::at("Expected indented impl body", self.peek_pos()));
            }
            self.bump();
            while !self.at(&Tok::Dedent) && !self.at(&Tok::Eof) {
                if self.eat(&Tok::Newline) {
                    continue;
                }
                let f = self.parse_fn(None)?;
                methods.push(f);
            }
            self.expect(&Tok::Dedent, "blok sonu")?;
        }
        Ok(ImplDecl {
            trait_name,
            target,
            methods,
            pos: kw.pos,
        })
    }

    fn parse_struct(&mut self) -> Result<StructDecl, Error> {
        let kw = self.expect(&Tok::Struct, "`struct`")?;
        let (name, _) = self.expect_ident("yapi adi")?;
        let mut type_params = Vec::new();
        if self.eat(&Tok::LBracket) || self.eat(&Tok::Lt) {
            loop {
                let (param, pos) = self.expect_ident("type parameter")?;
                if type_params.contains(&param) {
                    return Err(Error::at("yinelenen type parameter", pos));
                }
                type_params.push(param);
                if self.eat(&Tok::Comma) {
                    continue;
                }
                break;
            }
            if self.at(&Tok::RBracket) || self.at(&Tok::Gt) {
                self.bump();
            } else {
                return Err(Error::at("expected `]` or `>`", self.peek_pos()));
            }
        }
        if self.eat(&Tok::LBrace) {
            self.eat_terminators();
            let mut fields = Vec::new();
            while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
                if self.eat(&Tok::Newline) || self.eat(&Tok::Semicolon) || self.eat(&Tok::Comma) {
                    continue;
                }
                if self.at(&Tok::Fn) {
                    return Err(Error::at(
                        "Methods are defined at the top level as `fn name(self: &Struct)`",
                        self.peek_pos(),
                    ));
                }
                let (fname, fpos) = self.expect_ident("alan adi")?;
                self.expect(&Tok::Colon, "`:` (for field type)")?;
                let ty = self.parse_type()?;
                if self.eat(&Tok::Comma) {}
                self.eat_terminators();
                fields.push(FieldDecl {
                    name: fname,
                    ty,
                    pos: fpos,
                });
            }
            self.expect(&Tok::RBrace, "`}`")?;
            if fields.is_empty() {
                return Err(Error::at(
                    format!("Struct `{}` must have at least one field", name),
                    kw.pos,
                ));
            }
            return Ok(StructDecl {
                name,
                type_params: type_params.clone(),
                fields,
                pos: kw.pos,
            });
        }
        self.expect(&Tok::Colon, "`:`")?;
        self.expect_newline()?;
        if !self.at(&Tok::Indent) {
            return Err(Error::at(
                format!("Expected an indented field list for struct `{}`", name),
                self.peek_pos(),
            ));
        }
        self.bump();
        let mut fields = Vec::new();
        while !self.at(&Tok::Dedent) && !self.at(&Tok::Eof) {
            if self.eat(&Tok::Newline) {
                continue;
            }
            if self.at(&Tok::Fn) {
                return Err(Error::at(
                    "Methods are defined at the top level as `fn name(self: &Struct)`",
                    self.peek_pos(),
                ));
            }
            let (fname, fpos) = self.expect_ident("alan adi")?;
            self.expect(&Tok::Colon, "`:` (for field type)")?;
            let ty = self.parse_type()?;
            self.expect_newline()?;
            fields.push(FieldDecl {
                name: fname,
                ty,
                pos: fpos,
            });
        }
        self.expect(&Tok::Dedent, "blok sonu")?;
        if fields.is_empty() {
            return Err(Error::at(
                format!("Struct `{}` must have at least one field", name),
                kw.pos,
            ));
        }
        Ok(StructDecl {
            name,
            type_params,
            fields,
            pos: kw.pos,
        })
    }

    fn parse_enum(&mut self) -> Result<EnumDecl, Error> {
        let kw = self.expect(&Tok::Enum, "`enum`")?;
        let (name, _) = self.expect_ident("enum adi")?;
        let mut type_params = Vec::new();
        if self.eat(&Tok::LBracket) || self.eat(&Tok::Lt) {
            loop {
                let (param, pos) = self.expect_ident("type parameter")?;
                if type_params.contains(&param) {
                    return Err(Error::at("yinelenen type parameter", pos));
                }
                type_params.push(param);
                if self.eat(&Tok::Comma) {
                    continue;
                }
                break;
            }
            if self.at(&Tok::RBracket) || self.at(&Tok::Gt) {
                self.bump();
            } else {
                return Err(Error::at("expected `]` or `>`", self.peek_pos()));
            }
        }
        if self.eat(&Tok::LBrace) {
            self.eat_terminators();
            let mut variants = Vec::new();
            while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
                if self.eat(&Tok::Newline) || self.eat(&Tok::Semicolon) || self.eat(&Tok::Comma) {
                    continue;
                }
                let (vname, vpos) = self.expect_ident("variant name")?;
                let mut fields = Vec::new();
                if self.eat(&Tok::LParen) {
                    if !self.at(&Tok::RParen) {
                        loop {
                            fields.push(self.parse_type()?);
                            if self.eat(&Tok::Comma) {
                                if self.at(&Tok::RParen) {
                                    break;
                                }
                                continue;
                            }
                            break;
                        }
                    }
                    self.expect(&Tok::RParen, "`)`")?;
                }
                if self.eat(&Tok::Comma) {}
                self.eat_terminators();
                variants.push(VariantDecl {
                    name: vname,
                    fields,
                    pos: vpos,
                });
            }
            self.expect(&Tok::RBrace, "`}`")?;
            if variants.is_empty() {
                return Err(Error::at(
                    format!("Enum `{}` must have at least one variant", name),
                    kw.pos,
                ));
            }
            return Ok(EnumDecl {
                name,
                type_params: type_params.clone(),
                variants,
                pos: kw.pos,
            });
        }
        self.expect(&Tok::Colon, "`:`")?;
        self.expect_newline()?;
        if !self.at(&Tok::Indent) {
            return Err(Error::at(
                format!("Expected an indented variant list for enum `{}`", name),
                self.peek_pos(),
            ));
        }
        self.bump();
        let mut variants = Vec::new();
        while !self.at(&Tok::Dedent) && !self.at(&Tok::Eof) {
            if self.eat(&Tok::Newline) {
                continue;
            }
            let (vname, vpos) = self.expect_ident("variant name")?;
            let mut fields = Vec::new();
            if self.eat(&Tok::LParen) {
                if !self.at(&Tok::RParen) {
                    loop {
                        fields.push(self.parse_type()?);
                        if self.eat(&Tok::Comma) {
                            if self.at(&Tok::RParen) {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                self.expect(&Tok::RParen, "`)`")?;
            }
            self.expect_newline()?;
            variants.push(VariantDecl {
                name: vname,
                fields,
                pos: vpos,
            });
        }
        self.expect(&Tok::Dedent, "blok sonu")?;
        if variants.is_empty() {
            return Err(Error::at(
                format!("Enum `{}` must have at least one variant", name),
                kw.pos,
            ));
        }
        Ok(EnumDecl {
            name,
            type_params,
            variants,
            pos: kw.pos,
        })
    }

    fn parse_fn(&mut self, library: Option<String>) -> Result<FnDecl, Error> {
        let kw = self.expect(&Tok::Fn, "`fn`")?;
        let (name, _) = self.expect_ident("function name")?;
        let mut type_params = Vec::new();
        if self.eat(&Tok::LBracket) || self.eat(&Tok::Lt) {
            loop {
                let (param, pos) = self.expect_ident("type parameter")?;
                if type_params.contains(&param) {
                    return Err(Error::at("yinelenen type parameter", pos));
                }
                type_params.push(param);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            if !self.eat(&Tok::RBracket) {
                self.expect(&Tok::Gt, "`>`")?;
            }
        }
        self.expect(&Tok::LParen, "`(`")?;

        let mut params = Vec::new();
        if !self.at(&Tok::RParen) {
            loop {
                let (pname, ppos) = self.expect_ident("parameter name")?;
                self.expect(&Tok::Colon, "`:` (for parameter type)")?;
                let ty = self.parse_type()?;
                params.push(Param {
                    name: pname,
                    ty,
                    pos: ppos,
                });
                if self.eat(&Tok::Comma) {
                    if self.at(&Tok::RParen) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(&Tok::RParen, "`)`")?;

        let ret = if self.eat(&Tok::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };

        let (body, external, ret) = if let Some(library) = library {
            if !type_params.is_empty() {
                return Err(Error::at("extern jenerik olamaz", kw.pos));
            }
            let mut abi = Vec::new();
            for p in &mut params {
                let (t, a) = ffi_type(&p.ty, false)
                    .ok_or_else(|| Error::at("Unsupported C ABI parameter", p.pos))?;
                p.ty = t;
                abi.push(a.to_string());
            }
            let (ret, abi_ret) = ffi_type(ret.as_ref().unwrap_or(&Type::Unit), true)
                .ok_or_else(|| Error::at("Unsupported C ABI return type", kw.pos))?;
            if library.starts_with("python:")
                && (abi.iter().any(|a| a == "*const i8") || abi_ret == "*const i8")
            {
                return Err(Error::at(
                    "The Python bridge currently supports numeric and Bool types",
                    kw.pos,
                ));
            }
            self.expect_newline()?;
            (
                vec![],
                Some(External {
                    library,
                    params: abi,
                    ret: abi_ret.into(),
                }),
                Some(ret),
            )
        } else {
            if self.at(&Tok::Colon) {
                self.bump();
            }
            (self.parse_block()?, None, ret)
        };
        Ok(FnDecl {
            name,
            type_params,
            external,
            params,
            ret,
            body,
            pos: kw.pos,
        })
    }

    fn parse_type(&mut self) -> Result<Type, Error> {
        let tok = self.peek().clone();
        match &tok.tok {
            Tok::Amp => {
                self.bump();
                let mutable = self.eat(&Tok::Mut);
                let inner = self.parse_type()?;
                Ok(if mutable {
                    Type::RefMut(Box::new(inner))
                } else {
                    Type::Ref(Box::new(inner))
                })
            }
            Tok::LParen => {
                self.bump();
                if self.at(&Tok::RParen) {
                    self.bump();
                    return Ok(Type::Unit);
                }
                let first = self.parse_type()?;
                if self.eat(&Tok::Comma) {
                    let mut items = vec![first];
                    if !self.at(&Tok::RParen) {
                        loop {
                            items.push(self.parse_type()?);
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                            if self.at(&Tok::RParen) {
                                break;
                            }
                        }
                    }
                    self.expect(&Tok::RParen, "`)`")?;
                    return Ok(Type::Tuple(items));
                }
                self.expect(&Tok::RParen, "`)`")?;
                Ok(first)
            }
            Tok::Ident(name) => {
                self.bump();
                match name.as_str() {
                    "Int" => Ok(Type::Int),
                    "Float" => Ok(Type::Float),
                    "Bool" => Ok(Type::Bool),
                    "Str" | "String" => Ok(Type::Str),
                    "Unit" => Ok(Type::Unit),
                    "Fn" if self.at(&Tok::LParen) => {
                        self.bump();
                        let mut params = Vec::new();
                        if !self.at(&Tok::RParen) {
                            loop {
                                params.push(self.parse_type()?);
                                if !self.eat(&Tok::Comma) {
                                    break;
                                }
                                if self.at(&Tok::RParen) {
                                    break;
                                }
                            }
                        }
                        self.expect(&Tok::RParen, "`)`")?;
                        self.expect(&Tok::Arrow, "`->`")?;
                        let ret = self.parse_type()?;
                        Ok(Type::Func(params, Box::new(ret)))
                    }
                    "Option" | "Result" if self.at(&Tok::LBracket) || self.at(&Tok::Lt) => {
                        let close = if self.eat(&Tok::LBracket) {
                            Tok::RBracket
                        } else {
                            Tok::Gt
                        };
                        let first = self.parse_type()?;
                        let mut args = vec![first.to_string()];
                        if name == "Result" {
                            self.expect(&Tok::Comma, "`,`")?;
                            args.push(self.parse_type()?.to_string());
                        }
                        self.expect(&close, "`]`/`>`")?;
                        Ok(Type::Named(format!("{}[{}]", name, args.join(", "))))
                    }
                    "List" | "Vec" => {
                        let close = if self.eat(&Tok::LBracket) {
                            Tok::RBracket
                        } else {
                            self.expect(&Tok::Lt, "`<`")?;
                            Tok::Gt
                        };
                        let inner = self.parse_type()?;
                        self.expect(&close, "`]`/`>`")?;
                        Ok(Type::List(Box::new(inner)))
                    }
                    "Box" => {
                        let close = if self.eat(&Tok::LBracket) {
                            Tok::RBracket
                        } else {
                            self.expect(&Tok::Lt, "`<`")?;
                            Tok::Gt
                        };
                        let inner = self.parse_type()?;
                        self.expect(&close, "`]`/`>`")?;
                        Ok(Type::Boxed(Box::new(inner)))
                    }
                    other => {
                        if is_type_name_word(other) {
                            return Err(Error::at(
                                format!("`{}` cannot be used as a type name", other),
                                tok.pos,
                            ));
                        }
                        // Generic named type: Name[T] or Name<T>
                        if self.at(&Tok::LBracket) || self.at(&Tok::Lt) {
                            let close = if self.eat(&Tok::LBracket) {
                                Tok::RBracket
                            } else {
                                self.bump();
                                Tok::Gt
                            };
                            let mut args = Vec::new();
                            loop {
                                args.push(self.parse_type()?.to_string());
                                if !self.eat(&Tok::Comma) {
                                    break;
                                }
                            }
                            self.expect(&close, "`]`/`>`")?;
                            return Ok(Type::Named(format!("{}[{}]", other, args.join(", "))));
                        }
                        Ok(Type::Named(other.to_string()))
                    }
                }
            }
            _ => Err(Error::at(
                format!("Expected a type, found {}", tok.tok.describe()),
                tok.pos,
            )),
        }
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, Error> {
        // Brace-style block: { stmt; stmt; }
        if self.eat(&Tok::LBrace) {
            self.eat_terminators();
            let mut stmts = Vec::new();
            while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
                if self.eat(&Tok::Newline) || self.eat(&Tok::Semicolon) {
                    continue;
                }
                stmts.push(self.parse_stmt()?);
                self.eat_terminators();
            }
            self.expect(&Tok::RBrace, "`}`")?;
            return Ok(stmts);
        }

        // Indentation-style block (legacy)
        self.expect_newline()?;
        if !self.at(&Tok::Indent) {
            return Err(Error::at(
                "Expected an indented block after `:` or `{`",
                self.peek_pos(),
            ));
        }
        self.bump();
        let mut stmts = Vec::new();
        while !self.at(&Tok::Dedent) && !self.at(&Tok::Eof) {
            if self.eat(&Tok::Newline) {
                continue;
            }
            stmts.push(self.parse_stmt()?);
        }
        if !self.eat(&Tok::Dedent) {
            return Err(Error::at(
                "Block was not closed (indentation error)",
                self.peek_pos(),
            ));
        }
        Ok(stmts)
    }

    // ---- deyimler ----

    fn parse_stmt(&mut self) -> Result<Stmt, Error> {
        let pos = self.peek_pos();
        match self.peek_tok() {
            Tok::Let => self.parse_let(),
            Tok::If => self.parse_if(),
            Tok::While => self.parse_while(),
            Tok::For => self.parse_for(),
            Tok::Match => self.parse_match(),
            Tok::Return => {
                self.bump();
                let value = if self.at(&Tok::Newline)
                    || self.at(&Tok::Semicolon)
                    || self.at(&Tok::RBrace)
                {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                self.eat_terminators();
                Ok(Stmt::Return { value, pos })
            }
            Tok::Break => {
                self.bump();
                self.eat_terminators();
                Ok(Stmt::Break { pos })
            }
            Tok::Continue => {
                self.bump();
                self.eat_terminators();
                Ok(Stmt::Continue { pos })
            }
            Tok::Pass => {
                self.bump();
                self.eat_terminators();
                Ok(Stmt::Pass { pos })
            }
            _ => self.parse_expr_or_assign(),
        }
    }

    fn parse_let(&mut self) -> Result<Stmt, Error> {
        let kw = self.expect(&Tok::Let, "`let`")?;
        let mutable = self.eat(&Tok::Mut);
        let (name, _) = self.expect_ident("variable name")?;
        let ty = if self.eat(&Tok::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&Tok::Assign, "`=` (for initial value)")?;
        let init = self.parse_expr()?;
        self.expect_newline()?;
        Ok(Stmt::Let {
            name,
            ty,
            mutable,
            init,
            pos: kw.pos,
        })
    }

    fn parse_if(&mut self) -> Result<Stmt, Error> {
        let kw = self.expect(&Tok::If, "`if`")?;
        let cond = self.parse_expr()?;
        if self.at(&Tok::Colon) {
            self.bump();
        }
        let then_body = self.parse_block()?;

        let mut elifs = Vec::new();
        loop {
            if self.at(&Tok::Elif) {
                self.bump();
                let c = self.parse_expr()?;
                if self.at(&Tok::Colon) {
                    self.bump();
                }
                let b = self.parse_block()?;
                elifs.push((c, b));
                continue;
            }
            // Rust-style: else if
            if self.at(&Tok::Else)
                && matches!(self.tokens.get(self.pos + 1).map(|t| &t.tok), Some(Tok::If))
            {
                self.bump(); // else
                self.bump(); // if
                let c = self.parse_expr()?;
                if self.at(&Tok::Colon) {
                    self.bump();
                }
                let b = self.parse_block()?;
                elifs.push((c, b));
                continue;
            }
            break;
        }

        let else_body = if self.at(&Tok::Else) {
            self.bump();
            if self.at(&Tok::Colon) {
                self.bump();
            }
            Some(self.parse_block()?)
        } else {
            None
        };

        Ok(Stmt::If {
            cond,
            then_body,
            elifs,
            else_body,
            pos: kw.pos,
        })
    }

    fn parse_while(&mut self) -> Result<Stmt, Error> {
        let kw = self.expect(&Tok::While, "`while`")?;
        let cond = self.parse_expr()?;
        if self.at(&Tok::Colon) {
            self.bump();
        }
        let body = self.parse_block()?;
        Ok(Stmt::While {
            cond,
            body,
            pos: kw.pos,
        })
    }

    fn parse_for(&mut self) -> Result<Stmt, Error> {
        let kw = self.expect(&Tok::For, "`for`")?;
        let (var, _) = self.expect_ident("loop variable")?;
        self.expect(&Tok::In, "`in`")?;
        let first = self.parse_expr()?;
        if self.eat(&Tok::DotDot) {
            let end = self.parse_expr()?;
            if self.at(&Tok::Colon) {
                self.bump();
            }
            let body = self.parse_block()?;
            Ok(Stmt::For {
                var,
                start: first,
                end,
                body,
                pos: kw.pos,
            })
        } else {
            if self.at(&Tok::Colon) {
                self.bump();
            }
            let body = self.parse_block()?;
            Ok(Stmt::ForIn {
                var,
                iter: first,
                body,
                pos: kw.pos,
            })
        }
    }

    fn parse_match(&mut self) -> Result<Stmt, Error> {
        let kw = self.expect(&Tok::Match, "`match`")?;
        let scrutinee = self.parse_expr()?;
        // Rust-style: match expr { arms }
        if self.eat(&Tok::LBrace) {
            self.eat_terminators();
            let mut arms = Vec::new();
            while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
                if self.eat(&Tok::Newline) || self.eat(&Tok::Semicolon) || self.eat(&Tok::Comma) {
                    continue;
                }
                let pattern = self.parse_pattern()?;
                if self.eat(&Tok::FatArrow) {
                    // arm body: block or single statement/expression-as-statement
                } else {
                    self.expect(&Tok::Colon, "`=>` or `:`")?;
                }
                let body = if self.at(&Tok::LBrace) {
                    self.parse_block()?
                } else {
                    // single statement then optional comma
                    let stmt = self.parse_stmt()?;
                    vec![stmt]
                };
                arms.push(MatchArm { pattern, body });
                if self.eat(&Tok::Comma) {}
                self.eat_terminators();
            }
            self.expect(&Tok::RBrace, "`}`")?;
            if arms.is_empty() {
                return Err(Error::at("`match` en az bir desen dali icermeli", kw.pos));
            }
            return Ok(Stmt::Match {
                scrutinee,
                arms,
                pos: kw.pos,
            });
        }

        // Legacy indent style
        self.expect(&Tok::Colon, "`:`")?;
        self.expect_newline()?;
        if !self.at(&Tok::Indent) {
            return Err(Error::at(
                "Expected indented pattern branches after `match`",
                self.peek_pos(),
            ));
        }
        self.bump();
        let mut arms = Vec::new();
        while !self.at(&Tok::Dedent) && !self.at(&Tok::Eof) {
            if self.eat(&Tok::Newline) {
                continue;
            }
            let pattern = self.parse_pattern()?;
            if !self.eat(&Tok::FatArrow) {
                self.expect(&Tok::Colon, "`:`")?;
            }
            let body = self.parse_block()?;
            arms.push(MatchArm { pattern, body });
        }
        self.expect(&Tok::Dedent, "`match` blok sonu")?;
        if arms.is_empty() {
            return Err(Error::at("`match` en az bir desen dali icermeli", kw.pos));
        }
        Ok(Stmt::Match {
            scrutinee,
            arms,
            pos: kw.pos,
        })
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Error> {
        let tok = self.peek().clone();
        match &tok.tok {
            Tok::Int(v) => {
                let v = *v;
                self.bump();
                return Ok(Pattern::Literal(PatternLit::Int(v), tok.pos));
            }
            Tok::Float(v) => {
                let v = *v;
                self.bump();
                return Ok(Pattern::Literal(PatternLit::Float(v), tok.pos));
            }
            Tok::Str(s) => {
                let s = s.clone();
                self.bump();
                return Ok(Pattern::Literal(PatternLit::Str(s), tok.pos));
            }
            Tok::True | Tok::False => {
                let value = matches!(tok.tok, Tok::True);
                self.bump();
                return Ok(Pattern::Literal(PatternLit::Bool(value), tok.pos));
            }
            Tok::Minus => {
                self.bump();
                let next = self.peek().clone();
                return match next.tok {
                    Tok::Int(v) => {
                        self.bump();
                        let Some(v) = v.checked_neg() else {
                            return Err(Error::at("Integer literal out of range", next.pos));
                        };
                        Ok(Pattern::Literal(PatternLit::Int(v), tok.pos))
                    }
                    Tok::Float(v) => {
                        self.bump();
                        Ok(Pattern::Literal(PatternLit::Float(-v), tok.pos))
                    }
                    other => Err(Error::at(
                        format!(
                            "Expected a number after `-` in a pattern, found {}",
                            other.describe()
                        ),
                        next.pos,
                    )),
                };
            }
            _ => (),
        }
        let mut first = match &tok.tok {
            Tok::Ident(name) => {
                self.bump();
                name.clone()
            }
            other => {
                return Err(Error::at(
                    format!(
                    "Expected a pattern (`_`, a literal, a binding, or `Enum.Variant`), found {}",
                    other.describe()
                ),
                    tok.pos,
                ))
            }
        };
        if first == "_" {
            return Ok(Pattern::Wildcard);
        }
        if self.at(&Tok::LBracket) || self.at(&Tok::Lt) {
            // Generic enum pattern: Name[T,...].Variant
            let close = if self.eat(&Tok::LBracket) {
                Tok::RBracket
            } else {
                Tok::Gt
            };
            let mut types = Vec::new();
            loop {
                types.push(self.parse_type()?.to_string());
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(&close, "`]`/`>`")?;
            first = format!("{}[{}]", first, types.join(", "));
        } else if !(self.at(&Tok::Dot) || self.at(&Tok::ColonColon)) {
            return Ok(Pattern::Binding(first, tok.pos));
        }
        if !self.eat(&Tok::Dot) {
            self.expect(&Tok::ColonColon, "`::`")?;
        }
        let (variant, _) = self.expect_ident("variant name")?;
        let mut bindings = Vec::new();
        if self.eat(&Tok::LParen) {
            if !self.at(&Tok::RParen) {
                loop {
                    let (b, _) = self.expect_ident("baglayici adi")?;
                    bindings.push(b);
                    if self.eat(&Tok::Comma) {
                        if self.at(&Tok::RParen) {
                            break;
                        }
                        continue;
                    }
                    break;
                }
            }
            self.expect(&Tok::RParen, "`)`")?;
        }
        Ok(Pattern::Variant {
            enum_name: first,
            variant,
            bindings,
            pos: tok.pos,
        })
    }

    fn parse_expr_or_assign(&mut self) -> Result<Stmt, Error> {
        let pos = self.peek_pos();
        let first = self.parse_expr()?;

        let op = match self.peek_tok() {
            Tok::Assign => Some(AssignOp::Set),
            Tok::PlusEq => Some(AssignOp::Add),
            Tok::MinusEq => Some(AssignOp::Sub),
            Tok::StarEq => Some(AssignOp::Mul),
            Tok::SlashEq => Some(AssignOp::Div),
            Tok::PercentEq => Some(AssignOp::Mod),
            Tok::AmpEq => Some(AssignOp::BitAnd),
            Tok::PipeEq => Some(AssignOp::BitOr),
            Tok::CaretEq => Some(AssignOp::BitXor),
            Tok::ShlEq => Some(AssignOp::Shl),
            Tok::ShrEq => Some(AssignOp::Shr),
            _ => None,
        };
        let Some(op) = op else {
            self.expect_newline()?;
            return Ok(Stmt::Expr(first));
        };
        let op_pos = self.peek_pos();
        self.bump();

        let target = match first {
            Expr::Var(name, _) => LValue::Var { name },
            Expr::Index { target, index, .. } => match *target {
                Expr::Var(name, _) => LValue::Index { name, index: *index },
                _ => {
                    return Err(Error::at(
                        "Unsupported assignment target: use `x = ...`, `xs[i] = ...`, or `object.field = ...`",
                        op_pos,
                    ))
                }
            },
            Expr::Dot { target, name: field, args: None, .. } => {
                // flatten nested field: a.b.c -> root a, fields [b,c]
                fn flatten(mut expr: Expr, last: String) -> Option<(String, Vec<String>)> {
                    let mut path = vec![last];
                    loop {
                        match expr {
                            Expr::Var(name, _) => { path.reverse(); return Some((name, path)); }
                            Expr::Dot { target, name, args: None, .. } => { path.push(name); expr = *target; }
                            _ => return None,
                        }
                    }
                }
                if let Some((name, fields)) = flatten(*target, field) {
                    LValue::Field { name, fields }
                } else {
                    return Err(Error::at(
                        "Field assignment only supports `variable.field = ...` (nested fields allowed)",
                        op_pos,
                    ));
                }
            },
            other => {
                return Err(Error::at(
                    format!(
                        "Invalid assignment: expected a variable, `xs[i]`, or `object.field` before `=` (line {})",
                        other.pos().line
                    ),
                    op_pos,
                ))
            }
        };

        let value = self.parse_expr()?;
        self.expect_newline()?;
        Ok(Stmt::Assign {
            target,
            op,
            value,
            pos,
        })
    }

    // ---- expressions (precedence: or < and < not/! < comparison < addition < multiplication < unary < postfix) ----

    fn parse_expr(&mut self) -> Result<Expr, Error> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_and()?;
        while self.at(&Tok::Or) || self.at(&Tok::PipePipe) {
            let op_pos = self.bump().pos;
            let right = self.parse_and()?;
            left = Expr::Binary {
                op: BinOp::Or,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_not()?;
        while self.at(&Tok::And) || self.at(&Tok::AmpAmp) {
            let op_pos = self.bump().pos;
            let right = self.parse_not()?;
            left = Expr::Binary {
                op: BinOp::And,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expr, Error> {
        if self.at(&Tok::Not) || self.at(&Tok::Bang) {
            let p = self.bump().pos;
            let inner = self.parse_not()?;
            Ok(Expr::Unary {
                op: UnOp::Not,
                expr: Box::new(inner),
                pos: p,
            })
        } else {
            self.parse_cmp()
        }
    }

    fn parse_cmp(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_bitor()?;
        loop {
            let op = match self.peek_tok() {
                Tok::EqEq => BinOp::Eq,
                Tok::NotEq => BinOp::NotEq,
                Tok::Lt => BinOp::Lt,
                Tok::Le => BinOp::Le,
                Tok::Gt => BinOp::Gt,
                Tok::Ge => BinOp::Ge,
                _ => break,
            };
            let op_pos = self.bump().pos;
            let right = self.parse_bitor()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_bitor(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_bitxor()?;
        while self.at(&Tok::Pipe) {
            let op_pos = self.bump().pos;
            let right = self.parse_bitxor()?;
            left = Expr::Binary {
                op: BinOp::BitOr,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_bitand()?;
        while self.at(&Tok::Caret) {
            let op_pos = self.bump().pos;
            let right = self.parse_bitand()?;
            left = Expr::Binary {
                op: BinOp::BitXor,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_bitand(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_shift()?;
        while self.at(&Tok::Amp) {
            let op_pos = self.bump().pos;
            let right = self.parse_shift()?;
            left = Expr::Binary {
                op: BinOp::BitAnd,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_shift(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_add()?;
        loop {
            let op = match self.peek_tok() {
                Tok::Shl => BinOp::Shl,
                Tok::Shr => BinOp::Shr,
                _ => break,
            };
            let op_pos = self.bump().pos;
            let right = self.parse_add()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_add(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_mul()?;
        loop {
            let op = match self.peek_tok() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => break,
            };
            let op_pos = self.bump().pos;
            let right = self.parse_mul()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_mul(&mut self) -> Result<Expr, Error> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek_tok() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::Percent => BinOp::Mod,
                _ => break,
            };
            let op_pos = self.bump().pos;
            let right = self.parse_unary()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
                pos: op_pos,
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, Error> {
        match self.peek_tok() {
            Tok::Minus => {
                let p = self.bump().pos;
                let inner = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnOp::Neg,
                    expr: Box::new(inner),
                    pos: p,
                })
            }
            Tok::Amp => {
                let p = self.bump().pos;
                let mutable = self.eat(&Tok::Mut);
                let inner = self.parse_unary()?;
                Ok(Expr::Ref {
                    mutable,
                    target: Box::new(inner),
                    pos: p,
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_call_args(&mut self) -> Result<Vec<Expr>, Error> {
        self.expect(&Tok::LParen, "`(`")?;
        let mut args = Vec::new();
        if !self.at(&Tok::RParen) {
            loop {
                args.push(self.parse_expr()?);
                if self.eat(&Tok::Comma) {
                    if self.at(&Tok::RParen) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(&Tok::RParen, "`)` (to close the call)")?;
        Ok(args)
    }

    fn parse_postfix(&mut self) -> Result<Expr, Error> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.at(&Tok::LParen) {
                let pos = expr.pos();
                let name = match expr {
                    Expr::Var(name, _) => name,
                    _ => {
                        return Err(Error::at(
                            "Only function names can be called (e.g. `fib(10)`)",
                            pos,
                        ))
                    }
                };
                let args = self.parse_call_args()?;
                expr = Expr::Call { name, args, pos };
            } else if self.at(&Tok::Bang)
                && matches!(
                    self.tokens.get(self.pos + 1).map(|t| &t.tok),
                    Some(Tok::LParen)
                )
                && matches!(expr, Expr::Var(..))
            {
                let pos = expr.pos();
                let Expr::Var(name, _) = expr else {
                    unreachable!()
                };
                self.bump(); // '!'
                let args = self.parse_call_args()?;
                expr = Expr::Call { name, args, pos };
            } else if self.at(&Tok::Dot) || self.at(&Tok::ColonColon) {
                let pos = self.bump().pos;
                let fname = if let Tok::Int(n) = self.peek_tok().clone() {
                    self.bump();
                    n.to_string()
                } else if let Tok::Float(f) = self.peek_tok().clone() {
                    // Lexer may tokenize `p.1.0` as Dot Float(1.0). Split into tuple indices.
                    let s = format!("{:?}", f);
                    if let Some((a, b)) = s.split_once('.') {
                        let bval: i64 = b.parse().unwrap_or(0);
                        let cur_pos = self.peek().pos;
                        // Replace current Float token with Dot, insert Int after it.
                        self.tokens[self.pos] = Token {
                            tok: Tok::Dot,
                            pos: cur_pos,
                        };
                        self.tokens.insert(
                            self.pos + 1,
                            Token {
                                tok: Tok::Int(bval),
                                pos: cur_pos,
                            },
                        );
                        a.to_string()
                    } else {
                        let (fname, _) = self.expect_ident("alan veya metot adi")?;
                        fname
                    }
                } else {
                    let (fname, _) = self.expect_ident("alan veya metot adi")?;
                    fname
                };
                let args = if self.at(&Tok::LParen) {
                    Some(self.parse_call_args()?)
                } else {
                    None
                };
                expr = Expr::Dot {
                    target: Box::new(expr),
                    name: fname,
                    args,
                    pos,
                };
            } else if self.at(&Tok::Question) {
                let pos = self.bump().pos;
                expr = Expr::Try {
                    expr: Box::new(expr),
                    pos,
                };
            } else if self.at(&Tok::LBracket) {
                // A type argument list followed by a call is a generic call.
                let mut depth = 0usize;
                let mut end = None;
                for i in self.pos..self.tokens.len() {
                    match self.tokens[i].tok {
                        Tok::LBracket => depth += 1,
                        Tok::RBracket => {
                            depth -= 1;
                            if depth == 0 {
                                end = Some(i);
                                break;
                            }
                        }
                        Tok::Newline | Tok::Eof => break,
                        _ => (),
                    }
                }
                if matches!(expr, Expr::Var(..))
                    && end
                        .is_some_and(|i| self.tokens.get(i + 1).is_some_and(|t| t.tok == Tok::Dot))
                    && matches!(&expr, Expr::Var(name, _) if name.chars().next().is_some_and(|c| c.is_uppercase()))
                {
                    let Expr::Var(name, pos) = expr else {
                        unreachable!()
                    };
                    self.bump();
                    let mut types = Vec::new();
                    loop {
                        types.push(self.parse_type()?.to_string());
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(&Tok::RBracket, "`]`")?;
                    expr = Expr::Var(format!("{}[{}]", name, types.join(", ")), pos);
                    continue;
                }
                if matches!(expr, Expr::Var(..))
                    && end.is_some_and(|i| {
                        self.tokens.get(i + 1).is_some_and(|t| t.tok == Tok::LParen)
                    })
                {
                    let Expr::Var(name, pos) = expr else {
                        unreachable!()
                    };
                    self.bump();
                    let mut types = Vec::new();
                    loop {
                        types.push(self.parse_type()?.to_string());
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(&Tok::RBracket, "`] `")?;
                    let args = self.parse_call_args()?;
                    expr = Expr::Call {
                        name: format!("{}#{}", name, types.join(",")),
                        args,
                        pos,
                    };
                    continue;
                }
                self.bump();
                let index = self.parse_expr()?;
                self.expect(&Tok::RBracket, "`]`")?;
                let pos = expr.pos();
                expr = Expr::Index {
                    target: Box::new(expr),
                    index: Box::new(index),
                    pos,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, Error> {
        let tok = self.peek().clone();
        match tok.tok {
            Tok::Pipe => {
                let pos = tok.pos;
                self.bump(); // |
                let mut params = Vec::new();
                if !self.at(&Tok::Pipe) {
                    loop {
                        let _mutable = self.eat(&Tok::Mut);
                        let (name, ppos) = self.expect_ident("lambda parameter name")?;
                        let ty = if self.eat(&Tok::Colon) {
                            self.parse_type()?
                        } else {
                            return Err(Error::at(
                                "Lambda parameter type is required".to_string(),
                                ppos,
                            ));
                        };
                        params.push(Param {
                            name,
                            ty,
                            pos: ppos,
                        });
                        if self.eat(&Tok::Comma) {
                            if self.at(&Tok::Pipe) {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                self.expect(&Tok::Pipe, "`|`")?;
                let ret = if self.eat(&Tok::Arrow) {
                    Some(self.parse_type()?)
                } else {
                    None
                };
                let body = if self.at(&Tok::LBrace) {
                    self.parse_block()?
                } else {
                    let e = self.parse_expr()?;
                    let p = e.pos();
                    vec![Stmt::Return {
                        value: Some(e),
                        pos: p,
                    }]
                };
                Ok(Expr::Lambda {
                    params,
                    ret,
                    body,
                    pos,
                })
            }
            Tok::Int(v) => {
                self.bump();
                Ok(Expr::Int(v, tok.pos))
            }
            Tok::Float(v) => {
                self.bump();
                Ok(Expr::Float(v, tok.pos))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s, tok.pos))
            }
            Tok::True => {
                self.bump();
                Ok(Expr::Bool(true, tok.pos))
            }
            Tok::False => {
                self.bump();
                Ok(Expr::Bool(false, tok.pos))
            }
            Tok::Ident(name) => {
                self.bump();
                // Struct construction only when name looks like a type (uppercase) to avoid
                // ambiguity with `if x { ... }` / `match x { ... }` / `while x { ... }`.
                let is_type_name = name.chars().next().is_some_and(|c| c.is_ascii_uppercase());
                if is_type_name && self.at(&Tok::LBrace) {
                    // Struct construction: Point { x: 1, y: 2 }
                    self.bump();
                    let mut fields = Vec::new();
                    if !self.at(&Tok::RBrace) {
                        loop {
                            let (fname, fpos) = self.expect_ident("alan adi")?;
                            self.expect(&Tok::Colon, "`:` (for field value)")?;
                            let val = self.parse_expr()?;
                            fields.push((fname, val, fpos));
                            if self.eat(&Tok::Comma) {
                                if self.at(&Tok::RBrace) {
                                    break;
                                }
                                continue;
                            }
                            break;
                        }
                    }
                    self.expect(&Tok::RBrace, "`}` (to close struct construction)")?;
                    Ok(Expr::StructLit {
                        name,
                        fields,
                        pos: tok.pos,
                    })
                } else {
                    Ok(Expr::Var(name, tok.pos))
                }
            }
            Tok::LParen => {
                self.bump();
                if self.at(&Tok::RParen) {
                    self.bump();
                    // unit literal - represent as empty tuple? no Unit type literal exists; keep simple
                    return Ok(Expr::TupleLit {
                        items: vec![],
                        pos: tok.pos,
                    });
                }
                let first = self.parse_expr()?;
                if self.eat(&Tok::Comma) {
                    let mut items = vec![first];
                    if !self.at(&Tok::RParen) {
                        loop {
                            items.push(self.parse_expr()?);
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                            if self.at(&Tok::RParen) {
                                break;
                            }
                        }
                    }
                    self.expect(&Tok::RParen, "`)`")?;
                    Ok(Expr::TupleLit {
                        items,
                        pos: tok.pos,
                    })
                } else {
                    self.expect(&Tok::RParen, "`)`")?;
                    Ok(first)
                }
            }
            Tok::LBracket => {
                self.bump();
                let mut items = Vec::new();
                if !self.at(&Tok::RBracket) {
                    loop {
                        items.push(self.parse_expr()?);
                        if self.eat(&Tok::Comma) {
                            if self.at(&Tok::RBracket) {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                self.expect(&Tok::RBracket, "`]` (to close the list)")?;
                Ok(Expr::List(items, tok.pos))
            }
            other => Err(Error::at(
                format!("Expected an expression, found {}", other.describe()),
                tok.pos,
            )),
        }
    }
}
