//! Monomorphize explicitly instantiated generic functions.
use crate::ast::*;
use crate::error::Error;
use std::collections::{HashMap, HashSet};

type Sub = HashMap<String, Type>;

fn substitute(t: &Type, sub: &Sub) -> Type {
    match t {
        Type::Named(n) if n.contains('[') && n.ends_with(']') => {
            let (base, rest) = n.split_once('[').unwrap();
            let args = split_types(&rest[..rest.len() - 1])
                .iter()
                .map(|s| substitute(&decode(s), sub).to_string())
                .collect::<Vec<_>>();
            Type::Named(format!("{}[{}]", base, args.join(", ")))
        }
        Type::Named(n) => sub.get(n).cloned().unwrap_or_else(|| t.clone()),
        Type::List(inner) => Type::List(Box::new(substitute(inner, sub))),
        Type::Boxed(inner) => Type::Boxed(Box::new(substitute(inner, sub))),
        Type::Tuple(items) => Type::Tuple(items.iter().map(|it| substitute(it, sub)).collect()),
        Type::Func(params, ret) => Type::Func(
            params.iter().map(|p| substitute(p, sub)).collect(),
            Box::new(substitute(ret, sub)),
        ),
        Type::Ref(inner) => Type::Ref(Box::new(substitute(inner, sub))),
        Type::RefMut(inner) => Type::RefMut(Box::new(substitute(inner, sub))),
        _ => t.clone(),
    }
}

