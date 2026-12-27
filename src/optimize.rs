//! Bytecode peephole optimizer.
//!
//! Fuses common load/constant/operator/store sequences emitted by the
//! compiler into superinstructions, folds constant expressions, and drops
//! unreachable instructions. All rewrites are semantics-preserving: sequences
//! straddling a jump target are never fused, operations that would raise a
//! runtime error are left intact, and jump targets are remapped to the new
//! instruction stream.

use crate::ast::BinOp;
use crate::compile::{ChainStep, Const, LoopBodyOp, Op};

fn constant(op: &Op) -> Option<Const> {
    match op {
        Op::ConstInt(i) => Some(Const::Int(*i)),
        Op::ConstFloat(f) => Some(Const::Float(*f)),
        _ => None,
    }
}

fn binary(op: &Op) -> Option<BinOp> {
    match op {
        Op::Add => Some(BinOp::Add),
        Op::Sub => Some(BinOp::Sub),
        Op::Mul => Some(BinOp::Mul),
        Op::Div => Some(BinOp::Div),
        Op::Mod => Some(BinOp::Mod),
        Op::Eq => Some(BinOp::Eq),
        Op::NotEq => Some(BinOp::NotEq),
        Op::Lt => Some(BinOp::Lt),
        Op::Le => Some(BinOp::Le),
        Op::Gt => Some(BinOp::Gt),
        Op::Ge => Some(BinOp::Ge),
        _ => None,
    }
}

fn collect_targets(code: &[Op]) -> Vec<bool> {
    let mut target = vec![false; code.len() + 1];
    for op in code.iter() {
        let t = match op {
            Op::Jump(t) | Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => Some(*t),
            Op::JumpIfCmpFalseLocal(_, _, _, t) | Op::JumpIfCmpFalseConst(_, _, _, t) => Some(*t),
            _ => None,
        };
        if let Some(t) = t {
            if t <= code.len() {
                target[t] = true;
            }
        }
    }
    target
}

fn remap_jumps(out: &mut [Op], map: &[usize], old_len: usize) {
    for op in out.iter_mut() {
        match op {
            Op::Jump(t) | Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => {
                if *t <= old_len {
                    *t = map[*t];
                }
            }
            Op::JumpIfCmpFalseLocal(_, _, _, t) | Op::JumpIfCmpFalseConst(_, _, _, t) => {
                if *t <= old_len {
                    *t = map[*t];
                }
            }
            _ => (),
        }
    }
}

/// Rewrites `code` in place: superinstruction fusion, constant folding,
/// constant-branch folding, and unreachable-code elimination.
pub fn optimize(code: &mut Vec<Op>) {
    loop {
        let before = code.len();
        fuse_ops(code);
        fuse_chains(code);
        fuse_branch_ops(code);
        fuse_counted_loops(code);
        fold_constants(code);
        fold_branches(code);
        prune_unreachable(code);
        if code.len() == before {
            break;
        }
    }
}

