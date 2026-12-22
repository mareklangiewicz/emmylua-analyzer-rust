use emmylua_parser::{
    BinaryOperator, LuaAssignStat, LuaAstNode, LuaBlock, LuaBreakStat, LuaCallExpr,
    LuaCallExprStat, LuaClosureExpr, LuaExpr, LuaForRangeStat, LuaForStat, LuaIndexExpr,
    LuaIndexKey, LuaLiteralToken, LuaLocalName, LuaLocalStat, LuaRepeatStat, LuaReturnStat,
    LuaSyntaxId, LuaSyntaxNode, LuaVarExpr, LuaWhileStat, NumberResult, UnaryOperator,
};
use rowan::TextSize;
use std::collections::HashSet;

use super::{DeclMultiReturnRef, DeclMultiReturnRefAt, FlowId, binder::FlowBinder};
use crate::semantic_db::def::{LuaMemberKey, SemanticId};

pub(super) fn check_local_immutable(_binder: &mut FlowBinder, _decl_id: &SemanticId) -> bool {
    // M0: no reference index, so assume immutable.
    true
}

pub(super) fn check_value_expr_is_check_expr(value_expr: LuaExpr) -> bool {
    match value_expr {
        LuaExpr::BinaryExpr(binary_expr) => {
            let Some(op) = binary_expr.get_op_token() else {
                return false;
            };

            matches!(op.get_op(), BinaryOperator::OpEq | BinaryOperator::OpNe)
        }
        LuaExpr::CallExpr(call) => call.is_type(),
        _ => false, // Other expressions can be checked
    }
}

/// The lists a statement visibly shrinks (#127): the first argument of each `table.remove(...)`
/// in `exprs` outside a closure, then each target `list[k]` with a key that is not a constant, or
/// `list[1]` (#124; the flag: it leaves the other elements), and a `nil` value. A call that only gets
/// the list may shrink it too, but is not counted: that would end most length guards (Marek, 2026-12-21).
pub(super) fn shrunk_lists(
    binder: &FlowBinder<'_>,
    exprs: &[LuaExpr],
    vars: &[LuaVarExpr],
) -> Vec<(LuaSyntaxId, bool)> {
    let mut lists = Vec::new();
    for expr in exprs {
        for call in expr.descendants::<LuaCallExpr>() {
            if !is_table_remove(binder, &call) {
                continue;
            }
            // `expr` may be the closure itself (`local f = function() table.remove(L) end`).
            let in_closure = matches!(expr, LuaExpr::ClosureExpr(_))
                || call
                    .syntax()
                    .ancestors()
                    .take_while(|node| node != expr.syntax())
                    .any(|node| LuaClosureExpr::cast(node).is_some());
            if !in_closure
                && let Some(list) = call.get_args_list().and_then(|args| args.get_args().next())
            {
                lists.push((list.get_syntax_id(), false));
            }
        }
    }
    for (i, var) in vars.iter().enumerate() {
        let LuaVarExpr::IndexExpr(index_expr) = var else {
            continue;
        };
        // A missing value is nil, unless the last one is a call or `...` that may fill it.
        let gets_nil = match exprs.get(i) {
            Some(value) => is_nil_literal(value),
            None => exprs
                .last()
                .is_none_or(|last| !matches!(last, LuaExpr::CallExpr(_)) && !is_dots(last)),
        };
        // A key that is not a constant may be the last one; `L[1]` is nil exactly when `#L` may be 0, which
        // ends what `L[#L]` relies on (#124). Another constant key leaves the first element, so `#L` stays above 0.
        let first_only = match index_expr.get_index_key() {
            Some(LuaIndexKey::Expr(_)) => false,
            Some(LuaIndexKey::Integer(number))
                if matches!(
                    number.get_number_value(),
                    NumberResult::Int(1) | NumberResult::Uint(1)
                ) =>
            {
                true
            }
            _ => continue,
        };
        if gets_nil && let Some(list) = index_expr.get_prefix_expr() {
            lists.push((list.get_syntax_id(), first_only));
        }
    }
    lists
}