pub(crate) fn split_types(s: &str) -> Vec<String> {
    let mut depth = 0i32;
    let mut paren = 0i32;
    let mut start = 0;
    let mut out = Vec::new();
    for (i, c) in s.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            '(' => paren += 1,
            ')' => paren -= 1,
            ',' if depth == 0 && paren == 0 => {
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
    let s = s.trim();
    match s {
        "Int" => Type::Int,
        "Float" => Type::Float,
        "Bool" => Type::Bool,
        "Str" => Type::Str,
        "Unit" => Type::Unit,
        _ if s.starts_with("List[") && s.ends_with(']') => {
            Type::List(Box::new(decode(&s[5..s.len() - 1])))
        }
        _ if s.starts_with("Box[") && s.ends_with(']') => {
            Type::Boxed(Box::new(decode(&s[4..s.len() - 1])))
        }
        _ if s.starts_with("&mut ") => Type::RefMut(Box::new(decode(&s[5..]))),
        _ if s.starts_with("&") => Type::Ref(Box::new(decode(&s[1..]))),
        _ if s.starts_with('(') && s.ends_with(')') => {
            let inner = &s[1..s.len() - 1];
            if inner.trim().is_empty() {
                return Type::Unit;
            }
            let parts = split_types(inner);
            if parts.len() == 1 {
                return decode(&parts[0]);
            }
            Type::Tuple(parts.iter().map(|p| decode(p)).collect())
        }
        _ => Type::Named(s.into()),
    }
}

fn type_var_index(params: &[String], name: &str) -> Option<usize> {
    params.iter().position(|p| p == name)
}

/// Matches a parameter type shape against an inferred argument type and fills
/// any unresolved type parameters. Unsupported shapes are left to the type
/// checker after monomorphization.
fn unify_type_param(
    pattern: &Type,
    actual: &Type,
    params: &[String],
    inferred: &mut [Option<Type>],
) {
    match pattern {
        Type::Named(n) if n.starts_with("Option[") || n.starts_with("Result[") => {
            let Type::Named(a) = actual else {
                return;
            };
            let Some((base, rest)) = n.split_once('[') else {
                return;
            };
            if !a.starts_with(&format!("{}[", base)) || !a.ends_with(']') || !rest.ends_with(']') {
                return;
            }
            let Some((_, arest)) = a.split_once('[') else {
                return;
            };
            let p_args = split_types(&rest[..rest.len() - 1]);
            let a_args = split_types(&arest[..arest.len() - 1]);
            if p_args.len() != a_args.len() {
                return;
            }
            for (p, a) in p_args.iter().zip(a_args.iter()) {
                unify_type_param(&decode(p), &decode(a), params, inferred);
            }
        }
        Type::Named(n) => {
            if let Some(i) = type_var_index(params, n) {
                if inferred[i].is_none() {
                    inferred[i] = Some(actual.clone());
                }
            }
        }
        Type::List(inner) => {
            if let Type::List(actual_inner) = actual {
                unify_type_param(inner, actual_inner, params, inferred);
            }
        }
        Type::Ref(inner) => {
            if let Type::Ref(actual_inner) = actual {
                unify_type_param(inner, actual_inner, params, inferred);
            }
        }
        Type::RefMut(inner) => {
            if let Type::RefMut(actual_inner) = actual {
                unify_type_param(inner, actual_inner, params, inferred);
            }
        }
        _ => (),
    }
}

fn infer_expr_type(
    expr: &Expr,
    env: &HashMap<String, Type>,
    instances: &Instances,
) -> Option<Type> {
    match expr {
        Expr::Int(..) => Some(Type::Int),
        Expr::Float(..) => Some(Type::Float),
        Expr::Bool(..) => Some(Type::Bool),
        Expr::Str(..) => Some(Type::Str),
        Expr::Var(name, _) => env.get(name).cloned(),
        Expr::List(items, _) => items
            .first()
            .and_then(|item| infer_expr_type(item, env, instances))
            .map(|t| Type::List(Box::new(t))),
        Expr::TupleLit { items, .. } => {
            let mut tys = Vec::new();
            for it in items {
                tys.push(infer_expr_type(it, env, instances)?);
            }
            Some(Type::Tuple(tys))
        }
        Expr::Lambda { params, ret, .. } => {
            let r = ret.clone().unwrap_or(Type::Unit);
            Some(Type::Func(
                params.iter().map(|p| p.ty.clone()).collect(),
                Box::new(r),
            ))
        }
        Expr::Unary { op, expr, .. } => match op {
            UnOp::Neg => infer_expr_type(expr, env, instances),
            UnOp::Not => Some(Type::Bool),
        },
        Expr::Binary {
            op, left, right, ..
        } => match op {
            BinOp::Eq
            | BinOp::NotEq
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::And
            | BinOp::Or => Some(Type::Bool),
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                Some(Type::Int)
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                infer_expr_type(left, env, instances)
                    .or_else(|| infer_expr_type(right, env, instances))
            }
        },
        Expr::Call { name, args, .. } => {
            if let Some(ret) = instances.returns.get(name) {
                return Some(ret.clone());
            }
            if let Some(def) = instances.defs.get(name) {
                if def.type_params.is_empty() {
                    return Some(def.ret.clone().unwrap_or(Type::Unit));
                }
            }
            match name.as_str() {
                "len" | "to_int" | "unix_ms" => Some(Type::Int),
                "to_float" | "sqrt" | "exp" | "ln" | "sin" | "cos" => Some(Type::Float),
                "str" | "json_field" | "http_get" => Some(Type::Str),
                "abs" => args
                    .first()
                    .and_then(|a| infer_expr_type(a, env, instances)),
                "map_values" => args
                    .first()
                    .and_then(|a| infer_expr_type(a, env, instances))
                    .and_then(|t| map_kv_type(&t))
                    .map(|(_, v)| Type::List(Box::new(v))),
                "map_get_or" => args
                    .first()
                    .and_then(|a| infer_expr_type(a, env, instances))
                    .and_then(|t| map_kv_type(&t))
                    .map(|(_, v)| v),
                _ => None,
            }
        }
        Expr::Try { expr, .. } => match infer_expr_type(expr, env, instances) {
            Some(Type::Named(n)) if n.starts_with("Option[") && n.ends_with(']') => {
                Some(Type::Named(n["Option[".len()..n.len() - 1].to_string()))
            }
            Some(Type::Named(n)) if n.starts_with("Result[") && n.ends_with(']') => {
                let inner = &n["Result[".len()..n.len() - 1];
                inner
                    .find(',')
                    .map(|i| Type::Named(inner[..i].trim().to_string()))
            }
            _ => None,
        },
        Expr::Index { target, .. } => match infer_expr_type(target, env, instances) {
            Some(Type::List(inner)) => Some(*inner),
            _ => None,
        },
        Expr::StructLit { name, .. } => Some(Type::Named(name.clone())),
        Expr::Ref { target, .. } => {
            infer_expr_type(target, env, instances).map(|t| Type::Ref(Box::new(t)))
        }
        Expr::Dot {
            target, name, args, ..
        } => match target.as_ref() {
            // Enum construction (`Option[Int].Some(...)`, `Option.Some(...)`,
            // `Color.Red`) has a variable-shaped path that is not a local binding.
            Expr::Var(raw, _) if !env.contains_key(raw) => {
                if let Some(encoded) = instances.encoded_type_name(raw) {
                    return Some(Type::Named(encoded));
                }
                if (raw.starts_with("Option[") || raw.starts_with("Result[")) && raw.ends_with(']')
                {
                    return Some(Type::Named(raw.clone()));
                }
                if raw == "Option" && name == "Some" && instances.is_builtin_container("Option") {
                    if let Some(t) = args
                        .as_ref()
                        .and_then(|a| a.first())
                        .and_then(|a| infer_expr_type(a, env, instances))
                    {
                        return Some(Type::Named(format!("Option[{}]", t)));
                    }
                }
                Some(Type::Named(raw.clone()))
            }
            _ => None,
        },
    }
}