fn fuse_ops(code: &mut Vec<Op>) {
    let old_len = code.len();
    if old_len < 2 {
        return;
    }

    // Jump targets index old instruction positions. Do not fuse across them.
    let target = collect_targets(code);
    let crosses_target =
        |start: usize, len: usize| -> bool { (1..len).any(|offset| target[start + offset]) };

    let old = std::mem::take(code);
    let mut out: Vec<Op> = Vec::with_capacity(old_len);
    let mut map = vec![0usize; old_len + 1];
    let mut i = 0;
    while i < old_len {
        let at = out.len();
        map[i] = at;

        let mut consumed = 0usize;
        let mut fused: Option<Op> = None;

        // locals[b] = locals[a] <op> k
        if i + 4 <= old_len && !crosses_target(i, 4) {
            if let (Op::Load(a), Some(k), Some(op), Op::Store(b)) = (
                &old[i],
                constant(&old[i + 1]),
                binary(&old[i + 2]),
                &old[i + 3],
            ) {
                fused = Some(if a == b {
                    Op::LocalAssignConst(*a, op, k)
                } else {
                    Op::LocalSetConst(*b, *a, op, k)
                });
                consumed = 4;
            }
        }
        // locals[c] = locals[a] <op> locals[b]
        if fused.is_none() && i + 4 <= old_len && !crosses_target(i, 4) {
            if let (Op::Load(a), Op::Load(b), Some(op), Op::Store(c)) =
                (&old[i], &old[i + 1], binary(&old[i + 2]), &old[i + 3])
            {
                fused = Some(if a == c {
                    Op::LocalAssignLocal(*a, op, *b)
                } else {
                    Op::LocalSetLocal(*c, op, *a, *b)
                });
                consumed = 4;
            }
        }
        // locals[a] <op> k
        if fused.is_none() && i + 3 <= old_len && !crosses_target(i, 3) {
            if let (Op::Load(a), Some(k), Some(op)) =
                (&old[i], constant(&old[i + 1]), binary(&old[i + 2]))
            {
                fused = Some(Op::LocalConstOp(*a, op, k));
                consumed = 3;
            }
        }
        // locals[a] <op> locals[b]
        if fused.is_none() && i + 3 <= old_len && !crosses_target(i, 3) {
            if let (Op::Load(a), Op::Load(b), Some(op)) =
                (&old[i], &old[i + 1], binary(&old[i + 2]))
            {
                fused = Some(Op::LocalLocalOp(*a, op, *b));
                consumed = 3;
            }
        }
        // <top> <op> k
        if fused.is_none() && i + 2 <= old_len && !crosses_target(i, 2) {
            if let (Some(k), Some(op)) = (constant(&old[i]), binary(&old[i + 1])) {
                fused = Some(Op::ConstOp(op, k));
                consumed = 2;
            }
        }
        // locals[dst] = locals[src]
        if fused.is_none() && i + 2 <= old_len && !crosses_target(i, 2) {
            if let (Op::Load(src), Op::Store(dst)) = (&old[i], &old[i + 1]) {
                fused = Some(Op::LocalCopy(*dst, *src));
                consumed = 2;
            }
        }

        match fused {
            Some(op) => {
                for j in 1..consumed {
                    map[i + j] = at;
                }
                out.push(op);
                i += consumed;
            }
            None => {
                out.push(old[i].clone());
                i += 1;
            }
        }
    }
    map[old_len] = out.len();

    remap_jumps(&mut out, &map, old_len);
    *code = out;
}

fn is_comparison(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
    )
}

