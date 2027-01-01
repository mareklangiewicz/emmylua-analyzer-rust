# The member flow model (`semantic_model/flow.rs`)

How a member read like `t.x` gets its flow-sensitive type, and what each piece assumes. Read this
before fixing a narrowing bug (need-check-nil, unnecessary-if, a lost guard, a wrong value after a
write), then place the bug in it: name the piece and the assumption it breaks. Written for #43;
line numbers are at fork `4f768591`, "main" means upstream main `41366714`. Per-row corpus
detail (which tree, which line, which build) goes in the tracker issue, not here.

## 1. The read layer picks a subject (`type_of_expr_at_node`, flow.rs)

An `IndexExpr` read is not one query. The read layer (IndexExpr arm, flow.rs) picks
**one member identity** and traces it, then may replace the result from other sources:

| step | source |
|---|---|
| a | `resolve_member(t.x).member_id`, else `narrowed_member_id` (first `member_infos_with_key` id of the prefix's type, non-union prefixes only) |
| b | trace that id: `trace_member(id, access = Some(t.x))` when the file has conditions or complex control, else `type_of_member_access_at` |
| c | the resolved id is a runtime member and the prefix is a declared `Ref/Def/Generic`: the **declared field** of the prefix wins, nil dropped when the trace is more specific |
| d | the resolved id is **not** a runtime member, and some runtime member of the owner with that name has a write before `offset` anywhere (`latest_member_assignment`, by position, not by path): **trace that runtime member** with `type_of_member_at`, i.e. `access = None` |
| e | the prefix's type projects a different, more specific member: that wins |
| f | no member id at all: the VM's flow-insensitive type (`type_of_expr_node`) |

Every exit passes through `guarded_index_type` (the `guarded` closure, fork 8f94b3fe; on main only
the tail does).
Its walk (`guarded_on_all_paths`) is the only one a member with no id gets (a field of an inline `{ x: T }`).
Each path back ends at the first guard that settles it (not nil, or `type(t.x) == 'name'`). A write in a loop between
that guard and the read is one more path, and proves nothing when its value is not known (`loop_writes_since`: the
graph has no back edge in the walk, so positions decide). `type(t.x) ~= 'name'`
only refines the path, since a nil it leaves may be gone by an earlier guard, and it proves no presence for
`LocalTableFlow` (#136).

Assumptions:
- **A1.** One access has one identity. It doesn't: a class field, one runtime member *per write
  site* (`s.desc = "x"` and `s.desc = nil` are two ids), and an access path `(decl, keys)`. Steps
  b–e each trace or project a different one, and the first that answers wins.
- **A2.** A runtime member that was written *somewhere before* the read (step d) holds the read's
  value. Position is not path: the write may sit on a branch the read's path skips.
- **A3.** A member with no id (step f) is the VM's business. The VM types a missing member as `Nil`
  only when `missing_member_is_nil` says so (a class or enum, and no constructor sets the field); a
  table's is `Unknown`.
  Not for a literal that is the default of an `or` (`o.s or {}`, `is_or_default`, #133): the value may be the
  left side, whose unknown type the union drops.

## 2. The subject: what a member trace tracks

`trace_member(model, member, access, tree, flow_id, visited, path)` (flow.rs) tracks one
`SemanticId` (`TraceSubject::Member`, cache.rs), plus the optional read expression `access`.

- With `access = Some`, writes are matched both by id and by access path (`member_write_match`,
  flow.rs: `Exact` / `Invalidates` / `ReplacesOwner` / `Unrelated`), and guards are matched
  syntactically (`same_member_access`).
- With `access = None`, only a write whose `FlowEffect::AssignMember.member` **equals the id** is
  seen (`member_write_match` returns `Unrelated` for everything else).

Assumptions:
- **S1.** `access = None` is safe because the id names every write to the member. False for a
  runtime member: each write site has its own id (see A1).
- **S2.** The entry type (`member_entry_type`) is what the member held before any write on
  the path. With `access = Some` and a `Decl`-owned member, it is the read's flow-insensitive
  type (72c462ea, #41), except in two cases, which keep the old base:
  - the write site is a function statement (`function M:m()`, `defines_a_function`): it defines
    the member, so another method's body reads the function, not an inherited `m?` field;
  - the read's type is a bare `Nil` (or `Unknown`, a re-entered memo): that is the VM's answer for
    a member the owner doesn't declare, not a field type.

  A param's member that the param's type does not declare is `any` (#131): the caller made the table.
  Not `unknown`, which a local initialized by the read takes for "not inferred".

  Otherwise `flow_member_value_type`: for a runtime member owned by a `Decl`, that is
  **the member's own written value** (`type_of_member`), a write that hasn't happened on this path.
  Both exceptions were found on the corpus, not by tests: a broader first rule ("written in the
  reading closure", then "the value is a function") added false hits on tuis and lualine (#41).

## 3. Walking back: collecting guards (`trace_member_uncached`, flow.rs)

From the read's flow node, walk antecedents:

- `Assignment` with an `Exact` write: the result is the written value (with a declared field
  annotation: widened when it fits, else the annotation), finalized with the path's **casts
  only**: guards met before the write are dropped. `ReplacesOwner`: the owner's new field, else the
  entry type (`any` for a field the owner's type does not declare), never the member's own value: its
  write went to the old owner or comes later. `Invalidates`: the member's value type.
- `TrueCondition`/`FalseCondition`: unless `path.ignore_guards` (an assign-target query), push the
  `Narrowing` from `narrow_member_condition` onto `PathState.narrowings`.
- `TagCast`: push a `CastOp` with the narrowing count when met. A cast of the read's owner
  (`---@cast t T` for `t.x`) pushes `CastOp::Narrow(T's field)`: `finalize` narrows whatever the
  walk ends on to it (`narrow_to`, #114).
- A statement with a `FlowEffect::Shrink` of the traced list (`table.remove(L)`, `L[k] = nil` with a key that is
  not a constant; the builder's `shrunk_lists`): push `Narrowing::Shrunk`, which drops the array length that the
  guards and base before it proved (#127). The decl walk does it too, and so do both purity checks of §4. A call
  that only gets the list is no shrink, on purpose. `L[1] = nil` pushes `Narrowing::FirstCleared` instead: the
  other elements stay, but `#L` may be 0 (#124). The graph has no back edges, so a loop's entry carries the
  shrinks of its body and its new lists (`loop_shrunk_lists`): a length proved before the loop ends there, one
  proved inside it does not. A read after a loop that may not run still sees the length from before it.
- `Start`/`Unreachable` or no antecedent: the entry type, finalized with the whole path.

`finalize` applies casts and guards in program order (far to near).

Assumptions:
- **G1.** A guard narrows the member's *value*. Guards that narrow the *owner* by a member
  (`MemberTruthy`, `MemberDiscriminant`) go through `apply_narrowing` on the owner's own trace
  (`filter_type_by_member_truthiness`).
- **G1b.** Owner narrowing by a member test (`if t.k then`, dropping the components of `t` with
  no `k`) works when `t` is a local, not when it is itself a member (`if a.t.k then`): the
  missing-union-member rule (§6) then reports `a.t.k` as `found nil` inside its own guard.
  Fixture: snacks `notifier.lua:700` reduced to a conditional `a.t = size()` (a type without
  `k`), then `a.t.k = v`, then `if a.t.k then use(a.t.k) end`. Found on branch
  `fix-runtime-member-writes`, where `a.t` first reads as the union. **Fixed**: the member trace
  had no owner arm; `narrow_member_condition` now turns `<access>.k` into `MemberTruthy`, as
  `direct_narrow_condition` does for a local (test `test_member_test_narrows_a_member_owner`).
- **G2.** An `Unreachable` node returns the entry type like `Start`. Unlike `walk_decl`,
  the member walk has no `TraceMode::MergeBranch`. Its merge drops a branch whose last node is a
  call that never returns (`live_branches`, #122, #128), but a branch with dead code after such a
  call, or one that ends at `Unreachable`, still contributes to a merge.

## 4. Merges (`walk_member`, flow.rs)

At a `Multiple` antecedent:
1. If every branch is a straight line back to one common node (`local_merge_common`) with
   no write to, guard on, or cast of the member (`member_branch_is_pure`): skip the merge
   and continue at the common node.
2. Else trace each branch with a clone of `visited` and `path`, and `merge_types` the results.
   `None` (cycle, unknown node) is skipped; a `never` branch adds nothing (`merge_types` drops
   it, as the decl walk does).
   A branch straight from a literal condition that never goes that way (`1` being falsy in
   `a and 1 or b`), or one ending in a call that never returns (G2), is dropped first (`live_branches`). An array keeps only the length bound that
   every branch proves (`merge_types`).

Assumptions:
- **M1.** Every branch's answer is about the same subject. True by construction inside one trace,
  but which subject the trace runs on is chosen above it, in the read layer (A1, S1).
- **M3.** A call never returns by its declared `never`, or, for a local function of this file, by its body: no
  `return` and no reachable end (`local_never_returns`, #132). The same rule drops the implicit "returns nothing" at
  the end of a function that ends in such a call.
- **M2.** Guards distribute over the merge: narrowing each branch, then merging, equals narrowing
  the merge. That is what lets the memo (below) apply guards to a cached merged state.

## 5. The memo (`trace_member` / `trace_decl`, flow.rs; `TraceStateKey`, cache.rs)

Key: `(file, subject, flow node)`. For members, the subject includes `access` (the read's syntax
id) and `ignore_guards`, so a member entry is reused only by the same read in one query.

- Off for nodes on a cycle (`tree.is_in_cycle`), and when the path holds a `Correlated` narrowing.
- **The memo holds the state for an empty incoming path.** A query arriving with guards or casts
  computes (or fetches) that state, then `finalize`s its own path on top.
- An entry is `Ready` only if no `InProgress`/`Provisional` entry was read while computing it
  (`is_complete(revision)`); otherwise it is `Provisional`, reused only within the current outer
  query and dropped at its end (`QueryCacheScope`).

On main, the **decl** memo (main flow.rs) has no empty-path split: a hit returns the state
computed with the first query's guards, and a later query's guards are lost. That is upstream
1360. The member memo on main already has the split.

Assumptions:
- **C1.** The state for an empty path depends only on `(node, subject)`. It also depends on which
  queries are in progress when it is computed (`InProgress` reads as `None`), which the
  `Provisional` state contains within one outer query.
- **C2.** M2 holds for every `Narrowing` the path can carry. Upstream 1360 lists the variants it
  checked (`narrows_a_merged_state`); `Correlated` is excluded explicitly.

## 6. After the read: checkers that re-derive member facts

**First: does the checker reach the read layer at all?** §1–5 run only under
`type_of_expr_at` (types.rs → `type_of_expr_at_node`, types.rs). Plain `type_of_expr`
(signature.rs) runs the inference VM: a static member read `t.x` there is `IndexMember(Static)`
(vm.rs), the prefix's VM type indexed, with no member trace. Only a dynamic key (vm.rs) and
a call argument (vm.rs) re-enter flow. So instrumenting §1 for a checker on the VM path shows
nothing fire (#49 looked like this; its cause was the owner's own decl trace, see the table).
`grep -rnE 'type_of_expr_at\(|ResultPack::from_expr' src/check/checker/` lists the checkers that
reach it (`ResultPack::from_expr` calls it); every other checker reads member values without flow.
Some call `type_of_expr` too, so check the call site.

- `member_missing_in_union` (access.rs), used by `param_type_check.rs`: for an
  index-expression argument whose prefix is a union with a component lacking the key, the checker
  reports `found nil` itself. The read's type never contains that `nil`: the read layer takes the
  other components' field type. The fork adds `&& !is_compatible(nil, param)` (upstream 1423).

Assumption:
- **X1.** "A missing member reads as nil" lives in the read type. It doesn't: it lives in three
  other places, which share `missing_member_is_nil`: the VM (A3), the narrowing by a member test
  (`filter_type_by_member_truthiness`) and the checker's special case for a union. The read layer
  gives another answer (the present components' type).

## 7. Widening a local: loop-carried and captured reads (`widen_loop_carried`, flow.rs)

One rule underlies both: a read's type is the join of every value that can reach it. Loops and
closures are the two places where this flow graph misses some of those values, so a read there
gets a stand-in. A stand-in may be wider than the true join (it costs precision); it must not be
narrower (it hides a value that reaches).

- **Loop-carried** (`widen_if_loop_carried`): a read inside a loop that assigns the local, or
  after such a loop in the same function. The graph has no back edges, so the read sees the first
  pass only; the value from before the loop does reach it. Not a fixpoint: no body write is
  evaluated, the value keeps its **kind** instead (`false` → `boolean`, `0` → `integer`).
- **Captured** (`decl_position_type`, `captured` = the `capturing_closure` range): a read that a
  closure writing the local may run before (in the local's own function), or a read inside a
  closure that captures it. Its base is the type **at the declaration**, the initializer's kind
  (716f9638).

`widen_loop_carried` keeps a `nil` beside other values (`string?` stays `string?`) and widens only
a bare `nil`/`never` to `unknown`. It once widened the `nil` inside a union too; the union
absorbs that `unknown`, so `string?` read as `string`: narrower than the value, on every path.

The assumptions, as measured (#72):
- **W1.** Losing a union's `nil` is harmless. False: #72's repro (`local function change()
  value = nil end`, then `value:upper()` after `change()`) missed the `need-check-nil` that 0.25.1
  and upstream report. That read is in the local's own function and reaches the declaration
  along its own flow, so the declaration's `nil` really reaches it. Fixed: it keeps the `nil`.
- **W2.** Keeping the `nil` costs loop reads. Mostly false: the lazy.nvim `view/text.lua:138`
  lines that 92b26137 and 3692eaa2 added are reported by 0.25.1 and upstream alike (there an inner
  `find` may return nil). In the plain correlated pair (`from, to = s:find(p)`, `while from do …
  to + 1`) upstream's hit is false, because a join per variable loses the link, but that loss is
  upstream's design. The old widening instead gave a fork-only false `param-type-mismatch`
  (`integer?` / `number`) there. Both earlier attempts changed the captured path as well, through
  the shared function, and the captured half is where their false hits came from (W3).
  The 12 corpus rows on which the loop path still differs from upstream hold no new fault: each is
  an older rule whose result the old widening hid (5fee5da6 bare local, e16e0870 number join, the
  array-append literal check, #111 by-name call typing). Per-row reductions: #72.
- **W3.** The declaration's type stands for a read inside a capturing closure. False: the code
  often rules the `nil` out *before* the closure exists (neovim `vim/text.lua:204`, `prefix =
  prefix and prefix or ' '`; `treesitter/dev.lua:411`), but the base is still the initializer's
  `string?`. **Still unsound, kept on purpose:** such a read turns a union's `nil` into `unknown`
  (`union_nil_to_unknown`). That hides those false `nil`s and, with them, any true one.

The sound direction for W3 (not started): a captured read's base is the local's type **where the
closure is created** (the flow builder inlines a closure's body at its creation point, so the
backward walk already passes it), joined with the kinds of every write that can run while the
closure may: the closure's own writes, writes in other closures, and the outer writes after the
creation or in a loop around it. It is a new concept for a small gain: fc1704a0, which kept the
`nil` on every captured read, found 1 true hit for 26 false ones (2026-11-20), and the
own-function reads it covered now keep the `nil` anyway (W1). The gain left is unmeasured, so
the policy parks it.

Pins: `test_loop_carried_nullable_keeps_its_nil`, `test_loop_carried_find_pair_keeps_integer_kind`,
`test_closure_read_after_nil_is_ruled_out` (W3, red on 3692eaa2), the `value = nil` row of
`test_correlated_guards_keep_nil_after_captured_write` (W1), and upstream's five #1466
saved-type-guard tests.

## 8. A local's trace has a purpose (`DeclTracePurpose`, cache.rs; `trace_decl`, flow.rs)

One walk answers four questions about a local. The purpose picks where it starts from and what it listens to:

| purpose | base at the declaration | writes | guards | casts | merge |
|---|---|---|---|---|---|
| `ReadValue { capture }` | the local's own type (`decl_position_type`, §7) | the written value; with `capture`, only writes inside it | yes | yes | union |
| `ReadContract(T)` | `T` | end the walk: `T` again, see below | those after the last write | yes | union |
| `AssignTarget(None)` | the declared type | ignored | ignored | yes | intersection |
| `AssignTarget(Some(T))` | `T` | ignored | ignored | yes | intersection |
| `OriginalSignatures(seed)` | the seed's signatures | drop them all (`Unknown`) | only an unreachable branch | remove or drop | the surviving ones |

`ReadContract` asks "if the local could be `T`, what do the guards and casts leave?" Its callers are the callable
candidates (access.rs) and `may_lack_entry` (flow/entry.rs, `checkers.md`).

Assumptions:
- **P1.** `ReadContract` starts from `T` on every path. Two walks have to keep that. At a write it hands over to
  `type_of_decl_assign_contract_at`, which walks on from there as `AssignTarget(Some(T))` for the casts, and then it
  applies the guards met after the write. So a base changed for one of the two purposes is changed for both.
  `DeclPosition` once gave the declaration's own type to both: 9652f7bc fixed `ReadContract`, 2166d781 the other.
- **P2.** A shortcut gives the walk's answer. There are two, and a test that takes one does not run the walk:
  - `type_of_decl_assign_contract_at` returns `T` at once in a file with no `---@cast` (`has_tag_cast`, for the whole
    file). Test a change to `AssignTarget`, or to `ReadContract` past a write, with and without an unrelated
    `---@cast`: the gap 2166d781 closed showed only with one.
  - `type_of_decl_read_at` returns its fallback when the local has no write before the read, no condition, cast or
    branch lies between the declaration and the read, and the read is not a captured one (§7).

## Bug placement (#43 step 3)

| bug | piece, assumption broken | evidence |
|---|---|---|
| #41 conditional member write drops the skip path (main + fork) | §1 step d + §2 S1/S2: the override traces the write site's runtime member with `access = None`; on the path that skips the write, the entry type is that write's own value | instrumented read (fork tip): step b traced the class field and got `string?`; step d replaced it with runtime member `141..145` traced to `String`. Variant `---@field desc? string\|integer` reads `string`, not `string\|integer`, so it isn't step c |
| **new**: straight-line `s.desc = "x"; s.desc = nil` reads `"x"` (main + fork; 0.25.1 `nil`) | same: step d takes the *first* runtime member; with `access = None` the later write (another id) is `Unrelated` | predicted from the #41 mechanism, then confirmed; the reverse order reads `nil` |
| upstream 1360 (decl memo loses a later query's guards) | §5 C1 on main's decl memo: no empty-path split | main `trace_decl` vs fork's; 1360's PR body, oracle build |
| #49 a member written on a returned branch reads that literal after the branch (luagnd onest.lua:174; main + fork) | §3 G1, owner side: `filter_type_by_member_discriminant` dropped, on the false branch of `x.k == lit`, every component whose `k` *may* be `lit`, so `ctx` (`current?: Br`) read `Never` after `if ctx.current == nil then … return end`; the VM read on `Never` then took the runtime member. Rule now: drop only when `k` is a single value overlapping `lit` | instrumented VM `index_member_impl`: owner `ctx` was `Never`, `type_has_member=false`; fixed in 4ea678e9 |
| upstream 1361 (false branch of `res and res.ok` drops `Res`) | §3 G1: owner narrowing by member truthiness asked "can be truthy" on both branches | fixed on the fork in 4c1949d5 (same diff as 1361) |
| #42 `if not t.x then return end` doesn't narrow on main | §1: one of the two guard sources (trace narrowing, `guarded_index_type`) missed this shape on main 41366714/2c400ee2 | **gone upstream**: #42's repro is clean on main 70dbcf4d, 0.25.1 and fork c60fdcd9 (probe 2026-11-20); no port needed, so the fork commit was never identified |
| `self.hunk_cache may be nil` (diffs.nvim `runtime/cache.lua`) | §1 step f + A3/X1, **not** a non-optional field: `self` is the un-annotated `local Cache = {}`, not `diffs.Cache`. `resolve_member` finds owner `Decl(Cache)` and no member id; the VM types the missing member `Nil` | 28-line reduction (`---@class diffs.Cache` beside a bare `local Cache`, constructor `setmetatable({ hunk_cache = {} }, Cache)`) reports on main and fork, clean on 0.25.1; instrumented read: `resolved=(None, Decl(Cache))`, `vm-fallback ty=Nil`. Without the constructor the fork reports `undefined-field` only |
| #114 `---@cast t T` then `t[1]` reads an earlier `t = v`'s field once `t[1]` is written in the function (neovim lsp/util.lua:795; fork, latent upstream) | §3 TagCast: `collect_member_cast` matched only an `IndexExpr` key, so the walk passed an owner cast and reached `ReplacesOwner` at `t = v`. Fixed in 60e4bd20 + 651afbd0: at an owner cast the walk narrows the member's state before the cast by the cast owner's field (ending the walk there, d0d56f72, lost writes before the cast: snacks layout.lua:93; a `nil`-only intersection is no narrowing: conform init.lua:777) | probe grid in #114; corpus ci-c15661c5-1204 (6 lines gone, all agreeing with upstream; none added) |
| missing union member rule (upstream 1423, #40) | §6 X1: the nil is added by the checker, not by the read | access.rs, param_type_check.rs |
| its range on a colon call (which-key `mappings.lua:258:39`) | not flow: `check_arg_pairs` pairs a colon call's receiver with the first argument's range | not traced in this pass |
| #9 which failing constructor field gets reported flips | doesn't fit the flow walk: files are checked serially, so a flip needs per-process order. Leads: hashbrown containers (randomly seeded) in member collection for the table-vs-class check (`type_check/simple_type.rs`, `member_infos`); C1's order dependence would not flip between runs on its own | not traced |

## Fix ranking (#43 step 4)

Status at 2026-11-20 (fork c60fdcd9, upstream main 70dbcf4d), each checked with `gndx emmylua probe`:

1. **Member identity (A1, S1, S2): #41 and the straight-line write bug. Done on the fork**
   (d29ae223, 3ff0d5c6, merged in abe9fd8a): the step-d override traces by the read's access, and
   the straight-line path takes the latest write among the owner's runtime members for that key.
   The entry type for a runtime member read before its write is the S2 rule (72c462ea, narrowed
   in 67e6bfb3: 146 fork-corpus lines removed, 143 of them need-check-nil, all agreeing with 0.25.1).
   #41's repro reads `string?` on the fork, as on 0.25.1. Upstream: PR 1447 (76f8fb50, ready,
   awaiting a maintainer). The straight-line `s.desc = "x"; s.desc = nil` reads `nil` on upstream
   main too.
2. **The memo's empty-path state (C1/C2): upstream 1360.** Fixed on the fork; the upstream PR is
   open and ready. Nothing new to do.
3. **Where "missing member ⇒ nil" lives (A3, X1): the diffs.nvim hits, upstream 1423 (draft).**
   Unifying it (the read's type carries the `nil`, or neither does) deletes the checker's special
   case but moves many hits; corpus-measure before choosing. **Parked**: 1 is done, so this is
   the next fix in the cluster, but it is a choice with a large corpus effect, so it is Marek's.
   Measured 2026-11-20 (#40, branch `x1-union-missing-nil`): nil in the read type plus no
   checker case gives +95 `need-check-nil`, almost all false on module unions (`(M|{…})`, a
   required module's literal component lacks the key). It is blocked on #48 / A3.
4. **Guard sources (G1, G1b, G2): #42, 1361.** 1361 is fixed on the fork (upstream draft open),
   G1b is fixed in 50b21557, and #42 is gone upstream. G2 was #128, fixed with #122 for a branch
   that ends in the never-returning call.
5. **Outside flow: #9 and the colon-call range.** These are separate issues: #9 is open, and the
   colon-call range has no issue yet.
