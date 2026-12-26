//! Fixed-point domain for type inference.
//!
//! Inference is a monotonic fixed point. semantic's `cycle_fn` is a fixed-point iterator, but
//! **convergence must happen on a bounded value domain**. The candidate set (sorted/deduped) is from a finite set,
//! so it converges and cannot grow unboundedly like structural types.

use std::collections::BTreeMap;
use std::sync::Arc;

use emmylua_parser::BinaryOperator;
use smol_str::SmolStr;

use crate::FileId;

/// Convert an exact, in-range floating-point integer without saturating the cast.
pub(crate) fn exact_integer(value: f64) -> Option<i64> {
    (value.fract() == 0.0 && (i64::MIN as f64..i64::MAX as f64).contains(&value))
        .then_some(value as i64)
}

pub(crate) fn checked_integer_arithmetic(op: BinaryOperator, left: i64, right: i64) -> Option<i64> {
    match op {
        BinaryOperator::OpAdd => left.checked_add(right),
        BinaryOperator::OpSub => left.checked_sub(right),
        BinaryOperator::OpMul => left.checked_mul(right),
        BinaryOperator::OpDiv => exact_integer(left as f64 / right as f64),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PrimitiveType {
    Nil,
    Boolean,
    Integer,
    Number,
    String,
    Table,
    Function,
    /// Empty object literal `{}` in docs: structurally an "empty table", not a broad `table`.
    EmptyObject,
}

/// Synthetic identity for anonymous table literals (file + table syntax range). `Ord`; rebuilt when converting to `SemanticId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TableId {
    pub file_id: u32,
    pub start: u32,
    pub end: u32,
}

impl TableId {
    pub fn from_range(file_id: FileId, range: rowan::TextRange) -> Self {
        TableId {
            file_id: file_id.id,
            start: u32::from(range.start()),
            end: u32::from(range.end()),
        }
    }
}

/// Structured function type (`fun<T>(a: number): string`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FunctionShell {
    pub params: Vec<TypeShell>,
    /// Parameter names (aligned with params; `...` is variadic).
    pub param_names: Vec<SmolStr>,
    pub returns: TypeShell,
    /// Per-slot return types (`---@return number, string` = 2 slots).
    pub returns_multi: Vec<TypeShell>,
    /// Generic parameter names for `fun<T, U>(...)` (`T` inside parameters → `Generic("T")`; `TplRef` is built during projection).
    pub generic_params: Vec<SmolStr>,
    /// `async fun(...)` / `sync fun(...)`: 0 = None, 1 = Async, 2 = Sync.
    pub async_state: u8,
    /// `fun(self: ...)` / method definition.
    pub is_colon_define: bool,
    /// Parameters have `...`.
    pub is_variadic: bool,
}

/// Literal constant candidates (bounded: constants appearing in program/docs).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LiteralShell {
    String(SmolStr),
    Integer(i64),
    /// f64 bit pattern (f64 has no Ord; bitwise comparison keeps the domain bounded).
    Float(u64),
    Boolean(bool),
    Nil,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StrTplRef {
    pub prefix: SmolStr,
    pub name: SmolStr,
    pub tpl_index: Option<u32>,
    pub suffix: SmolStr,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GenericInstanceRef {
    pub name: SmolStr,
    pub args: Vec<TypeShell>,
}

/// A field key of a doc object type: `{ x: T }` / `{ ["x"]: T }` name `x`, `{ [1]: T }` integer `1`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ObjectFieldKey {
    Name(SmolStr),
    Integer(i64),
}

/// Doc object type (`{ x: T, [K]: V }`): fields by key, plus key-type → value-type index pairs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjectShell {
    pub fields: BTreeMap<ObjectFieldKey, TypeShell>,
    pub index_access: Vec<(TypeShell, TypeShell)>,
}

