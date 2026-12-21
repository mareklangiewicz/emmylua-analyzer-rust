//! Ordered Lua results. Each alternative keeps its fixed values and repeating tail.

use emmylua_parser::{
    LuaAstNode, LuaClosureExpr, LuaExpr, LuaLiteralToken, LuaReturnStat, LuaSyntaxId,
};

use crate::{DeclKind, LuaType, SemanticId, VariadicType};

use super::{
    SemanticModel,
    flow::is_rewritten,
    type_eval::{expand_alias_head, with_expanded_alias},
};

/// In an expression list, only a final call or `...` can supply multiple values.
pub(crate) fn can_expand_results(expr: &LuaExpr) -> bool {
    matches!(expr, LuaExpr::CallExpr(_))
        || matches!(expr, LuaExpr::LiteralExpr(literal)
            if matches!(literal.get_literal(), Some(LuaLiteralToken::Dots(_))))
}

/// Whether nothing says how many values `expr` gives: a call that no known signature answers
/// (the callee is `any`, a bare `function`, from an unresolved module). The call's own type
/// cannot tell, since `fun(): any` gives `any` too, and exactly one. A local function of this
/// file with no declared returns that returns such a call is no answer either (#125).
pub(crate) fn result_count_unknown(
    model: &SemanticModel<'_>,
    expr: &LuaExpr,
    ty: &LuaType,
) -> bool {
    count_unknown(model, expr, ty, &mut Vec::new())
}

/// `result_count_unknown`, with the closures being followed, so a recursive one ends.
fn count_unknown(
    model: &SemanticModel<'_>,
    expr: &LuaExpr,
    ty: &LuaType,
    seen: &mut Vec<LuaSyntaxId>,
) -> bool {
    let LuaExpr::CallExpr(call) = expr else {
        return false;
    };
    let Some(callee) = call.get_prefix_expr() else {
        return false;
    };
    (matches!(ty, LuaType::Unknown | LuaType::Any)
        && model.callable_candidates_for_expr(&callee).is_empty())
        || forwards_unknown_count(model, &callee, seen)
}

/// Whether `callee` names a local function of this file with no declared returns or overloads, no `---@type`
/// and no later write, one of whose own `return`s ends in a call of unknown count: the values it
/// forwards are not counted.
fn forwards_unknown_count(
    model: &SemanticModel<'_>,
    callee: &LuaExpr,
    seen: &mut Vec<LuaSyntaxId>,
) -> bool {
    let LuaExpr::NameExpr(name) = callee else {
        return false;
    };
    let Some(owner) = model.resolve_name(name.get_position()) else {
        return false;
    };
    if !matches!(&owner, SemanticId::Decl(key) if key.file_id == model.file_id()) {
        return false;
    }
    let Some(facts) = model.file_facts() else {
        return false;
    };
    let Some(decl) = facts.decl_by_id(&owner) else {
        return false;
    };
    let (DeclKind::Local { .. }, Some(value), None, None) = (
        &decl.kind,
        decl.value_expr_syntax,
        decl.doc_type_syntax,
        decl.multi_return_index,
    ) else {
        return false;
    };
    if seen.contains(&value)
        || facts.signature_by_closure(value).is_none_or(|signature| {
            signature.declares_returns()
                || signature
                    .docs
                    .as_ref()
                    .is_some_and(|docs| !docs.overloads.is_empty())
        })
    {
        return false;
    }
    if model
        .flow_tree()
        .is_none_or(|tree| is_rewritten(tree, &owner, value))
    {
        return false;
    }
    let Some(root) = model.syntax_tree().map(|tree| tree.get_red_root()) else {
        return false;
    };
    let Some(closure) = value
        .to_node_from_root(&root)
        .and_then(LuaClosureExpr::cast)
    else {
        return false;
    };
    seen.push(value);
    closure
        .descendants::<LuaReturnStat>()
        .filter(|ret| ret.ancestors::<LuaClosureExpr>().next().as_ref() == Some(&closure))
        .filter_map(|ret| ret.get_expr_list().last())
        .any(|last| {
            let ty = model.type_of_expr(last.get_syntax_id());
            count_unknown(model, &last, &ty, seen)
        })
}

pub(crate) struct ResultPack {
    rows: Vec<ResultRow>,
}

struct ResultRow {
    fixed: Vec<LuaType>,
    repeated: Option<LuaType>,
}

impl ResultRow {
    fn get(&self, index: usize) -> Option<&LuaType> {
        self.fixed.get(index).or(self.repeated.as_ref())
    }
}

impl ResultPack {
    pub(crate) fn from_type(ty: &LuaType, alias_model: Option<&SemanticModel<'_>>) -> Self {
        let mut rows = Vec::new();
        collect_rows(ty, alias_model, &mut Vec::new(), &mut rows);
        Self { rows }
    }

