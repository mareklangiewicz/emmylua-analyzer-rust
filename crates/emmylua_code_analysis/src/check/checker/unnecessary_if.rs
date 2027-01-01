//! # unnecessary_if —— if conditions that are always truthy / always falsy

use emmylua_parser::{BinaryOperator, LuaAstNode, LuaExpr, LuaIfStat};

use crate::semantic_db::facts::{member_key_from_index_key, static_truthiness};
use crate::semantic_model::SemanticModel;
use crate::semantic_model::flow::may_lack_entry;
use crate::semantic_model::infer::vm::logical_left_nullable_extra;
use crate::semantic_model::member::declared_class_instances_set_member;
use crate::{DiagnosticCode, LuaMemberKey, LuaType};

use super::{CheckContext, Checker};

pub struct UnnecessaryIfChecker;

impl Checker for UnnecessaryIfChecker {
    const CODES: &[DiagnosticCode] = &[DiagnosticCode::UnnecessaryIf];

    fn check(context: &mut CheckContext<'_>, semantic_model: &SemanticModel<'_>) {
        let Some(tree) = semantic_model.syntax_tree() else {
            return;
        };
        let root = tree.get_red_root();
        for if_statement in root.descendants().filter_map(LuaIfStat::cast) {
            if let Some(condition) = if_statement.get_condition_expr() {
                check_condition(context, semantic_model, &condition);
            }
            for clause in if_statement.get_else_if_clause_list() {
                if let Some(condition) = clause.get_condition_expr() {
                    check_condition(context, semantic_model, &condition);
                }
            }
        }
    }
}

fn check_condition(
    context: &mut CheckContext<'_>,
    semantic_model: &SemanticModel<'_>,
    condition: &LuaExpr,
) {
    let syntax = condition.get_syntax_id();
    // A condition tests truthiness like an `and`/`or` operand: add back the nil an optional
    // function/class field's projection omits.
    let nil = logical_left_nullable_extra(semantic_model, syntax);
    let with_nil = |ty: LuaType| match &nil {
        Some(nil) => LuaType::from_vec(vec![ty, nil.clone()]),
        None => ty,
    };
    let expr_type = with_nil(semantic_model.type_of_expr(syntax));
    let truthy = expr_type.is_always_truthy();
    if !truthy && !expr_type.is_always_falsy() {
        return;
    }
    // The type at this place must agree. Alone neither decides: the first can be a member's later
    // write (#131), the second takes a call before the `if` to leave the member as it was.
    let place_type = if is_computed_value(condition) {
        expr_type
    } else {
        with_nil(semantic_model.type_of_expr_at(syntax, condition.get_range().start()))
    };
    if truthy && place_type.is_always_truthy() && !may_lack_entry(semantic_model, condition) {
        context.add_diagnostic(
            DiagnosticCode::UnnecessaryIf,
            condition.get_range(),
            t!("Unnecessary `if` statement: this condition is always truthy"),
        );
    } else if !truthy
        && place_type.is_always_falsy()
        && !reads_constructor_field(semantic_model, condition)
    {
        context.add_diagnostic(
            DiagnosticCode::UnnecessaryIf,
            condition.get_range(),
            t!("Impossible `if` statement: this condition is always falsy"),
        );
    }
}

/// Whether the condition tests a field its class does not declare but its constructor sets
/// (`obj.x = v` for the `obj` of `setmetatable(obj, C)`). A missing field of a declared class reads
/// as nil, which is no proof here: the field is reported as undefined, and the test may pass.
fn reads_constructor_field(semantic_model: &SemanticModel<'_>, condition: &LuaExpr) -> bool {
    match condition {
        LuaExpr::ParenExpr(paren) => paren
            .get_expr()
            .is_some_and(|inner| reads_constructor_field(semantic_model, &inner)),
        LuaExpr::BinaryExpr(binary)
            if binary.get_op_token().is_some_and(|op| {
                matches!(op.get_op(), BinaryOperator::OpAnd | BinaryOperator::OpOr)
            }) =>
        {
            binary.get_exprs().is_some_and(|(left, right)| {
                reads_constructor_field(semantic_model, &left)
                    || reads_constructor_field(semantic_model, &right)
            })
        }
        LuaExpr::IndexExpr(index) => {
            let (Some(prefix), Some(key)) = (index.get_prefix_expr(), index.get_index_key()) else {
                return false;
            };
            let Some(LuaMemberKey::Name(name)) = member_key_from_index_key(&key) else {
                return false;
            };
            let class =
                semantic_model.type_of_expr_at(prefix.get_syntax_id(), index.get_position());
            semantic_model
                .member_info(&class, &LuaMemberKey::Name(name.clone()))
                .is_none()
                && declared_class_instances_set_member(semantic_model, &class, &name)
        }
        _ => false,
    }
}

/// Arithmetic and `..` give a number or a string whatever their operands hold (`if n % step then`
/// is always truthy), so operands unknown at that place prove nothing against it. Nor do they
/// against an `and` of two such values, or an `or` with one, a literal included.
fn is_computed_value(condition: &LuaExpr) -> bool {
    if static_truthiness(condition) == Some(true) {
        return true;
    }
    match condition {
        LuaExpr::ParenExpr(paren) => paren
            .get_expr()
            .is_some_and(|inner| is_computed_value(&inner)),
        LuaExpr::BinaryExpr(binary) => {
            let (Some(op), Some((left, right))) = (binary.get_op_token(), binary.get_exprs())
            else {
                return false;
            };
            match op.get_op() {
                BinaryOperator::OpAnd => is_computed_value(&left) && is_computed_value(&right),
                BinaryOperator::OpOr => is_computed_value(&left) || is_computed_value(&right),
                BinaryOperator::OpAdd
                | BinaryOperator::OpSub
                | BinaryOperator::OpMul
                | BinaryOperator::OpDiv
                | BinaryOperator::OpIDiv
                | BinaryOperator::OpMod
                | BinaryOperator::OpPow
                | BinaryOperator::OpConcat => true,
                _ => false,
            }
        }
        _ => false,
    }
}
