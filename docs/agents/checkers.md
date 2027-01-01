# Where a diagnostic is decided

Per diagnostic code, the hand-offs between files that grep alone doesn't show: which function
decides *whether* a hit is reported, and which decides *where* and with *what message*. Paths are
under `crates/emmylua_code_analysis/src/`. Add a code here when a session had to trace it.

## `assign-type-mismatch`

1. `check/checker/assign_type_mismatch.rs`: walks `local`, assignment and `return` statements, and
   table fields with their own doc type (`check_inline_table_fields`). Every value goes through
   `check_value_against`.
2. `check_value_against` first asks `check/checker/check_field.rs` `table_literal_mismatches`
   about a table literal value. That walk reports only **nested** literals (a field whose value is
   itself a `{ … }`), plus missing and injected fields. If it reports anything, step 3 is skipped.
3. Otherwise the whole value goes to `is_compatible` / `check_type_at`. On failure,
   `add_mismatch` re-runs `check_type_at` with detail and, given a
   `TypeCheckFailReason::TypeNotMatchAtField`, moves the diagnostic onto that one field's entry.
   So **one** hit per literal, on the first field that fails.
4. That field comes from `semantic_model/type_check/simple_type.rs` `check_table_record`, which
   checks a literal against an object (`{ [1]: T }`) and against a class (`class_fields` turns it
   into a `LuaObjectType` first). It walks the fields in key order (#59: hash order made the line
   move between runs). `check_constructor_value` builds the `TypeNotMatchAtField`.

## `param-type-mismatch` on a table-literal argument

`check/checker/param_type_check.rs` `table_argument_mismatches` reports the whole literal when
`check_type_at(literal, expected)` returns any `Err`, `Unresolved` included. When the field types
look compatible, ask `semantic_model::type_check::check_type_detail(model, actual, expected)` for
the reason first. `Unresolved` comes from an expected type that reaches an undeclared name (an
alias of `Missing|{…}`) or a recursive alias, and is reported on purpose: upstream 1361c218's
recursive-alias tests (`test_recursive_scalar_alias_rejects_table_arguments`) pin it (#84).

## Generic binding from call args (`param-type-mismatch`, `V` left unbound)

`semantic_model/infer/overload.rs` converts each arg before unifying it with the param (a table
literal becomes an array through `table_literal_as_array` only for an `Array` param). Std's own
signatures are the heaviest callers of that path: `ipairs` and `pairs` (`resources/std/global.lua`)
and `table.remove` (`resources/std/table.lua`) take `V[] | table<integer, V> | …` unions. Before a
corpus run of a binding change, grep `resources/std/*.lua` for the param shape it touches: #50's
+33 corpus lines came almost entirely through those three.

## Generic ids (a generic bound or substituted wrong)

A class's doc generics and a method's own doc generics both lower to `Type(index)`, so index
bindings for `C<X, …>` collide with a method's first generics (#71: vim.Iter `fold`'s `A` took
`V1`). Inside a method, the class generics it names are named `Ref`s, substituted by name. A
function field's `generic_params` (`---@field f fun(v: T): T`) also lists the class's generics, so a
"method's own generics" filter has to drop names the class declares: shadowing every listed generic
inside `unify::substitute` broke 11 tests. 99282893 filters in `semantic_model/member.rs` instead.

## Argument/param alignment (which param an argument meets)

