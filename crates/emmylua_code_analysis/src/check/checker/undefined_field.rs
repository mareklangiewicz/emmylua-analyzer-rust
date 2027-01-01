//! # undefined_field: accesses fields that do not exist on a named type
//!
//! M0+: when `resolve_member` returns no result, decide whether to allow based on the prefix type:
//! - Skip Any/Unknown/Table/TableConst (unbound)/Userdata/Global/unconstrained TplRef;
//! - Allow array integer keys; `table<K,V>` checks key type compatibility with K;
//! - Named types: report statically missing members; allow `m[expr]` (string keys) / `[]` inside conditional expressions (except enum);
//! - Enum bound to a table literal: static keys must match an enum member name/value, otherwise report;
//! - Class runtime value bound to a table literal: check against the class member surface.

use emmylua_parser::{
    LuaAssignStat, LuaAstNode, LuaDocType, LuaExpr, LuaIndexExpr, LuaIndexKey, LuaSyntaxKind,
    LuaTokenKind,
};
use rowan::TextRange;

use crate::DiagnosticCode;
use crate::semantic_db::def::{
    Decl, DeclKind, ModuleExport, SemanticId, TypeDef, TypeDefKind, TypeVisibility,
};
use crate::semantic_model::flow::is_guarded_present;
use crate::semantic_model::member::{
    attached_global_table_member, instances_set_member, table_may_have_key,
};
use crate::semantic_model::type_check::is_compatible;
use crate::semantic_model::{SemanticModel, type_eval};
use crate::{FileId, InFiled, LuaMemberKey, LuaType, LuaTypeDeclId};

use super::check_export::is_imported_table;
use super::{CheckContext, Checker};

pub struct UndefinedFieldChecker;

impl Checker for UndefinedFieldChecker {
    const CODES: &[DiagnosticCode] = &[DiagnosticCode::UndefinedField];

    fn check(context: &mut CheckContext<'_>, semantic_model: &SemanticModel<'_>) {
        let Some(tree) = semantic_model.syntax_tree() else {
            return;
        };
        let root = tree.get_red_root();
        for index_expr in root.descendants().filter_map(LuaIndexExpr::cast) {
            check_index(context, semantic_model, &index_expr);
        }
    }
}

fn check_index(
    context: &mut CheckContext<'_>,
    semantic_model: &SemanticModel<'_>,
    index_expr: &LuaIndexExpr,
) {
    if !is_undefined_field(semantic_model, index_expr) {
        return;
    }
    let Some(index_key) = index_expr.get_index_key() else {
        return;
    };
    context.add_diagnostic(
        DiagnosticCode::UndefinedField,
        index_key
            .get_range()
            .unwrap_or_else(|| index_expr.get_range()),
        t!(
            "Undefined field: `%{name}`",
            name = index_key.get_path_part()
        ),
    );
}

