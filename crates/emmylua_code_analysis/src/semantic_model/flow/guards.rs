//! Shared traversal and syntax matching for guarded array reads.

use super::{live_branches, same_member_access};
use std::collections::HashSet;

use emmylua_parser::{
    BinaryOperator, LuaAstNode, LuaBlock, LuaExpr, LuaIndexExpr, LuaLoopStat, LuaSyntaxKind,
    LuaSyntaxNode, UnaryOperator,
};
use rowan::TextSize;

use crate::semantic_db::flow::{FlowAntecedent, FlowId, FlowNodeKind, FlowTree, LuaClosureId};
use crate::{LuaArrayLen, LuaType};

use super::{SemanticModel, flow_assign_stat, flow_condition_expr, literal_type};

/// What an assignment met on the way back from a read means for that path.
pub(super) enum AssignStep<A> {
    /// The assignment leaves the read alone: keep walking.
    Continue,
    /// The assignment writes the read's value, which settles the path like a guard and proves `A`.
    Established(A),
}

/// What a condition met on the way back from a read says about the read's value.
pub(super) enum GuardStep<G> {
    /// It narrows the value, but an earlier guard may narrow it further: keep walking.
    Refines(G),
    /// It proves all the walk looks for: the path ends here.
    Settles(G),
}

/// What the incoming paths proved, one proof per path: those ended by a guard, then those ended
/// by an establishing assignment, each list in walk order. Callers that union them keep that order
/// (guards first), which a union's display follows. A path's guards run from the read backwards.
pub(super) struct PathProofs<G, A> {
    pub(super) guards: Vec<Vec<G>>,
    pub(super) assigned: Vec<(A, Vec<G>)>,
}

