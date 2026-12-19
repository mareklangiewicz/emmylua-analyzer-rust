//! Shared traversal and syntax matching for guarded array reads.

use super::same_member_access;
use std::collections::HashSet;

use emmylua_parser::{BinaryOperator, LuaAstNode, LuaExpr, LuaIndexExpr, UnaryOperator};
use rowan::TextSize;

use crate::semantic_db::flow::{FlowAntecedent, FlowId, FlowNodeKind, FlowTree, LuaClosureId};
use crate::{LuaArrayLen, LuaType};

use super::{SemanticModel, flow_condition_expr, literal_type};

/// What an assignment met on the way back from a read means for that path.
pub(super) enum AssignStep<A> {
    /// The assignment leaves the read alone: keep walking.
    Continue,
    /// The assignment writes the read's value, which settles the path like a guard and proves `A`.
    Established(A),
}

/// What the incoming paths proved, one proof per path: those ended by a guard, then those ended
/// by an establishing assignment, each list in walk order. Callers that union them keep that order
/// (guards first), which a union's display follows.
pub(super) struct PathProofs<G, A> {
    pub(super) guards: Vec<G>,
    pub(super) assigned: Vec<A>,
}

/// Each incoming path must reach a guard (or an establishing assignment) in the same function
/// before a loop, goto boundary, or entry point. `guard` says what a condition proves on its
/// branch (`None`: it is no guard); callers decide which assignments are safe.
pub(super) fn guarded_on_all_paths<G, A>(
    model: &SemanticModel,
    index: &LuaIndexExpr,
    offset: TextSize,
    mut guard: impl FnMut(LuaExpr, bool) -> Option<G>,
    mut check_assignment: impl FnMut(&FlowTree, FlowId) -> Option<AssignStep<A>>,
) -> Option<PathProofs<G, A>> {
    let mut proofs = PathProofs {
        guards: Vec::new(),
        assigned: Vec::new(),
    };
    let tree = model.flow_tree()?;
    let closure = LuaClosureId::from_node(index.syntax());
    let mut pending = vec![tree.get_flow_id_at(offset)?];
    let mut visited = HashSet::new();
    while let Some(current) = pending.pop() {
        if !visited.insert(current) {
            continue;
        }
        let node = tree.get_flow_node(current)?;
        match &node.kind {
            FlowNodeKind::Assignment(ptr) if !ptr.get_syntax_id().get_range().contains(offset) => {
                if let AssignStep::Established(proof) = check_assignment(&tree, current)? {
                    proofs.assigned.push(proof);
                    continue;
                }
            }
            // A `---@cast` of this same access between the guard and the read re-types it:
            // guards before the cast no longer hold (the member trace orders the two).
            FlowNodeKind::TagCast(cast_ptr)
                if model
                    .chunk()
                    .and_then(|chunk| cast_ptr.to_node(&chunk))
                    .and_then(|cast| cast.get_key_expr())
                    .is_some_and(|target| {
                        same_member_access(model, &target, &LuaExpr::IndexExpr(index.clone()))
                    }) =>
            {
                return None;
            }
            FlowNodeKind::TrueCondition(ptr) | FlowNodeKind::FalseCondition(ptr) => {
                let cond = flow_condition_expr(model, ptr)?;
                if LuaClosureId::from_node(cond.syntax()) != closure {
                    return None;
                }
                if let Some(proof) =
                    guard(cond, matches!(node.kind, FlowNodeKind::TrueCondition(_)))
                {
                    proofs.guards.push(proof);
                    continue;
                }
            }
            FlowNodeKind::Start | FlowNodeKind::LoopLabel | FlowNodeKind::NamedLabel(_) => {
                return None;
            }
            FlowNodeKind::Unreachable => continue,
            _ => {}
        }
        match node.antecedent.as_ref()? {
            FlowAntecedent::Single(next) => pending.push(*next),
            FlowAntecedent::Multiple(multi) => pending.extend(tree.get_multi_antecedents(*multi)?),
        }
    }
    Some(proofs)
}

pub(super) fn unparenthesized(mut expr: LuaExpr) -> Option<LuaExpr> {
    while let LuaExpr::ParenExpr(paren) = expr {
        expr = paren.get_expr()?;
    }
    Some(expr)
}