/// Whether `index_expr` reads a member its prefix's type does not have: the site this checker
/// reports, so other checkers can leave it to undefined-field.
pub(crate) fn is_undefined_field(
    semantic_model: &SemanticModel<'_>,
    index_expr: &LuaIndexExpr,
) -> bool {
    // `function C.hidden()` / `C.hidden = value`: the member definition target is not an access.
    if is_definition_index_expr(index_expr) {
        return false;
    }
    let Some(prefix) = index_expr.get_prefix_expr() else {
        return false;
    };
    let resolved = semantic_model.resolve_member(index_expr);
    // The member exists, but only in declarations hidden by `---@version`: report it instead of
    // silently accepting an API that is absent from this runtime.
    if resolved.is_some() && semantic_model.is_version_hidden_member_access(index_expr) {
        return true;
    }
    match resolved {
        Some(resolved) if resolved.member_id.is_some() => return false,
        Some(_) => {}
        // Only member paths (`a.b.c`) resolve by owner; a call-result prefix (`C.new().x`)
        // has none, so its field is judged by the prefix type alone.
        None if has_member_path(&prefix) => return false,
        None => {}
    }
    if let LuaExpr::NameExpr(name_expr) = &prefix
        && name_expr.get_name_text().is_some_and(|name| {
            matches!(
                name.as_str(),
                "table" | "string" | "math" | "io" | "os" | "coroutine" | "utf8" | "bit32"
            )
        })
    {
        return false;
    }
    let prefix_ty = match &prefix {
        LuaExpr::NameExpr(_) => {
            semantic_model.type_of_expr_at(prefix.get_syntax_id(), prefix.get_range().start())
        }
        _ => semantic_model.type_of_expr(prefix.get_syntax_id()),
    };
    let prefix_ty = resolve_generic_param(semantic_model, &prefix_ty);
    if is_invalid_prefix_type(&prefix_ty) {
        return false;
    }
    let Some(index_key) = index_expr.get_index_key() else {
        return false;
    };
    !is_valid_member(semantic_model, &prefix_ty, &prefix, index_expr, &index_key)
        // The guard is reported; what it proved present is not undefined. An open owner stays in
        // the branch without declaring the member. A computed key is not reported in a condition,
        // so its guarded read still is.
        && (matches!(index_key, LuaIndexKey::Expr(_))
            || !is_guarded_present(semantic_model, index_expr))
}

/// Whether `expr` is a name/index chain, the shape `member_ref_from_index_expr` resolves.
fn has_member_path(expr: &LuaExpr) -> bool {
    let mut current = expr.clone();
    loop {
        let next = match &current {
            LuaExpr::NameExpr(_) => return true,
            LuaExpr::IndexExpr(index) => index.get_prefix_expr(),
            LuaExpr::ParenExpr(paren) => paren.get_expr(),
            _ => return false,
        };
        let Some(next) = next else {
            return false;
        };
        current = next;
    }
}

/// Whether the index expression is a declaration/assignment target rather than a read. Only the
/// target itself: a prefix of one (`x.missing` in `x.missing.y = 1`) is read to reach it.
fn is_definition_index_expr(index_expr: &LuaIndexExpr) -> bool {
    let node = index_expr.syntax();
    let Some(parent) = node.parent() else {
        return false;
    };
    if parent.kind() == LuaSyntaxKind::FuncStat.into() {
        return true;
    }
    LuaAssignStat::cast(parent).is_some_and(|assign| {
        let (vars, _) = assign.get_var_and_expr_list();
        vars.iter()
            .any(|var| var.syntax().text_range() == node.text_range())
    })
}

fn is_invalid_prefix_type(ty: &LuaType) -> bool {
    match ty {
        LuaType::Any
        | LuaType::Unknown
        | LuaType::Table
        | LuaType::Userdata
        | LuaType::Global
        | LuaType::String
        | LuaType::Integer
        | LuaType::Number
        | LuaType::Boolean
        | LuaType::Function
        | LuaType::Thread
        | LuaType::StringConst(_)
        | LuaType::IntegerConst(_)
        | LuaType::FlagConst(..)
        | LuaType::FloatConst(_)
        | LuaType::BooleanConst(_)
        | LuaType::DocStringConst(_)
        | LuaType::DocIntegerConst(_)
        | LuaType::DocBooleanConst(_) => true,
        LuaType::TplRef(tpl) => tpl.get_constraint().is_none(),
        LuaType::Instance(instance) => is_invalid_prefix_type(instance.get_base()),
        _ => false,
    }
}

