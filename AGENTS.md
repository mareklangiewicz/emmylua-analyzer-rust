# emmylua-analyzer-rust — Marek's permanent fork

Branch `marek-main-fixes`, kept close to upstream main by small, frequent merges. This file and
`docs/agents/` are fork-only. Open work, history and measurements live in the GitHub tracker:
start at pinned issue #1. Commands: `gndx emmylua --help`, `gndx builds emmylua --help`.

## Policy

- **Reliability first.** A new emmylua hit in our Lua repos (luagnd, myhypr, myvi) gets a Lua-side
  answer first: an annotation, a typed local, a cast. Change the engine only for a root-caused bug.
- **Accept upstream's deliberate design**, even when it flags our code. Intent is evidence in
  upstream's own code (a comment, a test that flipped against 0.25.1); a guess or a commit title is
  not. Each known-deliberate entry names its evidence; an entry without it belongs in an issue:
  - an unconstrained generic is any-like in the checker (`undefined_field.rs` header, 3474c99d);
  - files are checked serially (`emmylua_check/src/lib.rs` "concurrent diagnose calls … not safe", #34).
  - a type name with no declaration accepts almost no value: `param-type-mismatch` and its siblings report beside
    `type-not-found` (0.25.1 `type_check/ref_type.rs` has its own message for it, "type `X` not found."; today's
    `check_ref_type_compact`: "The type definition must exist."). Declare the type.
- **Coarse and sound beats precise.** Fix at the root with the coarsest rule that is still sound
  (widen by kind, give up to the declared type, `unknown`). Park a fix when it adds a fixpoint or
  re-evaluates bodies, costs > ~5% gate time, or removes ≤ ~3 hits at the price of a new concept.
  Go ahead when it deletes a special case, unifies two paths, or is a one-line change at the root.
- **Pick work by cause.** Name the one rule that is wrong and count its hits on the whole corpus before changing
  code: `gndx emmylua corpus hits RUN --code=… --message=… --source=PATTERN` lists them with their source lines, per
  tree. An issue's old count is a lead: recount it, and `probe` its repro on the installed build first (#48 was fixed
  for a month and still open).
- **Chase only clear slowdowns:** large and reproducible in one short run. Record the numbers and
  park the rest (#34).
- **Upstream is Marek's call.** Prepare locally; upstream PRs open as drafts. Mention upstream in
  this tracker as plain text ("upstream #1364").

## Remote first: this machine is Marek's

Marek uses this machine while agents work, so cargo builds, test runs, lint and corpus runs go to GitHub's
runners (Marek, 2026-12-04). Here an agent dispatches, waits, downloads and reads; it edits, and runs `probe`,
`reduce`, `stack` and the gate's light steps. Every heavy step has a wrapper that runs it remotely and gives the
same verdict as a local run:

| Need | Command (runs on GitHub, but for the first two) |
|---|---|
| does it compile, in a worktree that has built | `gndx emmylua check WT` (here: ~5 s after an edit, 25 s the first time) |
| a filtered test, in a worktree that has built | `gndx emmylua test WT --filter=…` (here) |
| a test, red then green | `gndx emmylua test WT --ci --filter=… [--red-uncommitted / --red-at=… / --red-revert=… / --red-patch=…]` |
| build, whole tests, lint of a commit | `gndx emmylua ci WT [--steps=build,test,lint]` (a CI lint counts as `lint`) |
| judge a fork change | `gndx emmylua judge` (chains `ci`, a CI corpus run and the diff) |
| install a build | `gndx builds emmylua install --ci --with-gate` |
| upstream main's build | `gndx builds emmylua upstream --fetch --ci` |
| a corpus run | `gndx emmylua corpus run LABEL BIN --ci` |
| the commit that changes a hit on a fixture | `gndx emmylua bisect hit OLD NEW FIXTURE --code=… [--file= --line= --message=]` |
| the commit that made a tree slow | `gndx emmylua bisect GOOD BAD --tree=… --above=S --ci` |

- `test --ci` runs the worktree as it is: uncommitted work goes up as a snapshot commit, and the red tree runs
  beside it in a parallel job; timeouts of both run again alone in one more run. A fresh worktree costs nothing
  with `--ci`, so checking many PR branches is one `test --ci` per branch, started together. A topic worktree's
  leftover local build goes with `gndx builds emmylua clean --targets-of=NAME,… --apply`.
- Once `check` has run in a worktree, `ci`, `judge` and `test --ci` run it first and start no round on code that does not
  compile. `--red-uncommitted` proves a fix red then green before it is committed.
- Local cargo is the exception: the edit-compile-test loop in a worktree that has already built. Every local
  cargo run passes `cargo_unit`, which refuses a cold build (~5 CPU-min and 2.3 GB; on 2026-12-05 twelve in a
  row spun the fan overnight) and names the remote command; `GNDX_EMMYLUA_COLD=1` overrides it, only when Marek
  asks. Local cargo runs at `CPUWeight=idle` (`lab.BUILD_CPU_WEIGHT`), so it yields to his work. Run cargo only
  through the lab, never bare.
- `corpus run --ci` uses a CI build of BINARY's commit (0.25.1's tag too) and the trees at the frozen list's
  commits (`corpus pin`, applied only on purpose), each with the lab's cap. CI runs compare with each other;
  against a local run, snacks.nvim differs (243 gitignored test-dep files exist only here; `corpus pin` names it).