    pub(crate) fn from_expr(model: &SemanticModel<'_>, expr: &LuaExpr) -> Self {
        let ty = model.type_of_expr_at(expr.get_syntax_id(), expr.get_range().start());
        let resolve_aliases = matches!(expr, LuaExpr::CallExpr(_));
        if result_count_unknown(model, expr, &ty) {
            if matches!(ty, LuaType::Unknown | LuaType::Any) {
                return Self {
                    rows: vec![ResultRow {
                        fixed: vec![ty.clone()],
                        repeated: Some(ty),
                    }],
                };
            }
            // A wrapper (#125) keeps the values it gives before the call it forwards, whose
            // placeholder ends a row; any number of unchecked values may follow.
            let mut pack = Self::from_type(&ty, Some(model));
            for row in &mut pack.rows {
                if matches!(row.fixed.last(), Some(LuaType::Unknown)) {
                    row.fixed.pop();
                }
                row.repeated.get_or_insert(LuaType::Unknown);
            }
            return pack;
        }
        Self::from_type(&ty, resolve_aliases.then_some(model))
    }

    /// The longest fixed prefix and the maximum result count, which may be unbounded.
    pub(crate) fn bounds(&self) -> (usize, Option<usize>) {
        let mut fixed = 0;
        let mut repeats = false;
        for row in &self.rows {
            fixed = fixed.max(row.fixed.len());
            repeats |= row.repeated.is_some();
        }
        (fixed, (!repeats).then_some(fixed))
    }

    pub(crate) fn min_len(&self) -> usize {
        self.rows
            .iter()
            .map(|row| row.fixed.len())
            .min()
            .unwrap_or(0)
    }

    /// Trailing optional annotations and repeating tails can be left out.
    pub(crate) fn required_len(&self) -> usize {
        self.rows
            .iter()
            .map(|row| {
                row.fixed
                    .iter()
                    .rposition(|ty| !ty.is_optional())
                    .map_or(0, |index| index + 1)
            })
            .min()
            .unwrap_or(0)
    }

    pub(crate) fn is_single(&self, ty: &LuaType) -> bool {
        matches!(self.rows.as_slice(), [row]
            if row.repeated.is_none() && row.fixed.as_slice() == std::slice::from_ref(ty))
    }

    /// Combine the supplied values at this position. A caller may pad omitted
    /// alternatives with nil when its context requires a value.
    pub(crate) fn slot(&self, index: usize, pad_missing: bool) -> Option<LuaType> {
        if let [row] = self.rows.as_slice() {
            return row.get(index).cloned();
        }

        let mut types: Vec<_> = self
            .rows
            .iter()
            .filter_map(|row| row.get(index).cloned())
            .collect();
        if types.is_empty() {
            return None;
        }
        if pad_missing && types.len() < self.rows.len() {
            types.push(LuaType::Nil);
        }
        Some(LuaType::from_vec(types))
    }

    /// The value at this position in the alternatives that surely give one. A repeating tail gives
    /// any number of values, also none: `s:match('(%d)')` returns `string?...`, here one value.
    pub(crate) fn certain_slot(&self, index: usize) -> Option<LuaType> {
        let types: Vec<_> = self
            .rows
            .iter()
            .filter_map(|row| row.fixed.get(index).cloned())
            .collect();
        (!types.is_empty()).then(|| LuaType::from_vec(types))
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut LuaType> {
        self.rows
            .iter_mut()
            .flat_map(|row| row.fixed.iter_mut().chain(row.repeated.iter_mut()))
    }
}

fn collect_rows(
    ty: &LuaType,
    alias_model: Option<&SemanticModel<'_>>,
    prefix: &mut Vec<LuaType>,
    rows: &mut Vec<ResultRow>,
) {
    match ty {
        LuaType::Union(union) => {
            for alternative in union.iter() {
                collect_rows(alternative, alias_model, prefix, rows);
            }
        }
        LuaType::Variadic(pack) => match pack.as_ref() {
            VariadicType::Multi(types) => {
                let Some((tail, fixed)) = types.split_last() else {
                    rows.push(ResultRow {
                        fixed: prefix.clone(),
                        repeated: None,
                    });
                    return;
                };
                let len = prefix.len();
                // Non-final expressions contribute one slot, even if the call returns nothing.
                prefix.extend(fixed.iter().map(|ty| {
                    if ty.contain_multi_return() {
                        ResultPack::from_type(ty, alias_model)
                            .slot(0, true)
                            .unwrap_or(LuaType::Nil)
                    } else {
                        ty.clone()
                    }
                }));
                collect_rows(tail, alias_model, prefix, rows);
                prefix.truncate(len);
            }
            VariadicType::Base(LuaType::Tuple(tuple)) => {
                rows.push(ResultRow {
                    fixed: prefix.iter().chain(tuple.get_types()).cloned().collect(),
                    repeated: None,
                });
            }
            // A generic T... can be bound to another pack, including alternative rows.
            VariadicType::Base(base) if base.contain_multi_return() => {
                collect_rows(base, alias_model, prefix, rows);
            }
            VariadicType::Base(base) | VariadicType::Repeat(base) => {
                rows.push(ResultRow {
                    fixed: prefix.clone(),
                    repeated: Some(base.clone()),
                });
            }
        },
        _ => {
            // Keep the alias active while consuming its results. A pack can refer back to it.
            if let Some(model) = alias_model
                && expand_alias_head(model, ty).is_some_and(|head| head.contain_multi_return())
                && with_expanded_alias(model, ty, |head| {
                    collect_rows(head, alias_model, prefix, rows);
                })
                .is_some()
            {
                return;
            }
            rows.push(ResultRow {
                fixed: prefix.iter().chain(std::iter::once(ty)).cloned().collect(),
                repeated: None,
            });
        }
    }
}