/// Follows alias definitions until a non-alias type is reached. Returns `None` when the
/// input is not an alias (or when an alias cycle/unresolved target prevents expansion).
fn expand_alias_type(semantic_model: &SemanticModel<'_>, ty: &LuaType) -> Option<LuaType> {
    let mut current = ty.clone();
    let mut visited = Vec::new();
    loop {
        let id = match &current {
            LuaType::Ref(id) | LuaType::Def(id) => id.clone(),
            _ => {
                return if visited.is_empty() {
                    None
                } else {
                    Some(current)
                };
            }
        };
        let def = semantic_model.type_def_of(&id)?;
        if def.kind != TypeDefKind::Alias {
            return if visited.is_empty() {
                None
            } else {
                Some(current)
            };
        }
        if visited.contains(&id) {
            return None;
        }
        visited.push(id.clone());
        current = semantic_model.alias_target(&def)?;
    }
}

fn is_valid_member(
    semantic_model: &SemanticModel<'_>,
    prefix_ty: &LuaType,
    prefix: &LuaExpr,
    index_expr: &LuaIndexExpr,
    index_key: &LuaIndexKey,
) -> bool {
    // Aliases do not have their own member surface; expand before checking so an alias to
    // `unknown`/`any`/`table`/a class/object behaves like the target type.
    if let Some(expanded) = expand_alias_type(semantic_model, prefix_ty) {
        return is_valid_member(semantic_model, &expanded, prefix, index_expr, index_key);
    }
    match prefix_ty {
        LuaType::TableConst(table) => {
            let Some((decl, def)) = table_binding(semantic_model, table.file_id, table.value)
            else {
                // Unbound table: a local export table is still checked against the export surface (old check_export semantics).
                return !is_export_surface_missing(semantic_model, table, index_key)
                    || is_instance_field_of_self(semantic_model, prefix_ty, prefix, index_key);
            };
            // Members of std built-in tables (table/string/...) are not checked for undefined fields.
            if matches!(
                def.name.as_str(),
                "table" | "string" | "math" | "io" | "os" | "coroutine" | "utf8" | "bit32"
            ) {
                return true;
            }
            match def.kind {
                TypeDefKind::Enum => {
                    enum_table_access(semantic_model, Some(&decl), &def, index_key)
                }
                // An alias owns no members, so this dispatch is what expands it to its target
                // (`---@alias List {string}` must behave like `{string}`). Calling
                // `valid_named_member` directly would look up members on the alias itself and
                // reject every access.
                TypeDefKind::Class | TypeDefKind::Alias => {
                    let class_ty = class_lua_type(&def);
                    is_valid_member(semantic_model, &class_ty, prefix, index_expr, index_key)
                }
            }
        }
        LuaType::Array(_) => {
            let key_ty = key_type(semantic_model, index_key);
            key_matches(semantic_model, &key_ty, &LuaType::Integer)
                || is_unknown_key(&key_ty)
                || in_conditional_statement(index_expr)
        }
        LuaType::Generic(generic) => {
            let base = generic.get_base_type_id();
            if base.get_name() != "table" {
                return valid_named_member(
                    semantic_model,
                    prefix_ty,
                    prefix,
                    index_expr,
                    index_key,
                );
            }
            let params = generic.get_params();
            let mut key_ty = key_type(semantic_model, index_key);
            key_ty = resolve_generic_param(semantic_model, &key_ty);
            if is_unknown_key(&key_ty) || is_unconstrained_generic_name(semantic_model, &key_ty) {
                return true;
            }
            params
                .first()
                .is_some_and(|table_key| key_matches(semantic_model, &key_ty, table_key))
                || in_conditional_statement(index_expr)
        }
        LuaType::Ref(_) | LuaType::Def(_) => {
            valid_named_member(semantic_model, prefix_ty, prefix, index_expr, index_key)
        }
        LuaType::Intersection(intersection) => intersection.get_types().iter().any(|component| {
            is_valid_member(semantic_model, component, prefix, index_expr, index_key)
        }),
        LuaType::Union(union) => union.iter().any(|component| {
            is_valid_member(semantic_model, component, prefix, index_expr, index_key)
        }),
        LuaType::Object(object) => {
            let key_ty = key_type(semantic_model, index_key);
            if is_unknown_key(&key_ty) || matches!(index_key, LuaIndexKey::Expr(_)) {
                return true;
            }
            // Index signatures: `{ [string]: V }` / `{ [integer]: V }`.
            if object
                .get_index_access()
                .iter()
                .any(|(table_key, _)| key_matches(semantic_model, &key_ty, table_key))
            {
                return true;
            }
            if let Some(key) = static_member_key(semantic_model, index_key) {
                return semantic_model.member_info(prefix_ty, &key).is_some();
            }
            false
        }
        _ => true,
    }
}

