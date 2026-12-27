use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::error::{Error, Pos};

// ---------------------------------------------------------------------------
// Type information and program records
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FnSig {
    pub params: Vec<(String, Type)>,
    pub ret: Type,
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub fields: Vec<(String, Type)>,
    pub field_index: HashMap<String, usize>,
    /// A struct is Copy if all its fields are Copy.
    pub copy: bool,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub variants: Vec<(String, Vec<Type>)>,
    pub variant_index: HashMap<String, usize>,
}

#[derive(Debug, Clone, Default)]
pub struct ProgramInfo {
    pub sigs: HashMap<String, FnSig>,
    pub structs: HashMap<String, StructDef>,
    pub enums: HashMap<String, EnumDef>,
    /// (enum, variant) -> global tag number
    pub variant_tags: HashMap<(String, String), u32>,
    /// tag number -> (enum, variant)
    pub tag_names: Vec<(String, String)>,
    /// (struct, method) -> function name
    pub methods: HashMap<(String, String), String>,
    pub struct_ids: HashMap<String, u32>,
    pub struct_order: Vec<String>,
}

impl ProgramInfo {
    pub fn deref<'a>(&self, t: &'a Type) -> &'a Type {
        match t {
            Type::Ref(i) | Type::RefMut(i) => i,
            other => other,
        }
    }

    pub fn is_data(&self, t: &Type) -> bool {
        match t {
            Type::Int | Type::Float | Type::Bool | Type::Str => true,
            Type::List(e) | Type::Boxed(e) => self.is_data(e),
            Type::Tuple(items) => items.iter().all(|it| self.is_data(it)),
            Type::Func(_, _) => false,
            Type::Named(n) => {
                if Self::is_map_name(n) {
                    return Self::map_args(n)
                        .map(|(k, v)| self.is_data(&k) && self.is_data(&v))
                        .unwrap_or(false);
                }
                self.structs.contains_key(n) || self.enums.contains_key(n)
            }
            _ => false,
        }
    }

    pub fn is_map_name(n: &str) -> bool {
        n == "HashMap" || n.starts_with("HashMap[") || n.starts_with("HashMap__")
    }
    pub fn map_args(n: &str) -> Option<(Type, Type)> {
        let inner = if n.starts_with("HashMap[") && n.ends_with(']') {
            &n[8..n.len() - 1]
        } else if let Some(r) = n.strip_prefix("HashMap__") {
            r
        } else {
            return None;
        };
        let parts = crate::generics::split_types(inner);
        if parts.len() != 2 {
            return None;
        }
        Some((
            crate::generics::decode(parts[0].trim()),
            crate::generics::decode(parts[1].trim()),
        ))
    }

    /// Owned/move types: Str, List, Box, Map, tuple containing move field, and structs containing a move field.
    pub fn is_move(&self, t: &Type) -> bool {
        match t {
            Type::Str | Type::List(_) | Type::Boxed(_) => true,
            Type::Tuple(items) => items.iter().any(|it| self.is_move(it)),
            Type::Func(_, _) => false,
            Type::Named(n) => {
                if Self::is_map_name(n) {
                    return true;
                }
                self.structs.get(n).map(|s| !s.copy).unwrap_or(false)
            }
            _ => false,
        }
    }

    pub fn struct_of(&self, t: &Type) -> Option<String> {
        if let Type::Named(n) = self.deref(t) {
            if self.structs.contains_key(n) {
                return Some(n.clone());
            }
        }
        None
    }

    pub fn field_type(&self, sname: &str, field: &str) -> Option<&Type> {
        self.structs
            .get(sname)
            .and_then(|s| s.fields.iter().find(|(n, _)| n == field).map(|(_, t)| t))
    }
}

pub fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "print"
            | "println"
            | "len"
            | "str"
            | "push"
            | "pop"
            | "list_insert"
            | "list_remove"
            | "list_reverse"
            | "list_clear"
            | "list_extend"
            | "list_slice"
            | "list_contains"
            | "list_index_of"
            | "list_swap"
            | "str_join"
            | "clone"
            | "box_new"
            | "unbox"
            | "map_new"
            | "map_put"
            | "map_get"
            | "map_has"
            | "map_remove"
            | "map_len"
            | "map_keys"
            | "map_values"
            | "map_clear"
            | "map_get_or"
            | "to_int"
            | "to_float"
            | "abs"
            | "sqrt"
            | "exp"
            | "ln"
            | "sin"
            | "cos"
            | "floor"
            | "ceil"
            | "round"
            | "pow"
            | "min"
            | "max"
            | "relu"
            | "sigmoid"
            | "tanh"
            | "dot"
            | "argmax"
            | "softmax"
            | "str_contains"
            | "str_starts_with"
            | "str_ends_with"
            | "str_replace"
            | "str_trim"
            | "str_split"
            | "str_lower"
            | "str_upper"
            | "str_slice"
            | "str_repeat"
            | "str_chars"
            | "panic"
            | "assert"
            | "read_text"
            | "write_text"
            | "unix_ms"
            | "json_field"
            | "http_get"
    )
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct VarInfo {
    id: u64,
    ty: Type,
    mutable: bool,
    moved: bool,
    moved_fields: HashSet<String>,
}

type Scopes = Vec<HashMap<String, VarInfo>>;

fn merge_moved(scopes: &mut Scopes, base: &Scopes, states: &[Scopes]) {
    *scopes = base.clone();
    for st in states {
        for (si, scope) in st.iter().enumerate() {
            for (name, var) in scope {
                if let Some(target) = scopes.get_mut(si).and_then(|s| s.get_mut(name)) {
                    if var.moved {
                        target.moved = true;
                    }
                    for f in &var.moved_fields {
                        target.moved_fields.insert(f.clone());
                    }
                }
            }
        }
    }
}

fn moved_states_equal(a: &Scopes, b: &Scopes) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for (sa, sb) in a.iter().zip(b.iter()) {
        if sa.len() != sb.len() {
            return false;
        }
        for (name, va) in sa {
            let Some(vb) = sb.get(name) else {
                return false;
            };
            if va.moved != vb.moved || va.moved_fields != vb.moved_fields {
                return false;
            }
        }
    }
    true
}

fn stmts_always_return(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_always_returns)
}

fn stmt_always_returns(s: &Stmt) -> bool {
    match s {
        Stmt::Return { .. } => true,
        Stmt::If {
            then_body,
            elifs,
            else_body,
            ..
        } => match else_body {
            Some(eb) => {
                stmts_always_return(then_body)
                    && elifs.iter().all(|(_, b)| stmts_always_return(b))
                    && stmts_always_return(eb)
            }
            None => false,
        },
        Stmt::Match { arms, .. } => {
            !arms.is_empty() && arms.iter().all(|a| stmts_always_return(&a.body))
        }
        _ => false,
    }
}

fn assign_op_symbol(op: AssignOp) -> &'static str {
    match op {
        AssignOp::Set => "=",
        AssignOp::Add => "+=",
        AssignOp::Sub => "-=",
        AssignOp::Mul => "*=",
        AssignOp::Div => "/=",
        AssignOp::Mod => "%=",
        AssignOp::BitAnd => "&=",
        AssignOp::BitOr => "|=",
        AssignOp::BitXor => "^=",
        AssignOp::Shl => "<<=",
        AssignOp::Shr => ">>=",
    }
}

fn check_compound(op: AssignOp, ty: &Type, pos: Pos, what: &str) -> Result<(), Error> {
    let ok = match op {
        AssignOp::Set => true,
        AssignOp::Add => matches!(ty, Type::Int | Type::Float | Type::Str),
        AssignOp::Sub | AssignOp::Mul | AssignOp::Div => matches!(ty, Type::Int | Type::Float),
        AssignOp::Mod
        | AssignOp::BitAnd
        | AssignOp::BitOr
        | AssignOp::BitXor
        | AssignOp::Shl
        | AssignOp::Shr => matches!(ty, Type::Int),
    };
    if ok {
        Ok(())
    } else {
        Err(Error::at(
            format!(
                "Operation `{}` is unsupported for type `{}` (target: {})",
                assign_op_symbol(op),
                ty,
                what
            ),
            pos,
        ))
    }
}

fn root_var(expr: &Expr) -> Option<(&str, Pos)> {
    match expr {
        Expr::Var(n, p) => Some((n.as_str(), *p)),
        Expr::Dot { target, .. } => root_var(target),
        _ => None,
    }
}

const RESERVED_TYPE_NAMES: [&str; 7] = ["Int", "Float", "Bool", "Str", "Unit", "List", "Self"];

fn contains_named_unguarded(
    ty: &Type,
    name: &str,
    info: &ProgramInfo,
    seen: &mut HashSet<String>,
) -> bool {
    match ty {
        Type::Named(n) if n == name => true,
        Type::Named(n) => {
            if !seen.insert(n.clone()) {
                return false;
            }
            if let Some(sd) = info.structs.get(n) {
                return sd
                    .fields
                    .iter()
                    .any(|(_, ft)| contains_named_unguarded(ft, name, info, seen));
            }
            if let Some(ed) = info.enums.get(n) {
                return ed.variants.iter().any(|(_, fs)| {
                    fs.iter()
                        .any(|ft| contains_named_unguarded(ft, name, info, seen))
                });
            }
            false
        }
        Type::Tuple(items) => items
            .iter()
            .any(|it| contains_named_unguarded(it, name, info, seen)),
        Type::Func(params, ret) => {
            params
                .iter()
                .any(|it| contains_named_unguarded(it, name, info, seen))
                || contains_named_unguarded(ret, name, info, seen)
        }
        Type::List(_) | Type::Boxed(_) => false, // heap indirection breaks the cycle
        Type::Ref(_) | Type::RefMut(_) => false,
        _ => false,
    }
}

fn type_is_copy(info: &ProgramInfo, struct_copy: &HashMap<String, bool>, ty: &Type) -> bool {
    match ty {
        Type::Int | Type::Float | Type::Bool => true,
        Type::Str | Type::List(_) | Type::Boxed(_) => false,
        Type::Tuple(items) => items.iter().all(|it| type_is_copy(info, struct_copy, it)),
        Type::Func(_, _) => true,
        Type::Named(n) => {
            if let Some(sd) = info.structs.get(n) {
                sd.copy
            } else if let Some(v) = struct_copy.get(n) {
                *v
            } else if let Some(ed) = info.enums.get(n) {
                ed.variants
                    .iter()
                    .all(|(_, fs)| fs.iter().all(|ft| type_is_copy(info, struct_copy, ft)))
            } else {
                false
            }
        }
        _ => false,
    }
}

fn validate_type_syntax(info: &ProgramInfo, ty: &Type) -> Result<(), String> {
    match ty {
        Type::Int | Type::Float | Type::Bool | Type::Str => Ok(()),
        Type::List(e) | Type::Boxed(e) => {
            validate_type_syntax(info, e)?;
            if info.is_data(e) {
                Ok(())
            } else {
                Err(format!(
                    "Type `{}` is not supported as an element (expected a data type)",
                    e
                ))
            }
        }
        Type::Tuple(items) => {
            for it in items {
                validate_type_syntax(info, it)?;
                if !info.is_data(it) {
                    return Err(format!(
                        "Type `{}` is not supported in tuple (expected a data type)",
                        it
                    ));
                }
            }
            Ok(())
        }
        Type::Func(params, ret) => {
            for p in params {
                validate_type_syntax(info, p)?;
            }
            validate_type_syntax(info, ret)?;
            Ok(())
        }
        Type::Named(n) => {
            if ProgramInfo::is_map_name(n) {
                let Some((k, v)) = ProgramInfo::map_args(n) else {
                    return Err(format!("Invalid HashMap type: `{}`", n));
                };
                validate_type_syntax(info, &k)?;
                validate_type_syntax(info, &v)?;
                if !info.is_data(&k) || !info.is_data(&v) {
                    return Err(format!("HashMap key/value must be data types: `{}`", n));
                }
                return Ok(());
            }
            if info.structs.contains_key(n) || info.enums.contains_key(n) {
                Ok(())
            } else {
                Err(format!("Unknown type: `{}`", n))
            }
        }
        Type::Unit => Err("`Unit` cannot be used as a type here".to_string()),
        Type::Ref(_) | Type::RefMut(_) => {
            Err("References (`&T` / `&mut T`) can only be function parameters".to_string())
        }
    }
}

// ---------------------------------------------------------------------------
// Program entry point
// ---------------------------------------------------------------------------