/// What the body of `loop_node` does to the lists it indexes, for the loop's entry: the next pass
/// starts after it (#124). These are its `shrunk_lists`, and each list it assigns anew, itself or
/// through what holds it (`s = t` replaces `s.list`). A closure's body is left out, and a statement after which this loop does not go round again.
pub(super) fn loop_shrunk_lists(
    binder: &FlowBinder<'_>,
    loop_node: &LuaSyntaxNode,
) -> Vec<(LuaSyntaxId, bool)> {
    let mut lists = Vec::new();
    let mut assigned = Vec::new();
    let mut indexed = Vec::new();
    let mut pending: Vec<LuaSyntaxNode> = loop_node.children().collect();
    while let Some(node) = pending.pop() {
        if LuaClosureExpr::can_cast(node.kind().into()) {
            continue;
        }
        pending.extend(node.children());
        if let Some(prefix) =
            LuaIndexExpr::cast(node.clone()).and_then(|index| index.get_prefix_expr())
        {
            indexed.push(prefix);
        }
        let (values, vars) = if let Some(assign) = LuaAssignStat::cast(node.clone()) {
            let (vars, values) = assign.get_var_and_expr_list();
            (values, vars)
        } else if let Some(local) = LuaLocalStat::cast(node.clone()) {
            (local.get_value_exprs().collect(), Vec::new())
        } else if let Some(call) =
            LuaCallExprStat::cast(node.clone()).and_then(|stat| stat.get_call_expr())
        {
            (vec![LuaExpr::CallExpr(call)], Vec::new())
        } else {
            continue;
        };
        let shrunk = shrunk_lists(binder, &values, &vars);
        if (shrunk.is_empty() && vars.is_empty()) || leaves_loop(&node, loop_node) {
            continue;
        }
        lists.extend(shrunk);
        assigned.extend(vars);
    }
    // A name or field the loop never indexes needs no entry: most assignments are not of lists.
    let assigned: HashSet<String> = assigned
        .iter()
        .map(|var| var.syntax().text().to_string())
        .collect();
    if !assigned.is_empty() {
        lists.extend(
            indexed
                .iter()
                .filter(|list| {
                    std::iter::successors(Some((*list).clone()), |link| match link {
                        LuaExpr::IndexExpr(index) => index.get_prefix_expr(),
                        _ => None,
                    })
                    .any(|link| assigned.contains(&link.syntax().text().to_string()))
                })
                .map(|list| (list.get_syntax_id(), false)),
        );
    }
    lists
}

/// Whether a block around `stat` inside `loop_node` ends by leaving that loop: with `return`, or
/// with a `break` that no inner loop takes.
fn leaves_loop(stat: &LuaSyntaxNode, loop_node: &LuaSyntaxNode) -> bool {
    let mut in_inner_loop = false;
    for node in stat.ancestors().take_while(|node| node != loop_node) {
        if let Some(last) = LuaBlock::cast(node.clone())
            .and_then(|block| block.get_stats().last())
            .map(|stat| stat.syntax().clone())
            && (LuaReturnStat::can_cast(last.kind().into())
                || (!in_inner_loop && LuaBreakStat::can_cast(last.kind().into())))
        {
            return true;
        }
        let kind = node.kind().into();
        in_inner_loop |= LuaWhileStat::can_cast(kind)
            || LuaRepeatStat::can_cast(kind)
            || LuaForStat::can_cast(kind)
            || LuaForRangeStat::can_cast(kind);
    }
    false
}

/// Whether `call` is `table.remove(...)` on the global `table`.
fn is_table_remove(binder: &FlowBinder<'_>, call: &LuaCallExpr) -> bool {
    let Some(LuaExpr::IndexExpr(callee)) = call.get_prefix_expr() else {
        return false;
    };
    let Some(LuaExpr::NameExpr(table)) = callee.get_prefix_expr() else {
        return false;
    };
    matches!(callee.get_index_key(), Some(LuaIndexKey::Name(name)) if name.get_name_text() == "remove")
        && table.get_name_text().as_deref() == Some("table")
        && binder
            .facts
            .find_visible_decl_before_offset("table", table.get_position())
            .is_none()
}

fn is_nil_literal(expr: &LuaExpr) -> bool {
    matches!(expr, LuaExpr::LiteralExpr(literal) if matches!(literal.get_literal(), Some(LuaLiteralToken::Nil(_))))
}

fn is_dots(expr: &LuaExpr) -> bool {
    matches!(expr, LuaExpr::LiteralExpr(literal) if matches!(literal.get_literal(), Some(LuaLiteralToken::Dots(_))))
}

pub(super) fn get_local_decl_ids(
    binder: &FlowBinder<'_>,
    local_names: &[LuaLocalName],
) -> Vec<Option<SemanticId>> {
    local_names
        .iter()
        .map(|name| Some(SemanticId::decl(binder.file_id, name.get_range())))
        .collect()
}

pub(super) fn get_var_decl_ids(
    binder: &FlowBinder<'_>,
    vars: &[LuaVarExpr],
) -> Vec<Option<SemanticId>> {
    vars.iter()
        .map(|var| match var {
            LuaVarExpr::NameExpr(name_expr) => {
                let name = name_expr.get_name_text()?;
                binder
                    .facts
                    .find_visible_decl_before_offset(&name, name_expr.get_position())
                    .map(|decl| decl.id.clone())
            }
            _ => None,
        })
        .collect()
}

