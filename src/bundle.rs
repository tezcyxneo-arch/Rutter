//! Self-contained executable bundles.
//!
//! A built Rutter executable is the current Rutter VM binary with serialized
//! bytecode appended after a small footer. No external compiler is invoked.
use crate::ast::{BinOp, External};
use crate::compile::{Builtin, ChainStep, Chunk, Compiled, Const, LoopBodyOp, Op};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"RTRBNDL1";
const FOOTER_LEN: u64 = 16;

struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }
    fn u8(&mut self, v: u8) {
        self.bytes.push(v);
    }
    fn u64(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }
    fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }
    fn str(&mut self, v: &str) {
        self.usize(v.len());
        self.bytes.extend_from_slice(v.as_bytes());
    }
    fn write_const(&mut self, c: Const) {
        match c {
            Const::Int(v) => {
                self.u8(0);
                self.i64(v);
            }
            Const::Float(v) => {
                self.u8(1);
                self.f64(v);
            }
        }
    }
    fn write_binop(&mut self, op: BinOp) {
        self.u8(match op {
            BinOp::Add => 0,
            BinOp::Sub => 1,
            BinOp::Mul => 2,
            BinOp::Div => 3,
            BinOp::Mod => 4,
            BinOp::Eq => 5,
            BinOp::NotEq => 6,
            BinOp::Lt => 7,
            BinOp::Le => 8,
            BinOp::Gt => 9,
            BinOp::Ge => 10,
            BinOp::And => 11,
            BinOp::Or => 12,
            BinOp::BitAnd => 13,
            BinOp::BitOr => 14,
            BinOp::BitXor => 15,
            BinOp::Shl => 16,
            BinOp::Shr => 17,
        });
    }
    fn write_builtin(&mut self, b: Builtin) {
        self.u8(match b {
            Builtin::Assert => 0,
            Builtin::ReadText => 1,
            Builtin::WriteText => 2,
            Builtin::UnixMs => 3,
            Builtin::JsonField => 4,
            Builtin::HttpGet => 5,
            Builtin::Print => 6,
            Builtin::Len => 7,
            Builtin::Push => 8,
            Builtin::Pop => 9,
            Builtin::ListInsert => 10,
            Builtin::ListRemove => 11,
            Builtin::ListReverse => 12,
            Builtin::ListClear => 13,
            Builtin::ListExtend => 14,
            Builtin::ListSlice => 15,
            Builtin::ListContains => 16,
            Builtin::ListIndexOf => 17,
            Builtin::ListSwap => 18,
            Builtin::StrJoin => 19,
            Builtin::CloneVal => 20,
            Builtin::BoxNew => 21,
            Builtin::Unbox => 22,
            Builtin::MapNew => 23,
            Builtin::MapPut => 24,
            Builtin::MapGet => 25,
            Builtin::MapHas => 26,
            Builtin::MapRemove => 27,
            Builtin::MapLen => 28,
            Builtin::MapKeys => 29,
            Builtin::MapValues => 30,
            Builtin::MapClear => 31,
            Builtin::MapGetOr => 32,
            Builtin::Str => 33,
            Builtin::ToInt => 34,
            Builtin::ToFloat => 35,
            Builtin::Abs => 36,
            Builtin::Sqrt => 37,
            Builtin::Exp => 62,
            Builtin::Ln => 63,
            Builtin::Sin => 64,
            Builtin::Cos => 65,
            Builtin::Floor => 38,
            Builtin::Ceil => 39,
            Builtin::Round => 40,
            Builtin::Pow => 41,
            Builtin::Min => 42,
            Builtin::Max => 43,
            Builtin::Relu => 44,
            Builtin::Sigmoid => 45,
            Builtin::Tanh => 46,
            Builtin::Dot => 47,
            Builtin::Argmax => 48,
            Builtin::Softmax => 49,
            Builtin::StrContains => 50,
            Builtin::StrStartsWith => 51,
            Builtin::StrEndsWith => 52,
            Builtin::StrReplace => 53,
            Builtin::StrTrim => 54,
            Builtin::StrSplit => 55,
            Builtin::StrLower => 56,
            Builtin::StrUpper => 57,
            Builtin::StrSlice => 58,
            Builtin::StrRepeat => 59,
            Builtin::StrChars => 60,
            Builtin::Panic => 61,
        });
    }
    fn write_chain(&mut self, steps: &[ChainStep]) {
        self.usize(steps.len());
        for step in steps {
            match step {
                ChainStep::Const(op, c) => {
                    self.u8(0);
                    self.write_binop(*op);
                    self.write_const(*c);
                }
                ChainStep::Local(op, slot) => {
                    self.u8(1);
                    self.write_binop(*op);
                    self.usize(*slot);
                }
            }
        }
    }
    fn write_loop_op(&mut self, op: &LoopBodyOp) {
        match op {
            LoopBodyOp::Chain(dst, steps) => {
                self.u8(0);
                self.usize(*dst);
                self.write_chain(steps);
            }
            LoopBodyOp::SetChain(dst, base, steps) => {
                self.u8(1);
                self.usize(*dst);
                self.usize(*base);
                self.write_chain(steps);
            }
            LoopBodyOp::Copy(dst, src) => {
                self.u8(2);
                self.usize(*dst);
                self.usize(*src);
            }
            LoopBodyOp::SetConst(dst, src, op, c) => {
                self.u8(3);
                self.usize(*dst);
                self.usize(*src);
                self.write_binop(*op);
                self.write_const(*c);
            }
            LoopBodyOp::SetLocal(dst, op, a, b) => {
                self.u8(4);
                self.usize(*dst);
                self.write_binop(*op);
                self.usize(*a);
                self.usize(*b);
            }
        }
    }
    fn write_op(&mut self, op: &Op) {
        match op {
            Op::ConstInt(v) => {
                self.u8(0);
                self.i64(*v);
            }
            Op::ConstFloat(v) => {
                self.u8(1);
                self.f64(*v);
            }
            Op::ConstBool(v) => {
                self.u8(2);
                self.bool(*v);
            }
            Op::ConstStr(v) => {
                self.u8(3);
                self.str(v);
            }
            Op::Unit => self.u8(4),
            Op::Load(slot) => {
                self.u8(5);
                self.usize(*slot);
            }
            Op::Store(slot) => {
                self.u8(6);
                self.usize(*slot);
            }
            Op::LocalAssignConst(slot, op, c) => {
                self.u8(7);
                self.usize(*slot);
                self.write_binop(*op);
                self.write_const(*c);
            }
            Op::LocalAssignLocal(slot, op, src) => {
                self.u8(8);
                self.usize(*slot);
                self.write_binop(*op);
                self.usize(*src);
            }
            Op::LocalSetConst(dst, src, op, c) => {
                self.u8(9);
                self.usize(*dst);
                self.usize(*src);
                self.write_binop(*op);
                self.write_const(*c);
            }
            Op::LocalSetLocal(dst, op, a, b) => {
                self.u8(10);
                self.usize(*dst);
                self.write_binop(*op);
                self.usize(*a);
                self.usize(*b);
            }
            Op::LocalCopy(dst, src) => {
                self.u8(11);
                self.usize(*dst);
                self.usize(*src);
            }
            Op::LocalChain(slot, steps) => {
                self.u8(12);
                self.usize(*slot);
                self.write_chain(steps);
            }
            Op::LocalSetChain(dst, src, steps) => {
                self.u8(13);
                self.usize(*dst);
                self.usize(*src);
                self.write_chain(steps);
            }
            Op::LocalConstOp(slot, op, c) => {
                self.u8(14);
                self.usize(*slot);
                self.write_binop(*op);
                self.write_const(*c);
            }
            Op::ConstOp(op, c) => {
                self.u8(15);
                self.write_binop(*op);
                self.write_const(*c);
            }
            Op::LocalLocalOp(a, op, b) => {
                self.u8(16);
                self.usize(*a);
                self.write_binop(*op);
                self.usize(*b);
            }
            Op::Pop => self.u8(17),
            Op::Dup => self.u8(18),
            Op::Add => self.u8(19),
            Op::Sub => self.u8(20),
            Op::Mul => self.u8(21),
            Op::Div => self.u8(22),
            Op::Mod => self.u8(23),
            Op::Neg => self.u8(24),
            Op::Not => self.u8(25),
            Op::Eq => self.u8(26),
            Op::NotEq => self.u8(27),
            Op::Lt => self.u8(28),
            Op::Le => self.u8(29),
            Op::Gt => self.u8(30),
            Op::Ge => self.u8(31),
            Op::BitAnd => self.u8(32),
            Op::BitOr => self.u8(33),
            Op::BitXor => self.u8(34),
            Op::Shl => self.u8(35),
            Op::Shr => self.u8(36),
            Op::Jump(target) => {
                self.u8(37);
                self.usize(*target);
            }
            Op::JumpIfFalse(target) => {
                self.u8(38);
                self.usize(*target);
            }
            Op::JumpIfTrue(target) => {
                self.u8(39);
                self.usize(*target);
            }
            Op::JumpIfCmpFalseLocal(a, op, b, target) => {
                self.u8(40);
                self.usize(*a);
                self.write_binop(*op);
                self.usize(*b);
                self.usize(*target);
            }
            Op::JumpIfCmpFalseConst(a, op, c, target) => {
                self.u8(41);
                self.usize(*a);
                self.write_binop(*op);
                self.write_const(*c);
                self.usize(*target);
            }
            Op::LocalCountedLoop(iv, end, body) => {
                self.u8(42);
                self.usize(*iv);
                self.usize(*end);
                self.usize(body.len());
                for op in body {
                    self.write_loop_op(op);
                }
            }
            Op::MakeList(n) => {
                self.u8(43);
                self.usize(*n);
            }
            Op::MakeTuple(n) => {
                self.u8(44);
                self.usize(*n);
            }
            Op::Index => self.u8(45),
            Op::SetIndex => self.u8(46),
            Op::MakeStruct(name, fields) => {
                self.u8(47);
                self.str(name);
                self.usize(fields.len());
                for f in fields {
                    self.str(f);
                }
            }
            Op::GetField(name) => {
                self.u8(48);
                self.str(name);
            }
            Op::SetField(name) => {
                self.u8(49);
                self.str(name);
            }
            Op::MakeVariant(en, var, n) => {
                self.u8(50);
                self.str(en);
                self.str(var);
                self.usize(*n);
            }
            Op::IsVariant(en, var) => {
                self.u8(51);
                self.str(en);
                self.str(var);
            }
            Op::VariantField(n) => {
                self.u8(52);
                self.usize(*n);
            }
            Op::CallMethod(argc, candidates) => {
                self.u8(53);
                self.usize(*argc);
                self.usize(candidates.len());
                for (name, idx) in candidates {
                    self.str(name);
                    self.usize(*idx);
                }
            }
            Op::Call(idx, argc) => {
                self.u8(54);
                self.usize(*idx);
                self.usize(*argc);
            }
            Op::CallIndirect(argc) => {
                self.u8(55);
                self.usize(*argc);
            }
            Op::ConstFunc(idx) => {
                self.u8(56);
                self.usize(*idx);
            }
            Op::CallBuiltin(b, argc) => {
                self.u8(57);
                self.write_builtin(*b);
                self.usize(*argc);
            }
            Op::Return => self.u8(58),
            Op::TryPropagate => self.u8(59),
        }
    }
    fn write_external(&mut self, ext: &External) {
        self.str(&ext.library);
        self.usize(ext.params.len());
        for p in &ext.params {
            self.str(p);
        }
        self.str(&ext.ret);
    }
    fn write_chunk(&mut self, chunk: &Chunk) {
        self.str(&chunk.name);
        self.usize(chunk.code.len());
        for op in &chunk.code {
            self.write_op(op);
        }
        self.usize(chunk.nlocals);
        self.usize(chunk.nparams);
        self.usize(chunk.param_refs.len());
        for r in &chunk.param_refs {
            self.bool(*r);
        }
        match &chunk.external {
            None => self.u8(0),
            Some(ext) => {
                self.u8(1);
                self.write_external(ext);
            }
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "Corrupt Rutter bundle".to_string())?;
        if end > self.bytes.len() {
            return Err("Corrupt Rutter bundle: unexpected end of data".into());
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64, String> {
        let b = self.take(8)?;
        Ok(i64::from_le_bytes(b.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_bits(self.u64()?))
    }
    fn bool(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }
    fn usize(&mut self) -> Result<usize, String> {
        usize::try_from(self.u64()?).map_err(|_| "Corrupt Rutter bundle: bad size".to_string())
    }
    fn str(&mut self) -> Result<String, String> {
        let n = self.usize()?;
        let bytes = self.take(n)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|_| "Corrupt Rutter bundle: invalid string".to_string())
    }
    fn read_const(&mut self) -> Result<Const, String> {
        match self.u8()? {
            0 => Ok(Const::Int(self.i64()?)),
            1 => Ok(Const::Float(self.f64()?)),
            _ => Err("Corrupt Rutter bundle: bad constant".into()),
        }
    }
    fn read_binop(&mut self) -> Result<BinOp, String> {
        Ok(match self.u8()? {
            0 => BinOp::Add,
            1 => BinOp::Sub,
            2 => BinOp::Mul,
            3 => BinOp::Div,
            4 => BinOp::Mod,
            5 => BinOp::Eq,
            6 => BinOp::NotEq,
            7 => BinOp::Lt,
            8 => BinOp::Le,
            9 => BinOp::Gt,
            10 => BinOp::Ge,
            11 => BinOp::And,
            12 => BinOp::Or,
            13 => BinOp::BitAnd,
            14 => BinOp::BitOr,
            15 => BinOp::BitXor,
            16 => BinOp::Shl,
            17 => BinOp::Shr,
            _ => return Err("Corrupt Rutter bundle: bad operator".into()),
        })
    }
    fn read_builtin(&mut self) -> Result<Builtin, String> {
        Ok(match self.u8()? {
            0 => Builtin::Assert,
            1 => Builtin::ReadText,
            2 => Builtin::WriteText,
            3 => Builtin::UnixMs,
            4 => Builtin::JsonField,
            5 => Builtin::HttpGet,
            6 => Builtin::Print,
            7 => Builtin::Len,
            8 => Builtin::Push,
            9 => Builtin::Pop,
            10 => Builtin::ListInsert,
            11 => Builtin::ListRemove,
            12 => Builtin::ListReverse,
            13 => Builtin::ListClear,
            14 => Builtin::ListExtend,
            15 => Builtin::ListSlice,
            16 => Builtin::ListContains,
            17 => Builtin::ListIndexOf,
            18 => Builtin::ListSwap,
            19 => Builtin::StrJoin,
            20 => Builtin::CloneVal,
            21 => Builtin::BoxNew,
            22 => Builtin::Unbox,
            23 => Builtin::MapNew,
            24 => Builtin::MapPut,
            25 => Builtin::MapGet,
            26 => Builtin::MapHas,
            27 => Builtin::MapRemove,
            28 => Builtin::MapLen,
            29 => Builtin::MapKeys,
            30 => Builtin::MapValues,
            31 => Builtin::MapClear,
            32 => Builtin::MapGetOr,
            33 => Builtin::Str,
            34 => Builtin::ToInt,
            35 => Builtin::ToFloat,
            36 => Builtin::Abs,
            37 => Builtin::Sqrt,
            62 => Builtin::Exp,
            63 => Builtin::Ln,
            64 => Builtin::Sin,
            65 => Builtin::Cos,
            38 => Builtin::Floor,
            39 => Builtin::Ceil,
            40 => Builtin::Round,
            41 => Builtin::Pow,
            42 => Builtin::Min,
            43 => Builtin::Max,
            44 => Builtin::Relu,
            45 => Builtin::Sigmoid,
            46 => Builtin::Tanh,
            47 => Builtin::Dot,
            48 => Builtin::Argmax,
            49 => Builtin::Softmax,
            50 => Builtin::StrContains,
            51 => Builtin::StrStartsWith,
            52 => Builtin::StrEndsWith,
            53 => Builtin::StrReplace,
            54 => Builtin::StrTrim,
            55 => Builtin::StrSplit,
            56 => Builtin::StrLower,
            57 => Builtin::StrUpper,
            58 => Builtin::StrSlice,
            59 => Builtin::StrRepeat,
            60 => Builtin::StrChars,
            61 => Builtin::Panic,
            _ => return Err("Corrupt Rutter bundle: bad builtin".into()),
        })
    }
    fn read_chain(&mut self) -> Result<Vec<ChainStep>, String> {
        let n = self.usize()?;
        let mut steps = Vec::with_capacity(n);
        for _ in 0..n {
            steps.push(match self.u8()? {
                0 => ChainStep::Const(self.read_binop()?, self.read_const()?),
                1 => ChainStep::Local(self.read_binop()?, self.usize()?),
                _ => return Err("Corrupt Rutter bundle: bad chain step".into()),
            });
        }
        Ok(steps)
    }
    fn read_loop_op(&mut self) -> Result<LoopBodyOp, String> {
        Ok(match self.u8()? {
            0 => LoopBodyOp::Chain(self.usize()?, self.read_chain()?),
            1 => {
                let dst = self.usize()?;
                let base = self.usize()?;
                LoopBodyOp::SetChain(dst, base, self.read_chain()?)
            }
            2 => LoopBodyOp::Copy(self.usize()?, self.usize()?),
            3 => {
                let dst = self.usize()?;
                let src = self.usize()?;
                let op = self.read_binop()?;
                let c = self.read_const()?;
                LoopBodyOp::SetConst(dst, src, op, c)
            }
            4 => {
                let dst = self.usize()?;
                let op = self.read_binop()?;
                let a = self.usize()?;
                let b = self.usize()?;
                LoopBodyOp::SetLocal(dst, op, a, b)
            }
            _ => return Err("Corrupt Rutter bundle: bad loop op".into()),
        })
    }
    fn read_op(&mut self) -> Result<Op, String> {
        Ok(match self.u8()? {
            0 => Op::ConstInt(self.i64()?),
            1 => Op::ConstFloat(self.f64()?),
            2 => Op::ConstBool(self.bool()?),
            3 => Op::ConstStr(self.str()?),
            4 => Op::Unit,
            5 => Op::Load(self.usize()?),
            6 => Op::Store(self.usize()?),
            7 => Op::LocalAssignConst(self.usize()?, self.read_binop()?, self.read_const()?),
            8 => Op::LocalAssignLocal(self.usize()?, self.read_binop()?, self.usize()?),
            9 => Op::LocalSetConst(
                self.usize()?,
                self.usize()?,
                self.read_binop()?,
                self.read_const()?,
            ),
            10 => Op::LocalSetLocal(
                self.usize()?,
                self.read_binop()?,
                self.usize()?,
                self.usize()?,
            ),
            11 => Op::LocalCopy(self.usize()?, self.usize()?),
            12 => Op::LocalChain(self.usize()?, self.read_chain()?),
            13 => {
                let dst = self.usize()?;
                let src = self.usize()?;
                Op::LocalSetChain(dst, src, self.read_chain()?)
            }
            14 => Op::LocalConstOp(self.usize()?, self.read_binop()?, self.read_const()?),
            15 => Op::ConstOp(self.read_binop()?, self.read_const()?),
            16 => Op::LocalLocalOp(self.usize()?, self.read_binop()?, self.usize()?),
            17 => Op::Pop,
            18 => Op::Dup,
            19 => Op::Add,
            20 => Op::Sub,
            21 => Op::Mul,
            22 => Op::Div,
            23 => Op::Mod,
            24 => Op::Neg,
            25 => Op::Not,
            26 => Op::Eq,
            27 => Op::NotEq,
            28 => Op::Lt,
            29 => Op::Le,
            30 => Op::Gt,
            31 => Op::Ge,
            32 => Op::BitAnd,
            33 => Op::BitOr,
            34 => Op::BitXor,
            35 => Op::Shl,
            36 => Op::Shr,
            37 => Op::Jump(self.usize()?),
            38 => Op::JumpIfFalse(self.usize()?),
            39 => Op::JumpIfTrue(self.usize()?),
            40 => Op::JumpIfCmpFalseLocal(
                self.usize()?,
                self.read_binop()?,
                self.usize()?,
                self.usize()?,
            ),
            41 => Op::JumpIfCmpFalseConst(
                self.usize()?,
                self.read_binop()?,
                self.read_const()?,
                self.usize()?,
            ),
            42 => {
                let iv = self.usize()?;
                let end = self.usize()?;
                let n = self.usize()?;
                let mut body = Vec::with_capacity(n);
                for _ in 0..n {
                    body.push(self.read_loop_op()?);
                }
                Op::LocalCountedLoop(iv, end, body)
            }
            43 => Op::MakeList(self.usize()?),
            44 => Op::MakeTuple(self.usize()?),
            45 => Op::Index,
            46 => Op::SetIndex,
            47 => {
                let name = self.str()?;
                let n = self.usize()?;
                let mut fields = Vec::with_capacity(n);
                for _ in 0..n {
                    fields.push(self.str()?);
                }
                Op::MakeStruct(name, fields)
            }
            48 => Op::GetField(self.str()?),
            49 => Op::SetField(self.str()?),
            50 => Op::MakeVariant(self.str()?, self.str()?, self.usize()?),
            51 => Op::IsVariant(self.str()?, self.str()?),
            52 => Op::VariantField(self.usize()?),
            53 => {
                let argc = self.usize()?;
                let n = self.usize()?;
                let mut candidates = Vec::with_capacity(n);
                for _ in 0..n {
                    candidates.push((self.str()?, self.usize()?));
                }
                Op::CallMethod(argc, candidates)
            }
            54 => Op::Call(self.usize()?, self.usize()?),
            55 => Op::CallIndirect(self.usize()?),
            56 => Op::ConstFunc(self.usize()?),
            57 => Op::CallBuiltin(self.read_builtin()?, self.usize()?),
            58 => Op::Return,
            59 => Op::TryPropagate,
            _ => return Err("Corrupt Rutter bundle: bad instruction".into()),
        })
    }
    fn read_external(&mut self) -> Result<External, String> {
        let library = self.str()?;
        let n = self.usize()?;
        let mut params = Vec::with_capacity(n);
        for _ in 0..n {
            params.push(self.str()?);
        }
        let ret = self.str()?;
        Ok(External {
            library,
            params,
            ret,
        })
    }
    fn read_chunk(&mut self) -> Result<Chunk, String> {
        let name = self.str()?;
        let n = self.usize()?;
        let mut code = Vec::with_capacity(n);
        for _ in 0..n {
            code.push(self.read_op()?);
        }
        let nlocals = self.usize()?;
        let nparams = self.usize()?;
        let rn = self.usize()?;
        let mut param_refs = Vec::with_capacity(rn);
        for _ in 0..rn {
            param_refs.push(self.bool()?);
        }
        let external = match self.u8()? {
            0 => None,
            1 => Some(self.read_external()?),
            _ => return Err("Corrupt Rutter bundle: bad external table".into()),
        };
        Ok(Chunk {
            name,
            code,
            nlocals,
            nparams,
            param_refs,
            external,
        })
    }
}

pub fn encode(compiled: &Compiled) -> Vec<u8> {
    let mut w = Writer::new();
    w.usize(compiled.chunks.len());
    for chunk in &compiled.chunks {
        w.write_chunk(chunk);
    }
    w.usize(compiled.main);
    w.bytes
}

pub fn decode(bytes: &[u8]) -> Result<Compiled, String> {
    let mut r = Reader::new(bytes);
    let n = r.usize()?;
    let mut chunks = Vec::with_capacity(n);
    for _ in 0..n {
        chunks.push(r.read_chunk()?);
    }
    let main = r.usize()?;
    if main >= chunks.len() {
        return Err("Corrupt Rutter bundle: bad entry point".into());
    }
    Ok(Compiled { chunks, main })
}

#[allow(dead_code)]
fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4 + bytes.len() / 57 + 1);
    for line in bytes.chunks(57) {
        for group in line.chunks(3) {
            let b0 = group[0] as u32;
            let b1 = *group.get(1).unwrap_or(&0) as u32;
            let b2 = *group.get(2).unwrap_or(&0) as u32;
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(if group.len() > 1 {
                TABLE[((n >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if group.len() > 2 {
                TABLE[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out.push('\n');
    }
    out
}

#[allow(dead_code)]
fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
    let mut hash = seed;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// macOS refuses to execute a Mach-O file whose code signature was displaced
/// by appended data. Emit a small self-extracting shell launcher instead: it
/// keeps the signed runtime and bytecode payload unchanged as extracted files.
#[cfg(target_os = "macos")]
fn write_macos_bundle(executable: &Path, payload: &[u8], output: &Path) -> Result<(), String> {
    let runtime = std::fs::read(executable)
        .map_err(|e| format!("Could not open current executable: {}", e))?;
    let runtime_hash = fnv1a(0xcbf29ce484222325, &runtime);
    let payload_hash = fnv1a(runtime_hash, payload);
    let id = format!("{:016x}{:016x}", runtime_hash, payload_hash);
    let runtime_b64 = base64_encode(&runtime);
    let payload_b64 = base64_encode(payload);
    let script = format!(
        "#!/bin/sh\n# RTRBNDL1\nset -eu\nCACHE=\"${{TMPDIR:-/tmp}}/rutter-bundle-{id}\"\nRUNTIME=\"$CACHE/runtime\"\nPAYLOAD=\"$CACHE/payload\"\nif [ ! -x \"$RUNTIME\" ] || [ ! -f \"$PAYLOAD\" ]; then\n  mkdir -p \"$CACHE\"\n  base64 -D > \"$RUNTIME.tmp.$$\" <<'RTR_RUNTIME_B64'\n{runtime_b64}RTR_RUNTIME_B64\n  chmod 755 \"$RUNTIME.tmp.$$\"\n  mv \"$RUNTIME.tmp.$$\" \"$RUNTIME\"\n  base64 -D > \"$PAYLOAD.tmp.$$\" <<'RTR_PAYLOAD_B64'\n{payload_b64}RTR_PAYLOAD_B64\n  mv \"$PAYLOAD.tmp.$$\" \"$PAYLOAD\"\nfi\nRUTTER_BUNDLE_PAYLOAD=\"$PAYLOAD\" exec \"$RUNTIME\" \"$@\"\n"
    );
    let mut out = File::create(output)
        .map_err(|e| format!("Could not create {}: {}", output.display(), e))?;
    out.write_all(script.as_bytes())
        .map_err(|e| format!("Could not write {}: {}", output.display(), e))?;
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// Writes the current Rutter executable with the compiled program appended.
pub fn write_executable(
    executable: &Path,
    compiled: &Compiled,
    output: &Path,
) -> Result<Vec<u8>, String> {
    let payload = encode(compiled);
    #[cfg(target_os = "macos")]
    write_macos_bundle(executable, &payload, output)?;
    #[cfg(not(target_os = "macos"))]
    {
        let mut exe = File::open(executable)
            .map_err(|e| format!("Could not open current executable: {}", e))?;
        let mut out = File::create(output)
            .map_err(|e| format!("Could not create {}: {}", output.display(), e))?;
        std::io::copy(&mut exe, &mut out)
            .map_err(|e| format!("Could not write {}: {}", output.display(), e))?;
        out.write_all(&payload)
            .map_err(|e| format!("Could not write {}: {}", output.display(), e))?;
        out.write_all(MAGIC)
            .and_then(|_| out.write_all(&(payload.len() as u64).to_le_bytes()))
            .map_err(|e| format!("Could not finish {}: {}", output.display(), e))?;
        out.flush().map_err(|e| e.to_string())?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(executable)
            .map(|m| m.permissions().mode())
            .unwrap_or(0o755);
        std::fs::set_permissions(output, std::fs::Permissions::from_mode(mode | 0o111))
            .map_err(|e| format!("Could not make {} executable: {}", output.display(), e))?;
    }
    Ok(payload)
}

/// Returns `Some` when the running executable contains an embedded program.
pub fn load_embedded() -> Option<Result<Compiled, String>> {
    if let Ok(path) = std::env::var("RUTTER_BUNDLE_PAYLOAD") {
        let bytes = std::fs::read(path).ok()?;
        return Some(decode(&bytes));
    }
    let exe = std::env::current_exe().ok()?;
    let mut file = File::open(exe).ok()?;
    let len = file.metadata().ok()?.len();
    if len < FOOTER_LEN + 8 {
        return None;
    }
    file.seek(SeekFrom::End(-(FOOTER_LEN as i64))).ok()?;
    let mut footer = [0u8; 16];
    file.read_exact(&mut footer).ok()?;
    if &footer[..8] != MAGIC {
        return None;
    }
    let payload_len = u64::from_le_bytes(footer[8..16].try_into().unwrap());
    if payload_len > len - FOOTER_LEN {
        return Some(Err("Corrupt Rutter bundle: invalid length".into()));
    }
    let start = len - FOOTER_LEN - payload_len;
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut payload = vec![0u8; payload_len as usize];
    file.read_exact(&mut payload).ok()?;
    Some(decode(&payload))
}