fn valid_named_member(
    semantic_model: &SemanticModel<'_>,
    prefix_ty: &LuaType,
    prefix: &LuaExpr,
    index_expr: &LuaIndexExpr,
    index_key: &LuaIndexKey,
) -> bool {
    // Generic parameter (projected as Ref("T") in M0 scenarios): decide using the constraint type.
    let prefix_ty = resolve_generic_param(semantic_model, prefix_ty);
    if is_unconstrained_generic_name(semantic_model, &prefix_ty) {
        return true;
    }

    // A required module typed by its local's bare name (`local M = setmetatable({}, mt)`), which no
    // type declares: the name lists only the fields written to it. check_export has the table.
    if named_type_def(semantic_model, &prefix_ty).is_none()
        && is_imported_table(semantic_model, prefix)
    {
        return true;
    }

    // Mapped type instance (`Required<T> = { [K in keyof T]: ... }`): allow any static key.
    if let Some(def) = named_type_def(semantic_model, &prefix_ty)
        && is_mapped_alias(semantic_model, &def)
    {
        return true;
    }

    // Accessing an enum variable member via `.` is reported (enum is a value, not a table).
    if let Some(def) = named_type_def(semantic_model, &prefix_ty)
        && def.kind == TypeDefKind::Enum
    {
        // Only the enum's runtime table exposes constructor keys: its own declaration, or its
        // definition type read through another name or a module. An enum-typed value is neither
        // and remains invalid, including in conditions.
        let decl = enum_runtime_decl(semantic_model, prefix, &def);
        return (decl.is_some() || matches!(prefix_ty, LuaType::Def(_)))
            && enum_table_access(semantic_model, decl, &def, index_key);
    }

    let key_ty = key_type(semantic_model, index_key);
    // Index signatures on named types: `@field [string]` / `@field [integer]`.
    if semantic_model
        .applicable_index_infos(&prefix_ty, &key_ty)
        .is_ok_and(|infos| !infos.is_empty())
    {
        return true;
    }

    // Static members are checked directly against the member surface.
    if let Some(key) = static_member_key(semantic_model, index_key)
        && (semantic_model.member_info(&prefix_ty, &key).is_some()
            || attached_global_table_member(semantic_model, &prefix_ty, &key).is_some())
    {
        return true;
    }
    if is_unknown_key(&key_ty) {
        return true;
    }
    // `m[expr]`: dynamic string / enum alias / enum member table identity keys are allowed broadly on named types (keyof/enum parameter scenarios).
    if matches!(index_key, LuaIndexKey::Expr(_))
        && (is_string_key(&key_ty)
            || is_enum_like_key(semantic_model, &key_ty)
            || matches!(key_ty, LuaType::TableConst(_)))
    {
        return true;
    }
    // `[]` inside a conditional expression is allowed broadly (old check_field semantics).
    in_conditional_statement(index_expr) && has_bracket(index_expr)
}

