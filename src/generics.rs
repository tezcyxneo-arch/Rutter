//! Monomorphize explicitly instantiated generic functions.
use crate::ast::*;
use crate::error::Error;
use std::collections::{HashMap, HashSet};

type Sub = HashMap<String, Type>;

fn substitute(t: &Type, sub: &Sub) -> Type {
    match t {
        Type::Named(n)
            if (n.starts_with("Option[") || n.starts_with("Result[")) && n.ends_with(']') =>
        {
            let (base, rest) = n.split_once('[').unwrap();
            let args = split_types(&rest[..rest.len() - 1])
                .iter()
                .map(|s| substitute(&decode(s), sub).to_string())
                .collect::<Vec<_>>();
            Type::Named(format!("{}[{}]", base, args.join(", ")))
        }
        Type::Named(n) => sub.get(n).cloned().unwrap_or_else(|| t.clone()),
        Type::List(inner) => Type::List(Box::new(substitute(inner, sub))),
        Type::Ref(inner) => Type::Ref(Box::new(substitute(inner, sub))),
        Type::RefMut(inner) => Type::RefMut(Box::new(substitute(inner, sub))),
        _ => t.clone(),
    }
}

pub(crate) fn split_types(s: &str) -> Vec<String> {
    let mut depth = 0i32;
    let mut start = 0;
    let mut out = Vec::new();
    for (i, c) in s.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..i].trim().to_string());
                start = i + 1;
            }
            _ => (),
        }
    }
    out.push(s[start..].trim().to_string());
    out
}

pub(crate) fn decode(s: &str) -> Type {
    match s {
        "Int" => Type::Int,
        "Float" => Type::Float,
        "Bool" => Type::Bool,
        "Str" => Type::Str,
        "Unit" => Type::Unit,
        _ if s.starts_with("List[") && s.ends_with(']') => {
            Type::List(Box::new(decode(&s[5..s.len() - 1])))
        }
        _ => Type::Named(s.into()),
    }
}

struct Instances {
    defs: HashMap<String, FnDecl>,
    names: HashMap<(String, Vec<String>), String>,
    pending: Vec<FnDecl>,
    used: HashSet<String>,
    substitutions: HashMap<String, Sub>,
    builtin_enabled: bool,
    builtin_names: HashMap<String, String>,
    builtin_enums: Vec<EnumDecl>,
}

