//! # call_non_callable — calling a non-function type
//!
//! Every resolved union member must be callable. An intersection needs one
//! callable member. A named type is callable with `---@overload` or `---@operator call`, a
//! generic instance by its base type.

use emmylua_parser::{LuaAstNode, LuaCallExpr};

use crate::DiagnosticCode;
use crate::LuaType;
use crate::semantic_db::def::{TypeDef, TypeDefKind};
use crate::semantic_model::SemanticModel;
use crate::semantic_model::type_eval::with_expanded_alias;

use super::{CheckContext, Checker};
use crate::semantic_model::render::humanize_type;

pub struct CallNonCallableChecker;

impl Checker for CallNonCallableChecker {
    const CODES: &[DiagnosticCode] = &[DiagnosticCode::CallNonCallable];

    fn check(context: &mut CheckContext<'_>, semantic_model: &SemanticModel<'_>) {
        let Some(tree) = semantic_model.syntax_tree() else {
            return;
        };
        let root = tree.get_red_root();
        for call_expr in root.descendants().filter_map(LuaCallExpr::cast) {
            check_call(context, semantic_model, &call_expr);
        }
    }
}

fn check_call(
    context: &mut CheckContext<'_>,
    semantic_model: &SemanticModel<'_>,
    call_expr: &LuaCallExpr,
) {
    let Some(prefix_expr) = call_expr.get_prefix_expr() else {
        return;
    };
    let callee_ty = match &prefix_expr {
        // The flow read, in a local initializer too: `i = function() end` makes `i()` callable,
        // and `type(t) == 'function' and t()` / `type(t.x) == 'function' and t.x()` narrow.
        emmylua_parser::LuaExpr::NameExpr(_) | emmylua_parser::LuaExpr::IndexExpr(_) => {
            semantic_model
                .type_of_expr_at(prefix_expr.get_syntax_id(), prefix_expr.get_range().start())
        }
        _ => semantic_model.type_of_expr(prefix_expr.get_syntax_id()),
    };
    if callability(semantic_model, &callee_ty) != Some(false) {
        return;
    }
    context.add_diagnostic(
        DiagnosticCode::CallNonCallable,
        prefix_expr.get_range(),
        t!(
            "Cannot call expression of type `%{name}`.",
            name = humanize_type(semantic_model, &callee_ty)
        ),
    );
}

/// Return `None` when alias expansion stops or when every member of a
/// non-empty union or intersection is unresolved.
fn callability(model: &SemanticModel, ty: &LuaType) -> Option<bool> {
    Some(match ty {
        LuaType::Function
        | LuaType::DocFunction(_)
        | LuaType::Signature(_)
        | LuaType::Any
        | LuaType::Unknown
        | LuaType::Nil
        | LuaType::SelfInfer
        | LuaType::Global => true,
        LuaType::TableConst(_) => !model.callable_functions_cached(ty).is_empty(),
        // Generic parameters: pass when the constraint is a callable type.
        LuaType::TplRef(tpl) => match tpl.get_constraint() {
            Some(constraint) => return callability(model, constraint),
            None => false,
        },
        LuaType::Union(union) => {
            let mut resolved = union.iter().filter_map(|member| callability(model, member));
            let first = resolved.next()?;
            return Some(first && resolved.all(|callable| callable));
        }
        LuaType::Intersection(intersection) => {
            let members = intersection.get_types();
            if members.is_empty() {
                return Some(false);
            }

            let mut resolved = members
                .iter()
                .filter_map(|member| callability(model, member));
            let first = resolved.next()?;
            return Some(first || resolved.any(|callable| callable));
        }
        // Named types: check after alias expansion; otherwise callable if it has `---@overload`
        // or `---@operator call`. Generic instances (`Box<integer>`): an alias is checked on its
        // instantiation, a class by its base type's call candidates.
        // Unresolved types are handled by analyze_error, so call-non-callable is not reported here.
        LuaType::Ref(id) | LuaType::Def(id) => {
            let Some(def) = model.callable_type_def_of(id) else {
                return Some(true);
            };
            if def.kind == TypeDefKind::Alias {
                return alias_callability(model, ty);
            }
            has_call_candidate(model, &def)
        }
        LuaType::Generic(generic) => {
            let Some(def) = model.callable_type_def_of(&generic.get_base_type_id()) else {
                return Some(true);
            };
            if def.kind == TypeDefKind::Alias {
                return alias_callability(model, ty);
            }
            has_call_candidate(model, &def)
        }
        _ => false,
    })
}

fn alias_callability(model: &SemanticModel, ty: &LuaType) -> Option<bool> {
    with_expanded_alias(model, ty, |target| callability(model, target)).flatten()
}

fn has_call_candidate(model: &SemanticModel, def: &TypeDef) -> bool {
    !def.call_overloads.is_empty()
        || model
            .file_facts_of(def.file_id)
            .is_some_and(|facts| facts.operator_of(&def.id, "call").is_some())
}