fn fn_env(f: &FnDecl) -> HashMap<String, Type> {
    f.params
        .iter()
        .map(|p| (p.name.clone(), p.ty.clone()))
        .collect()
}

fn list_elem_type(ty: &Type) -> Option<Type> {
    match ty {
        Type::Ref(inner) | Type::RefMut(inner) => list_elem_type(inner),
        Type::List(inner) => Some((**inner).clone()),
        _ => None,
    }
}

fn map_kv_type(ty: &Type) -> Option<(Type, Type)> {
    let ty = match ty {
        Type::Ref(inner) | Type::RefMut(inner) => inner.as_ref(),
        other => other,
    };
    let Type::Named(n) = ty else {
        return None;
    };
    let inner = n.strip_prefix("HashMap[")?.strip_suffix(']')?;
    let parts = split_types(inner);
    if parts.len() != 2 {
        return None;
    }
    Some((decode(&parts[0]), decode(&parts[1])))
}

fn infer_generic_args(
    def: &FnDecl,
    sub: &Sub,
    args: &[Expr],
    env: &HashMap<String, Type>,
    instances: &Instances,
) -> Vec<Option<Type>> {
    let mut inferred: Vec<Option<Type>> = vec![None; def.type_params.len()];
    for (i, p) in def.params.iter().enumerate() {
        let Some(arg) = args.get(i) else {
            break;
        };
        if let Some(actual) = infer_expr_type(arg, env, instances) {
            unify_type_param(&p.ty, &actual, &def.type_params, &mut inferred);
        }
    }
    for t in inferred.iter_mut() {
        if let Some(ty) = t {
            *ty = substitute(ty, sub);
        }
    }
    inferred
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
    returns: HashMap<String, Type>,
    fn_params: HashMap<String, Vec<Type>>,
    struct_templates: HashMap<String, StructDecl>,
    enum_templates: HashMap<String, EnumDecl>,
    type_names: HashMap<(String, Vec<String>), String>,
    regular_structs: HashMap<String, StructDecl>,
    regular_enums: HashMap<String, EnumDecl>,
    method_params: HashMap<(String, String), Vec<Type>>,
    method_params_by_name: HashMap<String, Vec<Type>>,
    user_type_names: HashSet<String>,
    instantiated_structs: Vec<StructDecl>,
    instantiated_enums: Vec<EnumDecl>,
}

impl Instances {
    /// Whether a name refers to the compiler-provided `Option`/`Result` types
    /// rather than a user-declared struct or enum that shadows the name.
    fn is_builtin_container(&self, base: &str) -> bool {
        (base == "Option" || base == "Result") && !self.user_type_names.contains(base)
    }

    /// Maps a mangled/monomorphized type name back to its encoded form
    /// (`Option[Int]`, `Pair[Int, Str]`, ...). Encoded names already in that
    /// form are returned as-is.
    fn encoded_type_name(&self, name: &str) -> Option<String> {
        if self.builtin_names.contains_key(name) {
            return Some(name.to_string());
        }
        if let Some((encoded, _)) = self
            .builtin_names
            .iter()
            .find(|(_, mangled)| mangled.as_str() == name)
        {
            return Some(encoded.clone());
        }
        self.type_names
            .iter()
            .find(|((_, _), mangled)| mangled.as_str() == name)
            .map(|((base, args), _)| format!("{}[{}]", base, args.join(", ")))
    }

    fn expected_container_type(&self, expected: Option<&Type>) -> Option<String> {
        let Type::Named(name) = expected? else {
            return None;
        };
        let encoded = self.encoded_type_name(name).unwrap_or_else(|| name.clone());
        if (encoded.starts_with("Option[") || encoded.starts_with("Result["))
            && encoded.ends_with(']')
        {
            Some(encoded)
        } else {
            None
        }
    }

