use crate::error::Pos;
use std::fmt;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int,
    Float,
    Bool,
    Str,
    Unit,
    List(Box<Type>),
    /// Heap-allocated owned box (used for recursive data).
    Boxed(Box<Type>),
    /// User-defined struct or enum name.
    Named(String),
    /// Tuple: (T1, T2, ...)
    Tuple(Vec<Type>),
    /// Function type: Fn(params) -> ret
    Func(Vec<Type>, Box<Type>),
    /// Shared borrow: &T (only used as a function parameter)
    Ref(Box<Type>),
    /// Mutable borrow: &mut T (only used as a function parameter)
    RefMut(Box<Type>),
}

impl Type {
    pub fn is_ref(&self) -> bool {
        matches!(self, Type::Ref(_) | Type::RefMut(_))
    }

    /// The underlying type of a reference, or the type itself for non-references.
    pub fn deref(&self) -> &Type {
        match self {
            Type::Ref(t) | Type::RefMut(t) => t,
            other => other,
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Int => write!(f, "Int"),
            Type::Float => write!(f, "Float"),
            Type::Bool => write!(f, "Bool"),
            Type::Str => write!(f, "Str"),
            Type::Unit => write!(f, "Unit"),
            Type::List(t) => write!(f, "List[{}]", t),
            Type::Boxed(t) => write!(f, "Box[{}]", t),
            Type::Named(n) => write!(f, "{}", n),
            Type::Tuple(items) => {
                let s = items
                    .iter()
                    .map(|t| t.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "({})", s)
            }
            Type::Func(params, ret) => {
                let s = params
                    .iter()
                    .map(|t| t.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "Fn({}) -> {}", s, ret)
            }
            Type::Ref(t) => write!(f, "&{}", t),
            Type::RefMut(t) => write!(f, "&mut {}", t),
        }
    }
}

// ---------------------------------------------------------------------------
// Program / function
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Program {
    pub fns: Vec<FnDecl>,
    pub structs: Vec<StructDecl>,
    pub enums: Vec<EnumDecl>,
    pub traits: Vec<TraitDecl>,
    pub impls: Vec<ImplDecl>,
    pub mods: Vec<(String, Pos)>,
    pub tests: Vec<(String, String, Pos)>,
}

#[derive(Debug, Clone)]
pub struct TraitDecl {
    pub name: String,
    pub methods: Vec<TraitMethod>,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct TraitMethod {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Type,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct ImplDecl {
    pub trait_name: Option<String>,
    pub target: String,
    pub methods: Vec<FnDecl>,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub fields: Vec<FieldDecl>,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub name: String,
    pub ty: Type,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: Vec<VariantDecl>,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct VariantDecl {
    pub name: String,
    pub fields: Vec<Type>,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct FnDecl {
    pub name: String,
    pub type_params: Vec<String>,
    pub external: Option<External>,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub body: Vec<Stmt>,
    pub pos: Pos,
}

#[derive(Debug, Clone)]
pub struct External {
    pub library: String,
    pub params: Vec<String>,
    pub ret: String,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    pub pos: Pos,
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::Eq => "==",
            BinOp::NotEq => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Int(i64, Pos),
    Float(f64, Pos),
    Bool(bool, Pos),
    Str(String, Pos),
    Var(String, Pos),
    List(Vec<Expr>, Pos),
    Unary {
        op: UnOp,
        expr: Box<Expr>,
        pos: Pos,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
        pos: Pos,
    },
    Call {
        name: String,
        args: Vec<Expr>,
        pos: Pos,
    },
    Index {
        target: Box<Expr>,
        index: Box<Expr>,
        pos: Pos,
    },
    /// expr? propagate None/Err
    Try {
        expr: Box<Expr>,
        pos: Pos,
    },

    /// `target.field`, `target.method(args)`, `Enum.Variant(args)`, or `Enum.Variant`
    Dot {
        target: Box<Expr>,
        name: String,
        args: Option<Vec<Expr>>,
        pos: Pos,
    },
    /// `Point { x: 1, y: 2 }`
    StructLit {
        name: String,
        fields: Vec<(String, Expr, Pos)>,
        pos: Pos,
    },
    /// &x or &mut x. Meaningful only as a call argument.
    Ref {
        mutable: bool,
        target: Box<Expr>,
        pos: Pos,
    },
    /// Tuple literal: (a, b)
    TupleLit {
        items: Vec<Expr>,
        pos: Pos,
    },
    /// no-capture lambda: |x: Int| -> Int { ... }
    Lambda {
        params: Vec<Param>,
        ret: Option<Type>,
        body: Vec<Stmt>,
        pos: Pos,
    },
}

impl Expr {
    pub fn pos(&self) -> Pos {
        match self {
            Expr::Int(_, p)
            | Expr::Float(_, p)
            | Expr::Bool(_, p)
            | Expr::Str(_, p)
            | Expr::Var(_, p)
            | Expr::List(_, p)
            | Expr::Call { pos: p, .. }
            | Expr::Dot { pos: p, .. }
            | Expr::StructLit { pos: p, .. }
            | Expr::Index { pos: p, .. }
            | Expr::Try { pos: p, .. }
            | Expr::TupleLit { pos: p, .. }
            | Expr::Lambda { pos: p, .. } => *p,
            Expr::Unary { pos, .. } | Expr::Binary { pos, .. } | Expr::Ref { pos, .. } => *pos,
        }
    }
}

// ---------------------------------------------------------------------------
// Statements
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

#[derive(Debug, Clone)]
pub enum LValue {
    Var {
        name: String,
    },
    Index {
        name: String,
        index: Expr,
    },
    /// `p.x = ...` or nested `b.a.x = ...`
    Field {
        name: String,
        fields: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum PatternLit {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Wildcard,
    /// Binds the whole scrutinee to a local variable (`x:`).
    Binding(String, Pos),
    /// Matches a scalar literal (`0:`, `"ok":`, `true:`).
    Literal(PatternLit, Pos),
    Variant {
        enum_name: String,
        variant: String,
        bindings: Vec<String>,
        pos: Pos,
    },
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum Stmt {
    Let {
        name: String,
        ty: Option<Type>,
        mutable: bool,
        init: Expr,
        pos: Pos,
    },
    Assign {
        target: LValue,
        op: AssignOp,
        value: Expr,
        pos: Pos,
    },
    Expr(Expr),
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        elifs: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
        pos: Pos,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
        pos: Pos,
    },
    For {
        var: String,
        start: Expr,
        end: Expr,
        body: Vec<Stmt>,
        pos: Pos,
    },
    /// `for x in xs:` iterates over list elements by copying them.
    ForIn {
        var: String,
        iter: Expr,
        body: Vec<Stmt>,
        pos: Pos,
    },
    Match {
        scrutinee: Expr,
        arms: Vec<MatchArm>,
        pos: Pos,
    },
    Return {
        value: Option<Expr>,
        pos: Pos,
    },
    Break {
        pos: Pos,
    },
    Continue {
        pos: Pos,
    },
    Pass {
        pos: Pos,
    },
}
