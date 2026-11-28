# The member flow model (`semantic_model/flow.rs`)

How a member read like `t.x` gets its flow-sensitive type, and what each piece assumes. Read this
before fixing a narrowing bug (need-check-nil, unnecessary-if, a lost guard, a wrong value after a
write), then place the bug in it: name the piece and the assumption it breaks. Written for #43;
line numbers are at fork `4f768591`, "main" means upstream main `41366714`.

## 1. The read layer picks a subject (`type_of_expr_at_node`, flow.rs:987)

An `IndexExpr` read is not one query. The read layer (IndexExpr arm, flow.rs:999–1213) picks
**one member identity** and traces it, then may replace the result from other sources:

| step | source | where |
|---|---|---|
| a | `resolve_member(t.x).member_id`, else `narrowed_member_id` (first `member_infos_with_key` id of the prefix's type, non-union prefixes only) | 1006, 3531 |
| b | trace that id: `trace_member(id, access = Some(t.x))` when the file has conditions or complex control, else `type_of_member_access_at` | 1012–1028 |
| c | the resolved id is a runtime member and the prefix is a declared `Ref/Def/Generic`: the **declared field** of the prefix wins, nil dropped when the trace is more specific | 1065–1090 |
| d | the resolved id is **not** a runtime member, and some runtime member of the owner with that name has a write before `offset` anywhere (`latest_member_assignment`, by position, not by path): **trace that runtime member** with `type_of_member_at`, i.e. `access = None` | 1118–1147 |
| e | the prefix's type projects a different, more specific member: that wins | 1150–1188 |
| f | no member id at all: the VM's flow-insensitive type (`type_of_expr_node`) | 1199 |

Every exit passes through `guarded_index_type` (the `guarded` closure, fork 8f94b3fe; on main only
the tail does).

Assumptions:
- **A1.** One access has one identity. It doesn't: a class field, one runtime member *per write
  site* (`s.desc = "x"` and `s.desc = nil` are two ids), and an access path `(decl, keys)`. Steps
  b–e each trace or project a different one, and the first that answers wins.
- **A2.** A runtime member that was written *somewhere before* the read (step d) holds the read's
  value. Position is not path: the write may sit on a branch the read's path skips.
- **A3.** A member with no id (step f) is the VM's business. The VM types a missing member of a
  table as `Nil`.

## 2. The subject: what a member trace tracks

`trace_member(model, member, access, tree, flow_id, visited, path)` (flow.rs:3152) tracks one
`SemanticId` (`TraceSubject::Member`, cache.rs:244), plus the optional read expression `access`.

- With `access = Some`, writes are matched both by id and by access path (`member_write_match`,
  flow.rs:2161: `Exact` / `Invalidates` / `ReplacesOwner` / `Unrelated`), and guards are matched
  syntactically (`same_member_access`).
- With `access = None`, only a write whose `FlowEffect::AssignMember.member` **equals the id** is
  seen (`member_write_match` returns `Unrelated` for everything else, 2170–2172).

Assumptions:
- **S1.** `access = None` is safe because the id names every write to the member. False for a
  runtime member: each write site has its own id (see A1).
- **S2.** The entry type (`member_entry_type`, 748) is what the member held before any write on
  the path. With `access = Some` and a `Decl`-owned member, it is the read's flow-insensitive
  type (72c462ea, #41), except in two cases, which keep the old base:
  - the write site is a function statement (`function M:m()`, `defines_a_function`): it defines
    the member, so another method's body reads the function, not an inherited `m?` field;
  - the read's type is a bare `Nil` (or `Unknown`, a re-entered memo): that is the VM's answer for
    a member the owner doesn't declare, not a field type.

  Otherwise `flow_member_value_type` (692): for a runtime member owned by a `Decl`, that is
  **the member's own written value** (`type_of_member`), a write that hasn't happened on this path.
  Both exceptions were found on the corpus, not by tests: a broader first rule ("written in the
  reading closure", then "the value is a function") added false hits on tuis and lualine (#41).

## 3. Walking back: collecting guards (`trace_member_uncached`, flow.rs:3216)

From the read's flow node, walk antecedents:

- `Assignment` with an `Exact` write: the result is the written value (with a declared field
  annotation: widened when it fits, else the annotation), finalized with the path's **casts
  only**: guards met before the write are dropped (3260–3283). `Invalidates`/`ReplacesOwner`:
  the owner's new field or the member's value type.
- `TrueCondition`/`FalseCondition`: unless `path.ignore_guards` (an assign-target query), push the
  `Narrowing` from `narrow_member_condition` (4903) onto `PathState.narrowings` (2425).
- `TagCast`: push a `CastOp` with the narrowing count when met.
- `Start`/`Unreachable` or no antecedent: the entry type, finalized with the whole path.

`finalize` (3398) applies casts and guards in program order (far to near).

Assumptions:
- **G1.** A guard narrows the member's *value*. Guards that narrow the *owner* by a member
  (`MemberTruthy`, `MemberDiscriminant`) go through `apply_narrowing` on the owner's own trace
  (`filter_type_by_member_truthiness`, 6238).
- **G1b.** Owner narrowing by a member test (`if t.k then`, dropping the components of `t` with
  no `k`) works when `t` is a local, not when it is itself a member (`if a.t.k then`): the
  missing-union-member rule (§6) then reports `a.t.k` as `found nil` inside its own guard.
  Fixture: snacks `notifier.lua:700` reduced to a conditional `a.t = size()` (a type without
  `k`), then `a.t.k = v`, then `if a.t.k then use(a.t.k) end`. Found on branch
  `fix-runtime-member-writes`, where `a.t` first reads as the union. **Fixed**: the member trace
  had no owner arm; `narrow_member_condition` now turns `<access>.k` into `MemberTruthy`, as
  `direct_narrow_condition` does for a local (test `test_member_test_narrows_a_member_owner`).
- **G2.** An `Unreachable` node returns the entry type like `Start` (3314). Unlike `walk_decl`,
  the member walk has no `TraceMode::MergeBranch`, so a branch that ends at `Unreachable` still
  contributes to a merge. Not yet tied to a bug: note it when placing one.

## 4. Merges (`walk_member`, flow.rs:6652)

At a `Multiple` antecedent:
1. If every branch is a straight line back to one common node (`local_merge_common`, 6400) with
   no write to, guard on, or cast of the member (`member_branch_is_pure`, 6586): skip the merge
   and continue at the common node.
2. Else trace each branch with a clone of `visited` and `path`, and `merge_types` the results.
   `None` (cycle, unknown node) is skipped; a `never` branch is not filtered out (the decl walk
   filters it).

Assumptions:
- **M1.** Every branch's answer is about the same subject. True by construction inside one trace,
  but which subject the trace runs on is chosen above it, in the read layer (A1, S1).
- **M2.** Guards distribute over the merge: narrowing each branch, then merging, equals narrowing
  the merge. That is what lets the memo (below) apply guards to a cached merged state.

## 5. The memo (`trace_member` / `trace_decl`, flow.rs:3152 / 2682; `TraceStateKey`, cache.rs:265)

Key: `(file, subject, flow node)`. For members, the subject includes `access` (the read's syntax
id) and `ignore_guards`, so a member entry is reused only by the same read in one query.

- Off for nodes on a cycle (`tree.is_in_cycle`), and when the path holds a `Correlated` narrowing.
- **The memo holds the state for an empty incoming path.** A query arriving with guards or casts
  computes (or fetches) that state, then `finalize`s its own path on top (3171–3184, 2715–2729).
- An entry is `Ready` only if no `InProgress`/`Provisional` entry was read while computing it
  (`is_complete(revision)`); otherwise it is `Provisional`, reused only within the current outer
  query and dropped at its end (`QueryCacheScope`).

On main, the **decl** memo (main flow.rs:2207) has no empty-path split: a hit returns the state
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
`type_of_expr_at` (types.rs:1591 → `type_of_expr_at_node`, types.rs:1658). Plain `type_of_expr`
(signature.rs:198) runs the inference VM: a static member read `t.x` there is `IndexMember(Static)`
(vm.rs:528), the prefix's VM type indexed, with no member trace. Only a dynamic key (vm.rs:518) and
a call argument (vm.rs:571) re-enter flow. So instrumenting §1 for a checker on the VM path shows
nothing fire (#49 looked like this; its cause was the owner's own decl trace, see the table). At fork
0883e61a, `grep -rn 'type_of_expr_at(' src/check/checker/`: only need_check_nil,
unnecessary_assert, assign_type_mismatch, call_non_callable, undefined_field,
return_type_mismatch and check_return_count call it (some also call `type_of_expr`, so check
the call site); every other checker (unnecessary_if,
param_type_check, cast_type_mismatch, …) reads member values without flow. Grep again before
relying on this list.

- `member_missing_in_union` (access.rs:694), used by `param_type_check.rs:838`: for an
  index-expression argument whose prefix is a union with a component lacking the key, the checker
  reports `found nil` itself. The read's type never contains that `nil`: the read layer takes the
  other components' field type. The fork adds `&& !is_compatible(nil, param)` (upstream 1423).

Assumption:
- **X1.** "A missing member reads as nil" lives in the read type. It doesn't: it lives in two
  other places with two answers (the VM's `Nil` for a plain table, A3; the checker's special case
  for a union), and the read layer gives a third (the present components' type).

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
  The 12 corpus rows on which 2d482124's loop path differs from upstream (2026-11-29, 10 source
  lines) hold no new engine fault. Each comes from an older rule whose result the old widening
  after a loop hid or displayed differently:
  - blink.cmp `lib/utils.lua` 110–123 (7 rows on 5 lines; 110 and 123 hold two each): the nil
    is `get_cursor()[2]` on `number[]`. The `context` module is an un-annotated `local context =
    {}` whose `get_cursor` body returns `c and {…} or unknown`. The fork types its call by a
    same-named `---@field get_cursor fun(): number[]` of a class not attached to it. Upstream does
    the same only when the return is wholly `unknown`. That by-name typing is a gap of its own
    (not traced in code). The `integer?`/`number?` rows on 110 and 123 are the number-vs-integer
    hit that upstream also reports, now with the nil.
  - which-key `layout.lua:138`: the read after the inner `for i` loop, along the path that skips
    it, where `value = row[c]` is `string?`. The fork checks an array-append literal (`line[#line
    + 1] = {…}`); upstream does not (commit not identified). 0.25.1 reports the same nil.
  - oil `view.lua:257`: `min_col = ranges.name[1]` is `integer?`, kept through the loop (read from
    the source, not reduced). 0.25.1 reports it.
  - diffview `arg_parser.lua:362`: true. `divideridx = math.huge` is a float in an `integer`
    field. The fork joins `number` with `integer` to `number` (e16e0870); upstream joins them to
    `integer`. The hit was reported before 2d482124 too, as `arg_lead: (unknown|string)`. Why
    0.25.1 is silent in situ is not reduced.
  - lualine `utils/loader.lua:255`: 5fee5da6, where a bare `local` is nil on the skip path. Upstream
    reads `unknown` there, and the merge with `any` absorbs it. True on its shape. False in situ
    through the `file_found` ↔ `retval` link only (assuming `dofile` returns a table). Pin
    `test_uninitialized_local_keeps_nil_beside_any`, whose post-loop row goes red when the loop
    path drops the nil again.
  - diffs `hunks.lua:237`: one hit on every build. Only its message changed.

  The corpus `agrees`/`differs` tag compares message text, so 0.25.1's older wording reads as
  `differs`.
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

## Bug placement (#43 step 3)

| bug | piece, assumption broken | evidence |
|---|---|---|
| #41 conditional member write drops the skip path (main + fork) | §1 step d + §2 S1/S2: the override traces the write site's runtime member with `access = None`; on the path that skips the write, the entry type is that write's own value | instrumented read (fork tip): step b traced the class field and got `string?`; step d replaced it with runtime member `141..145` traced to `String`. Variant `---@field desc? string\|integer` reads `string`, not `string\|integer`, so it isn't step c |
| **new**: straight-line `s.desc = "x"; s.desc = nil` reads `"x"` (main + fork; 0.25.1 `nil`) | same: step d takes the *first* runtime member; with `access = None` the later write (another id) is `Unrelated` | predicted from the #41 mechanism, then confirmed; the reverse order reads `nil` |
| upstream 1360 (decl memo loses a later query's guards) | §5 C1 on main's decl memo: no empty-path split | main `trace_decl` vs fork's; 1360's PR body, oracle build (#44) |
| #49 a member written on a returned branch reads that literal after the branch (luagnd onest.lua:174; main + fork) | §3 G1, owner side: `filter_type_by_member_discriminant` dropped, on the false branch of `x.k == lit`, every component whose `k` *may* be `lit`, so `ctx` (`current?: Br`) read `Never` after `if ctx.current == nil then … return end`; the VM read on `Never` then took the runtime member. Rule now: drop only when `k` is a single value overlapping `lit` | instrumented VM `index_member_impl`: owner `ctx` was `Never`, `type_has_member=false`; fixed in 4ea678e9 |
| upstream 1361 (false branch of `res and res.ok` drops `Res`) | §3 G1: owner narrowing by member truthiness asked "can be truthy" on both branches | fixed on the fork in 4c1949d5 (same diff as 1361) |
| #42 `if not t.x then return end` doesn't narrow on main | §1: one of the two guard sources (trace narrowing, `guarded_index_type`) missed this shape on main 41366714/2c400ee2 | **gone upstream**: #42's repro is clean on main 70dbcf4d, 0.25.1 and fork c60fdcd9 (probe 2026-11-20); no port needed, so the fork commit was never identified |
| `self.hunk_cache may be nil` (diffs.nvim `runtime/cache.lua`) | §1 step f + A3/X1, **not** a non-optional field: `self` is the un-annotated `local Cache = {}`, not `diffs.Cache`. `resolve_member` finds owner `Decl(Cache)` and no member id; the VM types the missing member `Nil` | 28-line reduction (`---@class diffs.Cache` beside a bare `local Cache`, constructor `setmetatable({ hunk_cache = {} }, Cache)`) reports on main and fork, clean on 0.25.1; instrumented read: `resolved=(None, Decl(Cache))`, `vm-fallback ty=Nil`. Without the constructor the fork reports `undefined-field` only |
| missing union member rule (upstream 1423, #40) | §6 X1: the nil is added by the checker, not by the read | access.rs:694, param_type_check.rs:838 |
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
   G1b is fixed in 50b21557, and #42 is gone upstream. G2 is still not tied to any bug.
5. **Outside flow: #9 and the colon-call range.** These are separate issues: #9 is open, and the
   colon-call range has no issue yet.