    fn instantiate_user_type(
        &mut self,
        encoded: &str,
        pos: crate::error::Pos,
    ) -> Result<Option<String>, Error> {
        let Some((base, rest)) = encoded.split_once('[') else {
            return Ok(None);
        };
        if !rest.ends_with(']') {
            return Ok(None);
        }
        let args_s = split_types(&rest[..rest.len() - 1]);
        let args: Vec<Type> = args_s.iter().map(|s| decode(s)).collect();
        if let Some(st) = self.struct_templates.get(base).cloned() {
            if args.len() != st.type_params.len() {
                return Err(Error::at(
                    format!(
                        "`{}` requires {} type arguments",
                        base,
                        st.type_params.len()
                    ),
                    pos,
                ));
            }
            let key = (
                base.to_string(),
                args.iter().map(ToString::to_string).collect(),
            );
            if let Some(n) = self.type_names.get(&key) {
                return Ok(Some(n.clone()));
            }
            let name = format!("__rutter_struct_{}", self.type_names.len());
            let bindings: Sub = st
                .type_params
                .iter()
                .cloned()
                .zip(args.into_iter())
                .collect();
            let mut inst = st.clone();
            inst.name = name.clone();
            inst.type_params.clear();
            for f in &mut inst.fields {
                f.ty = substitute(&f.ty, &bindings);
                self.builtin_type(&mut f.ty, f.pos)?;
            }
            self.type_names.insert(key, name.clone());
            self.instantiated_structs.push(inst);
            return Ok(Some(name));
        }
        if let Some(en) = self.enum_templates.get(base).cloned() {
            if args.len() != en.type_params.len() {
                return Err(Error::at(
                    format!(
                        "`{}` requires {} type arguments",
                        base,
                        en.type_params.len()
                    ),
                    pos,
                ));
            }
            let key = (
                base.to_string(),
                args.iter().map(ToString::to_string).collect(),
            );
            if let Some(n) = self.type_names.get(&key) {
                return Ok(Some(n.clone()));
            }
            let name = format!("__rutter_enum_{}", self.type_names.len());
            let bindings: Sub = en
                .type_params
                .iter()
                .cloned()
                .zip(args.into_iter())
                .collect();
            let mut inst = en.clone();
            inst.name = name.clone();
            inst.type_params.clear();
            for v in &mut inst.variants {
                for ty in &mut v.fields {
                    *ty = substitute(ty, &bindings);
                    self.builtin_type(ty, v.pos)?;
                }
            }
            self.type_names.insert(key, name.clone());
            self.instantiated_enums.push(inst);
            return Ok(Some(name));
        }
        Ok(None)
    }

    fn resolve_option_result_ctor(
        &mut self,
        ename: &str,
        vname: &str,
        args: Option<&[Expr]>,
        env: &HashMap<String, Type>,
        pos: crate::error::Pos,
        expected: Option<&Type>,
    ) -> Result<Option<String>, Error> {
        // 1) The expected type determines the concrete instantiation. This is
        // what makes `Option.None` and `Result.Err(...)` unambiguous.
        if let Some(encoded) = self.expected_container_type(expected) {
            if encoded.starts_with(&format!("{}[", ename)) {
                let mut ty = Type::Named(encoded);
                self.builtin_type(&mut ty, pos)?;
                if let Type::Named(mangled) = ty {
                    return Ok(Some(mangled));
                }
            }
        }
        // 2) Without an expected type, only `Option.Some(x)` carries enough
        // information: its payload fixes the single type parameter.
        if ename == "Option" && vname == "Some" {
            if let Some(a) = args.and_then(|a| a.first()) {
                if let Some(t) = infer_expr_type(a, env, self) {
                    let mut ty = Type::Named(format!("Option[{}]", t));
                    self.builtin_type(&mut ty, pos)?;
                    if let Type::Named(mangled) = ty {
                        return Ok(Some(mangled));
                    }
                }
            }
        }
        Ok(None)
    }

    fn struct_field_type(&self, name: &str, field: &str) -> Option<Type> {
        let decl = self
            .instantiated_structs
            .iter()
            .find(|s| s.name == name)
            .or_else(|| self.regular_structs.get(name))
            .or_else(|| self.struct_templates.get(name))?;
        decl.fields
            .iter()
            .find(|f| f.name == field)
            .map(|f| f.ty.clone())
    }

    fn enum_decl(&self, name: &str) -> Option<EnumDecl> {
        if let Some(e) = self.regular_enums.get(name) {
            return Some(e.clone());
        }
        if let Some(e) = self.enum_templates.get(name) {
            return Some(e.clone());
        }
        self.instantiated_enums
            .iter()
            .find(|e| e.name == name)
            .or_else(|| self.builtin_enums.iter().find(|e| e.name == name))
            .cloned()
    }

