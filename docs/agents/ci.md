# The CI side of the lab

What runs where, and the commands, are in `AGENTS.md` "Remote first". This file is how the GitHub half works.

## Workflows

- The fork's `main` only hosts CI: upstream's main plus `.github/workflows/lab.yml`, `corpus.yml` and `bisect.yml`
  (worktree `ci-host`), generic `workflow_dispatch` workflows that know nothing about their callers. lab.yml is a
  copy of luagnd's `lua/gndx/lab/lab.yml`, the same in every fork: edit it there, then `gndx lab workflow --write`
  copies it here, and without `--write` says which fork's copy differs. It takes `units` (each: commit, cargo runs,
  files to collect, artifact name, cache key, runner system) and returns each run's log and exit status. Build, upstream's test, lint, a red tree's test and a timeout alone are all units, their arguments defined
  once in the lab beside the local commands that use the same lists (luagnd `gndx.lab.cargo.ci_unit`). A check no
  wrapper covers yet gets a unit, not a local run. Try a workflow change from a `ci/*` branch first:
  `GNDX_EMMYLUA_CI_REF=ci/<commit8> gndx lab ci …`. A NEW workflow file cannot be tried that way: GitHub dispatches
  only a workflow the default branch already has, so its first run is from `main`.
- `bisect.yml` runs a whole bisect on one runner (NEW's first-parent chain after OLD, each probe built incrementally);
  the verdict is data (a `hit` or a `cpu_above` judge), never a script. A fixture dir goes up as one input (≤ 60000
  characters: reduce first) and is written on a tmpfs in path order, so commits that walk the workspace unsorted read
  it as a sorted walk does; the report says when the runner could not. The artifact stays in
  `~/.cache/gndx/emmylua-bisect/`. Upstream's own workflows stay disabled on the fork.

## Corpus runs

- `corpus run --ci` uses a CI build of BINARY's commit (0.25.1's tag too) and the trees at the frozen list's commits
  (`corpus pin`, applied only on purpose), each with the lab's cap. CI runs compare with each other; against a local
  run, snacks.nvim differs (243 gitignored test-dep files exist only here; `corpus pin` names it).

## After a killed or failed command

- A killed or timed-out command leaves its branch: `gndx lab ci prune --apply` deletes every `ci/*` branch, and
  refuses while a lab or corpus run is not completed.
- When a CI download fails after its retries, `corpus run … --ci --ci-run=ID` fetches the finished run.