- The fork's `main` only hosts CI: upstream's main plus `.github/workflows/lab.yml`, `corpus.yml` and `bisect.yml`
  (worktree `ci-host`), generic `workflow_dispatch` workflows that know nothing about their callers. lab.yml takes `units`
  (each: commit, cargo runs, files to collect, artifact name, cache key) and returns each run's log and exit
  status. Build, upstream's test, lint, a red tree's test and a timeout alone are all units, their arguments
  defined once in the lab beside the local commands that use the same lists (`lab.ci_step_unit`, `ci_cargo`).
  A check no wrapper covers yet gets a unit, not a local run. Try a workflow change from a `ci/*` branch first:
  `GNDX_EMMYLUA_CI_REF=ci/<commit8> gndx emmylua …`. A NEW workflow file cannot be tried that way: GitHub dispatches
  only a workflow the default branch already has, so its first run is from `main`.
- `bisect.yml` runs a whole bisect on one runner (NEW's first-parent chain after OLD, each probe built
  incrementally); the verdict is data (a `hit` or a `cpu_above` judge), never a script. A fixture dir goes up as one
  input (≤ 60000 characters: reduce first) and is written on a tmpfs in path order, so commits that walk the
  workspace unsorted read it as a sorted walk does; the report says when the runner could not. The artifact stays
  in `~/.cache/gndx/emmylua-bisect/`. Upstream's own workflows stay disabled on the fork.
- A commit on no fork branch is pushed to `ci/<commit8>` on `marek` without asking, and deleted when its run
  ends. A killed or timed-out command leaves its branch: `gndx emmylua ci prune --apply` deletes every `ci/*`
  branch, and refuses while a lab or corpus run is not completed. Every other fork branch, `marek-main-fixes`
  included, is pushed by Marek.

## The gated path (the only one; #1 links here)

1. Narrow loop: a red test first, then `gndx emmylua test --filter=…` (locally only in a worktree that has
   built, else `--ci`); `probe`, `reduce`; `gndx emmylua fmt` formats.
2. Commit: only a commit installs (`*.md` may stay uncommitted). `ci`, `judge` and `test --ci` also take
   uncommitted code, as a snapshot commit; its judge does not carry to the real commit, so commit before the judge
   you push on. A commit with new
   engine logic (a fix, a merge's conflict resolution, a commit on an upstream PR's branch) gets a correctness review
   now, before its first judge: read `~/.claude/skills/myreview/stages/correctness.md` and follow it (the skill itself
   only Marek can invoke): on 2026-12-21 the review changed all four such commits, and each judge started beside it was
   thrown away. Record what it found as a git note on the commit; `judge` ends by naming a commit without one, with the
   command. Each shape it must still
   report goes into neospector's `data/emmylua-corpus/must-report/` as a `--> code: message` line, which the judge
   checks; `gndx emmylua laws` checks them against the installed build in a second.