/// Type candidates. Bounded: primitives / name strings / generic names / synthetic table ids / generic instances (sets appearing in the program).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TypeShell {
    None,
    Primitive(PrimitiveType),
    Named(SmolStr),
    /// Generic parameter reference (`T` bound to GenericParam; represented by name before instantiation).
    Generic(SmolStr),
    /// Anonymous table literal (members collected under a synthetic owner).
    Table(TableId),
    /// Generic instantiation: `Box<number>` → base type name + argument types.
    GenericInstance(Arc<GenericInstanceRef>),
    /// Array: `T[]` → base type (the carrier used by unify to infer `T`).
    Array(Arc<TypeShell>),
    /// Variadic: `T...` → base type.
    Variadic(Arc<TypeShell>),
    /// Ordered result slots, with an optional expanding final slot.
    /// `return true, ...` with integer varargs keeps
    /// `Multi([Boolean, Repeat(Integer)])`, rather than `Boolean | Integer`.
    Multi(Vec<TypeShell>),
    /// Repeated runtime values; tuple values do not expand into their fields.
    Repeat(Arc<TypeShell>),
    /// Tuple: `[number, string]` → per-slot types.
    Tuple(Vec<TypeShell>),
    /// Doc object type: `{ x: T }` → its fields and index pairs.
    Object(Arc<ObjectShell>),
    Union(Vec<TypeShell>),
    Function(Arc<FunctionShell>),
    /// String template type (`` `T` `` / `` `prefix.T` ``): string arguments replace placeholder names.
    StrTpl(Arc<StrTplRef>),
    /// Literal constants (`1` / `"a"` / `true` / `nil`).
    Literal(LiteralShell),
    /// `---@module "name"` annotation: module reference (points directly to the target file).
    ModuleRef(FileId),
}

impl TypeShell {
    pub fn is_unknown(&self) -> bool {
        matches!(self, TypeShell::None)
    }

    /// The alternatives of this shell: a union's members, nothing for unknown, else itself.
    pub fn members(&self) -> &[TypeShell] {
        match self {
            TypeShell::None => &[],
            TypeShell::Union(members) => members,
            other => std::slice::from_ref(other),
        }
    }

    /// Union merge: flatten nested unions, remove `None`, deduplicate, and
    /// collapse one/zero-member unions. This is the canonicalizing constructor
    /// for `TypeShell::Union`.
    pub fn merge(&mut self, shell: TypeShell) {
        if shell.is_unknown() {
            return;
        } else if self.is_unknown() {
            *self = shell;
            return;
        }

        // A union's members are already flat and distinct: only the new ones need checking.
        let mut members = match std::mem::replace(self, TypeShell::None) {
            TypeShell::Union(members) => members,
            other => vec![other],
        };
        collect_union_members(shell, &mut members);
        *self = type_shell_from_union_members(members);
    }

    pub fn from_function(
        params: Vec<TypeShell>,
        param_names: Vec<SmolStr>,
        returns: TypeShell,
        returns_multi: Vec<TypeShell>,
        generic_params: Vec<SmolStr>,
        async_state: u8,
        is_colon_define: bool,
        is_variadic: bool,
    ) -> Self {
        Self::Function(Arc::new(FunctionShell {
            params,
            param_names,
            returns,
            returns_multi,
            generic_params,
            async_state,
            is_colon_define,
            is_variadic,
        }))
    }

    /// First value produced by this shell in a single-value context.
    ///
    /// `Multi` rows contribute their first slot; a union of rows contributes the
    /// union of each row's first slot, unknown if one of them is. `Repeat` values
    /// and non-row shells are returned unchanged (matching the pre-tree
    /// candidate-set behavior). A finite row with no slots yields `nil`.
    pub fn first_result(self) -> TypeShell {
        match self {
            TypeShell::None => TypeShell::None,
            TypeShell::Multi(slots) => slots
                .into_iter()
                .next()
                .map(TypeShell::first_result)
                .unwrap_or(TypeShell::Primitive(PrimitiveType::Nil)),
            TypeShell::Union(members) => {
                merge_slots(members.into_iter().map(TypeShell::first_result))
            }
            TypeShell::Variadic(base) => match unwrap_shell_arc(base) {
                TypeShell::Tuple(types) => types.into_iter().next().unwrap_or(TypeShell::None),
                other => other,
            },
            TypeShell::Repeat(base) => unwrap_shell_arc(base),
            other => other,
        }
    }