fn enum_table_access(
    semantic_model: &SemanticModel<'_>,
    decl: Option<&Decl>,
    def: &TypeDef,
    index_key: &LuaIndexKey,
) -> bool {
    // Preserve permissive handling of expression keys before static lookup;
    // static_member_key below is never asked to resolve a dynamic expression.
    if matches!(index_key, LuaIndexKey::Expr(_)) {
        return true;
    }
    // Constructor members are owned by the table syntax, not by its variable
    // declaration. Resolve the enum's runtime table (which may be an argument
    // to a constructor such as `local value = constructor { ... }`) and query it there.
    if let Some(SemanticId::Member(table_key)) = semantic_model.enum_table_owner(def)
        && let Some(key) = static_member_key(semantic_model, index_key)
        && semantic_model
            .member_info(
                &LuaType::TableConst(InFiled::new(table_key.file_id, table_key.key_range)),
                &key,
            )
            .is_some()
    {
        return true;
    }
    // `local E = enum { ... }` with an `enum` whose return type is unknown: the definition's own
    // surface still has the literal's fields.
    if let Some(key) = static_member_key(semantic_model, index_key)
        && semantic_model
            .member_info(&semantic_model.type_def_def(def), &key)
            .is_some()
    {
        return true;
    }
    // Keep the existing declaration-owned member/value fallback for entries
    // attached outside the constructor. Constructor keys take precedence above;
    // this fallback preserves the checker's prior acceptance policy.
    let Some(decl) = decl else {
        return false;
    };
    let key_text = index_key.get_path_part();
    let mut accepted: Vec<String> = Vec::new();
    for member_ref in semantic_model.members_of_owner(&decl.id).iter() {
        accepted.push(member_ref.name.to_string());
        if let Some(facts) = semantic_model.file_facts_of(member_ref.file_id)
            && let Some(member) = facts.member_by_id(&member_ref.id)
            && let Some(value_syntax) = member.value_syntax
            && let Some(node) = semantic_model
                .syntax_tree_of(member_ref.file_id)
                .and_then(|tree| value_syntax.to_node_from_root(&tree.get_red_root()))
        {
            let raw = node.text().to_string();
            accepted.push(raw.trim_matches(['"', '\'']).to_string());
        }
    }
    accepted.iter().any(|text| text == &key_text)
}

/// Finds the declaration and the type definition bound to a TableConst.
pub(super) fn table_binding(
    semantic_model: &SemanticModel<'_>,
    file_id: FileId,
    range: TextRange,
) -> Option<(Decl, TypeDef)> {
    let facts = semantic_model.file_facts_of(file_id)?;
    let decl = facts.decl_by_value_range(range)?;
    let def = facts
        .type_defs_by_owner_syntax(decl.owner_syntax?)
        .next()?
        .clone();
    Some((decl.clone(), def))
}

fn class_lua_type(def: &TypeDef) -> LuaType {
    match def.visibility {
        TypeVisibility::Public => LuaType::Ref(LuaTypeDeclId::global(&def.full_name)),
        _ => LuaType::Def(LuaTypeDeclId::file(def.file_id, &def.full_name)),
    }
}

fn key_type(semantic_model: &SemanticModel<'_>, key: &LuaIndexKey) -> LuaType {
    match key {
        LuaIndexKey::Name(_) | LuaIndexKey::String(_) => LuaType::String,
        LuaIndexKey::Integer(_) | LuaIndexKey::Idx(_) => LuaType::Integer,
        LuaIndexKey::Expr(expr) => semantic_model.type_of_expr(expr.get_syntax_id()),
    }
}

fn is_unknown_key(ty: &LuaType) -> bool {
    matches!(
        ty,
        LuaType::Any | LuaType::Unknown | LuaType::Never | LuaType::Table
    ) || matches!(ty, LuaType::Generic(_))
        || matches!(ty, LuaType::TplRef(tpl) if tpl.get_constraint().is_none())
}

fn is_string_key(ty: &LuaType) -> bool {
    match ty {
        LuaType::String
        | LuaType::StringConst(_)
        | LuaType::DocStringConst(_)
        | LuaType::StrTplRef(_) => true,
        LuaType::Union(union) => union.iter().any(is_string_key),
        _ => false,
    }
}