3. `gndx emmylua judge`: one CI round (build, test, lint), one CI corpus run of that build, and the diff
   against the installed build's gate run (else the base set's, `gndx emmylua corpus bases`), tagged against upstream and 0.25.1. PASS = no added hit upstream lacks, and
   no hit lost that neospector's truth set (`data/emmylua-corpus/truth/`) labels true. A FAIL lists the lines: reduce
   each one, fix, back to 1. For an added hit, first `probe` a fixture that declares the types your fix now infers. If
   the installed build reports it too, your fix only unmasked it: fix its own cause in a separate commit (cb1dc02f).
   The whole diff is in the run's `diff-<base>.txt`. `gndx emmylua score RUN BASE` gives the label score alone, on kept runs.
4. `gndx builds emmylua install --ci --with-gate`, then `gndx gate all` and `gndx nvim dev check emmylua`
   on the Lua repos. Agents run these without asking. After an upstream merge, move the corpus base set
   to the new runs: `gndx emmylua corpus bases --set=…`.
5. Push `marek-main-fixes`: Marek's call. The shared pre-push hook (`.git/hooks/pre-push`, `gndx emmylua pushable`)
   refuses every branch but `ci/*` whose code has no full corpus run, unless it changes only docs or `.github/`
   against upstream. A judge that reached its corpus verdict counts, PASS or FAIL. When it refuses, judge the commit; `--no-verify` is Marek's.

Commits that only touch `*.md` reuse the build of the commit under them, in `ci`, `install --ci` and
`judge`. A CI round runs only the steps its commit has not passed: a passed lint or test (ledger) and an
unexpired build artifact are reused, a failure runs again. When a CI download fails after its retries, `corpus run … --ci --ci-run=ID` fetches the finished run.

## Measuring: the three-way table comes first