    fn builtin_arg_expectations(
        &self,
        name: &str,
        args: &[Expr],
        env: &HashMap<String, Type>,
        expected: Option<&Type>,
    ) -> Vec<Option<Type>> {
        let mut out = vec![None; args.len()];
        let first = args.first().and_then(|a| infer_expr_type(a, env, self));
        match name {
            "push" if out.len() > 1 => {
                if let Some(t) = first.as_ref().and_then(list_elem_type) {
                    out[1] = Some(t);
                }
            }
            "list_insert" if out.len() > 2 => {
                if let Some(t) = first.as_ref().and_then(list_elem_type) {
                    out[2] = Some(t);
                }
            }
            "list_contains" | "list_index_of" if out.len() > 1 => {
                if let Some(t) = first.as_ref().and_then(list_elem_type) {
                    out[1] = Some(t);
                }
            }
            "map_put" if out.len() > 2 => {
                if let Some((k, v)) = first.as_ref().and_then(map_kv_type) {
                    out[1] = Some(k);
                    out[2] = Some(v);
                }
            }
            "map_get" | "map_has" | "map_remove" if out.len() > 1 => {
                if let Some((k, _)) = first.as_ref().and_then(map_kv_type) {
                    out[1] = Some(k);
                }
            }
            "map_get_or" if out.len() > 2 => {
                if let Some((k, v)) = first.as_ref().and_then(map_kv_type) {
                    out[1] = Some(k);
                    out[2] = Some(v);
                }
            }
            "box_new" if !out.is_empty() => {
                if let Some(Type::Boxed(inner)) = expected {
                    out[0] = Some((**inner).clone());
                }
            }
            _ => (),
        }
        out
    }