fn numeric_key(ty: &LuaType) -> bool {
    match ty {
        LuaType::Number
        | LuaType::Integer
        | LuaType::IntegerConst(_)
        | LuaType::FloatConst(_)
        | LuaType::FlagConst(..)
        | LuaType::DocIntegerConst(_) => true,
        LuaType::Union(union) => union.iter().any(numeric_key),
        LuaType::MultiLineUnion(union) => match union.to_union() {
            LuaType::Union(union) => union.iter().any(numeric_key),
            _ => false,
        },
        LuaType::Ref(_) | LuaType::Def(_) => false,
        _ => false,
    }
}

/// Whether `key` can be a key of `table<K,V>` (M0: basic expansion of string/integer and unions/aliases).
fn key_matches(semantic_model: &SemanticModel<'_>, key: &LuaType, table_key: &LuaType) -> bool {
    if table_key.is_unknown() || table_key.is_any() {
        return true;
    }
    if let Some(expanded) = expand_alias_type(semantic_model, key) {
        return key_matches(semantic_model, &expanded, table_key);
    }
    match table_key {
        LuaType::String | LuaType::StringConst(_) | LuaType::DocStringConst(_) => {
            // The shape checks miss a key the type check knows is a string: a `(key)` enum
            // (#82), a `---@class Name: string`, a union of string aliases.
            is_string_key(key) || is_compatible(semantic_model, key, table_key)
        }
        LuaType::Integer
        | LuaType::Number
        | LuaType::IntegerConst(_)
        | LuaType::FlagConst(..)
        | LuaType::DocIntegerConst(_) => {
            // Likewise an integer enum (#82); a mixed enum stays rejected.
            numeric_key(key) || is_compatible(semantic_model, key, table_key)
        }
        LuaType::Union(union) => union
            .into_vec()
            .iter()
            .any(|k| key_matches(semantic_model, key, k)),
        LuaType::Ref(_) | LuaType::Def(_) => {
            // Alias / class inheritance: recursive target or parent chain is handled by type_check.
            is_compatible(semantic_model, key, table_key)
        }
        _ => true,
    }
}

/// Unconstrained generic parameter name (`Ref("T")` with no constraint on T in the signature): allow any member access.
fn is_unconstrained_generic_name(semantic_model: &SemanticModel<'_>, ty: &LuaType) -> bool {
    let id = match ty {
        LuaType::Ref(id) | LuaType::Def(id) => id,
        _ => return false,
    };
    if named_type_def(semantic_model, ty).is_some() {
        return false;
    }
    let name = id.get_name();
    semantic_model
        .file_facts()
        .is_some_and(|facts| facts.is_unconstrained_generic_name(name))
}

fn named_type_def(semantic_model: &SemanticModel<'_>, ty: &LuaType) -> Option<TypeDef> {
    let id = match ty {
        LuaType::Ref(id) | LuaType::Def(id) => id,
        LuaType::Generic(generic) => {
            return named_type_def(semantic_model, &LuaType::Ref(generic.get_base_type_id()));
        }
        _ => return None,
    };
    semantic_model.type_def_of(id)
}

/// Whether the alias target is a mapped type (`{ [K in keyof T]: ... }`).
fn is_mapped_alias(semantic_model: &SemanticModel<'_>, def: &TypeDef) -> bool {
    let Some(syntax) = def.alias_type else {
        return false;
    };
    let Some(tree) = semantic_model.syntax_tree_of(def.file_id) else {
        return false;
    };
    let Some(node) = syntax.to_node_from_root(&tree.get_red_root()) else {
        return false;
    };
    matches!(LuaDocType::cast(node), Some(LuaDocType::Mapped(_)))
}