impl Instances {
    fn builtin_type(&mut self, ty: &mut Type, pos: crate::error::Pos) -> Result<(), Error> {
        if !self.builtin_enabled {
            return Ok(());
        }
        match ty {
            Type::List(inner) | Type::Ref(inner) | Type::RefMut(inner) => {
                self.builtin_type(inner, pos)?
            }
            Type::Named(n)
                if (n.starts_with("Option[") || n.starts_with("Result[")) && n.ends_with(']') =>
            {
                let encoded = n.clone();
                if let Some(name) = self.builtin_names.get(&encoded) {
                    *n = name.clone();
                    return Ok(());
                }
                let (base, rest) = encoded.split_once('[').unwrap();
                let args = split_types(&rest[..rest.len() - 1])
                    .iter()
                    .map(|s| decode(s))
                    .collect::<Vec<_>>();
                let count = if base == "Option" { 1 } else { 2 };
                if args.len() != count
                    || args
                        .iter()
                        .any(|t| !matches!(t, Type::Int | Type::Float | Type::Bool | Type::Str))
                {
                    return Err(Error::at(
                        "Option and Result currently require Int, Float, Bool, or Str",
                        pos,
                    ));
                }
                let name = format!("__rutter_builtin_{}", self.builtin_names.len());
                let variants = if base == "Option" {
                    vec![
                        VariantDecl {
                            name: "Some".into(),
                            fields: vec![args[0].clone()],
                            pos,
                        },
                        VariantDecl {
                            name: "None".into(),
                            fields: vec![],
                            pos,
                        },
                    ]
                } else {
                    vec![
                        VariantDecl {
                            name: "Ok".into(),
                            fields: vec![args[0].clone()],
                            pos,
                        },
                        VariantDecl {
                            name: "Err".into(),
                            fields: vec![args[1].clone()],
                            pos,
                        },
                    ]
                };
                self.builtin_names.insert(encoded, name.clone());
                self.builtin_enums.push(EnumDecl {
                    name: name.clone(),
                    variants,
                    pos,
                });
                *n = name;
            }
            _ => (),
        }
        Ok(())
    }
    fn call(&mut self, name: &mut String, pos: crate::error::Pos, sub: &Sub) -> Result<(), Error> {
        let (base, encoded) = match name.split_once('#') {
            Some((base, args)) => (base.to_string(), Some(args.to_string())),
            None => (name.clone(), None),
        };
        let Some(def) = self.defs.get(&base) else {
            if encoded.is_some() {
                return Err(Error::at(
                    format!("Generic function not found: {}", base),
                    pos,
                ));
            }
            return Ok(());
        };
        let Some(encoded) = encoded else {
            return Err(Error::at(
                format!("Specify type arguments for `{}`", base),
                pos,
            ));
        };
        let types: Vec<Type> = split_types(&encoded)
            .iter()
            .map(|s| substitute(&decode(s), sub))
            .collect();
        if types.len() != def.type_params.len() {
            return Err(Error::at(
                format!(
                    "`{}` requires {} type arguments",
                    base,
                    def.type_params.len()
                ),
                pos,
            ));
        }
        let key = (
            base.clone(),
            types.iter().map(ToString::to_string).collect::<Vec<_>>(),
        );
        if let Some(n) = self.names.get(&key) {
            *name = n.clone();
            return Ok(());
        }
        if self.names.len() >= 256 {
            return Err(Error::at("Generic instantiation limit exceeded", pos));
        }
        let mut index = self.names.len();
        let generated = loop {
            let candidate = format!("__rutter_mono_{}", index);
            if self.used.insert(candidate.clone()) {
                break candidate;
            }
            index += 1;
        };
        let bindings: Sub = def.type_params.iter().cloned().zip(types).collect();
        let mut instance = def.clone();
        instance.name = generated.clone();
        instance.type_params.clear();
        for p in &mut instance.params {
            p.ty = substitute(&p.ty, &bindings);
        }
        instance.ret = instance.ret.as_ref().map(|t| substitute(t, &bindings));
        // Body annotations and nested calls are processed when dequeued.
        self.names.insert(key, generated.clone());
        self.pending.push(instance);
        self.substitutions.insert(generated.clone(), bindings);
        *name = generated;
        Ok(())
    }
}

fn expression(e: &mut Expr, sub: &Sub, instances: &mut Instances) -> Result<(), Error> {
    match e {
        Expr::Var(name, pos) if instances.builtin_enabled => {
            let mut ty = Type::Named(name.clone());
            instances.builtin_type(&mut ty, *pos)?;
            if let Type::Named(n) = ty {
                *name = n;
            }
        }
        Expr::Call { name, args, pos } => {
            for arg in args {
                expression(arg, sub, instances)?;
            }
            instances.call(name, *pos, sub)?;
        }
        Expr::Unary { expr, .. } | Expr::Ref { target: expr, .. } => {
            expression(expr, sub, instances)?
        }
        Expr::Binary { left, right, .. } => {
            expression(left, sub, instances)?;
            expression(right, sub, instances)?;
        }
        Expr::Index { target, index, .. } => {
            expression(target, sub, instances)?;
            expression(index, sub, instances)?;
        }
        Expr::Dot { target, args, .. } => {
            expression(target, sub, instances)?;
            if let Some(args) = args {
                for arg in args {
                    expression(arg, sub, instances)?;
                }
            }
        }
        Expr::List(items, _) => {
            for item in items {
                expression(item, sub, instances)?;
            }
        }
        Expr::StructLit { fields, .. } => {
            for (_, value, _) in fields {
                expression(value, sub, instances)?;
            }
        }
        _ => (),
    }
    Ok(())
}