    /// Value produced by this shell at result slot `index` in a multi-assignment
    /// context. Missing slots in a finite result row are `nil`; unions keep each
    /// alternative's slot. `TypeShell::None` stays unknown at slot 0 instead of
    /// being reported as a missing (`nil`) value.
    pub fn result_slot(self, index: usize) -> Option<TypeShell> {
        match self {
            TypeShell::None => (index == 0).then_some(TypeShell::None),
            TypeShell::Multi(slots) => {
                // A row with no slots gives nil, as in `first_result`.
                let Some(last_idx) = slots.len().checked_sub(1) else {
                    return Some(TypeShell::Primitive(PrimitiveType::Nil));
                };
                if index < last_idx {
                    return slots.into_iter().nth(index).map(TypeShell::first_result);
                }
                let last = slots.into_iter().nth(last_idx)?;
                let offset = index - last_idx;
                let expands = matches!(last, TypeShell::Variadic(_) | TypeShell::Repeat(_));
                match last.result_slot(offset) {
                    Some(slot) => Some(slot),
                    None if !expands => Some(TypeShell::Primitive(PrimitiveType::Nil)),
                    None => None,
                }
            }
            TypeShell::Union(members) => {
                let slots: Vec<_> = members
                    .into_iter()
                    .map(|member| member.result_slot(index))
                    .collect();
                if !slots.iter().any(Option::is_some) {
                    return None;
                }
                Some(merge_slots(slots.into_iter().map(|slot| {
                    slot.unwrap_or(TypeShell::Primitive(PrimitiveType::Nil))
                })))
            }
            // `T...` bound to several rows holds a union of tuples: each gives its own slot.
            TypeShell::Variadic(base) => Some(merge_slots(base.members().iter().map(|value| {
                match value {
                    TypeShell::Tuple(types) => types
                        .get(index)
                        .cloned()
                        .map(TypeShell::first_result)
                        .unwrap_or(TypeShell::Primitive(PrimitiveType::Nil)),
                    other => other.clone().first_result(),
                }
            }))),
            TypeShell::Repeat(base) => Some(unwrap_shell_arc(base).first_result()),
            other if index == 0 => Some(other),
            _ => Some(TypeShell::Primitive(PrimitiveType::Nil)),
        }
    }

    pub fn any<F>(&self, mut f: F) -> bool
    where
        F: FnMut(&TypeShell) -> bool,
    {
        if let TypeShell::Union(u) = self {
            u.iter().any(&mut f)
        } else {
            f(self)
        }
    }
}

/// One result slot over several rows. A row whose value is unknown makes the slot unknown:
/// `return 1, x` beside `return 2` is not `nil` in slot 1.
fn merge_slots(slots: impl Iterator<Item = TypeShell>) -> TypeShell {
    let mut out = TypeShell::None;
    for slot in slots {
        if slot.is_unknown() {
            return TypeShell::None;
        }
        out.merge(slot);
    }
    out
}

fn unwrap_shell_arc(shell: Arc<TypeShell>) -> TypeShell {
    Arc::try_unwrap(shell).unwrap_or_else(|arc| (*arc).clone())
}

fn collect_union_members(shell: TypeShell, members: &mut Vec<TypeShell>) {
    match shell {
        TypeShell::None => {}
        TypeShell::Union(nested) => {
            for member in nested {
                collect_union_members(member, members);
            }
        }
        other => {
            if !members.contains(&other) {
                members.push(other);
            }
        }
    }
}