/// Remove outer parentheses and negations, preserving the selected branch.
pub(super) fn normalize_condition(mut cond: LuaExpr, mut truthy: bool) -> Option<(LuaExpr, bool)> {
    loop {
        cond = unparenthesized(cond)?;
        if let LuaExpr::UnaryExpr(unary) = &cond
            && unary.get_op_token()?.get_op() == UnaryOperator::OpNot
        {
            cond = unary.get_expr()?;
            truthy = !truthy;
        } else {
            return Some((cond, truthy));
        }
    }
}

/// Put the literal on the right and reverse relational operators as needed.
/// Callers control whether parentheses around operands are accepted.
pub(super) fn literal_comparison(
    left: LuaExpr,
    right: LuaExpr,
    op: BinaryOperator,
) -> Option<(LuaExpr, LuaType, BinaryOperator)> {
    match (left, right) {
        (value, LuaExpr::LiteralExpr(lit)) => Some((value, literal_type(&lit)?, op)),
        (LuaExpr::LiteralExpr(lit), value) => {
            let reversed = match op {
                BinaryOperator::OpLt => BinaryOperator::OpGt,
                BinaryOperator::OpLe => BinaryOperator::OpGe,
                BinaryOperator::OpGt => BinaryOperator::OpLt,
                BinaryOperator::OpGe => BinaryOperator::OpLe,
                other => other,
            };
            Some((value, literal_type(&lit)?, reversed))
        }
        _ => None,
    }
}

/// What `#x <op> bound` proves about the length of `x` on its `truthy` branch. Only an exact length
/// gives two bounds; the minimum comes last, since it is the one that proves an element.
pub(super) fn length_bounds(
    op: BinaryOperator,
    bound: i64,
    truthy: bool,
) -> Option<[LuaArrayLen; 2]> {
    use BinaryOperator::*;
    use LuaArrayLen::{Max, Min};
    Some(match (op, truthy) {
        (OpEq, true) | (OpNe, false) => [Max(bound), Min(bound)],
        // A length is never negative: "not 0" is "at least 1".
        (OpEq, false) | (OpNe, true) if bound == 0 => [LuaArrayLen::None, Min(1)],
        (OpGe, true) | (OpLt, false) => [LuaArrayLen::None, Min(bound)],
        // Saturating: no array is longer than `i64::MAX`, so that branch is never taken.
        (OpGt, true) | (OpLe, false) => [LuaArrayLen::None, Min(bound.saturating_add(1))],
        (OpLe, true) | (OpGt, false) => [Max(bound), LuaArrayLen::None],
        (OpLt, true) | (OpGe, false) => [Max(bound.checked_sub(1)?), LuaArrayLen::None],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use emmylua_parser::BinaryOperator::*;

    use super::length_bounds;
    use crate::LuaArrayLen::{self, Max, Min};

    /// Rows: operator, bound, what the true branch proves, what the false branch proves.
    #[test]
    fn length_bounds_read_every_comparison_on_both_branches() {
        const NO: LuaArrayLen = LuaArrayLen::None;
        let cases = [
            (OpEq, 2, Some([Max(2), Min(2)]), None),
            (OpEq, 0, Some([Max(0), Min(0)]), Some([NO, Min(1)])),
            (OpNe, 2, None, Some([Max(2), Min(2)])),
            (OpNe, 0, Some([NO, Min(1)]), Some([Max(0), Min(0)])),
            (OpGe, 1, Some([NO, Min(1)]), Some([Max(0), NO])),
            (OpGt, 0, Some([NO, Min(1)]), Some([Max(0), NO])),
            (OpGt, -1, Some([NO, Min(0)]), Some([Max(-1), NO])),
            (OpLe, 0, Some([Max(0), NO]), Some([NO, Min(1)])),
            (OpLt, 1, Some([Max(0), NO]), Some([NO, Min(1)])),
            (
                OpGt,
                i64::MAX,
                Some([NO, Min(i64::MAX)]),
                Some([Max(i64::MAX), NO]),
            ),
            (
                OpLe,
                i64::MAX,
                Some([Max(i64::MAX), NO]),
                Some([NO, Min(i64::MAX)]),
            ),
            (OpLt, i64::MIN, None, Some([NO, Min(i64::MIN)])),
            (OpGe, i64::MIN, Some([NO, Min(i64::MIN)]), None),
            (OpAdd, 1, None, None),
        ];
        for (op, bound, on_true, on_false) in cases {
            assert_eq!(length_bounds(op, bound, true), on_true, "#x {op:?} {bound}");
            assert_eq!(
                length_bounds(op, bound, false),
                on_false,
                "not #x {op:?} {bound}"
            );
        }
    }
}