- Before any verdict ("not an engine bug", "regression", "deliberate"), run the fixture on all
  three builds: 0.25.1, upstream main (`~/.local/opt/emmylua-upstream/current`) and the installed fork.
  On the corpus, the third leg is a same-day run tagged per line:
  `gndx emmylua corpus run v0251-<date> ~/.local/opt/emmylua-0.25.1/emmylua_check`, then
  `corpus diff A B --against v0251-<date>` (`agrees` = 0.25.1 reports B's count of that hit).
- After any change to `emmylua_code_analysis`, diff the corpus (`judge` does). Green tests and gates
  say nothing about what plugin trees report: a `resolve_member` change once passed everything and
  added 71 false hits on neotest. Install only what the diff keeps.
- A fixture is evidence for its own shape only. NOT RED on a build (`test --red-revert`, `probe`)
  says that shape passes there, not that the class is absent: the corpus diff decides. For #41,
  `--red-revert` was NOT RED on the fork while the fork corpus held all 146 false hits.
- Spend CPU on the narrow loop. Reduce each added corpus line to a fixture (from its real tree,
  `reduce --unless-bin`, see `measuring.md`), iterate with
  `gndx emmylua test --filter=…` and `corpus run LABEL BIN --trees=a,b` (diffed against today's full
  run), and run the full corpus and the full test suite once, before the commit.
- `docs/agents/measuring.md`, one section per path: a corpus base or diff (stale base, exit 2,
  `--exact`, `+dirty`); a `probe` fixture (flags, mapping a class, library form); mutation
  evidence (`mutant` writes the patch, `test --red-patch` runs it); a `resources/std` edit;
  timings; a crash, hang or blowup; an editor fix.
- A changed corpus line that may be run-to-run **noise** (record-field order, file order): fold it
  with `corpus diff --noise=LABEL` (a `corpus repeat`, or a CI run and its `corpus rerun`s `LABEL-2`…) or show
  each rerun's count with `--also=`, before calling it a change.
- **Porting a fork fix upstream:** `gndx emmylua port A..B T`, then `measuring.md` § Porting.

## Building and testing

- `install --with-gate` runs `gndx emmylua gate` on exactly the built binaries and installs only on
  a pass; a failure means a fix-up commit and the path again from step 3. What is installed:
  `gndx builds emmylua status`.
- **One target dir per worktree.** A shared `CARGO_TARGET_DIR` silently runs the previous
  worktree's test binary. A passing `gndx emmylua test` prints no test names: confirm with
  `<target>/debug/build/emmylua_code_analysis/*/out/emmylua_code_analysis-* --list | grep NAME`.
- **Stage explicit paths.** Workspace `cargo test` rewrites
  `crates/emmylua_code_analysis/resources/std-zh_CN/`; restore it with `git checkout --` and check
  `git show --stat` before pushing.
- In tests, `std-zh_CN/*.lua` loads as MAIN-workspace code, so std definitions count as user writes.
  When a test and `emmylua_check` disagree on one snippet, suspect this before the engine.
- `check_source` and `VirtualWorkspace::new()` load no std: a std call there checks against nothing and passes, and
  `error` ends no function. A test whose source calls std uses `check_source_with_std` or `new_with_init_std_lib`
  (`test` and `ci` warn of a changed one that does not). Tests load `std/` and `std-zh_CN/` both: a
  std edit goes in both twins, and a narrowed red run reverts both
  (`--red-revert=C:…/std/F,…/std-zh_CN/F`; the lab warns when one is left out).
- `lint` verdicts depend on the toolchain: keep `rustup update stable` level with upstream CI.
- Keep a current upstream main build: `gndx builds emmylua upstream --fetch --ci` whenever
  origin/main moves. Its worktree `upstream-main` stays put.

## Merging upstream

`gndx emmylua sync plan` is the routine. When upstream rewrites a type, read its new definition and our diff to that
file before the conflict hunks, one file at a time. When upstream rewrites a file the fork patched lightly: take
upstream's file whole (`git checkout --theirs`), then replay each fork-only commit touching it,
oldest first (`git show C -- FILE | git apply -3`), led by the fork's failing tests. When the fork's
side of the file is the larger one (`flow.rs`, `vm.rs`), resolve hunk by hunk with
`git checkout --conflict=diff3`. Behaviour added inside merge-commit resolutions is in no replayable
commit: diff the old fork tip's file for it, and give new resolution code a test of its own. A
fork test that fails only because upstream deliberately changed its reporting gets adapted, with
the reason stated in the test.

## Bringing an open upstream PR up to date

`gndx emmylua prs` shows them all, with conflicts. In the branch's worktree: merge `origin/main`; `gndx emmylua ci WT
--steps=lint` first, since a worktree that never built has no local compile check and `git merge` leaves calls to
helpers main dropped; the review (gated path, step 2); `test --ci --red-at=origin/main --filter=…` and `ci`;
`gndx emmylua judge --onto=origin/main`; then the push, with an explicit refspec to `marek`. Green tests hid 100 new
corpus hits on 1353 (2026-12-26).

## Memory safety (the session can die)

A lab run grinding at its memory cap gets **Hyprland** killed by systemd-oomd, not the lab. The lab
enforces headroom and `lab.BLOWUPS` (never upstream/0.25.1 over mason.nvim). Outside the lab, check
`free -g` first and exclude the trees #35 lists as blowups.

## Engine notes

- A flow or narrowing bug (need-check-nil, unnecessary-if, a lost guard, a wrong value after a
  member write, a local widened in a loop or a closure) starts with `docs/agents/flow.md`: place the bug in it (the piece and the
  assumption it breaks) before fixing a symptom.
- A diagnostic reported on the wrong line, with the wrong message, or not at all, a generic
  bound or substituted wrong, or a hit that comes and goes between checkouts (file order): start
  with `docs/agents/checkers.md`, which names the function that
  decides each code's hits and how generic ids collide.
- `rowan` `token_at_offset` scans children linearly: a root lookup per read is O(n²). Use
  `covering_element` (as in the fork's `flow::token_right_of`).
- `collect_named_indexes` marks a query incomplete for an undeclared name, which sweeps the query
  caches. Calling it per read is costly (#34).

## Layout

Main checkout `~/code/rust/emmylua-analyzer-rust` on a local `main` that is not kept current: an old
upstream commit, not upstream's current source. That is the detached worktree `upstream-main`, which
`gndx builds emmylua upstream` checks out at origin/main (`--fetch` to refresh it). This worktree
`~/code/rust/emmylua-analyzer-rust-worktrees/main`; topic and scratch worktrees beside it, each
with its own `target/`. Remotes: `marek` = this fork, `origin` = upstream. An upstream-PR branch
starts with no tracking, so a bare `git push` goes nowhere; its first push is
`git push -u marek <branch>`.

## Agent skills

### Issue tracker

GitHub issues on the fork mareklangiewicz/emmylua-analyzer-rust (always pass `--repo`). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five: needs-triage, needs-info, ready-for-agent, ready-for-human, wontfix. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: root `GLOSSARY.md` + `docs/adr/`, created lazily. See `docs/agents/domain.md`.