A colon call and a colon definition each shift the receiver, so argument `i` meets a different
param per cell. 0.25.1 aligned the call once, up front (`build_call_constraint_context`: it
inserted a `self` param for a dot call to a colon method, or the receiver as argument 0 for a
colon call to a plain function), and plain index pairing was right after that. Upstream's rewrite
(3474c99d) dropped that step, so each site aligns for itself, and a site that pairs by plain index
is wrong in two cells (#75).

The fork's shared rule is `CallAlignment` in `semantic_model/infer/call_alignment.rs`, one variant per cell,
decided once per candidate by `CallAlignment::of(func, colon_call)`:
- `Plain`: argument `i` fills param `i`. `ReceiverIsSelf`: a colon call's receiver fills a first param
  that is `self` (`first_param_is_self`: a param named `self`, `SelfInfer`, or `Ref("self")` from
  `---@param x self`). `ReceiverIsParam0`: a colon call's receiver fills a plain function's param 0
  and is checked against it (`o:f(x)` on `function M.f(a, x)`). `ArgIsReceiver`: a dot call's
  argument 0 is a colon method's receiver and fills no param.
- `param_of(i)` / `param(params, i)`: the param argument `i` fills, or its declared type (`None`
  for `ArgIsReceiver`'s receiver); `arg_of(p)`: the argument that fills param `p`; `receiver_param(params)`: `ReceiverIsParam0`'s param 0, which the
  receiver is checked against; `explicit_params` / `explicit_args`: the two slices a site that pairs
  in order zips.

A call as the last argument spreads its results: the first param past the explicit arguments takes its second
result, the next its third, in every cell (`param_type_check.rs` `check_arg_pairs`, #109). A param that no row of
results surely reaches is `param_count.rs`'s to report. A repeating tail proves nothing: `s:match('(%d)')` is
`string?...` and gives one value, so reading it as filling the next param gave six false hits in the corpus and no true one.

The sites on the rule: `grep -rn CallAlignment crates/ --exclude='*_test.rs'`. One reads it
differently: `overload.rs` `match_call_candidate_impl` still prepends a `ReceiverIsParam0` receiver
as argument 0 when its type is known, as 0.25.1 did. A new site that pairs arguments with params
reads `CallAlignment`, with a test per cell: a hand-written argument → param map that reused the
param → argument offsets was #76's bug, and in `vm.rs`, #77's.

## `unnecessary-if` / `unnecessary-assert` ("always truthy") on an index read

A `t[k]` on a `table<K, V>` (or `{ [K]: V }`, `---@field [K] V`) has the type `V`, with no nil, so uses of it are not
`need-check-nil`. That type says nothing about the entry being there, so both checkers also ask
`semantic_model/flow/entry.rs` `may_lack_entry` before they call a condition truthy. It adds the nil back and lets
the existing walks remove it: `guarded_index_type` for a read, `ReadContract` for a local that holds one. Coarse on
purpose: one such read among a local's writes counts for all its reads. `T[]` is not involved, it reads `T?`.
Not covered: `t[k] or d` still has the type `V` alone, without `d`'s.

## `undefined-field` / `need-check-nil` / "always falsy" on `self.x` that only a constructor sets

`self` in `function C:m()` has the type of the class `C`, and a field only the constructor sets is not a member of it.
`semantic_model/member.rs` `instances_set_member` asks the file's `setmetatable(obj, C)` calls instead (`self` or
`{ __index = C }` as the metatable count too). The VM then reads the field as `unknown`, not `nil`, for `C.x` as well.
For a class without `---@class`, `undefined-field` accepts it on `self` alone, so in a table the module returns `C.x` and
a misspelt `self.x` are still reported. For a `---@class` the field stays undefined (its declared fields decide), but it
is no proof of nil (`missing_member_is_nil`); the constructors are looked for in each file that declares the class or
one it extends.

## `undefined-field` on a required module (#138)

Two checkers judge `m.x` for `local m = require('mod')`: `undefined_field.rs` by the type of `m`, `check_export.rs` by the
table the module returns, which it leaves alone when the first one reports. A module's table is known only when its file
shows every way it gets fields. `semantic_model/member.rs` `table_may_have_key` is the one place that decides it, for both
checkers and for the VM's `nil` on a missing member: a computed-key write (`FileFacts::computed_keys_of`) opens the keys
its type admits, an `__index` function or unknown value opens all, an `__index` table adds that table's, and a table
assigned to the exported local later adds its own. A `---@class` table is not involved: its declared fields decide.
The same answer holds for `inject-field`. The assignments are not ordered: a value set after the `return` counts too.

## `redundant-return-value` / `missing-return-value`

1. `check/checker/check_return_count.rs`: for each closure, `return_expectation_of` turns the
   declared return into a `min`/`max` count. A declared `nil` (or a field typed `fun()` with no
   return list) means "at most 0".
2. The declared return comes from `declared_return_type`: the closure's own `---@return` wins; a
   closure with `---@overload`s and no `---@return` is skipped; otherwise it asks
   `semantic_model/signature.rs` `expected_member_signatures_for_closure` and needs exactly one
   signature.
3. `expected_member_signatures_for_closure` looks, in order, at a `---@type` on the local, an
   inline `---@type` on a table field, the closure's own overloads, and then the member's owner
   type. For a table-literal field (`SemanticId::Member`) it tries `expected_table_of_closure` and
   then falls back to `type_of_decl` of the local the literal initializes. On an un-annotated
   literal that type is the literal itself, so the closure is checked against **its own inferred
   signature** (#108): the check can only report what inference got wrong.
4. That inferred return is `semantic_model/infer/vm.rs` `compute_closure_return_type_with_env`, which joins each
   `return`'s slots. An `unknown`/`any` return is an alternative like the others (`return nil` plus `return p`
   infers `unknown?`, #107), except when it only waits for a recursive call. The index-time shell
   (`semantic_db/query.rs` `signature_returns`) gives up to unknown instead, so the VM decides.

## `type-not-found` on a description that starts with `in`

`---@field size integer in bytes` reports `Type 'bytes' not found`. The cause is in the parser,
not a checker: `in` is a binary type operator (`aType in bType`, `emmylua_parser/src/kind/mod.rs`
`LuaTypeBinaryOperator::In`), so `integer in bytes` is read as one type. No other common first
word does this (`of`, `or`, `and`, `is`, `as`, `not`, `to`, `for`, `the` were probed). 0.25.1,
upstream 21fd0142 and fork fea9ffdf all behave the same, so it is by design, not a regression.
In our annotations, start such a description with `#` (`---@field size integer # in bytes`).

## A hit that depends on file order

Symptom: a hit comes and goes between runs of one binary on different checkouts (two CI runners),
while local reruns agree. A member with several same-key entries is read first-match in file-id
order (`member_info`; for a module, `semantic_db/query.rs` `merge_canonical_members`), and file ids
follow the load order. The usual trigger is a test's mock beside the annotated definition
(`util.system = function(cb) end` next to `function M.system`): when the mock wins, a callback loses
its param types. Measurements: #113.

- **Load order is the path order.** `vfs/loader.rs` sorts the workspace walk by file name
  (5fb08c9a), so a flip now follows a path: reproduce it by moving a file to a path that sorts
  differently (`a/spec.lua` vs `z/spec.lua`).
- **A module's own file wins.** `merge_canonical_members` puts the module's own file first
  (b7af797c), in either order. Globals and `@class` members are still first-match by path: a spec
  that sorts first and writes `Util.system = …` to a global `Util` wins over the definition.
- **Test with one `def_files` batch per order**, as `emmylua_check` loads a workspace
  (`test_callback_param_typed_by_the_annotated_member_in_any_file_order`). One `def_file` per file
  stayed GREEN on #113's bug in both orders.
- **The loop on a real tree:** `gndx emmylua corpus shuffle TREE BINARY` checks the tree in several
  creation orders; a count that changes between seeds is an order dependence. With the sorted
  walk, only an order dependence inside the engine can still vary.