/// Converts an `IndexExpr` assignment lvalue into a member effect (owner + key + member identity).
/// Only accepts members already registered in facts; undefined fields are handled by `type_of_expr` as a fallback during backtracking.
pub(super) fn get_var_member_ids(
    binder: &FlowBinder<'_>,
    vars: &[LuaVarExpr],
) -> Vec<Option<(SemanticId, LuaMemberKey, SemanticId)>> {
    vars.iter()
        .map(|var| {
            let LuaVarExpr::IndexExpr(index_expr) = var else {
                return None;
            };
            let key = index_expr.get_index_key()?;
            let key_offset = key
                .get_range()
                .unwrap_or_else(|| index_expr.get_range())
                .start();
            let member = binder.facts.member_at_offset(key_offset)?;
            Some((member.owner.clone(), member.key.clone(), member.id.clone()))
        })
        .collect()
}

pub(super) fn bind_multi_return_refs(
    binder: &mut FlowBinder,
    decl_ids: &[Option<SemanticId>],
    values: &[LuaExpr],
    position: TextSize,
    flow_id: FlowId,
) {
    let last_value_idx = values.len().saturating_sub(1);

    for (i, decl_id) in decl_ids.iter().enumerate() {
        let Some(decl_id) = decl_id else {
            continue;
        };

        let reference = if i < last_value_idx {
            // Not the last expression: only take the first return value of that call.
            match values.get(i) {
                Some(LuaExpr::CallExpr(call_expr)) => Some(DeclMultiReturnRef {
                    call_expr: call_expr.to_ptr(),
                    return_index: 0,
                }),
                _ => None,
            }
        } else if let Some(LuaExpr::CallExpr(call_expr)) = values.last() {
            Some(DeclMultiReturnRef {
                call_expr: call_expr.to_ptr(),
                return_index: i - last_value_idx,
            })
        } else {
            None
        };

        binder
            .decl_multi_return_ref
            .entry(decl_id.clone())
            .or_default()
            .push(DeclMultiReturnRefAt {
                position,
                flow_id,
                reference,
            });
    }
}

pub(super) fn finish_entered_loop_post_flow(
    binder: &mut FlowBinder,
    after_loop_label: FlowId,
    block_flow: FlowId,
) -> FlowId {
    // Use pessimistic merging: only merge the loop body flow after the loop when the body is statically known to execute.
    binder.add_antecedent(after_loop_label, block_flow);
    if binder
        .get_flow(after_loop_label)
        .is_some_and(|flow_node| flow_node.antecedent.is_some())
    {
        after_loop_label
    } else {
        binder.unreachable
    }
}

/// Read a numeric literal through parentheses and unary signs, without queries.
pub(super) fn static_number_value(expr: &LuaExpr) -> Option<f64> {
    let mut expr = expr.clone();
    let mut negate = false;
    loop {
        expr = match expr {
            LuaExpr::ParenExpr(paren) => paren.get_expr()?,
            LuaExpr::UnaryExpr(unary) if unary.get_op_token()?.get_op() == UnaryOperator::OpUnm => {
                negate = !negate;
                unary.get_expr()?
            }
            LuaExpr::LiteralExpr(literal) => {
                let LuaLiteralToken::Number(number) = literal.get_literal()? else {
                    return None;
                };
                let value = match number.get_number_value() {
                    NumberResult::Int(value) => value,
                    NumberResult::Uint(value) => value as i64,
                    NumberResult::Float(value) => return Some(if negate { -value } else { value }),
                    NumberResult::Number => return None,
                };
                return Some(if negate { value.checked_neg()? } else { value } as f64);
            }
            _ => return None,
        };
    }
}

/// Static reachability judgement for loops; only accepts straightforward literal truthiness.
///
/// This is not full constant evaluation or path inference. Dynamic expressions and complex
/// constant expressions return unknown, and are later treated as not confirmed to enter the loop.
pub(super) fn static_literal_truthiness(expr: &LuaExpr) -> Option<bool> {
    match expr {
        LuaExpr::LiteralExpr(literal_expr) => match literal_expr.get_literal()? {
            LuaLiteralToken::Bool(bool_token) => Some(bool_token.is_true()),
            LuaLiteralToken::Nil(_) => Some(false),
            LuaLiteralToken::String(_) | LuaLiteralToken::Number(_) => Some(true),
            LuaLiteralToken::Dots(_) | LuaLiteralToken::Question(_) => None,
        },
        LuaExpr::ParenExpr(paren_expr) => static_literal_truthiness(&paren_expr.get_expr()?),
        LuaExpr::UnaryExpr(unary_expr)
            if unary_expr
                .get_op_token()
                .is_some_and(|op| op.get_op() == UnaryOperator::OpNot) =>
        {
            static_literal_truthiness(&unary_expr.get_expr()?).map(|truthy| !truthy)
        }
        _ => None,
    }
}