/// Resolve the declaration of an enum runtime table (`Enum.A`), excluding enum-typed values (`p.a`).
/// Both global and local enum runtime tables count as direct references; pure `---@type` variables do not.
fn enum_runtime_decl<'db>(
    semantic_model: &SemanticModel<'db>,
    prefix: &LuaExpr,
    def: &TypeDef,
) -> Option<&'db Decl> {
    let LuaExpr::NameExpr(name_expr) = prefix else {
        return None;
    };
    let decl_id = semantic_model.resolve_name(name_expr.get_position())?;
    let SemanticId::Decl(decl_key) = &decl_id else {
        return None;
    };
    // Globals can resolve to a declaration in another file. Use that file's
    // facts to distinguish the enum's runtime table from an enum-typed value.
    let facts = semantic_model.file_facts_of(decl_key.file_id)?;
    let decl = facts.decl_by_id(&decl_id)?;
    if decl.doc_type_syntax.is_some()
        || !matches!(decl.kind, DeclKind::Global | DeclKind::Local { .. })
    {
        return None;
    }
    let owner_syntax = def.owner_syntax?;
    facts
        .decls_by_owner_syntax(owner_syntax)
        .any(|associated| associated.id == decl_id)
        .then_some(decl)
}

/// A generic parameter reads as its constraint: a constrained `TplRef`, or the `Ref("T")`
/// projection fallback, replaced with the constraint declared in the signature doc.
fn resolve_generic_param<'a>(semantic_model: &'a SemanticModel<'_>, ty: &'a LuaType) -> LuaType {
    let id = match ty {
        LuaType::TplRef(tpl) => return tpl.get_constraint().cloned().unwrap_or_else(|| ty.clone()),
        LuaType::Ref(id) | LuaType::Def(id) => id,
        _ => return ty.clone(),
    };
    if named_type_def(semantic_model, ty).is_some() {
        return ty.clone();
    }
    let name = id.get_name();
    let Some(facts) = semantic_model.file_facts() else {
        return ty.clone();
    };
    // Rich, as the VM reads it: the shell form loses an object constraint's fields.
    if let Some((_, param)) = facts.generic_param_constraints(name).next()
        && let Some(constraint) = param.constraint
    {
        return semantic_model.doc_type_lua_rich(constraint);
    }
    ty.clone()
}

/// Whether a dynamic key is an enum alias / enum union (`event[EventName]`).
fn is_enum_like_key(semantic_model: &SemanticModel<'_>, key_ty: &LuaType) -> bool {
    is_enum_like_key_inner(semantic_model, key_ty, &mut Vec::new())
}

fn is_enum_like_key_inner(
    semantic_model: &SemanticModel<'_>,
    key_ty: &LuaType,
    visited: &mut Vec<LuaTypeDeclId>,
) -> bool {
    match key_ty {
        LuaType::Ref(_) | LuaType::Def(_) => {
            let Some(def) = named_type_def(semantic_model, key_ty) else {
                return false;
            };
            let id = match key_ty {
                LuaType::Ref(id) | LuaType::Def(id) => id,
                _ => return false,
            };
            if visited.contains(id) {
                return false;
            }
            visited.push(id.clone());
            match def.kind {
                TypeDefKind::Enum => true,
                TypeDefKind::Alias => semantic_model
                    .alias_target(&def)
                    .is_some_and(|target| is_enum_like_key_inner(semantic_model, &target, visited)),
                TypeDefKind::Class => false,
            }
        }
        LuaType::Union(union) => union
            .into_vec()
            .iter()
            .any(|component| is_enum_like_key_inner(semantic_model, component, visited)),
        _ => false,
    }
}

/// An unbound TableConst that is the current file's module export table should report UndefinedField for missing members.
fn is_export_surface_missing(
    semantic_model: &SemanticModel<'_>,
    table: &InFiled<TextRange>,
    index_key: &LuaIndexKey,
) -> bool {
    let Some(facts) = semantic_model.file_facts_of(table.file_id) else {
        return false;
    };
    let ModuleExport::Decl { decl, .. } = &facts.module_export else {
        return false;
    };
    let Some(export_decl) = facts.decl_by_id(decl) else {
        return false;
    };
    if export_decl
        .value_expr_syntax
        .is_none_or(|syntax| syntax.get_range() != table.value)
    {
        return false;
    }
    // The export table's own member surface (`export.aaa()` scenario).
    let export_ty = LuaType::TableConst(table.clone());
    if let Some(key) = static_member_key(semantic_model, index_key) {
        return semantic_model.member_info(&export_ty, &key).is_none()
            && !table_may_have_key(semantic_model, table, &key);
    }
    // Dynamic keys are not checked against the export surface.
    false
}