fn statements(body: &mut [Stmt], sub: &Sub, instances: &mut Instances) -> Result<(), Error> {
    for stmt in body {
        match stmt {
            Stmt::Let { ty, init, pos, .. } => {
                if let Some(t) = ty {
                    *t = substitute(t, sub);
                    instances.builtin_type(t, *pos)?;
                }
                expression(init, sub, instances)?;
            }
            Stmt::Assign { target, value, .. } => {
                if let LValue::Index { index, .. } = target {
                    expression(index, sub, instances)?;
                }
                expression(value, sub, instances)?;
            }
            Stmt::Expr(e) => expression(e, sub, instances)?,
            Stmt::If {
                cond,
                then_body,
                elifs,
                else_body,
                ..
            } => {
                expression(cond, sub, instances)?;
                statements(then_body, sub, instances)?;
                for (cond, body) in elifs {
                    expression(cond, sub, instances)?;
                    statements(body, sub, instances)?;
                }
                if let Some(body) = else_body {
                    statements(body, sub, instances)?;
                }
            }
            Stmt::While { cond, body, .. } => {
                expression(cond, sub, instances)?;
                statements(body, sub, instances)?;
            }
            Stmt::For {
                start, end, body, ..
            } => {
                expression(start, sub, instances)?;
                expression(end, sub, instances)?;
                statements(body, sub, instances)?;
            }
            Stmt::ForIn { iter, body, .. } => {
                expression(iter, sub, instances)?;
                statements(body, sub, instances)?;
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                expression(scrutinee, sub, instances)?;
                for arm in arms {
                    if let Pattern::Variant { enum_name, pos, .. } = &mut arm.pattern {
                        let mut ty = Type::Named(enum_name.clone());
                        instances.builtin_type(&mut ty, *pos)?;
                        if let Type::Named(n) = ty {
                            *enum_name = n;
                        }
                    }
                    statements(&mut arm.body, sub, instances)?;
                }
            }
            Stmt::Return { value: Some(e), .. } => expression(e, sub, instances)?,
            _ => (),
        }
    }
    Ok(())
}

pub fn expand(program: &mut Program) -> Result<(), Error> {
    let mut defs = HashMap::new();
    let mut used = HashSet::new();
    let mut regular = Vec::new();
    for f in std::mem::take(&mut program.fns) {
        used.insert(f.name.clone());
        if f.type_params.is_empty() {
            regular.push(f);
        } else {
            let name = f.name.clone();
            if defs.insert(name.clone(), f).is_some() {
                return Err(Error::global(format!(
                    "Duplicate generic function: {}",
                    name
                )));
            }
        }
    }
    for name in defs.keys() {
        if regular.iter().any(|f| &f.name == name) {
            return Err(Error::global(format!("Duplicate function: {}", name)));
        }
    }
    let mut instances = Instances {
        defs,
        names: HashMap::new(),
        pending: Vec::new(),
        used,
        substitutions: HashMap::new(),
        builtin_enabled: false,
        builtin_names: HashMap::new(),
        builtin_enums: Vec::new(),
    };
    for f in &mut regular {
        statements(&mut f.body, &Sub::new(), &mut instances)?;
    }
    while let Some(mut f) = instances.pending.pop() {
        let sub = instances.substitutions.remove(&f.name).unwrap_or_default();
        statements(&mut f.body, &sub, &mut instances)?;
        regular.push(f);
    }
    program.fns = regular;
    instances.builtin_enabled = true;
    for f in &mut program.fns {
        for p in &mut f.params {
            instances.builtin_type(&mut p.ty, p.pos)?;
        }
        if let Some(ret) = &mut f.ret {
            instances.builtin_type(ret, f.pos)?;
        }
        statements(&mut f.body, &Sub::new(), &mut instances)?;
    }
    for st in &mut program.structs {
        for field in &mut st.fields {
            instances.builtin_type(&mut field.ty, field.pos)?;
        }
    }
    for en in &mut program.enums {
        for variant in &mut en.variants {
            for ty in &mut variant.fields {
                instances.builtin_type(ty, variant.pos)?;
            }
        }
    }
    program.enums.extend(instances.builtin_enums);
    Ok(())
}