/// Each incoming path must reach a guard (or an establishing assignment) in the same function
/// before a goto boundary or entry point; the writes of a loop after it are paths of their own
/// ([`loop_writes_since`]). `guard` says what a condition proves on its branch (`None`: it is no
/// guard); callers decide which assignments are safe. A path that gets no further after a refining guard is proven by what
/// refined it: that guard is nearer to the read than whatever stopped the walk. A branch that never
/// reaches the read counts for nothing.
pub(super) fn guarded_on_all_paths<G: Clone, A>(
    model: &SemanticModel,
    index: &LuaIndexExpr,
    offset: TextSize,
    mut guard: impl FnMut(LuaExpr, bool) -> Option<GuardStep<G>>,
    mut check_assignment: impl FnMut(&FlowTree, FlowId) -> Option<AssignStep<A>>,
) -> Option<PathProofs<G, A>> {
    let mut proofs = PathProofs {
        guards: Vec::new(),
        assigned: Vec::new(),
    };
    let tree = model.flow_tree()?;
    let closure = LuaClosureId::from_node(index.syntax());
    // A node, and the conditions that refined the value between it and the read.
    let mut pending = vec![(tree.get_flow_id_at(offset)?, Vec::<(FlowId, G)>::new())];
    let mut visited = HashSet::new();
    while let Some((current, mut refined)) = pending.pop() {
        let refined_at: Vec<FlowId> = refined.iter().map(|(flow, _)| *flow).collect();
        if !visited.insert((current, refined_at)) {
            continue;
        }
        let proven = |refined: Vec<(FlowId, G)>| refined.into_iter().map(|(_, guard)| guard);
        // The nodes to walk on to; `None` when the walk is stopped short of a proof.
        let next = (|| {
            let node = tree.get_flow_node(current)?;
            match &node.kind {
                FlowNodeKind::Assignment(ptr)
                    if !ptr.get_syntax_id().get_range().contains(offset) =>
                {
                    if let AssignStep::Established(proof) = check_assignment(&tree, current)? {
                        let since = ptr.get_syntax_id().get_range().start();
                        let rewrites = loop_writes_since(
                            model,
                            &tree,
                            index,
                            offset,
                            since,
                            &mut check_assignment,
                        )?;
                        proofs
                            .assigned
                            .extend(rewrites.into_iter().map(|proof| (proof, Vec::new())));
                        let refined = std::mem::take(&mut refined);
                        proofs.assigned.push((proof, proven(refined).collect()));
                        return Some(Vec::new());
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
                    let since = cond.get_position();
                    let step = guard(cond, matches!(node.kind, FlowNodeKind::TrueCondition(_)));
                    if step.is_some() {
                        let rewrites = loop_writes_since(
                            model,
                            &tree,
                            index,
                            offset,
                            since,
                            &mut check_assignment,
                        )?;
                        proofs
                            .assigned
                            .extend(rewrites.into_iter().map(|proof| (proof, Vec::new())));
                    }
                    match step {
                        Some(GuardStep::Settles(proof)) => {
                            let refined = std::mem::take(&mut refined);
                            proofs.guards.push(proven(refined).chain([proof]).collect());
                            return Some(Vec::new());
                        }
                        // Once per condition: a `continue` leads back to its loop.
                        Some(GuardStep::Refines(proof))
                            if refined.iter().all(|(flow, _)| *flow != current) =>
                        {
                            refined.push((current, proof))
                        }
                        Some(GuardStep::Refines(_)) | None => {}
                    }
                }
                FlowNodeKind::Start | FlowNodeKind::NamedLabel(_) => return None,
                FlowNodeKind::Unreachable => return Some(Vec::new()),
                _ => {}
            }
            Some(match node.antecedent.as_ref()? {
                FlowAntecedent::Single(next) => vec![*next],
                FlowAntecedent::Multiple(multi) => {
                    live_branches(model, &tree, tree.get_multi_antecedents(*multi)?)
                }
            })
        })();
        match next {
            Some(nodes) => pending.extend(nodes.into_iter().map(|node| (node, refined.clone()))),
            None if refined.is_empty() => return None,
            None => proofs.guards.push(proven(refined).collect()),
        }
    }
    Some(proofs)
}

/// What the writes of the access in the loops that start between `since` and the read at `offset`
/// prove; `None` when one of them proves nothing. The graph leads from a loop to its entry alone, so the walk
/// itself misses a write further down the body, run in an earlier iteration, and one before a `break`.
/// A loop around both places runs `since` again before each read. A write computed from the read
/// itself (`t[k] = math.max(t[k], n)`) adds nothing to it.
fn loop_writes_since<A>(
    model: &SemanticModel,
    tree: &FlowTree,
    index: &LuaIndexExpr,
    offset: TextSize,
    since: TextSize,
    mut check_assignment: impl FnMut(&FlowTree, FlowId) -> Option<AssignStep<A>>,
) -> Option<Vec<A>> {
    let closure = LuaClosureId::from_node(index.syntax());
    let end = loops_around(index.syntax())
        .last()
        .map_or(offset, |outermost| outermost.get_range().end());
    let mut proofs = Vec::new();
    for (range, flow) in tree.assignments_between(since, end) {
        if range.contains(offset) {
            continue;
        }
        let assign = flow_assign_stat(model, tree, flow)?;
        if LuaClosureId::from_node(assign.syntax()) == closure
            && loops_around(assign.syntax()).any(|outer| {
                (since..offset).contains(&outer.get_position()) && may_run_before(&outer, offset)
            })
            && let AssignStep::Established(proof) = check_assignment(tree, flow)?
        {
            proofs.push(proof);
        }
    }
    Some(proofs)
}

/// Whether the body of a loop that starts before `offset` may run before the code there. That of a `for`
/// does not when `offset` is in its header, which is evaluated once.
fn may_run_before(loop_stat: &LuaLoopStat, offset: TextSize) -> bool {
    let node = loop_stat.syntax();
    match loop_stat {
        LuaLoopStat::WhileStat(_) | LuaLoopStat::RepeatStat(_) => true,
        LuaLoopStat::ForStat(_) | LuaLoopStat::ForRangeStat(_) => {
            !node.text_range().contains(offset)
                || node
                    .children()
                    .find_map(LuaBlock::cast)
                    .is_some_and(|body| body.get_range().contains(offset))
        }
    }
}

/// The loops around `node` in its own function, innermost first.
fn loops_around(node: &LuaSyntaxNode) -> impl Iterator<Item = LuaLoopStat> {
    node.ancestors()
        .take_while(|node| node.kind() != LuaSyntaxKind::ClosureExpr.into())
        .filter_map(LuaLoopStat::cast)
}

pub(crate) fn unparenthesized(mut expr: LuaExpr) -> Option<LuaExpr> {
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