/// `self.name` in a method of an undeclared class whose constructor sets `name`. The class table is
/// what `self` is typed as, but the field is on the instance. `C.name` is still a missing member.
fn is_instance_field_of_self(
    semantic_model: &SemanticModel<'_>,
    class: &LuaType,
    prefix: &LuaExpr,
    index_key: &LuaIndexKey,
) -> bool {
    let LuaExpr::NameExpr(name) = prefix else {
        return false;
    };
    let is_self = semantic_model
        .resolve_name(name.get_position())
        .is_some_and(|decl| {
            semantic_model
                .file_facts()
                .and_then(|facts| facts.decl_by_id(&decl))
                .is_some_and(|decl| decl.is_implicit_self)
        });
    is_self
        && matches!(static_member_key(semantic_model, index_key), Some(LuaMemberKey::Name(name))
            if instances_set_member(semantic_model, class, &name))
}

fn static_member_key(
    semantic_model: &SemanticModel<'_>,
    key: &LuaIndexKey,
) -> Option<LuaMemberKey> {
    match key {
        LuaIndexKey::Name(name) => Some(LuaMemberKey::Name(name.get_name_text().into())),
        LuaIndexKey::String(string) => Some(LuaMemberKey::Name(string.get_value().into())),
        LuaIndexKey::Integer(integer) => match integer.get_number_value() {
            emmylua_parser::NumberResult::Int(idx) => Some(LuaMemberKey::Integer(idx)),
            _ => None,
        },
        LuaIndexKey::Idx(idx) => Some(LuaMemberKey::Integer(*idx as i64)),
        LuaIndexKey::Expr(expr) => {
            type_eval::member_key_from_literal(&semantic_model.type_of_expr(expr.get_syntax_id()))
        }
    }
}

fn has_bracket(index_expr: &LuaIndexExpr) -> bool {
    index_expr
        .syntax()
        .children_with_tokens()
        .any(|child| child.kind() == LuaTokenKind::TkLeftBracket.into())
}

/// Whether the node is in the condition expression of an if/while/for/repeat statement.
fn in_conditional_statement(index_expr: &LuaIndexExpr) -> bool {
    let range = index_expr.get_range();
    for ancestor in index_expr.syntax().ancestors() {
        let kind: LuaSyntaxKind = ancestor.kind().into();
        match kind {
            LuaSyntaxKind::IfStat => {
                if let Some(condition) = emmylua_parser::LuaIfStat::cast(ancestor)
                    .and_then(|stat| stat.get_condition_expr())
                    && condition.get_range().contains_range(range)
                {
                    return true;
                }
            }
            LuaSyntaxKind::WhileStat => {
                if let Some(condition) = emmylua_parser::LuaWhileStat::cast(ancestor)
                    .and_then(|stat| stat.get_condition_expr())
                    && condition.get_range().contains_range(range)
                {
                    return true;
                }
            }
            LuaSyntaxKind::ElseIfClauseStat => {
                if let Some(condition) = emmylua_parser::LuaElseIfClauseStat::cast(ancestor)
                    .and_then(|stat| stat.get_condition_expr())
                    && condition.get_range().contains_range(range)
                {
                    return true;
                }
            }
            LuaSyntaxKind::RepeatStat => {
                if let Some(condition) = emmylua_parser::LuaRepeatStat::cast(ancestor)
                    .and_then(|stat| stat.get_condition_expr())
                    && condition.get_range().contains_range(range)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}