pub fn check_program(prog: &Program) -> Result<ProgramInfo, Error> {
    let mut info = ProgramInfo::default();

    // 0) Traits / impls basic semantic checks
    {
        let mut trait_names: HashMap<String, &crate::ast::TraitDecl> = HashMap::new();
        for tr in &prog.traits {
            if trait_names.insert(tr.name.clone(), tr).is_some() {
                return Err(Error::at(
                    format!("Trait `{}` is defined more than once", tr.name),
                    tr.pos,
                ));
            }
        }
        for im in &prog.impls {
            if let Some(tn) = &im.trait_name {
                let Some(tr) = trait_names.get(tn) else {
                    return Err(Error::at(
                        format!("Unknown trait `{}` in impl for `{}`", tn, im.target),
                        im.pos,
                    ));
                };
                for tm in &tr.methods {
                    let found = im.methods.iter().find(|m| m.name == tm.name);
                    let Some(m) = found else {
                        return Err(Error::at(
                            format!(
                                "impl {} for {} is missing method `{}`",
                                tn, im.target, tm.name
                            ),
                            im.pos,
                        ));
                    };
                    if m.params.len() != tm.params.len() {
                        return Err(Error::at(format!("Method `{}` in impl {} for {} has wrong arity (expected {}, got {})", tm.name, tn, im.target, tm.params.len(), m.params.len()), m.pos));
                    }
                }
            }
        }
    }

    // 1) Collect struct and enum names
    for s in &prog.structs {
        if RESERVED_TYPE_NAMES.contains(&s.name.as_str()) {
            return Err(Error::at(
                format!(
                    "`{}` is a reserved type name and cannot name a struct",
                    s.name
                ),
                s.pos,
            ));
        }
        if info.structs.contains_key(&s.name) {
            return Err(Error::at(
                format!("Struct `{}` is defined more than once", s.name),
                s.pos,
            ));
        }
        info.structs.insert(
            s.name.clone(),
            StructDef {
                fields: Vec::new(),
                field_index: HashMap::new(),
                copy: false,
            },
        );
    }
    // Pre-register enum names so recursive/forward refs resolve.
    for e in &prog.enums {
        if RESERVED_TYPE_NAMES.contains(&e.name.as_str()) {
            return Err(Error::at(
                format!(
                    "`{}` is a reserved type name and cannot name an enum",
                    e.name
                ),
                e.pos,
            ));
        }
        if info.structs.contains_key(&e.name) || info.enums.contains_key(&e.name) {
            return Err(Error::at(
                format!(
                    "Type `{}` is defined more than once (struct and enum names must be unique)",
                    e.name
                ),
                e.pos,
            ));
        }
        info.enums.insert(
            e.name.clone(),
            EnumDef {
                variants: Vec::new(),
                variant_index: HashMap::new(),
            },
        );
    }
    for e in &prog.enums {
        if e.variants.is_empty() {
            return Err(Error::at(
                format!("Enum `{}` must have at least one variant", e.name),
                e.pos,
            ));
        }
        let mut variants = Vec::new();
        let mut variant_index = HashMap::new();
        for v in &e.variants {
            if variant_index.contains_key(&v.name) {
                return Err(Error::at(
                    format!(
                        "Enum `{}` defines variant `{}` more than once",
                        e.name, v.name
                    ),
                    v.pos,
                ));
            }
            for t in &v.fields {
                if let Err(msg) = validate_type_syntax(&info, t) {
                    return Err(Error::at(
                        format!("Enum variant field type: {}", msg),
                        v.pos,
                    ));
                }
                if !info.is_data(t) {
                    return Err(Error::at(
                        format!(
                            "Enum variant field type `{}` is not a supported data type",
                            t
                        ),
                        v.pos,
                    ));
                }
            }
            let tag = info.tag_names.len() as u32;
            info.tag_names.push((e.name.clone(), v.name.clone()));
            info.variant_tags
                .insert((e.name.clone(), v.name.clone()), tag);
            variant_index.insert(v.name.clone(), variants.len());
            variants.push((v.name.clone(), v.fields.clone()));
        }
        info.enums.insert(
            e.name.clone(),
            EnumDef {
                variants,
                variant_index,
            },
        );
    }
    // Reject recursive enums without indirection.
    for e in &prog.enums {
        if let Some(ed) = info.enums.get(&e.name).cloned() {
            for (vname, fields) in &ed.variants {
                for ft in fields {
                    let mut seen = HashSet::new();
                    if contains_named_unguarded(ft, &e.name, &info, &mut seen) {
                        return Err(Error::at(
                            format!(
                                "Recursive enum `{}` needs indirection (use Box[{}]) in variant `{}`",
                                e.name, e.name, vname
                            ),
                            e.pos,
                        ));
                    }
                }
            }
        }
    }

    // 2) Resolve struct fields and reject cyclic dependencies
    let mut raw_fields: HashMap<String, Vec<(String, Type)>> = HashMap::new();
    for s in &prog.structs {
        if s.fields.is_empty() {
            return Err(Error::at(
                format!("Struct `{}` must have at least one field", s.name),
                s.pos,
            ));
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut fields = Vec::new();
        for f in &s.fields {
            if !seen.insert(f.name.clone()) {
                return Err(Error::at(
                    format!(
                        "Struct `{}` defines field `{}` more than once",
                        s.name, f.name
                    ),
                    f.pos,
                ));
            }
            if let Err(msg) = validate_type_syntax(&info, &f.ty) {
                return Err(Error::at(
                    format!("`{}.{}`: {}", s.name, f.name, msg),
                    f.pos,
                ));
            }
            fields.push((f.name.clone(), f.ty.clone()));
        }
        raw_fields.insert(s.name.clone(), fields);
    }

    // Cycle detection (struct -> struct fields)
    fn dfs_cycle(
        start: &str,
        cur: &str,
        raw: &HashMap<String, Vec<(String, Type)>>,
        stack: &mut Vec<String>,
    ) -> bool {
        if let Some(fields) = raw.get(cur) {
            for (_, ty) in fields {
                if let Type::Named(n) = ty {
                    if raw.contains_key(n) {
                        if n == start {
                            return true;
                        }
                        if !stack.contains(n) {
                            stack.push(n.clone());
                            if dfs_cycle(start, n, raw, stack) {
                                return true;
                            }
                            stack.pop();
                        }
                    }
                }
            }
        }
        false
    }
    let names: Vec<String> = raw_fields.keys().cloned().collect();
    for sname in &names {
        let mut stack = vec![sname.clone()];
        if dfs_cycle(sname, sname, &raw_fields, &mut stack) {
            let s = prog.structs.iter().find(|s| &s.name == sname).unwrap();
            return Err(Error::at(
                format!("Struct `{}` contains itself directly or indirectly; this field cannot be defined", sname),
                s.pos,
            ));
        }
    }

    // Copyability fixed point
    let mut copy_flags: HashMap<String, bool> = names.iter().map(|n| (n.clone(), false)).collect();
    loop {
        let mut changed = false;
        for sname in &names {
            let fields = &raw_fields[sname];
            let all_copy = fields
                .iter()
                .all(|(_, ty)| type_is_copy(&info, &copy_flags, ty));
            if all_copy && !copy_flags[sname] {
                copy_flags.insert(sname.clone(), true);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    for s in &prog.structs {
        let fields = raw_fields.remove(&s.name).unwrap();
        let mut field_index = HashMap::new();
        for (i, (n, _)) in fields.iter().enumerate() {
            field_index.insert(n.clone(), i);
        }
        info.struct_ids
            .insert(s.name.clone(), info.struct_order.len() as u32);
        info.struct_order.push(s.name.clone());
        info.structs.insert(
            s.name.clone(),
            StructDef {
                fields,
                field_index,
                copy: copy_flags[&s.name],
            },
        );
    }

    // 3) Functions and methods
    for f in &prog.fns {
        if is_builtin(&f.name) {
            return Err(Error::at(
                format!(
                    "`{}` is a built-in function name and cannot be redefined",
                    f.name
                ),
                f.pos,
            ));
        }
        if info.sigs.contains_key(&f.name) {
            return Err(Error::at(
                format!("Function `{}` is defined more than once", f.name),
                f.pos,
            ));
        }
        let ret = f.ret.clone().unwrap_or(Type::Unit);
        if ret.is_ref() {
            return Err(Error::at(
                "Functions cannot currently return references (`&T` / `&mut T`)",
                f.pos,
            ));
        }
        if ret != Type::Unit && !info.is_data(&ret) {
            return Err(Error::at(format!("Invalid return type: `{}`", ret), f.pos));
        }

        let mut params: Vec<(String, Type)> = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            if p.name == "self" {
                if i != 0 {
                    return Err(Error::at(
                        "`self` can only be the first method parameter",
                        p.pos,
                    ));
                }
                let inner = match &p.ty {
                    Type::Ref(t) => (**t).clone(),
                    Type::RefMut(t) => (**t).clone(),
                    _ => {
                        return Err(Error::at(
                            "The `self` parameter must have type `&Struct` or `&mut Struct`",
                            p.pos,
                        ))
                    }
                };
                let Type::Named(sname) = &inner else {
                    return Err(Error::at(
                        format!("Invalid `self: {}`: expected a reference to a struct (`&Struct` / `&mut Struct`)", p.ty),
                        p.pos,
                    ));
                };
                if !info.structs.contains_key(sname) {
                    return Err(Error::at(
                        format!("Invalid `self: {}`: `{}` is not a struct", p.ty, sname),
                        p.pos,
                    ));
                }
                let key = (sname.clone(), f.name.clone());
                if info.methods.contains_key(&key) {
                    return Err(Error::at(
                        format!(
                            "Struct `{}` defines method `{}` more than once",
                            sname, f.name
                        ),
                        f.pos,
                    ));
                }
                info.methods.insert(key, f.name.clone());
            } else {
                let ok = match &p.ty {
                    Type::Ref(inner) | Type::RefMut(inner) => info.is_data(inner),
                    Type::Func(_, _) => true,
                    other => info.is_data(other),
                };
                if !ok {
                    return Err(Error::at(
                        format!(
                            "`{}` cannot be a parameter type. Use a data type (Int, Float, Bool, Str, List[T], struct, enum) or a reference (&T / &mut T)",
                            p.ty
                        ),
                        p.pos,
                    ));
                }
            }
            if params.iter().any(|(n, _)| n == &p.name) {
                return Err(Error::at(
                    format!(
                        "Parameter `{}` is defined more than once in the same function",
                        p.name
                    ),
                    p.pos,
                ));
            }
            params.push((p.name.clone(), p.ty.clone()));
        }
        info.sigs.insert(f.name.clone(), FnSig { params, ret });
    }

    let Some(main_sig) = info.sigs.get("main") else {
        return Err(Error::global(
            "Missing `main` function: the program must have an entry point",
        ));
    };
    if !main_sig.params.is_empty() {
        return Err(Error::global(
            "The `main` function must not take parameters",
        ));
    }
    if main_sig.ret != Type::Unit {
        return Err(Error::global("The `main` function must not return a value"));
    }

    // 4) Check bodies
    for f in &prog.fns {
        if f.external.is_some() {
            continue;
        }
        let mut checker = FnChecker {
            info: &info,
            scopes: Vec::new(),
            ret_ty: f.ret.clone().unwrap_or(Type::Unit),
            fn_name: f.name.clone(),
            loop_depth: 0,
            next_id: 0,
            loop_borrows: HashMap::new(),
            active_borrows: Vec::new(),
        };
        checker.check_fn(f)?;
    }

    Ok(info)
}

// ---------------------------------------------------------------------------
// Function body checker
// ---------------------------------------------------------------------------

struct FnChecker<'a> {
    info: &'a ProgramInfo,
    scopes: Scopes,
    ret_ty: Type,
    fn_name: String,
    loop_depth: usize,
    next_id: u64,
    /// Bindings borrowed during a for-in loop (cannot be moved or modified)
    loop_borrows: HashMap<u64, u32>,
    /// Active call-scoped borrows, stacked for nested calls
    active_borrows: Vec<ActiveBorrow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefKind {
    Shared,
    Mut,
}

#[derive(Debug, Clone)]
struct ActiveBorrow {
    id: u64,
    kind: RefKind,
}

impl<'a> FnChecker<'a> {
    fn lookup(&self, name: &str) -> Option<&VarInfo> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Some(v);
            }
        }
        None
    }

    fn lookup_mut(&mut self, name: &str) -> Option<&mut VarInfo> {
        for s in self.scopes.iter_mut().rev() {
            if s.contains_key(name) {
                return s.get_mut(name);
            }
        }
        None
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn insert_var(&mut self, name: String, ty: Type, mutable: bool) {
        self.next_id += 1;
        let id = self.next_id;
        self.scopes.last_mut().unwrap().insert(
            name,
            VarInfo {
                id,
                ty,
                mutable,
                moved: false,
                moved_fields: HashSet::new(),
            },
        );
    }

    fn borrow_for_loop(&mut self, id: u64) {
        *self.loop_borrows.entry(id).or_insert(0) += 1;
    }

    fn release_loop_borrow(&mut self, id: u64) {
        if let Some(c) = self.loop_borrows.get_mut(&id) {
            *c -= 1;
            if *c == 0 {
                self.loop_borrows.remove(&id);
            }
        }
    }

    fn check_fn(&mut self, f: &FnDecl) -> Result<(), Error> {
        self.push_scope();
        for p in &f.params {
            self.insert_var(p.name.clone(), p.ty.clone(), false);
        }
        self.check_stmts(&f.body)?;
        if self.ret_ty != Type::Unit && !stmts_always_return(&f.body) {
            return Err(Error::at(
                format!(
                    "Function `{}` must return `{}`, but some paths lack a `return`",
                    self.fn_name, self.ret_ty
                ),
                f.pos,
            ));
        }
        self.pop_scope();
        Ok(())
    }

    fn check_loop_body(&mut self, body: &[Stmt], entry: &Scopes) -> Result<Scopes, Error> {
        let saved_active = self.active_borrows.clone();
        let saved_loop = self.loop_borrows.clone();
        let mut top = entry.clone();
        // Fixed-point iteration: a value moved in one pass must be seen as moved
        // at the start of the next pass (so a second move is an error).
        for _ in 0..8 {
            self.scopes = top.clone();
            self.active_borrows = saved_active.clone();
            self.loop_borrows = saved_loop.clone();
            self.loop_depth += 1;
            self.push_scope();
            self.check_stmts(body)?;
            self.pop_scope();
            self.loop_depth -= 1;
            let mut next_top = top.clone();
            let body_exit = self.scopes.clone();
            merge_moved(&mut next_top, &top, &[entry.clone(), body_exit]);
            if moved_states_equal(&top, &next_top) {
                self.active_borrows = saved_active;
                self.loop_borrows = saved_loop;
                return Ok(next_top);
            }
            top = next_top;
        }
        self.active_borrows = saved_active;
        self.loop_borrows = saved_loop;
        Ok(top)
    }

    fn check_stmts(&mut self, stmts: &[Stmt]) -> Result<(), Error> {
        for s in stmts {
            self.check_stmt(s)?;
        }
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &Stmt) -> Result<(), Error> {
        match stmt {
            Stmt::Let {
                name,
                ty,
                mutable,
                init,
                pos,
            } => {
                if name == "_" {
                    self.check_expr(init, ty.as_ref())?;
                    return Ok(());
                }
                let inferred = self.check_expr(init, ty.as_ref())?;
                let final_ty = match ty {
                    Some(t) => {
                        if &inferred != t {
                            return Err(Error::at(
                                format!(
                                    "Type mismatch: variable `{}` expects `{}`, found `{}`",
                                    name, t, inferred
                                ),
                                *pos,
                            ));
                        }
                        t.clone()
                    }
                    None => inferred,
                };
                if final_ty == Type::Unit {
                    return Err(Error::at(
                        format!(
                            "Variable `{}` cannot have type `Unit`: the assigned expression produces no value",
                            name
                        ),
                        *pos,
                    ));
                }
                let storable =
                    self.info.is_data(&final_ty) || matches!(&final_ty, Type::Func(_, _));
                if !storable {
                    return Err(Error::at(
                        format!(
                            "Type `{}` cannot be stored in a variable: references are only supported as function parameters",
                            final_ty
                        ),
                        *pos,
                    ));
                }
                self.insert_var(name.clone(), final_ty, *mutable);
                Ok(())
            }

            Stmt::Assign {
                target,
                op,
                value,
                pos,
            } => self.check_assign(target, *op, value, *pos),

            Stmt::Expr(e) => {
                self.check_expr(e, None)?;
                Ok(())
            }

            Stmt::If {
                cond,
                then_body,
                elifs,
                else_body,
                ..
            } => {
                let base = self.scopes.clone();
                let mut outcomes: Vec<Scopes> = Vec::new();
                let mut branches: Vec<(&Expr, &Vec<Stmt>)> = vec![(cond, then_body)];
                for (c, b) in elifs {
                    branches.push((c, b));
                }
                for (c, b) in branches {
                    self.scopes = base.clone();
                    let ct = self.check_expr(c, Some(&Type::Bool))?;
                    if ct != Type::Bool {
                        return Err(Error::at(
                            format!("`if` condition must be `Bool`, got `{}`", ct),
                            c.pos(),
                        ));
                    }
                    self.push_scope();
                    self.check_stmts(b)?;
                    self.pop_scope();
                    // A branch that always returns never reaches the merge point;
                    // its moves must not taint variables used after the `if`.
                    if !stmts_always_return(b) {
                        outcomes.push(self.scopes.clone());
                    }
                }
                match else_body {
                    Some(eb) => {
                        self.scopes = base.clone();
                        self.push_scope();
                        self.check_stmts(eb)?;
                        self.pop_scope();
                        if !stmts_always_return(eb) {
                            outcomes.push(self.scopes.clone());
                        }
                    }
                    None => outcomes.push(base.clone()),
                }
                merge_moved(&mut self.scopes, &base, &outcomes);
                Ok(())
            }

            Stmt::While { cond, body, .. } => {
                let base = self.scopes.clone();
                let ct = self.check_expr(cond, Some(&Type::Bool))?;
                if ct != Type::Bool {
                    return Err(Error::at(
                        format!("`while` condition must be `Bool`, got `{}`", ct),
                        cond.pos(),
                    ));
                }
                let body_exit = self.check_loop_body(body, &self.scopes.clone())?;
                merge_moved(&mut self.scopes, &base, &[body_exit]);
                Ok(())
            }

            Stmt::For {
                var,
                start,
                end,
                body,
                ..
            } => {
                let base = self.scopes.clone();
                let st = self.check_expr(start, Some(&Type::Int))?;
                if st != Type::Int {
                    return Err(Error::at(
                        format!("`for` range start must be `Int`, got `{}`", st),
                        start.pos(),
                    ));
                }
                let et = self.check_expr(end, Some(&Type::Int))?;
                if et != Type::Int {
                    return Err(Error::at(
                        format!("`for` range end must be `Int`, got `{}`", et),
                        end.pos(),
                    ));
                }
                let after_bounds = self.scopes.clone();
                self.push_scope();
                self.insert_var(var.clone(), Type::Int, false);
                let body_entry = self.scopes.clone();
                let mut body_exit = self.check_loop_body(body, &body_entry)?;
                self.pop_scope();
                // Loop variable is not visible after the loop.
                if let Some(last) = body_exit.last_mut() {
                    last.remove(var);
                }
                merge_moved(&mut self.scopes, &base, &[after_bounds, body_exit]);
                Ok(())
            }

            Stmt::ForIn {
                var, iter, body, ..
            } => {
                let base = self.scopes.clone();
                let it_ty = self.check_borrow_expr(iter, None)?;
                let elem = match self.info.deref(&it_ty) {
                    Type::List(e) => (**e).clone(),
                    other => {
                        return Err(Error::at(
                            format!("`for ... in` requires a List, got `{}`", other),
                            iter.pos(),
                        ))
                    }
                };
                let after_iter = self.scopes.clone();
                let borrowed_id = match iter {
                    Expr::Var(n, _) => self.lookup(n).map(|v| v.id),
                    Expr::Dot { .. } => {
                        root_var(iter).and_then(|(n, _)| self.lookup(n).map(|v| v.id))
                    }
                    _ => None,
                };
                if let Some(id) = borrowed_id {
                    self.borrow_for_loop(id);
                }
                self.push_scope();
                self.insert_var(var.clone(), elem, false);
                let body_entry = self.scopes.clone();
                let body_exit_res = self.check_loop_body(body, &body_entry);
                self.pop_scope();
                if let Some(id) = borrowed_id {
                    self.release_loop_borrow(id);
                }
                let mut body_exit = body_exit_res?;
                if let Some(last) = body_exit.last_mut() {
                    last.remove(var);
                }
                merge_moved(&mut self.scopes, &base, &[after_iter, body_exit]);
                Ok(())
            }

            Stmt::Match {
                scrutinee,
                arms,
                pos,
            } => self.check_match(scrutinee, arms, *pos),

            Stmt::Return { value, pos } => {
                let ret_ty = self.ret_ty.clone();
                match (value, &ret_ty) {
                    (None, Type::Unit) => Ok(()),
                    (None, t) => Err(Error::at(
                        format!(
                            "Function `{}` must return `{}`; write `return value`",
                            self.fn_name, t
                        ),
                        *pos,
                    )),
                    (Some(e), Type::Unit) => {
                        let t = self.check_expr(e, None)?;
                        Err(Error::at(
                            format!(
                                "Function `{}` does not return a value, but `return` provides `{}`",
                                self.fn_name, t
                            ),
                            *pos,
                        ))
                    }
                    (Some(e), t) => {
                        let et = self.check_expr(e, Some(t))?;
                        if &et != t {
                            return Err(Error::at(
                                format!(
                                    "Function `{}` must return `{}`, but returns `{}`",
                                    self.fn_name, t, et
                                ),
                                *pos,
                            ));
                        }
                        Ok(())
                    }
                }
            }

            Stmt::Break { pos } => {
                if self.loop_depth == 0 {
                    return Err(Error::at(
                        "`break` can only be used inside a loop (`while` / `for`)",
                        *pos,
                    ));
                }
                Ok(())
            }
            Stmt::Continue { pos } => {
                if self.loop_depth == 0 {
                    return Err(Error::at(
                        "`continue` can only be used inside a loop (`while` / `for`)",
                        *pos,
                    ));
                }
                Ok(())
            }
            Stmt::Pass { .. } => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------
// Checker, part 2: borrow helpers, assignment, match
// ---------------------------------------------------------------------------

impl<'a> FnChecker<'a> {
    fn record_borrow(&mut self, id: u64, name: &str, kind: RefKind, pos: Pos) -> Result<(), Error> {
        if let Some(b) = self.active_borrows.iter().find(|b| b.id == id) {
            if b.kind == RefKind::Mut || kind == RefKind::Mut {
                let existing = if b.kind == RefKind::Mut { "&mut" } else { "&" };
                let newk = if kind == RefKind::Mut { "&mut" } else { "&" };
                return Err(Error::at(
                    format!(
                        "`{}` cannot be borrowed multiple times in the same call: first `{}`, then `{}`",
                        name, existing, newk
                    ),
                    pos,
                ));
            }
        }
        self.active_borrows.push(ActiveBorrow { id, kind });
        Ok(())
    }

    fn check_not_borrowed(&self, id: u64, name: &str, pos: Pos, action: &str) -> Result<(), Error> {
        if let Some(b) = self.active_borrows.iter().find(|b| b.id == id) {
            let kind = if b.kind == RefKind::Mut { "&mut" } else { "&" };
            return Err(Error::at(
                format!(
                    "`{}` is currently borrowed (with `{}`); {}",
                    name,
                    kind,
                    if action.contains("tasima") {
                        "cannot be moved".to_string()
                    } else {
                        format!("{} yapilamaz", action)
                    }
                ),
                pos,
            ));
        }
        Ok(())
    }

    fn check_not_mut_borrowed(
        &self,
        id: u64,
        name: &str,
        pos: Pos,
        action: &str,
    ) -> Result<(), Error> {
        if self
            .active_borrows
            .iter()
            .any(|b| b.id == id && b.kind == RefKind::Mut)
        {
            return Err(Error::at(
                format!(
                    "`{}` is currently mutably borrowed; cannot {}",
                    name, action
                ),
                pos,
            ));
        }
        Ok(())
    }

    fn check_no_loop_borrow(
        &self,
        id: u64,
        name: &str,
        pos: Pos,
        action: &str,
    ) -> Result<(), Error> {
        if self.loop_borrows.contains_key(&id) {
            return Err(Error::at(
                format!("`{}` is borrowed during the loop; cannot {}", name, action),
                pos,
            ));
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Assignment
    // -----------------------------------------------------------------------
    fn check_assign(
        &mut self,
        target: &LValue,
        op: AssignOp,
        value: &Expr,
        pos: Pos,
    ) -> Result<(), Error> {
        match target {
            LValue::Var { name } => {
                let Some(v) = self.lookup(name) else {
                    return Err(Error::at(
                        format!("Assignment to undefined variable: `{}`", name),
                        pos,
                    ));
                };
                let id = v.id;
                let ty = v.ty.clone();
                let mutable = v.mutable;
                let moved = v.moved;
                if ty.is_ref() {
                    return Err(Error::at(
                        format!(
                            "`{}` is a reference (`{}`); a new value cannot be assigned to a reference variable",
                            name, ty
                        ),
                        pos,
                    ));
                }
                if !mutable {
                    return Err(Error::at(
                        format!(
                            "`{}` is immutable: declare it with `let mut {} = ...`",
                            name, name
                        ),
                        pos,
                    ));
                }
                self.check_no_loop_borrow(id, name, pos, "atama")?;
                if moved && op != AssignOp::Set {
                    return Err(Error::at(
                        format!(
                            "`{}` was moved; `{}` requires its previous value (assign a new value first)",
                            name,
                            assign_op_symbol(op)
                        ),
                        pos,
                    ));
                }
                let what = format!("`{}`", name);
                check_compound(op, &ty, pos, &what)?;
                let vt = self.check_expr(value, Some(&ty))?;
                if vt != ty {
                    return Err(Error::at(
                        format!(
                            "Type mismatch: `{}` expects `{}`, assigning `{}`",
                            name, ty, vt
                        ),
                        pos,
                    ));
                }
                let v = self.lookup_mut(name).unwrap();
                v.moved = false;
                v.moved_fields.clear();
                Ok(())
            }

            LValue::Index { name, index } => {
                let Some(v) = self.lookup(name) else {
                    return Err(Error::at(
                        format!("Assignment to undefined list: `{}`", name),
                        pos,
                    ));
                };
                let id = v.id;
                let vty = v.ty.clone();
                let mutable = v.mutable;
                let moved = v.moved;
                self.check_no_loop_borrow(id, name, pos, "assigning a list element")?;
                let (base, allowed, why) = match &vty {
                    Type::Ref(inner) => (
                        (**inner).clone(),
                        false,
                        "Shared borrow (&); elements cannot be modified",
                    ),
                    Type::RefMut(inner) => ((**inner).clone(), true, ""),
                    other => (
                        other.clone(),
                        mutable,
                        "Immutable: declare it with `let mut`",
                    ),
                };
                let elem = match &base {
                    Type::List(e) => (**e).clone(),
                    other => {
                        return Err(Error::at(
                            format!(
                                "`{}` is not a list (type `{}`); cannot assign `{}[i] = ...`",
                                name, other, name
                            ),
                            pos,
                        ))
                    }
                };
                if !allowed {
                    return Err(Error::at(
                        format!("`{}` {}; cannot assign to `{}[i]`", name, why, name),
                        pos,
                    ));
                }
                if moved {
                    return Err(Error::at(
                        format!("`{}` was moved; cannot assign to `{}[i]`", name, name),
                        pos,
                    ));
                }
                let it = self.check_expr(index, Some(&Type::Int))?;
                if it != Type::Int {
                    return Err(Error::at(
                        format!("List index must be `Int`, got `{}`", it),
                        index.pos(),
                    ));
                }
                let what = format!("`{}[i]`", name);
                check_compound(op, &elem, pos, &what)?;
                let vt = self.check_expr(value, Some(&elem))?;
                if vt != elem {
                    return Err(Error::at(
                        format!(
                            "Type mismatch: list `{}` expects `{}` elements, assigning `{}`",
                            name, elem, vt
                        ),
                        pos,
                    ));
                }
                Ok(())
            }

            LValue::Field { name, fields } => {
                let Some(v) = self.lookup(name) else {
                    return Err(Error::at(
                        format!("Assignment to undefined struct: `{}`", name),
                        pos,
                    ));
                };
                let id = v.id;
                let vty = v.ty.clone();
                let mutable = v.mutable;
                let moved = v.moved;
                self.check_no_loop_borrow(id, name, pos, "alan atamasi")?;
                let (mut sname, allowed, why): (String, bool, &str) = match &vty {
                    Type::Named(s) if self.info.structs.contains_key(s) => {
                        if mutable {
                            (s.clone(), true, "")
                        } else {
                            (s.clone(), false, "Immutable: declare it with `let mut`")
                        }
                    }
                    Type::RefMut(inner) => match &**inner {
                        Type::Named(s) if self.info.structs.contains_key(s) => {
                            (s.clone(), true, "")
                        }
                        _ => {
                            return Err(Error::at(
                                format!(
                                    "`{}` (type `{}`) is not a struct; cannot assign field",
                                    name, vty
                                ),
                                pos,
                            ))
                        }
                    },
                    Type::Ref(inner) => match &**inner {
                        Type::Named(s) if self.info.structs.contains_key(s) => (
                            s.clone(),
                            false,
                            "Shared borrow (&); fields cannot be modified",
                        ),
                        _ => {
                            return Err(Error::at(
                                format!(
                                    "`{}` (type `{}`) is not a struct; cannot assign field",
                                    name, vty
                                ),
                                pos,
                            ))
                        }
                    },
                    _ => {
                        return Err(Error::at(
                            format!(
                                "`{}` (type `{}`) is not a struct; cannot assign field",
                                name, vty
                            ),
                            pos,
                        ))
                    }
                };
                if !allowed {
                    return Err(Error::at(
                        format!("Cannot assign `{}.{}`: {}", name, fields.join("."), why),
                        pos,
                    ));
                }
                if moved {
                    return Err(Error::at(
                        format!(
                            "`{}` was moved as a whole; first assign a new struct with `{} = ...`",
                            name, name
                        ),
                        pos,
                    ));
                }
                let mut fty = Type::Unit;
                for (i, field) in fields.iter().enumerate() {
                    let Some(ft) = self.info.field_type(&sname, field).cloned() else {
                        return Err(Error::at(
                            format!("Struct `{}` has no field `{}`", sname, field),
                            pos,
                        ));
                    };
                    fty = ft.clone();
                    if i + 1 < fields.len() {
                        match &ft {
                            Type::Named(sn) if self.info.structs.contains_key(sn) => {
                                sname = sn.clone();
                            }
                            _ => {
                                return Err(Error::at(
                                    format!(
                                        "Field `{}` is not a struct; cannot access nested field",
                                        field
                                    ),
                                    pos,
                                ))
                            }
                        }
                    }
                }
                let field = fields.last().unwrap().clone();
                let what = format!("`{}.{}`", name, fields.join("."));
                check_compound(op, &fty, pos, &what)?;
                let vt = self.check_expr(value, Some(&fty))?;
                if vt != fty {
                    return Err(Error::at(
                        format!(
                            "Type mismatch: field `{}.{}` expects `{}`, assigning `{}`",
                            name,
                            fields.join("."),
                            fty,
                            vt
                        ),
                        pos,
                    ));
                }
                let v = self.lookup_mut(name).unwrap();
                if fields.len() == 1 {
                    v.moved_fields.remove(&field);
                } else { /* nested: conservative */
                }
                Ok(())
            }
        }
    }

    // -----------------------------------------------------------------------
    // match
    // -----------------------------------------------------------------------
    fn check_match(&mut self, scrutinee: &Expr, arms: &[MatchArm], pos: Pos) -> Result<(), Error> {
        let st = self.check_borrow_expr(scrutinee, None)?;
        let sty = self.info.deref(&st).clone();
        let enum_info: Option<(String, EnumDef)> = match &sty {
            Type::Named(n) if self.info.enums.contains_key(n) => {
                Some((n.clone(), self.info.enums[n].clone()))
            }
            Type::Int | Type::Float | Type::Bool | Type::Str => None,
            other => {
                return Err(Error::at(
                    format!(
                        "`match` requires an enum or scalar value (Int/Float/Bool/Str), got `{}`",
                        other
                    ),
                    scrutinee.pos(),
                ))
            }
        };
        let base = self.scopes.clone();
        let mut outcomes: Vec<Scopes> = Vec::new();
        let mut covered: HashSet<String> = HashSet::new();
        let mut seen_literals: Vec<&PatternLit> = Vec::new();
        let mut bool_seen = [false; 2];
        let mut has_catchall = false;
        for arm in arms {
            self.scopes = base.clone();
            self.push_scope();
            match &arm.pattern {
                Pattern::Wildcard => {
                    has_catchall = true;
                }
                Pattern::Binding(name, bpos) => {
                    if self.scopes.last().unwrap().contains_key(name) {
                        return Err(Error::at(
                            format!(
                                "Binding `{}` is used more than once in the same pattern",
                                name
                            ),
                            *bpos,
                        ));
                    }
                    self.insert_var(name.clone(), sty.clone(), false);
                    has_catchall = true;
                }
                Pattern::Literal(lit, lpos) => {
                    if seen_literals.iter().any(|seen| *seen == lit) {
                        return Err(Error::at(
                            "The same literal pattern is matched more than once",
                            *lpos,
                        ));
                    }
                    seen_literals.push(lit);
                    if let PatternLit::Bool(value) = lit {
                        bool_seen[usize::from(*value)] = true;
                    }
                    let (what, lt) = match lit {
                        PatternLit::Int(_) => ("integer", Type::Int),
                        PatternLit::Float(_) => ("float", Type::Float),
                        PatternLit::Bool(_) => ("bool", Type::Bool),
                        PatternLit::Str(_) => ("string", Type::Str),
                    };
                    if enum_info.is_some() {
                        return Err(Error::at(
                            format!(
                                "A {what} literal pattern cannot match enum type `{sty}`; use `Enum.Variant`"
                            ),
                            *lpos,
                        ));
                    }
                    if lt != sty {
                        return Err(Error::at(
                            format!(
                                "Literal pattern has type `{lt}`, but the matched value has type `{sty}`"
                            ),
                            *lpos,
                        ));
                    }
                }
                Pattern::Variant {
                    enum_name,
                    variant,
                    bindings,
                    pos: ppos,
                } => {
                    let Some((ename, def)) = &enum_info else {
                        return Err(Error::at(
                            format!(
                                "Variant pattern `{enum_name}.{variant}` requires an enum value, but the matched value has type `{sty}`"
                            ),
                            *ppos,
                        ));
                    };
                    let enum_name_ok = enum_name == ename
                        || (enum_name == "Option"
                            && def.variants.iter().any(|v| v.0 == "Some")
                            && def.variants.iter().any(|v| v.0 == "None"))
                        || (enum_name == "Result"
                            && def.variants.iter().any(|v| v.0 == "Ok")
                            && def.variants.iter().any(|v| v.0 == "Err"));
                    if !enum_name_ok {
                        return Err(Error::at(
                            format!(
                                "`{}.{}` pattern `{}` does not match the enum value",
                                enum_name, variant, ename
                            ),
                            *ppos,
                        ));
                    }
                    let Some(&vidx) = def.variant_index.get(variant) else {
                        return Err(Error::at(
                            format!("Enum `{}` has no variant `{}`", ename, variant),
                            *ppos,
                        ));
                    };
                    if !covered.insert(variant.clone()) {
                        return Err(Error::at(
                            format!("Variant `{}.{}` is matched more than once", ename, variant),
                            *ppos,
                        ));
                    }
                    let fields = &def.variants[vidx].1;
                    if bindings.len() != fields.len() {
                        return Err(Error::at(
                            format!(
                                "Variant `{}.{}` has {} fields; the pattern has {} bindings (an exact match is required)",
                                ename, variant, fields.len(), bindings.len()
                            ),
                            *ppos,
                        ));
                    }
                    for (i, b) in bindings.iter().enumerate() {
                        if b == "_" {
                            continue;
                        }
                        if self.scopes.last().unwrap().contains_key(b) {
                            return Err(Error::at(
                                format!(
                                    "Binding `{}` is used more than once in the same pattern",
                                    b
                                ),
                                *ppos,
                            ));
                        }
                        self.insert_var(b.clone(), fields[i].clone(), false);
                    }
                }
            }
            self.check_stmts(&arm.body)?;
            self.pop_scope();
            if !stmts_always_return(&arm.body) {
                outcomes.push(self.scopes.clone());
            }
        }
        self.scopes = base.clone();
        if !has_catchall {
            if let Some((ename, def)) = &enum_info {
                let missing: Vec<&str> = def
                    .variants
                    .iter()
                    .filter(|(n, _)| !covered.contains(n))
                    .map(|(n, _)| n.as_str())
                    .collect();
                if !missing.is_empty() {
                    return Err(Error::at(
                        format!(
                            "Non-exhaustive `match`: enum `{}` is missing variants: {} (or add `_`)",
                            ename,
                            missing.join(", ")
                        ),
                        pos,
                    ));
                }
            } else if sty == Type::Bool {
                let mut missing = Vec::new();
                if !bool_seen[0] {
                    missing.push("false");
                }
                if !bool_seen[1] {
                    missing.push("true");
                }
                if !missing.is_empty() {
                    return Err(Error::at(
                        format!(
                            "Non-exhaustive `match` on `Bool`: missing literal patterns {} (or add `_`)",
                            missing.join(", ")
                        ),
                        pos,
                    ));
                }
            } else {
                return Err(Error::at(
                    format!(
                        "Non-exhaustive `match` on `{sty}`: add a `_` or binding pattern to cover remaining values"
                    ),
                    pos,
                ));
            }
        }
        merge_moved(&mut self.scopes, &base, &outcomes);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Checker, part 3: expressions
// ---------------------------------------------------------------------------

impl<'a> FnChecker<'a> {
    fn check_expr(&mut self, expr: &Expr, expected: Option<&Type>) -> Result<Type, Error> {
        self.check_expr_mode(expr, expected, false)
    }

    /// Checks an expression without moving it, as a borrow: `len(xs)`, `xs == ys`,
    /// `for x in xs` and other read-only contexts.
    fn check_borrow_expr(&mut self, expr: &Expr, expected: Option<&Type>) -> Result<Type, Error> {
        self.check_expr_mode(expr, expected, true)
    }

    fn check_expr_mode(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        borrow: bool,
    ) -> Result<Type, Error> {
        match expr {
            Expr::Int(_, _) => Ok(Type::Int),
            Expr::Float(_, _) => Ok(Type::Float),
            Expr::Bool(_, _) => Ok(Type::Bool),
            Expr::Str(_, _) => Ok(Type::Str),
            Expr::Var(name, pos) => {
                if self.lookup(name).is_none() {
                    if let Some(sig) = self.info.sigs.get(name) {
                        let params = sig.params.iter().map(|(_,t)| t.clone()).collect();
                        return Ok(Type::Func(params, Box::new(sig.ret.clone())));
                    }
                    return Err(Error::at(format!("Undefined variable: `{}`", name), *pos));
                }
                let (id, ty, moved, moved_fields) = {
                    let v = self.lookup(name).unwrap();
                    let mut fs: Vec<String> = v.moved_fields.iter().cloned().collect();
                    fs.sort();
                    (v.id, v.ty.clone(), v.moved, fs)
                };
                if moved {
                    return Err(Error::at(
                        format!(
                            "`{}` was moved (ownership transferred); it cannot be used again",
                            name
                        ),
                        *pos,
                    ));
                }
                if !moved_fields.is_empty() {
                    return Err(Error::at(
                        format!(
                            "`{}` was partially moved: fields `{}` were moved; the whole struct cannot be used (access remaining fields with `{}.field`)",
                            name,
                            moved_fields.join("`, `"),
                            name
                        ),
                        *pos,
                    ));
                }
                if ty.is_ref() {
                    return Ok(ty);
                }
                self.check_not_mut_borrowed(id, name, *pos, "okuma")?;
                if !borrow && self.info.is_move(&ty) {
                    self.check_not_borrowed(id, name, *pos, "tasima")?;
                    self.check_no_loop_borrow(id, name, *pos, "tasima")?;
                    let v = self.lookup_mut(name).unwrap();
                    v.moved = true;
                }
                Ok(ty)
            }
            Expr::List(items, pos) => self.check_list_literal(items, *pos, expected),
            Expr::TupleLit { items, pos: _ } => {
                let mut tys = Vec::new();
                for it in items {
                    tys.push(self.check_expr(it, None)?);
                }
                Ok(Type::Tuple(tys))
            }
            Expr::Lambda { params, ret, .. } => {
                let ret_ty = ret.clone().unwrap_or(Type::Unit);
                Ok(Type::Func(params.iter().map(|p| p.ty.clone()).collect(), Box::new(ret_ty)))
            }
            Expr::Unary { op, expr: inner, pos } => match op {
                UnOp::Neg => {
                    let t = self.check_expr(inner, None)?;
                    match t {
                        Type::Int | Type::Float => Ok(t),
                        other => Err(Error::at(
                            format!(
                                "Unary `-` requires Int or Float, got `{}`",
                                other
                            ),
                            *pos,
                        )),
                    }
                }
                UnOp::Not => {
                    let t = self.check_expr(inner, Some(&Type::Bool))?;
                    if t != Type::Bool {
                        return Err(Error::at(
                            format!("`not` / `!` requires Bool, got `{}`", t),
                            *pos,
                        ));
                    }
                    Ok(Type::Bool)
                }
            },
            Expr::Binary { op, left, right, pos } => self.check_binary(*op, left, right, *pos),
            Expr::Call { name, args, pos } => {
                if name == "map_new" && args.is_empty() {
                    if let Some(Type::Named(n)) = expected {
                        if ProgramInfo::is_map_name(n) {
                            return Ok(Type::Named(n.clone()));
                        }
                    }
                }
                // Indirect call through a Func-typed local/param.
                if self.info.sigs.get(name).is_none() && !is_builtin(name) {
                    if let Some(vi) = self.lookup(name) {
                        if let Type::Func(params, ret) = vi.ty.clone() {
                            if params.len() != args.len() {
                                return Err(Error::at(format!("Function value `{}` expects {} argument(s), got {}", name, params.len(), args.len()), *pos));
                            }
                            for (a, pty) in args.iter().zip(params.iter()) {
                                self.check_expr_mode(a, Some(pty), borrow)?;
                            }
                            return Ok(*ret);
                        }
                    }
                }
                self.check_call(name, args, *pos)
            }
            Expr::Index { target, index, pos } => self.check_index(target, index, *pos),
            Expr::Dot { target, name, args, pos } => {
                self.check_dot_expr_mode(target, name, args.as_deref(), *pos, borrow, expected)
            }
            Expr::StructLit { name, fields, pos } => self.check_struct_lit(name, fields, *pos),
            Expr::Try { expr: inner, pos } => {
                let inner_ty = self.check_expr_mode(inner, None, borrow)?;
                let Type::Named(inner_name) = &inner_ty else {
                    return Err(Error::at("`?` can only be used on Option[T] or Result[T, E]".to_string(), *pos));
                };
                let ed = self.info.enums.get(inner_name).cloned();
                if let Some(ed) = ed {
                    let has_some = ed.variants.iter().any(|v| v.0 == "Some");
                    let has_none = ed.variants.iter().any(|v| v.0 == "None");
                    let has_ok = ed.variants.iter().any(|v| v.0 == "Ok");
                    let has_err = ed.variants.iter().any(|v| v.0 == "Err");
                    if has_some && has_none {
                        let ok_ty = ed.variants.iter().find(|v| v.0=="Some").and_then(|v| v.1.first().cloned()).unwrap_or(Type::Unit);
                        // return type must also be Option-like with same payload
                        let Type::Named(ret_name) = &self.ret_ty else {
                            return Err(Error::at("`?` on Option can only be used in a function returning Option[T]".to_string(), *pos));
                        };
                        let red = self.info.enums.get(ret_name).cloned().ok_or_else(|| Error::at("`?` on Option can only be used in a function returning Option[T]".to_string(), *pos))?;
                        let ret_some = red.variants.iter().find(|v| v.0=="Some").and_then(|v| v.1.first().cloned()).unwrap_or(Type::Unit);
                        let ret_none = red.variants.iter().any(|v| v.0=="None");
                        if !ret_none || ret_some != ok_ty {
                            return Err(Error::at(format!("`?` Option payload type `{}` does not match function return Option payload `{}`", ok_ty, ret_some), *pos));
                        }
                        return Ok(ok_ty);
                    }
                    if has_ok && has_err {
                        let ok_ty = ed.variants.iter().find(|v| v.0=="Ok").and_then(|v| v.1.first().cloned()).unwrap_or(Type::Unit);
                        let err_ty = ed.variants.iter().find(|v| v.0=="Err").and_then(|v| v.1.first().cloned()).unwrap_or(Type::Unit);
                        let Type::Named(ret_name) = &self.ret_ty else {
                            return Err(Error::at("`?` on Result can only be used in a function returning Result[T, E]".to_string(), *pos));
                        };
                        let red = self.info.enums.get(ret_name).cloned().ok_or_else(|| Error::at("`?` on Result can only be used in a function returning Result[T, E]".to_string(), *pos))?;
                        let ret_ok = red.variants.iter().find(|v| v.0=="Ok").and_then(|v| v.1.first().cloned()).unwrap_or(Type::Unit);
                        let ret_err = red.variants.iter().find(|v| v.0=="Err").and_then(|v| v.1.first().cloned()).unwrap_or(Type::Unit);
                        if ret_ok != ok_ty || ret_err != err_ty {
                            return Err(Error::at(format!("`?` Result error/payload type does not match function return type"), *pos));
                        }
                        return Ok(ok_ty);
                    }
                }
                Err(Error::at("`?` can only be used on Option[T] or Result[T, E]".to_string(), *pos))
            }
            Expr::Ref { pos, .. } => Err(Error::at(
                "`&` / `&mut` can only be used as an argument to a function with a reference parameter (e.g. `f(&x)`)",
                *pos,
            )),
        }
    }

    fn check_list_literal(
        &mut self,
        items: &[Expr],
        pos: Pos,
        expected: Option<&Type>,
    ) -> Result<Type, Error> {
        if items.is_empty() {
            if let Some(t) = expected {
                if let Type::List(e) = t {
                    if self.info.is_data(e) {
                        return Ok(Type::List(e.clone()));
                    }
                }
            }
            return Err(Error::at(
                "Cannot infer the element type of `[]`; specify it, e.g. `let xs: List[Int] = []`",
                pos,
            ));
        }
        let first = self.check_expr(&items[0], None)?;
        if !self.info.is_data(&first) {
            return Err(Error::at(
                format!("List elements must be a data type; got `{}`", first),
                items[0].pos(),
            ));
        }
        for it in &items[1..] {
            let t = self.check_expr(it, Some(&first))?;
            if t != first {
                return Err(Error::at(
                    format!(
                        "List elements must have the same type: `{}` and `{}` do not match",
                        first, t
                    ),
                    it.pos(),
                ));
            }
        }
        Ok(Type::List(Box::new(first)))
    }

    fn check_binary(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        pos: Pos,
    ) -> Result<Type, Error> {
        match op {
            BinOp::And | BinOp::Or => {
                let lt = self.check_expr(left, Some(&Type::Bool))?;
                if lt != Type::Bool {
                    return Err(Error::at(
                        format!(
                            "Operator `{}` expects Bool on the left, got `{}`",
                            op.symbol(),
                            lt
                        ),
                        left.pos(),
                    ));
                }
                let rt = self.check_expr(right, Some(&Type::Bool))?;
                if rt != Type::Bool {
                    return Err(Error::at(
                        format!(
                            "Operator `{}` expects Bool on the right, got `{}`",
                            op.symbol(),
                            rt
                        ),
                        right.pos(),
                    ));
                }
                Ok(Type::Bool)
            }
            BinOp::Eq | BinOp::NotEq => {
                let lt0 = self.check_borrow_expr(left, None)?;
                let rt0 = self.check_borrow_expr(right, None)?;
                let lt = self.info.deref(&lt0).clone();
                let rt = self.info.deref(&rt0).clone();
                if lt != rt {
                    return Err(Error::at(
                        format!(
                            "Operator `{}` expects matching types: `{}` and `{}` do not match",
                            op.symbol(),
                            lt0,
                            rt0
                        ),
                        pos,
                    ));
                }
                if !self.info.is_data(&lt) {
                    return Err(Error::at(
                        format!(
                            "Operator `{}` cannot be used with type `{}`",
                            op.symbol(),
                            lt
                        ),
                        pos,
                    ));
                }
                Ok(Type::Bool)
            }
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let lt_peek = self.check_borrow_expr(left, None)?;
                let borrow_cmp = matches!(self.info.deref(&lt_peek), Type::Str);
                let (lt, rt) = if borrow_cmp {
                    let lt = self.check_borrow_expr(left, None)?;
                    let rt = self.check_borrow_expr(right, Some(self.info.deref(&lt)))?;
                    (self.info.deref(&lt).clone(), self.info.deref(&rt).clone())
                } else {
                    let lt = self.check_expr(left, None)?;
                    let rt = self.check_expr(right, Some(&lt))?;
                    (lt, rt)
                };
                if !matches!(lt, Type::Int | Type::Float | Type::Str) {
                    return Err(Error::at(
                        format!("Comparison `{}` is invalid for type `{}`", op.symbol(), lt),
                        pos,
                    ));
                }
                if rt != lt {
                    return Err(Error::at(
                        format!(
                            "Type mismatch: both sides of `{}` must be `{}`, got `{}`",
                            op.symbol(),
                            lt,
                            rt
                        ),
                        pos,
                    ));
                }
                Ok(Type::Bool)
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                let lt = self.check_expr(left, Some(&Type::Int))?;
                let rt = self.check_expr(right, Some(&Type::Int))?;
                if lt != Type::Int || rt != Type::Int {
                    return Err(Error::at(
                        format!(
                            "Operator `{}` expects Int operands, got `{}` and `{}`",
                            op.symbol(),
                            lt,
                            rt
                        ),
                        pos,
                    ));
                }
                Ok(Type::Int)
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                // Borrow string operands for `+` to avoid accidental moves in common code.
                let lt_peek = self.check_borrow_expr(left, None)?;
                let str_add =
                    matches!(op, BinOp::Add) && matches!(self.info.deref(&lt_peek), Type::Str);
                let (lt, rt) = if str_add {
                    let lt = self.check_borrow_expr(left, None)?;
                    let rt = self.check_borrow_expr(right, Some(self.info.deref(&lt)))?;
                    (self.info.deref(&lt).clone(), self.info.deref(&rt).clone())
                } else {
                    let lt = self.check_expr(left, None)?;
                    let rt = self.check_expr(right, Some(&lt))?;
                    (lt, rt)
                };
                if rt != lt {
                    return Err(Error::at(
                        format!(
                            "Type mismatch: both sides of `{}` must have the same type: `{}` and `{}`",
                            op.symbol(),
                            lt,
                            rt
                        ),
                        pos,
                    ));
                }
                let ok = match (op, &lt) {
                    (BinOp::Add, Type::Int | Type::Float | Type::Str) => true,
                    (BinOp::Sub | BinOp::Mul | BinOp::Div, Type::Int | Type::Float) => true,
                    (BinOp::Mod, Type::Int) => true,
                    _ => false,
                };
                if !ok {
                    return Err(Error::at(
                        format!(
                            "Operator `{}` is unsupported for type `{}`",
                            op.symbol(),
                            lt
                        ),
                        pos,
                    ));
                }
                Ok(lt)
            }
        }
    }

    fn check_index(&mut self, target: &Expr, index: &Expr, pos: Pos) -> Result<Type, Error> {
        let tt = self.check_borrow_expr(target, None)?;
        let base = self.info.deref(&tt).clone();
        let elem = match base {
            Type::List(e) => (*e).clone(),
            other => {
                return Err(Error::at(
                    format!(
                        "Indexing `[i]` is only supported for `List`, got `{}`",
                        other
                    ),
                    pos,
                ))
            }
        };
        let it = self.check_expr(index, Some(&Type::Int))?;
        if it != Type::Int {
            return Err(Error::at(
                format!("List index must be `Int`, got `{}`", it),
                index.pos(),
            ));
        }
        Ok(elem)
    }

    fn check_struct_lit(
        &mut self,
        name: &str,
        fields: &[(String, Expr, Pos)],
        pos: Pos,
    ) -> Result<Type, Error> {
        let Some(def) = self.info.structs.get(name).cloned() else {
            if self.info.enums.contains_key(name) {
                return Err(Error::at(
                    format!(
                        "`{}` is an enum; construct values with `{}.Variant(...)`",
                        name, name
                    ),
                    pos,
                ));
            }
            return Err(Error::at(format!("Unknown struct: `{}`", name), pos));
        };
        let mut seen: HashSet<String> = HashSet::new();
        for (fname, val, fpos) in fields {
            if !def.field_index.contains_key(fname) {
                return Err(Error::at(
                    format!("Struct `{}` has no field `{}`", name, fname),
                    *fpos,
                ));
            }
            if !seen.insert(fname.clone()) {
                return Err(Error::at(
                    format!(
                        "Field `{}` was supplied more than once when constructing `{}`",
                        fname, name
                    ),
                    *fpos,
                ));
            }
            let fty = def.fields[def.field_index[fname]].1.clone();
            let vt = self.check_expr(val, Some(&fty))?;
            if vt != fty {
                return Err(Error::at(
                    format!("Field `{}.{}` expects `{}`, got `{}`", name, fname, fty, vt),
                    *fpos,
                ));
            }
        }
        let missing: Vec<&str> = def
            .fields
            .iter()
            .filter(|(n, _)| !seen.contains(n))
            .map(|(n, _)| n.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(Error::at(
                format!(
                    "Missing field(s) when constructing `{}`: {}",
                    name,
                    missing.join(", ")
                ),
                pos,
            ));
        }
        Ok(Type::Named(name.to_string()))
    }
}

/// Splits place expressions such as `x`, `x.a`, and `x.a.b` into a root variable and field path.
fn place_root(expr: &Expr) -> Option<(String, Vec<(String, Pos)>)> {
    match expr {
        Expr::Var(n, _) => Some((n.clone(), Vec::new())),
        Expr::Dot {
            target,
            name,
            args: None,
            pos,
        } => {
            let (root, mut path) = place_root(target)?;
            path.push((name.clone(), *pos));
            Some((root, path))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Checker, part 4: dot access, field reads, enum construction
// ---------------------------------------------------------------------------

impl<'a> FnChecker<'a> {
    fn check_dot_expr_mode(
        &mut self,
        target: &Expr,
        name: &str,
        args: Option<&[Expr]>,
        pos: Pos,
        borrow: bool,
        expected: Option<&Type>,
    ) -> Result<Type, Error> {
        // Check for an enum name first (`Color.Red`, `Shape.Circle(3.0)`). If a variable has the same name
        // prefer the variable for field or method access.
        if let Expr::Var(ename, _) = target {
            if self.lookup(ename).is_none() {
                if self.info.enums.contains_key(ename) {
                    return self.check_enum_construct(ename, name, args.unwrap_or(&[]), pos);
                }
                if ename == "Option" || ename == "Result" {
                    return self.check_builtin_option_result_ctor(
                        ename,
                        name,
                        args.unwrap_or(&[]),
                        pos,
                        expected,
                    );
                }
            }
        }
        match args {
            Some(a) => self.check_method_call(target, name, a, pos),
            None => self.check_field_read(target, name, pos, !borrow),
        }
    }

    fn check_builtin_option_result_ctor(
        &mut self,
        ename: &str,
        vname: &str,
        _args: &[Expr],
        pos: Pos,
        expected: Option<&Type>,
    ) -> Result<Type, Error> {
        // The generics pass normally rewrites `Option.Some(x)`, `Option.None`,
        // `Result.Ok(x)` and `Result.Err(x)` to a concrete instantiated enum.
        // Anything still unresolved here has no usable type context; report an
        // actionable error instead of letting code generation fail later.
        let Some(Type::Named(expected_name)) = expected else {
            return Err(Error::at(
                format!(
                    "Cannot infer the concrete type of `{}.{}` here; add a type annotation (for example `let x: Option[Int] = ...` or a function return type)",
                    ename, vname
                ),
                pos,
            ));
        };
        let expected_name = expected_name.clone();
        let Some(def) = self.info.enums.get(&expected_name) else {
            return Err(Error::at(
                format!(
                    "`{}.{}` requires an `{}` expected type; add a type annotation",
                    ename, vname, ename
                ),
                pos,
            ));
        };
        let matches = match ename {
            "Option" => {
                def.variants.iter().any(|v| v.0 == "Some")
                    && def.variants.iter().any(|v| v.0 == "None")
            }
            "Result" => {
                def.variants.iter().any(|v| v.0 == "Ok")
                    && def.variants.iter().any(|v| v.0 == "Err")
            }
            _ => false,
        };
        if !matches {
            return Err(Error::at(
                format!(
                    "`{}.{}` cannot be used where `{}` is expected; add a matching `{}` type annotation",
                    ename, vname, expected_name, ename
                ),
                pos,
            ));
        }
        Err(Error::at(
            format!(
                "Cannot resolve `{}.{}` to a concrete type here; write the explicit constructor type (for example `Option[Int].Some(...)` or `Result[Int, Str].Ok(...)`)",
                ename, vname
            ),
            pos,
        ))
    }

    fn check_enum_construct(
        &mut self,
        ename: &str,
        vname: &str,
        args: &[Expr],
        pos: Pos,
    ) -> Result<Type, Error> {
        let def = self.info.enums[ename].clone();
        let Some(&vidx) = def.variant_index.get(vname) else {
            let names: Vec<&str> = def.variants.iter().map(|(n, _)| n.as_str()).collect();
            return Err(Error::at(
                format!(
                    "Enum `{}` has no variant `{}` (variants: {})",
                    ename,
                    vname,
                    names.join(", ")
                ),
                pos,
            ));
        };
        let field_tys = &def.variants[vidx].1;
        if args.len() != field_tys.len() {
            let msg = if field_tys.is_empty() {
                format!(
                    "`{}.{}` is a fieldless variant; write `{}.{}` without parentheses",
                    ename, vname, ename, vname
                )
            } else {
                format!(
                    "Variant `{}.{}` expects {} values, got {}",
                    ename,
                    vname,
                    field_tys.len(),
                    args.len()
                )
            };
            return Err(Error::at(msg, pos));
        }
        for (i, (a, ft)) in args.iter().zip(field_tys.iter()).enumerate() {
            let at = self.check_expr(a, Some(ft))?;
            if &at != ft {
                return Err(Error::at(
                    format!(
                        "Variant `{0}.{1}` field {2} expects `{3}`, got `{4}`",
                        ename,
                        vname,
                        i + 1,
                        ft,
                        at
                    ),
                    a.pos(),
                ));
            }
        }
        Ok(Type::Named(ename.to_string()))
    }

    /// Field read. If `move_out` is true (normal expression context), owned fields
    /// are moved from the root variable. Otherwise, only the type is checked.
    fn check_field_read(
        &mut self,
        target: &Expr,
        field: &str,
        pos: Pos,
        move_out: bool,
    ) -> Result<Type, Error> {
        // Tuple field access: t.0
        if let Ok(idx) = field.parse::<usize>() {
            let t = self.check_borrow_expr(target, None)?;
            let base = self.info.deref(&t).clone();
            if let Type::Tuple(items) = base {
                if idx >= items.len() {
                    return Err(Error::at(
                        format!("Tuple has {} elements, no index `{}`", items.len(), idx),
                        pos,
                    ));
                }
                let fty = items[idx].clone();
                if move_out && self.info.is_move(&fty) {
                    return Err(Error::at(format!("Cannot move tuple element `{}` (`{}`) out of a tuple; bind it to a local first", idx, fty), pos));
                }
                return Ok(fty);
            }
            // not a tuple: fall through
        }
        let Some((root, path)) = place_root(target) else {
            // Read a field from a temporary value (e.g. `foo().x`)
            let t = self.check_expr(target, None)?;
            let base = self.info.deref(&t).clone();
            let Some(sname) = self.info.struct_of(&base) else {
                return Err(Error::at(
                    format!("`{}` is not a struct; it has no field `{}`", t, field),
                    pos,
                ));
            };
            let Some(fty) = self.info.field_type(&sname, field).cloned() else {
                return Err(Error::at(
                    format!("Struct `{}` has no field `{}`", sname, field),
                    pos,
                ));
            };
            if move_out && self.info.is_move(&fty) {
                return Err(Error::at(
                    format!(
                        "Cannot move field `{}` (`{}`) from a temporary value; assign it to a variable first",
                        field, fty
                    ),
                    pos,
                ));
            }
            return Ok(fty);
        };
        let Some(v) = self.lookup(&root) else {
            return Err(Error::at(
                format!("Undefined variable: `{}`", root),
                target.pos(),
            ));
        };
        let id = v.id;
        let vty = v.ty.clone();
        if v.moved {
            return Err(Error::at(
                format!(
                    "`{}` was moved (ownership transferred); its fields cannot be accessed",
                    root
                ),
                pos,
            ));
        }
        self.check_not_mut_borrowed(id, &root, pos, "alan okuma")?;
        let (mut cur_ty, borrowed_base) = match &vty {
            Type::Ref(inner) | Type::RefMut(inner) => ((**inner).clone(), true),
            other => (other.clone(), false),
        };
        let mut display = root.clone();
        for (fname, fpos) in &path {
            let Some(sname) = self.info.struct_of(&cur_ty) else {
                return Err(Error::at(
                    format!("`{}` is not a struct; it has no field `{}`", display, fname),
                    *fpos,
                ));
            };
            let Some(fty) = self.info.field_type(&sname, fname).cloned() else {
                return Err(Error::at(
                    format!("Struct `{}` has no field `{}`", sname, fname),
                    *fpos,
                ));
            };
            display = format!("{}.{}", display, fname);
            cur_ty = fty;
        }
        let Some(sname) = self.info.struct_of(&cur_ty) else {
            return Err(Error::at(
                format!("`{}` is not a struct; it has no field `{}`", display, field),
                pos,
            ));
        };
        let Some(fty) = self.info.field_type(&sname, field).cloned() else {
            return Err(Error::at(
                format!("Struct `{}` has no field `{}`", sname, field),
                pos,
            ));
        };
        let root_field = if path.is_empty() {
            field.to_string()
        } else {
            path[0].0.clone()
        };
        let root_field_moved = self
            .lookup(&root)
            .map(|v| v.moved_fields.contains(&root_field))
            .unwrap_or(false);
        if root_field_moved {
            return Err(Error::at(
                format!(
                    "`{}.{}` was already moved and cannot be used again",
                    root, root_field
                ),
                pos,
            ));
        }
        if move_out && self.info.is_move(&fty) {
            if borrowed_base {
                return Err(Error::at(
                    format!(
                        "`{}.{}` belongs to a borrowed struct; field `{}` cannot be moved out",
                        display, field, fty
                    ),
                    pos,
                ));
            }
            self.check_not_borrowed(id, &root, pos, "alan tasima")?;
            self.check_no_loop_borrow(id, &root, pos, "alan tasima")?;
            let v = self.lookup_mut(&root).unwrap();
            v.moved_fields.insert(root_field);
        }
        Ok(fty)
    }
}

// ---------------------------------------------------------------------------
// Checker, part 5: calls and borrowed arguments
// ---------------------------------------------------------------------------

impl<'a> FnChecker<'a> {
    fn check_call(&mut self, name: &str, args: &[Expr], pos: Pos) -> Result<Type, Error> {
        if is_builtin(name) {
            return self.check_builtin(name, args, pos);
        }
        let Some(sig) = self.info.sigs.get(name).cloned() else {
            return Err(Error::at(format!("Undefined function: `{}`", name), pos));
        };
        if sig.params.iter().any(|(p, _)| p == "self") {
            return Err(Error::at(
                format!("`{}` is a method; call it as `object.{}(...)`", name, name),
                pos,
            ));
        }
        if args.len() != sig.params.len() {
            return Err(Error::at(
                format!(
                    "Function `{}` expects {} arguments, got {}",
                    name,
                    sig.params.len(),
                    args.len()
                ),
                pos,
            ));
        }
        let mark = self.active_borrows.len();
        let res = self.check_call_args(name, &sig.params, args);
        self.active_borrows.truncate(mark);
        res?;
        Ok(sig.ret.clone())
    }

    fn check_method_call(
        &mut self,
        target: &Expr,
        method: &str,
        args: &[Expr],
        pos: Pos,
    ) -> Result<Type, Error> {
        let Expr::Var(vname, vpos) = target else {
            return Err(Error::at(
                "A method receiver must be a variable (e.g. `point.method(...)`)",
                target.pos(),
            ));
        };
        let Some(v) = self.lookup(vname) else {
            return Err(Error::at(format!("Undefined variable: `{}`", vname), *vpos));
        };
        let id = v.id;
        let vty = v.ty.clone();
        let mutable = v.mutable;
        if v.moved {
            return Err(Error::at(
                format!(
                    "`{}` was moved (ownership transferred); its method cannot be called",
                    vname
                ),
                pos,
            ));
        }
        if !v.moved_fields.is_empty() {
            return Err(Error::at(
                format!(
                    "`{}` was partially moved; its method cannot be called",
                    vname
                ),
                pos,
            ));
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Recv {
            Owned,
            RefMut,
            Ref,
        }
        let not_struct = |ty: &Type| -> Error {
            Error::at(
                format!(
                    "`{}` (type `{}`) is not a struct; it has no method `{}`",
                    vname, ty, method
                ),
                pos,
            )
        };
        let (sname, recv) = match &vty {
            Type::Named(s) if self.info.structs.contains_key(s) => (s.clone(), Recv::Owned),
            Type::RefMut(inner) => match &**inner {
                Type::Named(s) if self.info.structs.contains_key(s) => (s.clone(), Recv::RefMut),
                _ => return Err(not_struct(&vty)),
            },
            Type::Ref(inner) => match &**inner {
                Type::Named(s) if self.info.structs.contains_key(s) => (s.clone(), Recv::Ref),
                _ => return Err(not_struct(&vty)),
            },
            _ => return Err(not_struct(&vty)),
        };
        let Some(fn_name) = self
            .info
            .methods
            .get(&(sname.clone(), method.to_string()))
            .cloned()
        else {
            let mut avail: Vec<&str> = self
                .info
                .methods
                .keys()
                .filter(|(s, _)| s == &sname)
                .map(|(_, m)| m.as_str())
                .collect();
            avail.sort();
            let suffix = if avail.is_empty() {
                "This struct has no methods".to_string()
            } else {
                format!("mevcut metotlar: {}", avail.join(", "))
            };
            return Err(Error::at(
                format!("Struct `{}` has no method `{}` ({})", sname, method, suffix),
                pos,
            ));
        };
        let sig = self.info.sigs[&fn_name].clone();
        let want_mut = matches!(sig.params[0].1, Type::RefMut(_));
        if want_mut {
            if recv == Recv::Owned && !mutable {
                return Err(Error::at(
                    format!(
                        "`{}` is immutable: method `{}` requires `&mut self`; declare it with `let mut {} = ...`",
                        vname, method, vname
                    ),
                    pos,
                ));
            }
            if recv == Recv::Ref {
                return Err(Error::at(
                    format!(
                        "`{}` is a shared borrow (&); method `{}` requires `&mut self`",
                        vname, method
                    ),
                    pos,
                ));
            }
            self.check_no_loop_borrow(id, vname, pos, "`&mut self` metodu cagirma")?;
        }
        let mark = self.active_borrows.len();
        let kind = if want_mut {
            RefKind::Mut
        } else {
            RefKind::Shared
        };
        let res = (|| -> Result<Type, Error> {
            self.record_borrow(id, vname, kind, pos)?;
            let params = &sig.params[1..];
            if args.len() != params.len() {
                return Err(Error::at(
                    format!(
                        "Method `{}.{}` expects {} arguments (excluding the receiver), got {}",
                        sname,
                        method,
                        params.len(),
                        args.len()
                    ),
                    pos,
                ));
            }
            self.check_call_args(&format!("{}.{}", sname, method), params, args)?;
            Ok(sig.ret.clone())
        })();
        self.active_borrows.truncate(mark);
        res
    }

    fn check_call_args(
        &mut self,
        fname: &str,
        params: &[(String, Type)],
        args: &[Expr],
    ) -> Result<(), Error> {
        for (i, (arg, (pname, pty))) in args.iter().zip(params.iter()).enumerate() {
            match pty {
                Type::Ref(inner) => self.check_ref_arg(fname, i, pname, arg, inner, false)?,
                Type::RefMut(inner) => self.check_ref_arg(fname, i, pname, arg, inner, true)?,
                _ => self.check_value_arg(fname, i, pname, arg, pty)?,
            }
        }
        Ok(())
    }

    fn check_value_arg(
        &mut self,
        fname: &str,
        idx: usize,
        pname: &str,
        arg: &Expr,
        pty: &Type,
    ) -> Result<(), Error> {
        if let Expr::Ref { pos, .. } = arg {
            return Err(Error::at(
                format!(
                    "`&` / `&mut` can only be used for reference parameters; parameter `{}` of `{}` expects `{}`",
                    fname, pname, pty
                ),
                *pos,
            ));
        }
        let at = self.check_expr(arg, Some(pty))?;
        if &at != pty {
            return Err(Error::at(
                format!(
                    "Function `{}` argument {} (parameter `{}`) expects `{}`, got `{}`",
                    fname,
                    idx + 1,
                    pname,
                    pty,
                    at
                ),
                arg.pos(),
            ));
        }
        Ok(())
    }

    fn ref_mismatch(
        &self,
        fname: &str,
        arg_no: usize,
        pname: &str,
        want: &str,
        aty: &Type,
        pos: Pos,
    ) -> Error {
        Error::at(
            format!(
                "Function `{}` argument {} (parameter `{}`) expects `{}`, got `{}`",
                fname, arg_no, pname, want, aty
            ),
            pos,
        )
    }

    fn check_ref_arg(
        &mut self,
        fname: &str,
        idx: usize,
        pname: &str,
        arg: &Expr,
        inner: &Type,
        want_mut: bool,
    ) -> Result<(), Error> {
        let want = if want_mut {
            format!("&mut {}", inner)
        } else {
            format!("&{}", inner)
        };
        let arg_no = idx + 1;
        if let Expr::Ref {
            mutable: arg_mut,
            target,
            pos: rpos,
        } = arg
        {
            if *arg_mut != want_mut {
                let msg = if want_mut {
                    format!(
                        "Function `{}` argument {} (parameter `{}`) expects `{}`; use `&mut`",
                        fname, arg_no, pname, want
                    )
                } else {
                    format!(
                        "Function `{}` argument {} (parameter `{}`) expects `{}`; use `&` for a shared borrow",
                        fname, arg_no, pname, want
                    )
                };
                return Err(Error::at(msg, *rpos));
            }
            let Some((root, path)) = place_root(target) else {
                return Err(Error::at(
                    "`&` / `&mut` can only be applied to a variable or struct field (e.g. `&x`, `&mut point.items`)",
                    *rpos,
                ));
            };
            let Some(v) = self.lookup(&root) else {
                return Err(Error::at(
                    format!("Undefined variable: `{}`", root),
                    target.pos(),
                ));
            };
            let id = v.id;
            let vty = v.ty.clone();
            let mutable = v.mutable;
            if v.moved {
                return Err(Error::at(
                    format!("`{}` was moved and cannot be borrowed", root),
                    *rpos,
                ));
            }
            if vty.is_ref() {
                return Err(Error::at(
                    format!(
                        "`{}` is already a reference (`{}`); pass it directly as `{}` instead of adding `&` / `&mut`",
                        root, vty, root
                    ),
                    *rpos,
                ));
            }
            let partial_bad = if let Some((first, _)) = path.first() {
                self.lookup(&root)
                    .map(|v| v.moved_fields.contains(first))
                    .unwrap_or(false)
            } else {
                self.lookup(&root)
                    .map(|v| !v.moved_fields.is_empty())
                    .unwrap_or(false)
            };
            if partial_bad {
                return Err(Error::at(
                    format!("`{}` was partially moved and cannot be borrowed", root),
                    *rpos,
                ));
            }
            let mut cur = vty.clone();
            let mut display = root.clone();
            for (fname2, fpos2) in &path {
                let Some(sname) = self.info.struct_of(&cur) else {
                    return Err(Error::at(
                        format!(
                            "`{}` is not a struct; it has no field `{}`",
                            display, fname2
                        ),
                        *fpos2,
                    ));
                };
                let Some(fty) = self.info.field_type(&sname, fname2).cloned() else {
                    return Err(Error::at(
                        format!("Struct `{}` has no field `{}`", sname, fname2),
                        *fpos2,
                    ));
                };
                display = format!("{}.{}", display, fname2);
                cur = fty;
            }
            if &cur != inner {
                let got = if want_mut {
                    format!("&mut {}", cur)
                } else {
                    format!("&{}", cur)
                };
                return Err(Error::at(
                    format!(
                        "Function `{}` argument {} (parameter `{}`) expects `{}`, got `{}`",
                        fname, arg_no, pname, want, got
                    ),
                    *rpos,
                ));
            }
            if want_mut {
                let mut_ok = if path.is_empty() {
                    mutable
                } else {
                    match &vty {
                        Type::Named(s) if self.info.structs.contains_key(s) => mutable,
                        Type::RefMut(_) => true,
                        _ => false,
                    }
                };
                if !mut_ok {
                    let msg = if let Some((rf, _)) = path.first() {
                        if matches!(vty, Type::Ref(_)) {
                            format!(
                                "`{}` is a shared borrow (&); `{}.{}` cannot be passed as `&mut`",
                                root, root, rf
                            )
                        } else {
                            format!(
                                "`{0}` is immutable: use `let mut {3} = ...` to pass `{1}.{2}` as `&mut`",
                                root, root, rf, root
                            )
                        }
                    } else {
                        format!(
                            "`{}` must be mutable: use `let mut {} = ...` to pass `&mut`",
                            root, root
                        )
                    };
                    return Err(Error::at(msg, *rpos));
                }
                self.check_no_loop_borrow(id, &root, *rpos, "`&mut` verme")?;
            }
            let kind = if want_mut {
                RefKind::Mut
            } else {
                RefKind::Shared
            };
            self.record_borrow(id, &root, kind, *rpos)?;
            return Ok(());
        }
        // A reference variable of the same type can be passed through directly.
        let Expr::Var(name, vpos) = arg else {
            return Err(Error::at(
                format!(
                    "Function `{0}` argument {1} (parameter `{2}`) expects `{3}`; pass `&variable`, `&mut variable`, or a reference of the same type",
                    fname, arg_no, pname, want
                ),
                arg.pos(),
            ));
        };
        let Some(v) = self.lookup(name) else {
            return Err(Error::at(format!("Undefined variable: `{}`", name), *vpos));
        };
        let id = v.id;
        let aty = v.ty.clone();
        if v.moved {
            return Err(Error::at(
                format!("`{}` was moved and cannot be used", name),
                *vpos,
            ));
        }
        let kind = match (&aty, want_mut) {
            (Type::RefMut(inner_t), true) => {
                if inner_t.as_ref() != inner {
                    return Err(self.ref_mismatch(fname, arg_no, pname, &want, &aty, *vpos));
                }
                RefKind::Mut
            }
            (Type::RefMut(inner_t), false) => {
                if inner_t.as_ref() != inner {
                    return Err(self.ref_mismatch(fname, arg_no, pname, &want, &aty, *vpos));
                }
                RefKind::Shared
            }
            (Type::Ref(inner_t), false) => {
                if inner_t.as_ref() != inner {
                    return Err(self.ref_mismatch(fname, arg_no, pname, &want, &aty, *vpos));
                }
                RefKind::Shared
            }
            (Type::Ref(_), true) => {
                return Err(Error::at(
                    format!(
                        "`{0}` is a shared reference (`{1}`); it cannot be passed to parameter `{3}` expecting `&mut {2}`",
                        name, aty, inner, pname
                    ),
                    *vpos,
                ));
            }
            _ => return Err(self.ref_mismatch(fname, arg_no, pname, &want, &aty, *vpos)),
        };
        if kind == RefKind::Mut && self.loop_borrows.contains_key(&id) {
            return Err(Error::at(
                format!(
                    "`{}` is borrowed during the loop; it cannot be passed as `&mut`",
                    name
                ),
                *vpos,
            ));
        }
        self.record_borrow(id, name, kind, *vpos)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Checker, part 6: built-in functions
// ---------------------------------------------------------------------------

fn require_argc(name: &str, args: &[Expr], n: usize, pos: Pos) -> Result<(), Error> {
    if args.len() != n {
        Err(Error::at(
            format!(
                "Function `{}` expects {} arguments, got {}",
                name,
                n,
                args.len()
            ),
            pos,
        ))
    } else {
        Ok(())
    }
}

impl<'a> FnChecker<'a> {
    fn check_builtin(&mut self, name: &str, args: &[Expr], pos: Pos) -> Result<Type, Error> {
        match name {
            "print" | "println" => {
                for arg in args {
                    let t = self.check_borrow_expr(arg, None)?;
                    if !self.info.is_data(self.info.deref(&t)) {
                        return Err(Error::at(
                            format!("print cannot display this type: {}", t),
                            arg.pos(),
                        ));
                    }
                }
                Ok(Type::Unit)
            }
            "len" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&t).clone();
                match base {
                    Type::Str | Type::List(_) => Ok(Type::Int),
                    other => Err(Error::at(
                        format!("`len` requires Str or List, got `{}`", other),
                        args[0].pos(),
                    )),
                }
            }
            "str" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&t).clone();
                if !self.info.is_data(&base) {
                    return Err(Error::at(
                        format!("`str` cannot convert this type to text: `{}`", t),
                        args[0].pos(),
                    ));
                }
                Ok(Type::Str)
            }
            "push" => {
                require_argc(name, args, 2, pos)?;
                let elem = self.mutable_list_arg(&args[0], "push")?;
                let vt = self.check_expr(&args[1], Some(&elem))?;
                if vt != elem {
                    return Err(Error::at(
                        format!("`push` expects an element of type `{}`, got `{}`", elem, vt),
                        args[1].pos(),
                    ));
                }
                Ok(Type::Unit)
            }
            "pop" => {
                require_argc(name, args, 1, pos)?;
                self.mutable_list_arg(&args[0], "pop")
            }
            "list_insert" => {
                require_argc(name, args, 3, pos)?;
                let elem = self.mutable_list_arg(&args[0], "list_insert")?;
                let idx = self.check_expr(&args[1], Some(&Type::Int))?;
                if idx != Type::Int {
                    return Err(Error::at(
                        format!("`list_insert` expects an Int index, got `{}`", idx),
                        args[1].pos(),
                    ));
                }
                let vt = self.check_expr(&args[2], Some(&elem))?;
                if vt != elem {
                    return Err(Error::at(
                        format!(
                            "`list_insert` expects a value of type `{}`, got `{}`",
                            elem, vt
                        ),
                        args[2].pos(),
                    ));
                }
                Ok(Type::Unit)
            }
            "list_remove" => {
                require_argc(name, args, 2, pos)?;
                let elem = self.mutable_list_arg(&args[0], "list_remove")?;
                let idx = self.check_expr(&args[1], Some(&Type::Int))?;
                if idx != Type::Int {
                    return Err(Error::at(
                        format!("`list_remove` expects an Int index, got `{}`", idx),
                        args[1].pos(),
                    ));
                }
                Ok(elem)
            }
            "list_reverse" | "list_clear" => {
                require_argc(name, args, 1, pos)?;
                self.mutable_list_arg(&args[0], name)?;
                Ok(Type::Unit)
            }
            "list_extend" => {
                require_argc(name, args, 2, pos)?;
                let elem = self.mutable_list_arg(&args[0], "list_extend")?;
                let expected = Type::List(Box::new(elem.clone()));
                let other = self.check_borrow_expr(&args[1], Some(&expected))?;
                let base = self.info.deref(&other).clone();
                if base != expected {
                    return Err(Error::at(
                        format!(
                            "`list_extend` expects List[{}] as second argument, got `{}`",
                            elem, other
                        ),
                        args[1].pos(),
                    ));
                }
                Ok(Type::Unit)
            }
            "list_swap" => {
                require_argc(name, args, 3, pos)?;
                self.mutable_list_arg(&args[0], "list_swap")?;
                for arg in &args[1..] {
                    let t = self.check_expr(arg, Some(&Type::Int))?;
                    if t != Type::Int {
                        return Err(Error::at(
                            format!("`list_swap` expects Int indices, got `{}`", t),
                            arg.pos(),
                        ));
                    }
                }
                Ok(Type::Unit)
            }
            "list_slice" => {
                require_argc(name, args, 3, pos)?;
                let xs = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&xs).clone();
                let Type::List(elem) = base else {
                    return Err(Error::at(
                        format!(
                            "`list_slice` expects a List as first argument, got `{}`",
                            xs
                        ),
                        args[0].pos(),
                    ));
                };
                let a = self.check_expr(&args[1], Some(&Type::Int))?;
                let b = self.check_expr(&args[2], Some(&Type::Int))?;
                if a != Type::Int || b != Type::Int {
                    return Err(Error::at("`list_slice` expects (List, Int, Int)", pos));
                }
                Ok(Type::List(elem))
            }
            "list_contains" | "list_index_of" => {
                require_argc(name, args, 2, pos)?;
                let xs = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&xs).clone();
                let Type::List(elem) = base else {
                    return Err(Error::at(
                        format!("`{}` expects a List as first argument, got `{}`", name, xs),
                        args[0].pos(),
                    ));
                };
                let value = self.check_borrow_expr(&args[1], Some(&elem))?;
                let vbase = self.info.deref(&value).clone();
                if &vbase != elem.as_ref() {
                    return Err(Error::at(
                        format!(
                            "`{}` expects an element of type `{}`, got `{}`",
                            name, elem, value
                        ),
                        args[1].pos(),
                    ));
                }
                Ok(if name == "list_contains" {
                    Type::Bool
                } else {
                    Type::Int
                })
            }
            "clone" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_borrow_expr(&args[0], None)?;
                Ok(self.info.deref(&t).clone())
            }
            "box_new" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], None)?;
                if !self.info.is_data(&t) {
                    return Err(Error::at(
                        format!("`box_new` expects a data value, got `{}`", t),
                        args[0].pos(),
                    ));
                }
                Ok(Type::Boxed(Box::new(t)))
            }
            "unbox" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], None)?;
                match t {
                    Type::Boxed(inner) => Ok(*inner),
                    other => Err(Error::at(
                        format!("`unbox` expects Box[T], got `{}`", other),
                        args[0].pos(),
                    )),
                }
            }
            "map_new" => {
                require_argc(name, args, 0, pos)?;
                Err(Error::at(
                    "`map_new()` needs a type annotation, e.g. `let m: HashMap[Str, Int] = map_new()`".to_string(),
                    pos,
                ))
            }
            "map_put" => {
                require_argc(name, args, 3, pos)?;
                let (kty, vty) = self.check_map_target_mut(&args[0], "map_put")?;
                let kt = self.check_expr(&args[1], Some(&kty))?;
                if kt != kty {
                    return Err(Error::at(
                        format!("`map_put` key expects `{}`, got `{}`", kty, kt),
                        args[1].pos(),
                    ));
                }
                let vt = self.check_expr(&args[2], Some(&vty))?;
                if vt != vty {
                    return Err(Error::at(
                        format!("`map_put` value expects `{}`, got `{}`", vty, vt),
                        args[2].pos(),
                    ));
                }
                Ok(Type::Unit)
            }
            "map_get" => {
                require_argc(name, args, 2, pos)?;
                let mt = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&mt).clone();
                let Some((kty, vty)) = (match &base {
                    Type::Named(n) => ProgramInfo::map_args(n),
                    _ => None,
                }) else {
                    return Err(Error::at(
                        format!("`map_get` expects HashMap[K,V], got `{}`", mt),
                        args[0].pos(),
                    ));
                };
                let kt = self.check_expr(&args[1], Some(&kty))?;
                if kt != kty {
                    return Err(Error::at(
                        format!("`map_get` key expects `{}`, got `{}`", kty, kt),
                        args[1].pos(),
                    ));
                }
                Ok(vty)
            }
            "map_has" => {
                require_argc(name, args, 2, pos)?;
                let mt = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&mt).clone();
                let Some((kty, _)) = (match &base {
                    Type::Named(n) => ProgramInfo::map_args(n),
                    _ => None,
                }) else {
                    return Err(Error::at(
                        format!("`map_has` expects HashMap[K,V], got `{}`", mt),
                        args[0].pos(),
                    ));
                };
                let kt = self.check_expr(&args[1], Some(&kty))?;
                if kt != kty {
                    return Err(Error::at(
                        format!("`map_has` key expects `{}`, got `{}`", kty, kt),
                        args[1].pos(),
                    ));
                }
                Ok(Type::Bool)
            }
            "map_remove" => {
                require_argc(name, args, 2, pos)?;
                let (kty, _) = self.check_map_target_mut(&args[0], "map_remove")?;
                let kt = self.check_expr(&args[1], Some(&kty))?;
                if kt != kty {
                    return Err(Error::at(
                        format!("`map_remove` key expects `{}`, got `{}`", kty, kt),
                        args[1].pos(),
                    ));
                }
                Ok(Type::Unit)
            }
            "map_len" => {
                require_argc(name, args, 1, pos)?;
                let mt = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&mt).clone();
                let Some(_) = (match &base {
                    Type::Named(n) => ProgramInfo::map_args(n),
                    _ => None,
                }) else {
                    return Err(Error::at(
                        format!("`map_len` expects HashMap[K,V], got `{}`", mt),
                        args[0].pos(),
                    ));
                };
                Ok(Type::Int)
            }
            "map_keys" => {
                require_argc(name, args, 1, pos)?;
                let mt = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&mt).clone();
                let Some((kty, _)) = (match &base {
                    Type::Named(n) => ProgramInfo::map_args(n),
                    _ => None,
                }) else {
                    return Err(Error::at(
                        format!("`map_keys` expects HashMap[K,V], got `{}`", mt),
                        args[0].pos(),
                    ));
                };
                Ok(Type::List(Box::new(kty)))
            }
            "map_values" => {
                require_argc(name, args, 1, pos)?;
                let mt = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&mt).clone();
                let Some((_, vty)) = (match &base {
                    Type::Named(n) => ProgramInfo::map_args(n),
                    _ => None,
                }) else {
                    return Err(Error::at(
                        format!("`map_values` expects HashMap[K,V], got `{}`", mt),
                        args[0].pos(),
                    ));
                };
                Ok(Type::List(Box::new(vty)))
            }
            "map_clear" => {
                require_argc(name, args, 1, pos)?;
                self.check_map_target_mut(&args[0], "map_clear")?;
                Ok(Type::Unit)
            }
            "map_get_or" => {
                require_argc(name, args, 3, pos)?;
                let mt = self.check_borrow_expr(&args[0], None)?;
                let base = self.info.deref(&mt).clone();
                let Some((kty, vty)) = (match &base {
                    Type::Named(n) => ProgramInfo::map_args(n),
                    _ => None,
                }) else {
                    return Err(Error::at(
                        format!("`map_get_or` expects HashMap[K,V], got `{}`", mt),
                        args[0].pos(),
                    ));
                };
                let kt = self.check_expr(&args[1], Some(&kty))?;
                if kt != kty {
                    return Err(Error::at(
                        format!("`map_get_or` key expects `{}`, got `{}`", kty, kt),
                        args[1].pos(),
                    ));
                }
                let dt = self.check_expr(&args[2], Some(&vty))?;
                if dt != vty {
                    return Err(Error::at(
                        format!("`map_get_or` default expects `{}`, got `{}`", vty, dt),
                        args[2].pos(),
                    ));
                }
                Ok(vty)
            }
            "str_join" => {
                require_argc(name, args, 2, pos)?;
                let expected = Type::List(Box::new(Type::Str));
                let xs = self.check_borrow_expr(&args[0], Some(&expected))?;
                let base = self.info.deref(&xs).clone();
                if base != expected {
                    return Err(Error::at(
                        format!(
                            "`str_join` expects List[Str] as first argument, got `{}`",
                            xs
                        ),
                        args[0].pos(),
                    ));
                }
                let sep = self.check_borrow_expr(&args[1], Some(&Type::Str))?;
                let sepbase = self.info.deref(&sep).clone();
                if sepbase != Type::Str {
                    return Err(Error::at(
                        format!("`str_join` expects a Str separator, got `{}`", sep),
                        args[1].pos(),
                    ));
                }
                Ok(Type::Str)
            }
            "to_int" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], None)?;
                let t = self.info.deref(&t).clone();
                match t {
                    Type::Int | Type::Float | Type::Str => Ok(Type::Int),
                    other => Err(Error::at(
                        format!("`to_int` requires Int, Float, or Str, got `{}`", other),
                        args[0].pos(),
                    )),
                }
            }
            "to_float" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], None)?;
                let t = self.info.deref(&t).clone();
                match t {
                    Type::Int | Type::Float | Type::Str => Ok(Type::Float),
                    other => Err(Error::at(
                        format!("`to_float` requires Int, Float, or Str, got `{}`", other),
                        args[0].pos(),
                    )),
                }
            }
            "abs" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], None)?;
                let t = self.info.deref(&t).clone();
                match t {
                    Type::Int | Type::Float => Ok(t),
                    other => Err(Error::at(
                        format!("`abs` requires Int or Float, got `{}`", other),
                        args[0].pos(),
                    )),
                }
            }
            "sqrt" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], None)?;
                let t = self.info.deref(&t).clone();
                if t != Type::Float {
                    return Err(Error::at(
                        format!("`sqrt` expects Float, got `{}` (use `to_float` for Int)", t),
                        args[0].pos(),
                    ));
                }
                Ok(Type::Float)
            }
            "floor" | "ceil" | "round" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], None)?;
                let t = self.info.deref(&t).clone();
                if t != Type::Float {
                    return Err(Error::at(
                        format!("`{}` expects Float, got `{}`", name, t),
                        args[0].pos(),
                    ));
                }
                Ok(Type::Int)
            }
            "pow" => {
                require_argc(name, args, 2, pos)?;
                let a = self.check_expr(&args[0], Some(&Type::Float))?;
                let b = self.check_expr(&args[1], Some(&Type::Float))?;
                let a = self.info.deref(&a).clone();
                let b = self.info.deref(&b).clone();
                if a != Type::Float || b != Type::Float {
                    return Err(Error::at("`pow` expects (Float, Float)", pos));
                }
                Ok(Type::Float)
            }
            "min" | "max" => {
                require_argc(name, args, 2, pos)?;
                let a = self.check_expr(&args[0], None)?;
                let b = self.check_expr(&args[1], None)?;
                let a = self.info.deref(&a).clone();
                let b = self.info.deref(&b).clone();
                match (&a, &b) {
                    (Type::Int, Type::Int) => Ok(Type::Int),
                    (Type::Float, Type::Float) => Ok(Type::Float),
                    _ => Err(Error::at(
                        format!(
                            "`{}` expects (Int, Int) or (Float, Float), got ({}, {})",
                            name, a, b
                        ),
                        pos,
                    )),
                }
            }
            "relu" | "sigmoid" | "tanh" | "exp" | "ln" | "sin" | "cos" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], Some(&Type::Float))?;
                let t = self.info.deref(&t).clone();
                if t != Type::Float {
                    return Err(Error::at(
                        format!("`{}` expects Float, got `{}`", name, t),
                        args[0].pos(),
                    ));
                }
                Ok(Type::Float)
            }
            "dot" => {
                require_argc(name, args, 2, pos)?;
                let a = self.check_borrow_expr(&args[0], None)?;
                let b = self.check_borrow_expr(&args[1], None)?;
                let a = self.info.deref(&a).clone();
                let b = self.info.deref(&b).clone();
                if a != Type::List(Box::new(Type::Float)) || b != Type::List(Box::new(Type::Float))
                {
                    return Err(Error::at("`dot` expects (List[Float], List[Float])", pos));
                }
                Ok(Type::Float)
            }
            "argmax" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_borrow_expr(&args[0], None)?;
                let t = self.info.deref(&t).clone();
                if t != Type::List(Box::new(Type::Float)) {
                    return Err(Error::at("`argmax` expects List[Float]", args[0].pos()));
                }
                Ok(Type::Int)
            }
            "softmax" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_borrow_expr(&args[0], None)?;
                let t = self.info.deref(&t).clone();
                if t != Type::List(Box::new(Type::Float)) {
                    return Err(Error::at("`softmax` expects List[Float]", args[0].pos()));
                }
                Ok(Type::List(Box::new(Type::Float)))
            }
            "str_contains" | "str_starts_with" | "str_ends_with" => {
                require_argc(name, args, 2, pos)?;
                for arg in args {
                    let t = self.check_expr(arg, Some(&Type::Str))?;
                    if self.info.deref(&t).clone() != Type::Str {
                        return Err(Error::at(format!("`{}` expects Str", name), arg.pos()));
                    }
                }
                Ok(Type::Bool)
            }
            "str_replace" => {
                require_argc(name, args, 3, pos)?;
                for arg in args {
                    let t = self.check_expr(arg, Some(&Type::Str))?;
                    if self.info.deref(&t).clone() != Type::Str {
                        return Err(Error::at("`str_replace` expects Str arguments", arg.pos()));
                    }
                }
                Ok(Type::Str)
            }
            "str_trim" | "str_lower" | "str_upper" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], Some(&Type::Str))?;
                if self.info.deref(&t).clone() != Type::Str {
                    return Err(Error::at(format!("`{}` expects Str", name), args[0].pos()));
                }
                Ok(Type::Str)
            }
            "str_split" => {
                require_argc(name, args, 2, pos)?;
                for arg in args {
                    let t = self.check_expr(arg, Some(&Type::Str))?;
                    if self.info.deref(&t).clone() != Type::Str {
                        return Err(Error::at("`str_split` expects Str arguments", arg.pos()));
                    }
                }
                Ok(Type::List(Box::new(Type::Str)))
            }
            "str_slice" => {
                require_argc(name, args, 3, pos)?;
                let s = self.check_expr(&args[0], Some(&Type::Str))?;
                if self.info.deref(&s).clone() != Type::Str {
                    return Err(Error::at(
                        "`str_slice` expects Str as first argument",
                        args[0].pos(),
                    ));
                }
                let a = self.check_expr(&args[1], Some(&Type::Int))?;
                let b = self.check_expr(&args[2], Some(&Type::Int))?;
                if self.info.deref(&a).clone() != Type::Int
                    || self.info.deref(&b).clone() != Type::Int
                {
                    return Err(Error::at("`str_slice` expects (Str, Int, Int)", pos));
                }
                Ok(Type::Str)
            }
            "str_repeat" => {
                require_argc(name, args, 2, pos)?;
                let s = self.check_expr(&args[0], Some(&Type::Str))?;
                if self.info.deref(&s).clone() != Type::Str {
                    return Err(Error::at(
                        "`str_repeat` expects Str as first argument",
                        args[0].pos(),
                    ));
                }
                let n = self.check_expr(&args[1], Some(&Type::Int))?;
                if self.info.deref(&n).clone() != Type::Int {
                    return Err(Error::at(
                        "`str_repeat` expects an Int repeat count as second argument",
                        args[1].pos(),
                    ));
                }
                Ok(Type::Str)
            }
            "str_chars" => {
                require_argc(name, args, 1, pos)?;
                let s = self.check_expr(&args[0], Some(&Type::Str))?;
                if self.info.deref(&s).clone() != Type::Str {
                    return Err(Error::at("`str_chars` expects Str", args[0].pos()));
                }
                Ok(Type::List(Box::new(Type::Str)))
            }
            "panic" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], Some(&Type::Str))?;
                if t != Type::Str {
                    return Err(Error::at(
                        format!("`panic` expects Str, got `{}`", t),
                        args[0].pos(),
                    ));
                }
                Ok(Type::Unit)
            }
            "assert" => {
                require_argc(name, args, 1, pos)?;
                let t = self.check_expr(&args[0], Some(&Type::Bool))?;
                if t != Type::Bool {
                    return Err(Error::at("assert expects Bool", args[0].pos()));
                }
                Ok(Type::Unit)
            }
            "read_text" | "write_text" => {
                require_argc(name, args, if name == "read_text" { 1 } else { 2 }, pos)?;
                for arg in args {
                    if self.check_expr(arg, Some(&Type::Str))? != Type::Str {
                        return Err(Error::at("File operation expects Str", arg.pos()));
                    }
                }
                Ok(if name == "read_text" {
                    Type::Str
                } else {
                    Type::Unit
                })
            }
            "unix_ms" => {
                require_argc(name, args, 0, pos)?;
                Ok(Type::Int)
            }
            "http_get" => {
                require_argc(name, args, 1, pos)?;
                if self.check_expr(&args[0], Some(&Type::Str))? != Type::Str {
                    return Err(Error::at("http_get expects Str", args[0].pos()));
                }
                Ok(Type::Str)
            }
            "json_field" => {
                require_argc(name, args, 2, pos)?;
                for arg in args {
                    if self.check_expr(arg, Some(&Type::Str))? != Type::Str {
                        return Err(Error::at("json_field expects Str", arg.pos()));
                    }
                }
                Ok(Type::Str)
            }
            _ => Err(Error::at(
                format!("Unknown built-in function: `{}`", name),
                pos,
            )),
        }
    }

    /// `push`/`pop` accept `xs` (owned `mut` List), `p.items` (owned `mut` struct or
    /// `&mut Struct` parameter), `r` (`&mut List` parameter), or `&mut place`.
    fn mutable_list_arg(&mut self, arg: &Expr, bname: &str) -> Result<Type, Error> {
        let place = match arg {
            Expr::Ref {
                mutable,
                target,
                pos,
            } => {
                if !*mutable {
                    return Err(Error::at(
                        format!(
                            "`{}` requires a mutable list; use `&mut` instead of `&` or pass the list directly",
                            bname
                        ),
                        *pos,
                    ));
                }
                target.as_ref()
            }
            other => other,
        };
        let Some((root, path)) = place_root(place) else {
            return Err(Error::at(
                format!(
                    "The first argument to `{}` must be a list variable or struct field (e.g. `xs` or `point.items`)",
                    bname
                ),
                arg.pos(),
            ));
        };
        let epos = place.pos();
        let Some(v) = self.lookup(&root) else {
            return Err(Error::at(format!("Undefined variable: `{}`", root), epos));
        };
        let id = v.id;
        let vty = v.ty.clone();
        let mutable = v.mutable;
        if v.moved {
            return Err(Error::at(
                format!("`{}` was moved and cannot be used for `{}`", root, bname),
                epos,
            ));
        }
        self.check_no_loop_borrow(id, &root, epos, &format!("modifying with `{}`", bname))?;
        self.check_not_borrowed(id, &root, epos, &format!("modifying with `{}`", bname))?;
        let partial_bad = if let Some((first, _)) = path.first() {
            self.lookup(&root)
                .map(|v| v.moved_fields.contains(first))
                .unwrap_or(false)
        } else {
            self.lookup(&root)
                .map(|v| !v.moved_fields.is_empty())
                .unwrap_or(false)
        };
        if partial_bad {
            return Err(Error::at(
                format!(
                    "`{}` was partially moved and cannot be used with `{}`",
                    root, bname
                ),
                epos,
            ));
        }
        let (mut cur, owned_mut, shared_ref) = match &vty {
            Type::Ref(inner) => ((**inner).clone(), false, true),
            Type::RefMut(inner) => ((**inner).clone(), true, false),
            other => (other.clone(), mutable, false),
        };
        let mut display = root.clone();
        for (fname, fpos) in &path {
            let Some(sname) = self.info.struct_of(&cur) else {
                return Err(Error::at(
                    format!("`{}` is not a struct; it has no field `{}`", display, fname),
                    *fpos,
                ));
            };
            let Some(fty) = self.info.field_type(&sname, fname).cloned() else {
                return Err(Error::at(
                    format!("Struct `{}` has no field `{}`", sname, fname),
                    *fpos,
                ));
            };
            display = format!("{}.{}", display, fname);
            cur = fty;
        }
        let elem = match &cur {
            Type::List(e) => (**e).clone(),
            other => {
                return Err(Error::at(
                    format!(
                        "`{}` is not a list for `{}` (type `{}`); the first argument must be List",
                        display, bname, other
                    ),
                    epos,
                ))
            }
        };
        if shared_ref {
            return Err(Error::at(
                format!(
                    "`{}` is a shared borrow (&); cannot modify it with `{}`; a mutable reference (`&mut`) is required",
                    display, bname
                ),
                epos,
            ));
        }
        if !owned_mut {
            return Err(Error::at(
                format!(
                    "`{}` is immutable: use `let mut {} = ...` for `{}`",
                    root, bname, root
                ),
                epos,
            ));
        }
        Ok(elem)
    }

    fn check_map_target_mut(&mut self, arg: &Expr, bname: &str) -> Result<(Type, Type), Error> {
        let Some((root, path)) = place_root(arg) else {
            return Err(Error::at(
                format!("The first argument to `{}` must be a map variable", bname),
                arg.pos(),
            ));
        };
        let epos = arg.pos();
        let Some(v) = self.lookup(&root) else {
            return Err(Error::at(format!("Undefined variable: `{}`", root), epos));
        };
        let id = v.id;
        let vty = v.ty.clone();
        let mutable = v.mutable;
        if v.moved {
            return Err(Error::at(
                format!("`{}` was moved and cannot be used for `{}`", root, bname),
                epos,
            ));
        }
        self.check_no_loop_borrow(id, &root, epos, &format!("modifying with `{}`", bname))?;
        self.check_not_borrowed(id, &root, epos, &format!("modifying with `{}`", bname))?;
        let (cur, owned_mut, shared_ref) = match &vty {
            Type::Ref(inner) => ((**inner).clone(), false, true),
            Type::RefMut(inner) => ((**inner).clone(), true, false),
            other => (other.clone(), mutable, false),
        };
        if !path.is_empty() {
            return Err(Error::at(
                format!("`{}` field map mutation is not supported yet", bname),
                epos,
            ));
        }
        let base = self.info.deref(&cur).clone();
        let Some((k, vty2)) = (match &base {
            Type::Named(n) => ProgramInfo::map_args(n),
            _ => None,
        }) else {
            return Err(Error::at(
                format!("`{}` expects HashMap[K,V], got `{}`", bname, base),
                epos,
            ));
        };
        if shared_ref {
            return Err(Error::at(
                format!(
                    "`{}` is a shared borrow (&); cannot modify it with `{}`",
                    root, bname
                ),
                epos,
            ));
        }
        if !owned_mut {
            return Err(Error::at(
                format!(
                    "`{}` is immutable: use `let mut {} = ...` for `{}`",
                    root, root, bname
                ),
                epos,
            ));
        }
        Ok((k, vty2))
    }
}