fn type_shell_from_union_members(mut members: Vec<TypeShell>) -> TypeShell {
    match members.len() {
        0 => TypeShell::None,
        1 => members.pop().expect("len checked"),
        _ => TypeShell::Union(members),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn nil() -> TypeShell {
        TypeShell::Primitive(PrimitiveType::Nil)
    }

    fn int() -> TypeShell {
        TypeShell::Primitive(PrimitiveType::Integer)
    }

    fn string() -> TypeShell {
        TypeShell::Primitive(PrimitiveType::String)
    }

    #[test]
    fn result_slot_scalar_missing_slot_is_nil() {
        assert_eq!(int().result_slot(0), Some(int()));
        assert_eq!(int().result_slot(1), Some(nil()));
        assert_eq!(int().result_slot(5), Some(nil()));
    }

    #[test]
    fn result_slot_unknown_shell_keeps_unknown_at_first_slot() {
        assert_eq!(TypeShell::None.result_slot(0), Some(TypeShell::None));
        assert_eq!(TypeShell::None.result_slot(1), None);
    }

    #[test]
    fn result_slot_finite_multi_pads_missing_slots_with_nil() {
        let row = TypeShell::Multi(vec![int(), string()]);
        assert_eq!(row.clone().result_slot(0), Some(int()));
        assert_eq!(row.clone().result_slot(1), Some(string()));
        assert_eq!(row.result_slot(2), Some(nil()));
    }

    #[test]
    fn result_slot_multi_with_unknown_last_slot_keeps_it_unknown() {
        let row = TypeShell::Multi(vec![int(), TypeShell::None]);
        assert_eq!(row.clone().result_slot(0), Some(int()));
        assert_eq!(row.clone().result_slot(1), Some(TypeShell::None));
        assert_eq!(row.result_slot(2), Some(nil()));
    }

    #[test]
    fn result_slot_union_keeps_alternatives_and_missing_slots() {
        let row = TypeShell::Union(vec![int(), TypeShell::Multi(vec![int(), string()])]);
        assert_eq!(row.clone().result_slot(0), Some(int()));
        let mut expected_second = TypeShell::None;
        expected_second.merge(nil());
        expected_second.merge(string());
        assert_eq!(row.clone().result_slot(1), Some(expected_second));
        assert_eq!(row.result_slot(2), Some(nil()));

        let scalar_union = TypeShell::Union(vec![int(), string()]);
        assert_eq!(scalar_union.result_slot(1), Some(nil()));
    }

    #[test]
    fn result_slot_union_with_an_unknown_row_slot_is_unknown() {
        let rows = TypeShell::Union(vec![TypeShell::Multi(vec![int(), TypeShell::None]), int()]);
        assert_eq!(rows.clone().result_slot(0), Some(int()));
        assert_eq!(rows.result_slot(1), Some(TypeShell::None));
    }

    #[test]
    fn first_result_union_with_an_unknown_first_slot_is_unknown() {
        let known = TypeShell::Multi(vec![nil(), string()]);
        let unknown = TypeShell::Multi(vec![TypeShell::None, int()]);
        let union = TypeShell::Union(vec![known.clone(), unknown]);
        assert_eq!(union.clone().first_result(), TypeShell::None);
        assert_eq!(union.clone().first_result(), union.result_slot(0).unwrap());
        let empty = TypeShell::Multi(Vec::new());
        assert_eq!(TypeShell::Union(vec![known, empty]).first_result(), nil());
    }

    #[test]
    fn result_slot_empty_row_is_nil() {
        let row = TypeShell::Multi(Vec::new());
        assert_eq!(row.clone().result_slot(0), Some(nil()));
        assert_eq!(row.result_slot(1), Some(nil()));
    }

    #[test]
    fn result_slot_variadic_over_a_union_of_tuples_takes_each_ones_slot() {
        let rows = TypeShell::Variadic(Arc::new(TypeShell::Union(vec![
            TypeShell::Tuple(vec![int(), string()]),
            TypeShell::Tuple(vec![string()]),
        ])));
        assert_eq!(
            rows.clone().result_slot(0),
            Some(TypeShell::Union(vec![int(), string()]))
        );
        assert_eq!(
            rows.result_slot(1),
            Some(TypeShell::Union(vec![string(), nil()]))
        );
    }

    #[test]
    fn result_slot_variadic_and_repeat_tails() {
        let repeated_row = TypeShell::Multi(vec![
            TypeShell::Primitive(PrimitiveType::Boolean),
            TypeShell::Repeat(Arc::new(int())),
        ]);
        assert_eq!(repeated_row.clone().result_slot(1), Some(int()));
        assert_eq!(repeated_row.result_slot(5), Some(int()));

        let variadic = TypeShell::Variadic(Arc::new(int()));
        assert_eq!(variadic.clone().result_slot(0), Some(int()));
        assert_eq!(variadic.result_slot(4), Some(int()));

        let tuple_variadic = TypeShell::Variadic(Arc::new(TypeShell::Tuple(vec![int(), string()])));
        assert_eq!(tuple_variadic.clone().result_slot(0), Some(int()));
        assert_eq!(tuple_variadic.clone().result_slot(1), Some(string()));
        assert_eq!(tuple_variadic.result_slot(2), Some(nil()));
    }
}