/// Collapses a stack expression followed by a store into one local chain:
/// `LocalConstOp/LocalLocalOp, ConstOp*, Store(same slot)`.
fn fuse_chains(code: &mut Vec<Op>) {
    let old_len = code.len();
    if old_len < 3 {
        return;
    }
    let target = collect_targets(code);
    let crosses_target =
        |start: usize, len: usize| -> bool { (1..len).any(|offset| target[start + offset]) };
    let old = std::mem::take(code);
    let mut out = Vec::with_capacity(old_len);
    let mut map = vec![0usize; old_len + 1];
    let mut i = 0;
    while i < old_len {
        let at = out.len();
        map[i] = at;
        let mut fused = None;
        let first = match &old[i] {
            Op::LocalConstOp(slot, op, k) => Some((*slot, ChainStep::Const(*op, *k))),
            Op::LocalLocalOp(slot, op, src) => Some((*slot, ChainStep::Local(*op, *src))),
            _ => None,
        };
        if let Some((slot, first_step)) = first {
            let mut steps = vec![first_step];
            let mut j = i + 1;
            while j < old_len && !target[j] {
                if let Op::ConstOp(op, k) = &old[j] {
                    steps.push(ChainStep::Const(*op, *k));
                    j += 1;
                } else if j + 1 < old_len && !target[j + 1] {
                    if let (Op::Load(src), Some(op)) = (&old[j], binary(&old[j + 1])) {
                        steps.push(ChainStep::Local(op, *src));
                        j += 2;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            if steps.len() >= 2 && j < old_len && !target[j] {
                if let Op::Store(dst) = &old[j] {
                    let consumed = j - i + 1;
                    if !crosses_target(i, consumed) {
                        let op = if *dst == slot {
                            Op::LocalChain(slot, steps)
                        } else {
                            Op::LocalSetChain(*dst, slot, steps)
                        };
                        fused = Some((op, consumed));
                    }
                }
            }
        }
        if let Some((op, consumed)) = fused {
            for j in 1..consumed {
                map[i + j] = at;
            }
            out.push(op);
            i += consumed;
        } else {
            out.push(old[i].clone());
            i += 1;
        }
    }
    map[old_len] = out.len();
    remap_jumps(&mut out, &map, old_len);
    *code = out;
}

/// Fuses a fused local comparison followed by a false-branch jump.
fn fuse_branch_ops(code: &mut Vec<Op>) {
    let old_len = code.len();
    if old_len < 2 {
        return;
    }
    let target = collect_targets(code);
    let old = std::mem::take(code);
    let mut out = Vec::with_capacity(old_len);
    let mut map = vec![0usize; old_len + 1];
    let mut i = 0;
    while i < old_len {
        let at = out.len();
        map[i] = at;
        if i + 2 <= old_len && !target[i + 1] {
            if let Op::JumpIfFalse(jump) = &old[i + 1] {
                let jump = *jump;
                let fused = match &old[i] {
                    Op::LocalLocalOp(a, op, b) if is_comparison(*op) => {
                        Some(Op::JumpIfCmpFalseLocal(*a, *op, *b, jump))
                    }
                    Op::LocalConstOp(a, op, k) if is_comparison(*op) => {
                        Some(Op::JumpIfCmpFalseConst(*a, *op, *k, jump))
                    }
                    _ => None,
                };
                if let Some(op) = fused {
                    map[i + 1] = at;
                    out.push(op);
                    i += 2;
                    continue;
                }
            }
        }
        out.push(old[i].clone());
        i += 1;
    }
    map[old_len] = out.len();
    remap_jumps(&mut out, &map, old_len);
    *code = out;
}

/// Fuses canonical counted loops into one bytecode operation. The fused
/// operation preserves signed overflow checks and loop-body ordering.
fn fuse_counted_loops(code: &mut Vec<Op>) {
    let old_len = code.len();
    if old_len < 4 {
        return;
    }
    let target = collect_targets(code);
    let crosses_target =
        |start: usize, len: usize| -> bool { (1..len).any(|offset| target[start + offset]) };
    let old = std::mem::take(code);
    let mut out = Vec::with_capacity(old_len);
    let mut map = vec![0usize; old_len + 1];
    let mut i = 0;
    while i < old_len {
        let at = out.len();
        map[i] = at;
        let mut fused = None;
        if let Op::JumpIfCmpFalseLocal(iv, BinOp::Lt, end, exit) = old[i] {
            if i + 3 <= old_len {
                let mut j = i + 1;
                let mut body = Vec::new();
                while j < old_len && !target[j] {
                    match &old[j] {
                        Op::LocalChain(slot, steps) if *slot != iv && *slot != end => {
                            body.push(LoopBodyOp::Chain(*slot, steps.clone()));
                            j += 1;
                        }
                        Op::LocalSetChain(dst, base, steps) if *dst != iv && *dst != end => {
                            body.push(LoopBodyOp::SetChain(*dst, *base, steps.clone()));
                            j += 1;
                        }
                        Op::LocalAssignConst(slot, op, k) if *slot != iv && *slot != end => {
                            body.push(LoopBodyOp::Chain(*slot, vec![ChainStep::Const(*op, *k)]));
                            j += 1;
                        }
                        Op::LocalAssignLocal(slot, op, src) if *slot != iv && *slot != end => {
                            body.push(LoopBodyOp::Chain(*slot, vec![ChainStep::Local(*op, *src)]));
                            j += 1;
                        }
                        Op::LocalCopy(dst, src) if *dst != iv && *dst != end => {
                            body.push(LoopBodyOp::Copy(*dst, *src));
                            j += 1;
                        }
                        Op::LocalSetConst(dst, src, op, k) if *dst != iv && *dst != end => {
                            body.push(LoopBodyOp::SetConst(*dst, *src, *op, *k));
                            j += 1;
                        }
                        Op::LocalSetLocal(dst, op, a, b) if *dst != iv && *dst != end => {
                            body.push(LoopBodyOp::SetLocal(*dst, *op, *a, *b));
                            j += 1;
                        }
                        _ => break,
                    }
                }
                if j + 1 < old_len {
                    if let (Op::LocalAssignConst(slot, BinOp::Add, Const::Int(1)), Op::Jump(back)) =
                        (&old[j], &old[j + 1])
                    {
                        let consumed = j + 2 - i;
                        if *slot == iv
                            && *back == i
                            && exit == j + 2
                            && consumed <= old_len - i
                            && !crosses_target(i, consumed)
                        {
                            fused = Some((Op::LocalCountedLoop(iv, end, body), consumed));
                        }
                    }
                }
            }
        }
        if let Some((op, consumed)) = fused {
            for k in 1..consumed {
                map[i + k] = at;
            }
            out.push(op);
            i += consumed;
        } else {
            out.push(old[i].clone());
            i += 1;
        }
    }
    map[old_len] = out.len();
    remap_jumps(&mut out, &map, old_len);
    *code = out;
}

fn fold_int(a: i64, op: BinOp, k: Const) -> Option<Op> {
    let Const::Int(b) = k else {
        return None;
    };
    let value = match op {
        BinOp::Add => Op::ConstInt(a.checked_add(b)?),
        BinOp::Sub => Op::ConstInt(a.checked_sub(b)?),
        BinOp::Mul => Op::ConstInt(a.checked_mul(b)?),
        BinOp::Div => {
            if b == 0 {
                return None;
            }
            Op::ConstInt(a.checked_div(b)?)
        }
        BinOp::Mod => {
            if b == 0 {
                return None;
            }
            Op::ConstInt(a.checked_rem(b)?)
        }
        BinOp::Eq => Op::ConstBool(a == b),
        BinOp::NotEq => Op::ConstBool(a != b),
        BinOp::Lt => Op::ConstBool(a < b),
        BinOp::Le => Op::ConstBool(a <= b),
        BinOp::Gt => Op::ConstBool(a > b),
        BinOp::Ge => Op::ConstBool(a >= b),
        BinOp::BitAnd => Op::ConstInt(a & b),
        BinOp::BitOr => Op::ConstInt(a | b),
        BinOp::BitXor => Op::ConstInt(a ^ b),
        BinOp::Shl | BinOp::Shr => {
            if !(0..64).contains(&b) {
                return None;
            }
            let v = if op == BinOp::Shl {
                a.wrapping_shl(b as u32)
            } else {
                a.wrapping_shr(b as u32)
            };
            Op::ConstInt(v)
        }
        BinOp::And | BinOp::Or => return None,
    };
    Some(value)
}

fn fold_float(a: f64, op: BinOp, k: Const) -> Option<Op> {
    let Const::Float(b) = k else {
        return None;
    };
    let value = match op {
        BinOp::Add => Op::ConstFloat(a + b),
        BinOp::Sub => Op::ConstFloat(a - b),
        BinOp::Mul => Op::ConstFloat(a * b),
        BinOp::Div => {
            if b == 0.0 {
                return None;
            }
            Op::ConstFloat(a / b)
        }
        BinOp::Eq => Op::ConstBool(a == b),
        BinOp::NotEq => Op::ConstBool(a != b),
        BinOp::Lt => Op::ConstBool(a < b),
        BinOp::Le => Op::ConstBool(a <= b),
        BinOp::Gt => Op::ConstBool(a > b),
        BinOp::Ge => Op::ConstBool(a >= b),
        BinOp::Mod
        | BinOp::BitAnd
        | BinOp::BitOr
        | BinOp::BitXor
        | BinOp::Shl
        | BinOp::Shr
        | BinOp::And
        | BinOp::Or => return None,
    };
    Some(value)
}

fn fold_pair(left: &Op, right: &Op) -> Option<Op> {
    let Op::ConstOp(op, k) = right else {
        return None;
    };
    match left {
        Op::ConstInt(a) => fold_int(*a, *op, *k),
        Op::ConstFloat(a) => fold_float(*a, *op, *k),
        _ => None,
    }
}

/// Folds constant expressions such as `2 + 3`. Operations that would raise a
/// runtime error (overflow, division by zero) are left untouched so the error
/// is still produced at the same point during execution.
fn fold_constants(code: &mut Vec<Op>) {
    loop {
        if code.len() < 2 {
            return;
        }
        let old_len = code.len();
        let target = collect_targets(code);
        let mut out: Vec<Op> = Vec::with_capacity(old_len);
        let mut map = vec![0usize; old_len + 1];
        let mut changed = false;
        let mut i = 0;
        while i < old_len {
            let at = out.len();
            map[i] = at;
            if i + 2 <= old_len && !target[i + 1] {
                if let Some(folded) = fold_pair(&code[i], &code[i + 1]) {
                    map[i + 1] = at;
                    out.push(folded);
                    i += 2;
                    changed = true;
                    continue;
                }
            }
            out.push(code[i].clone());
            i += 1;
        }
        map[old_len] = out.len();
        remap_jumps(&mut out, &map, old_len);
        *code = out;
        if !changed {
            return;
        }
    }
}

/// Resolves jumps whose condition is a compile-time Bool constant.
fn fold_branches(code: &mut Vec<Op>) {
    let old_len = code.len();
    if old_len < 2 {
        return;
    }
    let target = collect_targets(code);
    let mut out: Vec<Op> = Vec::with_capacity(old_len);
    let mut map = vec![0usize; old_len + 1];
    let mut i = 0;
    while i < old_len {
        let at = out.len();
        map[i] = at;
        if i + 2 <= old_len && !target[i + 1] {
            if let Op::ConstBool(value) = code[i] {
                match code[i + 1] {
                    Op::JumpIfFalse(t) => {
                        map[i + 1] = at;
                        if !value {
                            out.push(Op::Jump(t));
                        }
                        i += 2;
                        continue;
                    }
                    Op::JumpIfTrue(t) => {
                        map[i + 1] = at;
                        if value {
                            out.push(Op::Jump(t));
                        }
                        i += 2;
                        continue;
                    }
                    _ => (),
                }
            }
        }
        out.push(code[i].clone());
        i += 1;
    }
    map[old_len] = out.len();
    remap_jumps(&mut out, &map, old_len);
    *code = out;
}

/// Drops instructions that cannot be reached from the entry of a function.
fn prune_unreachable(code: &mut Vec<Op>) {
    let old_len = code.len();
    if old_len == 0 {
        return;
    }
    let mut reachable = vec![false; old_len];
    let mut stack = vec![0usize];
    while let Some(i) = stack.pop() {
        if i >= old_len || reachable[i] {
            continue;
        }
        reachable[i] = true;
        match &code[i] {
            Op::Jump(t) => {
                if *t < old_len {
                    stack.push(*t);
                }
            }
            Op::Return => {}
            Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => {
                if *t < old_len {
                    stack.push(*t);
                }
                if i + 1 < old_len {
                    stack.push(i + 1);
                }
            }
            Op::JumpIfCmpFalseLocal(_, _, _, t) | Op::JumpIfCmpFalseConst(_, _, _, t) => {
                if *t < old_len {
                    stack.push(*t);
                }
                if i + 1 < old_len {
                    stack.push(i + 1);
                }
            }
            _ => {
                if i + 1 < old_len {
                    stack.push(i + 1);
                }
            }
        }
    }
    if reachable.iter().all(|&r| r) {
        return;
    }
    let mut map = vec![0usize; old_len + 1];
    let mut out = Vec::with_capacity(old_len);
    for (i, op) in code.iter().enumerate() {
        map[i] = out.len();
        if reachable[i] {
            out.push(op.clone());
        }
    }
    map[old_len] = out.len();
    remap_jumps(&mut out, &map, old_len);
    *code = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuses_common_sequences() {
        let mut code = vec![
            Op::Load(0),
            Op::ConstInt(1),
            Op::Add,
            Op::Store(0),
            Op::Load(0),
            Op::ConstInt(2),
            Op::Mul,
            Op::ConstInt(3),
            Op::Sub,
            Op::Load(0),
            Op::Load(1),
            Op::Lt,
            Op::Load(0),
            Op::Load(1),
            Op::Add,
            Op::Store(0),
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 5);
        assert!(matches!(
            code[0],
            Op::LocalAssignConst(0, BinOp::Add, Const::Int(1))
        ));
        assert!(matches!(
            code[1],
            Op::LocalConstOp(0, BinOp::Mul, Const::Int(2))
        ));
        assert!(matches!(code[2], Op::ConstOp(BinOp::Sub, Const::Int(3))));
        assert!(matches!(code[3], Op::LocalLocalOp(0, BinOp::Lt, 1)));
        assert!(matches!(code[4], Op::LocalAssignLocal(0, BinOp::Add, 1)));
    }

    #[test]
    fn does_not_fuse_across_jump_targets() {
        let mut code = vec![Op::Load(0), Op::ConstInt(1), Op::Add, Op::Jump(2)];
        optimize(&mut code);
        assert_eq!(code.len(), 4);
        assert!(matches!(code[0], Op::Load(0)));
        assert!(matches!(code[1], Op::ConstInt(1)));
        assert!(matches!(code[2], Op::Add));
        assert!(matches!(code[3], Op::Jump(2)));
    }

    #[test]
    fn jump_to_fused_start_stays_valid() {
        let mut code = vec![Op::Load(0), Op::ConstInt(1), Op::Add, Op::Jump(1)];
        optimize(&mut code);
        assert_eq!(code.len(), 3);
        assert!(matches!(code[0], Op::Load(0)));
        assert!(matches!(code[1], Op::ConstOp(BinOp::Add, Const::Int(1))));
        assert!(matches!(code[2], Op::Jump(1)));
    }

    #[test]
    fn remaps_jump_targets() {
        let mut code = vec![
            Op::Load(0),
            Op::ConstInt(1),
            Op::Add,
            Op::JumpIfFalse(4),
            Op::Unit,
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 3);
        assert!(matches!(
            code[0],
            Op::LocalConstOp(0, BinOp::Add, Const::Int(1))
        ));
        assert!(matches!(code[1], Op::JumpIfFalse(2)));
        assert!(matches!(code[2], Op::Unit));
    }

    #[test]
    fn folds_constant_expressions() {
        let mut code = vec![
            Op::ConstInt(2),
            Op::ConstInt(3),
            Op::Mul,
            Op::ConstInt(4),
            Op::Add,
            Op::Return,
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 2);
        assert!(matches!(code[0], Op::ConstInt(10)));
        assert!(matches!(code[1], Op::Return));
    }

    #[test]
    fn keeps_constant_errors_for_runtime() {
        let mut code = vec![Op::ConstInt(1), Op::ConstInt(0), Op::Div, Op::Return];
        optimize(&mut code);
        assert_eq!(code.len(), 3);
        assert!(matches!(code[1], Op::ConstOp(BinOp::Div, Const::Int(0))));

        let mut overflow = vec![Op::ConstInt(i64::MAX), Op::ConstInt(1), Op::Add, Op::Return];
        optimize(&mut overflow);
        assert_eq!(overflow.len(), 3);
        assert!(matches!(
            overflow[1],
            Op::ConstOp(BinOp::Add, Const::Int(1))
        ));
    }

    #[test]
    fn folds_constant_branches() {
        let mut taken = vec![
            Op::ConstInt(1),
            Op::ConstOp(BinOp::Eq, Const::Int(1)),
            Op::JumpIfFalse(3),
            Op::ConstInt(1),
            Op::Return,
        ];
        optimize(&mut taken);
        assert_eq!(taken.len(), 2);
        assert!(matches!(taken[0], Op::ConstInt(1)));
        assert!(matches!(taken[1], Op::Return));

        let mut not_taken = vec![
            Op::ConstBool(false),
            Op::JumpIfTrue(3),
            Op::ConstInt(2),
            Op::Return,
        ];
        optimize(&mut not_taken);
        assert_eq!(not_taken.len(), 2);
        assert!(matches!(not_taken[0], Op::ConstInt(2)));
        assert!(matches!(not_taken[1], Op::Return));

        let mut infinite = vec![
            Op::ConstBool(false),
            Op::JumpIfFalse(3),
            Op::ConstInt(2),
            Op::Return,
        ];
        optimize(&mut infinite);
        assert_eq!(infinite.len(), 2);
        assert!(matches!(infinite[0], Op::Jump(1)));
        assert!(matches!(infinite[1], Op::Return));
    }

    #[test]
    fn fuses_chain_and_counted_loop() {
        let mut code = vec![
            Op::JumpIfCmpFalseLocal(0, BinOp::Lt, 1, 10),
            Op::Load(2),
            Op::ConstInt(3),
            Op::Mul,
            Op::Store(2),
            Op::Load(0),
            Op::ConstInt(1),
            Op::Add,
            Op::Store(0),
            Op::Jump(0),
            Op::Load(2),
            Op::Return,
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 3);
        match &code[0] {
            Op::LocalCountedLoop(iv, end, body) => {
                assert_eq!((*iv, *end), (0, 1));
                assert_eq!(body.len(), 1);
                assert!(matches!(
                    &body[0],
                    LoopBodyOp::Chain(2, steps)
                        if steps.len() == 1
                            && steps[0] == ChainStep::Const(BinOp::Mul, Const::Int(3))
                ));
            }
            other => panic!("expected counted loop, got {:?}", other),
        }
        assert!(matches!(code[1], Op::Load(2)));
        assert!(matches!(code[2], Op::Return));
    }

    #[test]
    fn fuses_comparison_branch() {
        let mut code = vec![
            Op::Load(0),
            Op::Load(1),
            Op::Lt,
            Op::JumpIfFalse(4),
            Op::Unit,
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 2);
        assert!(matches!(
            code[0],
            Op::JumpIfCmpFalseLocal(0, BinOp::Lt, 1, 1)
        ));
        assert!(matches!(code[1], Op::Unit));
    }

    #[test]
    fn fuses_assignments_from_other_locals() {
        let mut code = vec![
            Op::Load(2),
            Op::ConstInt(4),
            Op::Add,
            Op::Store(0),
            Op::Load(2),
            Op::Load(3),
            Op::Sub,
            Op::Store(1),
            Op::Load(2),
            Op::Store(3),
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 3);
        assert!(matches!(
            code[0],
            Op::LocalSetConst(0, 2, BinOp::Add, Const::Int(4))
        ));
        assert!(matches!(code[1], Op::LocalSetLocal(1, BinOp::Sub, 2, 3)));
        assert!(matches!(code[2], Op::LocalCopy(3, 2)));
    }

    #[test]
    fn fuses_chains_with_local_operands_and_other_targets() {
        let mut same = vec![
            Op::LocalConstOp(1, BinOp::Mul, Const::Int(3)),
            Op::Load(0),
            Op::Add,
            Op::ConstOp(BinOp::Mod, Const::Int(7)),
            Op::Store(1),
        ];
        optimize(&mut same);
        assert_eq!(same.len(), 1);
        match &same[0] {
            Op::LocalChain(1, steps) => {
                assert_eq!(
                    steps,
                    &vec![
                        ChainStep::Const(BinOp::Mul, Const::Int(3)),
                        ChainStep::Local(BinOp::Add, 0),
                        ChainStep::Const(BinOp::Mod, Const::Int(7)),
                    ]
                );
            }
            other => panic!("expected chain, got {:?}", other),
        }

        let mut other = vec![
            Op::LocalConstOp(0, BinOp::Mul, Const::Int(3)),
            Op::Load(1),
            Op::Add,
            Op::Store(2),
        ];
        optimize(&mut other);
        assert_eq!(other.len(), 1);
        match &other[0] {
            Op::LocalSetChain(2, 0, steps) => {
                assert_eq!(
                    steps,
                    &vec![
                        ChainStep::Const(BinOp::Mul, Const::Int(3)),
                        ChainStep::Local(BinOp::Add, 1),
                    ]
                );
            }
            op => panic!("expected set chain, got {:?}", op),
        }
    }

    #[test]
    fn fuses_counted_loop_reading_the_counter() {
        let mut code = vec![
            Op::Load(0),
            Op::Load(1),
            Op::Lt,
            Op::JumpIfFalse(13),
            Op::Load(2),
            Op::Load(0),
            Op::Add,
            Op::Store(2),
            Op::Load(0),
            Op::ConstInt(1),
            Op::Add,
            Op::Store(0),
            Op::Jump(0),
            Op::Load(2),
            Op::Return,
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 3);
        match &code[0] {
            Op::LocalCountedLoop(iv, end, body) => {
                assert_eq!((*iv, *end), (0, 1));
                assert_eq!(
                    body,
                    &vec![LoopBodyOp::Chain(2, vec![ChainStep::Local(BinOp::Add, 0)])]
                );
            }
            op => panic!("expected counted loop, got {:?}", op),
        }
        assert!(matches!(code[1], Op::Load(2)));
        assert!(matches!(code[2], Op::Return));
    }

    #[test]
    fn removes_unreachable_instructions() {
        let mut code = vec![
            Op::Jump(3),
            Op::Unit,
            Op::Pop,
            Op::Return,
            Op::Unit,
            Op::Return,
        ];
        optimize(&mut code);
        assert_eq!(code.len(), 2);
        assert!(matches!(code[0], Op::Jump(1)));
        assert!(matches!(code[1], Op::Return));
    }
}