    fn builtin_type(&mut self, ty: &mut Type, pos: crate::error::Pos) -> Result<(), Error> {
        match ty {
            Type::List(inner) | Type::Ref(inner) | Type::RefMut(inner) | Type::Boxed(inner) => {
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
                    type_params: vec![],
                    variants,
                    pos,
                });
                *n = name;
            }
            Type::Named(n) if n.contains('[') && n.ends_with(']') => {
                let encoded = n.clone();
                if let Some(name) = self.type_names.get(&(
                    encoded.split_once('[').unwrap().0.to_string(),
                    split_types(&encoded[encoded.find('[').unwrap() + 1..encoded.len() - 1])
                        .iter()
                        .map(|s| decode(s).to_string())
                        .collect(),
                )) {
                    *n = name.clone();
                    return Ok(());
                }
                if let Some(name) = self.instantiate_user_type(&encoded, pos)? {
                    *n = name;
                }
            }
            _ => (),
        }
        Ok(())
    }
    fn call(
        &mut self,
        name: &mut String,
        pos: crate::error::Pos,
        sub: &Sub,
        args: &[Expr],
        env: &HashMap<String, Type>,
    ) -> Result<(), Error> {
        let (base, encoded) = match name.split_once('#') {
            Some((base, args)) => (base.to_string(), Some(args.to_string())),
            None => (name.clone(), None),
        };
        let Some(def) = self.defs.get(&base).cloned() else {
            if encoded.is_some() {
                return Err(Error::at(
                    format!("Generic function not found: {}", base),
                    pos,
                ));
            }
            return Ok(());
        };
        let encoded = match encoded {
            Some(encoded) => encoded,
            None => {
                let inferred = infer_generic_args(&def, sub, args, env, self);
                if inferred.iter().any(|t| t.is_none()) {
                    return Err(Error::at(
                        format!(
                            "Specify type arguments for `{}` (type parameters could not be inferred from the arguments)",
                            base
                        ),
                        pos,
                    ));
                }
                inferred
                    .into_iter()
                    .map(|t| t.unwrap().to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            }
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
        let ret_ty = instance.ret.clone().unwrap_or(Type::Unit);
        let param_tys = instance.params.iter().map(|p| p.ty.clone()).collect();
        // Body annotations and nested calls are processed when dequeued.
        self.names.insert(key, generated.clone());
        self.returns.insert(generated.clone(), ret_ty);
        self.fn_params.insert(generated.clone(), param_tys);
        self.pending.push(instance);
        self.substitutions.insert(generated.clone(), bindings);
        *name = generated;
        Ok(())
    }
}

fn expression(
    e: &mut Expr,
    sub: &Sub,
    instances: &mut Instances,
    env: &HashMap<String, Type>,
    expected: Option<&Type>,
) -> Result<(), Error> {
    // Resolve generic type parameters in the expected type before using it to
    // pick a concrete `Option`/`Result` instantiation.
    let substituted;
    let expected = match expected {
        Some(t) if !sub.is_empty() => {
            substituted = substitute(t, sub);
            Some(&substituted)
        }
        other => other,
    };
    match e {
        Expr::Var(name, pos) => {
            if name.contains('[') && name.ends_with(']') {
                if let Type::Named(n) = substitute(&Type::Named(name.clone()), sub) {
                    *name = n;
                }
            }
            if instances.builtin_enabled || name.contains('[') {
                let mut ty = Type::Named(name.clone());
                instances.builtin_type(&mut ty, *pos)?;
                if let Type::Named(n) = ty {
                    *name = n;
                }
            }
        }
        Expr::Call { name, args, pos } => {
            for arg in args.iter_mut() {
                expression(arg, sub, instances, env, None)?;
            }
            instances.call(name, *pos, sub, args, env)?;
            // Once the callee is known, pass its parameter types down so that
            // `f(Option.None)` and similar calls can resolve their constructors.
            if let Some(params) = instances.fn_params.get(name.as_str()).cloned() {
                for (arg, pty) in args.iter_mut().zip(params.iter()) {
                    let pty = substitute(pty, sub);
                    expression(arg, sub, instances, env, Some(&pty))?;
                }
            } else {
                let expectations =
                    instances.builtin_arg_expectations(name.as_str(), args, env, expected);
                for (arg, ty) in args.iter_mut().zip(expectations.iter()) {
                    if let Some(pty) = ty {
                        expression(arg, sub, instances, env, Some(pty))?;
                    }
                }
            }
        }
        Expr::Unary { expr, .. } | Expr::Ref { target: expr, .. } | Expr::Try { expr, .. } => {
            expression(expr, sub, instances, env, None)?
        }
        Expr::Binary {
            op, left, right, ..
        } => {
            expression(left, sub, instances, env, None)?;
            let equality = matches!(op, BinOp::Eq | BinOp::NotEq);
            let left_ty = if equality {
                infer_expr_type(left, env, instances)
            } else {
                None
            };
            expression(right, sub, instances, env, left_ty.as_ref())?;
            if equality
                && !left_ty
                    .as_ref()
                    .is_some_and(|t| instances.expected_container_type(Some(t)).is_some())
            {
                // `Option.None == Option.Some(1)`: the right operand can also
                // supply the expected type for the left operand.
                if let Some(right_ty) = infer_expr_type(right, env, instances) {
                    if instances.expected_container_type(Some(&right_ty)).is_some() {
                        expression(left, sub, instances, env, Some(&right_ty))?;
                    }
                }
            }
        }
        Expr::Index { target, index, .. } => {
            expression(target, sub, instances, env, None)?;
            expression(index, sub, instances, env, None)?;
        }
        Expr::Dot {
            target,
            args,
            name,
            pos,
        } => {
            expression(target, sub, instances, env, None)?;
            if let Some(args) = args {
                for arg in args.iter_mut() {
                    expression(arg, sub, instances, env, None)?;
                }
                // Method calls: pass the receiver method's parameter types down
                // as expected types for the arguments.
                let recv_ty = infer_expr_type(target, env, instances);
                let recv_base = recv_ty.and_then(|ty| {
                    let ty = match ty {
                        Type::Ref(inner) | Type::RefMut(inner) => *inner,
                        other => other,
                    };
                    let Type::Named(n) = ty else {
                        return None;
                    };
                    let encoded = instances.encoded_type_name(&n).unwrap_or(n);
                    Some(encoded.split('[').next().unwrap_or("").to_string())
                });
                if let Some(base) = recv_base {
                    if let Some(params) = instances
                        .method_params
                        .get(&(base, name.clone()))
                        .or_else(|| instances.method_params_by_name.get(name.as_str()))
                        .cloned()
                    {
                        for (arg, pty) in args.iter_mut().zip(params.iter()) {
                            let pty = substitute(pty, sub);
                            expression(arg, sub, instances, env, Some(&pty))?;
                        }
                    }
                }
            }
            // Builtin Option/Result constructors: rewrite to mangled concrete enum name.
            if let Expr::Var(ename, _) = target.as_ref().clone() {
                if instances.is_builtin_container(&ename) {
                    if let Some(mangled) = instances.resolve_option_result_ctor(
                        &ename,
                        name,
                        args.as_deref(),
                        env,
                        *pos,
                        expected,
                    )? {
                        *target = Box::new(Expr::Var(mangled, *pos));
                    }
                }
            }
        }
        Expr::List(items, _) => {
            let item_expected = match expected {
                Some(Type::List(inner)) => Some(inner.as_ref()),
                _ => None,
            };
            for item in items {
                expression(item, sub, instances, env, item_expected)?;
            }
        }
        Expr::TupleLit { items, .. } => {
            for (i, item) in items.iter_mut().enumerate() {
                let item_expected = match expected {
                    Some(Type::Tuple(tys)) => tys.get(i),
                    _ => None,
                };
                expression(item, sub, instances, env, item_expected)?;
            }
        }
        Expr::StructLit { name, fields, .. } => {
            for (fname, value, _) in fields {
                let field_ty = instances.struct_field_type(name, fname);
                expression(value, sub, instances, env, field_ty.as_ref())?;
            }
        }
        _ => (),
    }
    Ok(())
}

fn statements(
    body: &mut [Stmt],
    sub: &Sub,
    instances: &mut Instances,
    env: &mut HashMap<String, Type>,
) -> Result<(), Error> {
    for stmt in body {
        match stmt {
            Stmt::Let {
                name,
                ty,
                init,
                pos,
                ..
            } => {
                if let Some(t) = ty {
                    *t = substitute(t, sub);
                    instances.builtin_type(t, *pos)?;
                }
                // Rewrite generic struct literal: `Pair { ... }` with annotated type Pair[Int,Str]
                if let Some(Type::Named(concrete)) = ty.clone() {
                    if let Expr::StructLit { name: sname, .. } = init {
                        if sname != &concrete {
                            // if concrete is an instantiation of base sname, rewrite
                            let is_inst = instances
                                .type_names
                                .iter()
                                .any(|((base, _), mn)| base == sname && mn == &concrete);
                            if is_inst {
                                if let Expr::StructLit { name: sname2, .. } = init {
                                    *sname2 = concrete.clone();
                                }
                            }
                        }
                    }
                }
                expression(init, sub, instances, env, ty.as_ref())?;
                // also rewrite after type resolution if init was struct lit with template base and type inferred
                if let Expr::StructLit { name: sname, .. } = init {
                    if instances.struct_templates.contains_key(sname) {
                        // try to find instantiation matching annotation
                        if let Some(Type::Named(concrete)) = ty {
                            let is_inst = instances
                                .type_names
                                .iter()
                                .any(|((base, _), mn)| base == sname && mn == concrete);
                            if is_inst {
                                *sname = concrete.clone();
                            }
                        }
                    }
                }
                if name != "_" {
                    let inferred_ty = ty.clone().or_else(|| infer_expr_type(init, env, instances));
                    if let Some(t) = inferred_ty {
                        env.insert(name.clone(), t);
                    }
                }
            }
            Stmt::Assign { target, value, .. } => {
                if let LValue::Index { index, .. } = target {
                    expression(index, sub, instances, env, None)?;
                }
                let expected_ty = match target {
                    LValue::Var { name } => env.get(name).cloned(),
                    LValue::Index { name, .. } => match env.get(name) {
                        Some(Type::List(inner)) => Some(inner.as_ref().clone()),
                        _ => None,
                    },
                    LValue::Field { name, fields } => {
                        let mut current = env.get(name).cloned();
                        for field in fields {
                            current = current.and_then(|ty| match ty {
                                Type::Named(n) => instances.struct_field_type(&n, field),
                                _ => None,
                            });
                        }
                        current
                    }
                };
                expression(value, sub, instances, env, expected_ty.as_ref())?;
            }
            Stmt::Expr(e) => expression(e, sub, instances, env, None)?,
            Stmt::If {
                cond,
                then_body,
                elifs,
                else_body,
                ..
            } => {
                expression(cond, sub, instances, env, None)?;
                let base = env.clone();
                let mut then_env = base.clone();
                statements(then_body, sub, instances, &mut then_env)?;
                for (cond, body) in elifs {
                    expression(cond, sub, instances, env, None)?;
                    let mut elif_env = base.clone();
                    statements(body, sub, instances, &mut elif_env)?;
                }
                if let Some(body) = else_body {
                    let mut else_env = base;
                    statements(body, sub, instances, &mut else_env)?;
                }
            }
            Stmt::While { cond, body, .. } => {
                expression(cond, sub, instances, env, None)?;
                let mut body_env = env.clone();
                statements(body, sub, instances, &mut body_env)?;
            }
            Stmt::For {
                var,
                start,
                end,
                body,
                ..
            } => {
                expression(start, sub, instances, env, None)?;
                expression(end, sub, instances, env, None)?;
                let mut body_env = env.clone();
                body_env.insert(var.clone(), Type::Int);
                statements(body, sub, instances, &mut body_env)?;
            }
            Stmt::ForIn {
                var, iter, body, ..
            } => {
                expression(iter, sub, instances, env, None)?;
                let elem = match infer_expr_type(iter, env, instances) {
                    Some(Type::List(inner)) => Some(*inner),
                    _ => None,
                };
                let mut body_env = env.clone();
                if let Some(t) = elem {
                    body_env.insert(var.clone(), t);
                }
                statements(body, sub, instances, &mut body_env)?;
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                expression(scrutinee, sub, instances, env, None)?;
                let sty = infer_expr_type(scrutinee, env, instances);
                for arm in arms {
                    match &mut arm.pattern {
                        Pattern::Variant { enum_name, pos, .. } => {
                            let mut ty = substitute(&Type::Named(enum_name.clone()), sub);
                            instances.builtin_type(&mut ty, *pos)?;
                            if let Type::Named(n) = ty {
                                *enum_name = n;
                            }
                        }
                        _ => (),
                    }
                    let mut arm_env = env.clone();
                    match &arm.pattern {
                        Pattern::Binding(name, _) => {
                            if let Some(t) = &sty {
                                arm_env.insert(name.clone(), t.clone());
                            }
                        }
                        Pattern::Variant {
                            enum_name,
                            variant,
                            bindings,
                            ..
                        } => {
                            if let Some(def) = instances.enum_decl(enum_name) {
                                if let Some(v) = def.variants.iter().find(|v| v.name == *variant) {
                                    for (binding, field_ty) in bindings.iter().zip(v.fields.iter())
                                    {
                                        arm_env.insert(binding.clone(), field_ty.clone());
                                    }
                                }
                            }
                        }
                        _ => (),
                    }
                    statements(&mut arm.body, sub, instances, &mut arm_env)?;
                }
            }
            Stmt::Return { value: Some(e), .. } => {
                let ret_ty = env.get("__return_type__").cloned();
                expression(e, sub, instances, env, ret_ty.as_ref())?
            }
            _ => (),
        }
    }
    Ok(())
}

pub fn expand(program: &mut Program) -> Result<(), Error> {
    let user_type_names: HashSet<String> = program
        .structs
        .iter()
        .map(|s| s.name.clone())
        .chain(program.enums.iter().map(|e| e.name.clone()))
        .collect();
    let mut method_params: HashMap<(String, String), Vec<Type>> = HashMap::new();
    let mut method_params_by_name: HashMap<String, Vec<Type>> = HashMap::new();
    for f in &program.fns {
        if f.params.first().is_some_and(|p| p.name == "self") {
            method_params_by_name.insert(
                f.name.clone(),
                f.params.iter().skip(1).map(|p| p.ty.clone()).collect(),
            );
        }
    }
    for im in &program.impls {
        for m in &im.methods {
            if m.params.first().is_some_and(|p| p.name == "self") {
                method_params.insert(
                    (im.target.clone(), m.name.clone()),
                    m.params.iter().skip(1).map(|p| p.ty.clone()).collect(),
                );
            }
        }
    }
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
    let mut struct_templates = HashMap::new();
    let mut enum_templates = HashMap::new();
    let mut structs = Vec::new();
    let mut regular_structs = HashMap::new();
    for s in std::mem::take(&mut program.structs) {
        if s.type_params.is_empty() {
            regular_structs.insert(s.name.clone(), s.clone());
            structs.push(s);
        } else {
            struct_templates.insert(s.name.clone(), s);
        }
    }
    let mut enums = Vec::new();
    let mut regular_enums = HashMap::new();
    for e in std::mem::take(&mut program.enums) {
        if e.type_params.is_empty() {
            regular_enums.insert(e.name.clone(), e.clone());
            enums.push(e);
        } else {
            enum_templates.insert(e.name.clone(), e);
        }
    }
    let mut returns: HashMap<String, Type> = HashMap::new();
    let mut fn_params: HashMap<String, Vec<Type>> = HashMap::new();
    for f in &regular {
        returns.insert(f.name.clone(), f.ret.clone().unwrap_or(Type::Unit));
        fn_params.insert(
            f.name.clone(),
            f.params.iter().map(|p| p.ty.clone()).collect(),
        );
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
        returns,
        fn_params,
        struct_templates,
        enum_templates,
        type_names: HashMap::new(),
        regular_structs,
        regular_enums,
        method_params,
        method_params_by_name,
        user_type_names,
        instantiated_structs: Vec::new(),
        instantiated_enums: Vec::new(),
    };
    for f in &mut regular {
        let mut env = fn_env(f);
        if let Some(rt) = f.ret.clone() {
            env.insert("__return_type__".to_string(), rt);
        }
        statements(&mut f.body, &Sub::new(), &mut instances, &mut env)?;
    }
    while let Some(mut f) = instances.pending.pop() {
        let sub = instances.substitutions.remove(&f.name).unwrap_or_default();
        let mut env = fn_env(&f);
        if let Some(rt) = f.ret.clone() {
            env.insert("__return_type__".to_string(), rt);
        }
        statements(&mut f.body, &sub, &mut instances, &mut env)?;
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
        let mut env = fn_env(f);
        if let Some(rt) = f.ret.clone() {
            env.insert("__return_type__".to_string(), rt);
        }
        statements(&mut f.body, &Sub::new(), &mut instances, &mut env)?;
    }
    let mut all_structs = structs;
    let mut all_enums = enums;
    for st in &mut all_structs {
        for field in &mut st.fields {
            instances.builtin_type(&mut field.ty, field.pos)?;
        }
    }
    for en in &mut all_enums {
        for variant in &mut en.variants {
            for ty in &mut variant.fields {
                instances.builtin_type(ty, variant.pos)?;
            }
        }
    }
    // instantiated types may have been added during processing
    all_structs.extend(instances.instantiated_structs.clone());
    all_enums.extend(instances.instantiated_enums.clone());
    all_enums.extend(instances.builtin_enums);
    program.structs = all_structs;
    program.enums = all_enums;
    Ok(())
}
