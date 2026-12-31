---
name: pom-strata-fork-sync
description: Sync the POM's Strata fork (pieceofmindcloud/Strata, branch pom) with upstream Niko1221/Strata main and carry it through to a published pom-plugin-strata release - merge keeping every POM capability (layer split across processes, session files and turn deltas, slot sessions, mixed gate/up layers, server hooks), build and check it on a real GPU against the old runtime, review the new engine flags and settings for the plugin, build the runtimes for Linux (CUDA, HIP), macOS (Metal) and Windows (CUDA), and publish the release with the GitHub Action. Use it whenever the user asks to update, sync or bring upstream into the Strata fork, "atualizar o fork do Strata", "trazer a versão nova do Strata", finish a half-done upstream merge on branch pom, or publish pom-plugin-strata with a newer Strata - even if they mention only one of these steps.
---

# Sync the POM's Strata fork and publish the plugin

Done means all of this holds:

1. Branch `pom` of the fork contains the chosen upstream release, and every
   capability in `references/pom-surface.md` works, not only compiles.
2. The merged engine answers like the old one on a real GPU, whole and split.
3. `pom-plugin-strata` `main` passes its checks and offers the new settings
   worth offering.
4. "Build Strata runtime" is green for `cuda`, `hip`, `metal`, `cuda-windows`.
5. "Publish release" published `v<next>` with the three platforms.

Read `references/pom-surface.md` before resolving conflicts.
`references/2026-12-sync.md` tells how the last sync went.
Paths are relative to `/storage/nvme1/projects`; `$SKILL` is this directory and
`$W` a scratch folder outside every repository.

## Rules

- Never rewrite `pom`: merge upstream in, push fast-forward. No force.
- `strata.lock` follows the **head** of `pieceofmindcloud/Strata` `pom`. A push
  there changes the next runtime build at once: push only after step 4.
- The checkout `Strata/` and the worktrees of branch `pom` belong to the
  operator and hold untracked files: work in a worktree of your own.
- A running node reads `pom-plugin-strata/build/runtime`. Do not build into it
  for a check; it is also the "old" side of the comparison in step 4.
- Deploying (`update.sh`, `up.sh`, `plugin.sh`) is not part of this skill. Give
  the user the command.
- Export `LC_ALL=C`. Git's messages are translated on this machine, and a grep
  for `CONFLICT` then reports a clean merge that is not.
- The repositories have no git identity: pass the author of the last fork commit
  through `GIT_AUTHOR_*` / `GIT_COMMITTER_*`, do not change the config.

## 1. Look at what comes

```bash
export LC_ALL=C; cd Strata
git fetch upstream --tags && git fetch pom && git fetch origin
bash $SKILL/scripts/fork-delta.sh upstream/main pom/pom > $W/delta.md
```

Prefer a release tag to a commit in the middle of upstream's work. `pom` is both
a remote and a branch: write `pom/pom` or `refs/heads/pom`. Read the release
notes of every version in the range (`gh release view <tag> -R Niko1221/Strata`).

## 2. Merge

```bash
git worktree add -b sync/upstream-<version> ../.worktrees/Strata-sync pom/pom
cd ../.worktrees/Strata-sync
git merge --no-ff --no-commit upstream/main
```

Resolve so that both sides work; `pom-surface.md` section 2 has the rules per
file. Then do the part that matters most: section 3 of the same file, the
breakage git does not mark. Read every "hot file" of the delta report around
each POM change, conflict or not.

Write the conflicts and the silent fixes in the merge message.

## 3. Build and test

Run the three together, in the background; the first engine build takes about
ten minutes, `generate.cpp` and `iq_kernels.cu` most of it.

```bash
$SKILL/scripts/build-check.sh <worktree> $W/build flash 5
$SKILL/scripts/build-check.sh <worktree> $W/build q4_lite 5
$SKILL/scripts/build-check.sh <worktree> $W/build hosttests 5
```

Both geometries are needed: a field inside the wrong `#if` compiles in one only.

Python, with the packages of `terminal/requirements.txt` plus `pytest` and
`pytest-xdist` in a virtualenv:

```bash
cd terminal && python -m pytest -q -n 5 serve tests/terminal/test_pack_lock.py
```

Run the same suite in a worktree of pristine `upstream/main` at the same time and
compare the failing names: only a test that fails here and passes there counts.
Rerun those once, some depend on timing. `test_vision_workdir` never ends on
Python 3.14, upstream included (the runtime uses 3.12): end its worker.

Assemble a runtime for checking in `$W/rt`, laid out like the script
`docker/build-runtime-in-container.sh` does: `engine/strata`,
`engine/strata-q4-lite`, `strata/` (from `terminal/`), `pom_*.py`, and a link to
the installed runtime's `pylib`. Then the plugin's bridge against it:

```bash
export STRATA_TEST_RUNTIME=$W/rt PYTHONPATH=$W/rt:$W/rt/strata
python pom-plugin-strata/tests/test_turn_route.py
(cd pom-plugin-strata/runtime && python -B -m unittest test_pom_bridge_sessions && python -B test_pom_sessions.py)
```

## 4. Compare on the GPU

Check that the card is free (`nvidia-smi`), then run one at a time, old runtime
and new, for each family whole and split, and Flash-Next with sessions:

```bash
$SKILL/scripts/gpu-check.sh old pom-plugin-strata/build/runtime qwen4 split $W/gpu
$SKILL/scripts/gpu-check.sh new $W/rt qwen4 split $W/gpu
$SKILL/scripts/gpu-check.sh new $W/rt flash whole $W/gpu sessions
python3 $SKILL/scripts/gpu-compare.py $W/gpu
```

- A different wording is not a failure by itself: upstream's new kernels round
  differently. Build pristine upstream the same way (`engine/` from it, the
  rest of `$W/rt`) and compare with it. A difference that repeats must have a
  cause you can name: diff the two `engine.log`. One is ours by design, the extra
  checkpoint at the turn boundary (`turn_ckpt_at`), which reads the prompt in one
  more piece and so rounds differently.
- An error, an empty answer or a wrong fact is a failure.
- Read `engine.log` and `stage0.log` of the split runs, even when the answers are
  right. A failed warm-up window is a real defect that these prompts may not reach.

This machine also has an AMD card (gfx1101) and the image
`pom-plugin-strata-runtime:rocm7.2.4`: `docker/build-runtime-hip-in-container.sh`
in it, with `/src`, `/plugin`, `/work` and `/out` mounted from scratch folders and
`HIP_ARCHITECTURES=gfx1101`, finds HIP errors about an hour before the CI would.
`strata-inkling` does not link for HIP (a relocation error), before this sync too:
the runtime goes without it.

Commit the merge. Then keep the old head and push, without force:

```bash
old=$(git rev-parse pom/pom)   # before any push: pushing pom moves pom/pom
git push pom "$old:refs/heads/backup/pom-pre-upstream-<date>"
git push pom HEAD:refs/heads/pom
git ls-remote pom 'refs/heads/backup/*' refs/heads/pom   # the backup must show $old
```

`origin` (pereirajair/Strata) redirects to the same repository: push once.

## 5. The plugin

In `pom-plugin-strata` (`main`):

- Go through the "Engine flags", "Editable settings" and "Server config keys" of
  the delta report. Offer a setting (`src/settings.rs`) when a deployment would
  choose it per machine or per model, and it is safe with stages and sessions.
  A key of Strata's `EDITABLE` needs only the entry in `settings.rs`; an engine
  flag also needs `EngineOptions` in `src/engine.rs` and a test. Leave out what
  the engine decides well alone, experiments (`STRATA_*` variables off by
  default) and anything that exposes prompts. Say in the report why for each.
- Correct descriptions that upstream made false.
- Compare `terminal/setup.py`'s `LLAMA_CPP_COMMIT` with `strata.lock`, and
  `tools/packaging/mac/build_engine.sh` with `scripts/build-runtime-macos.sh`.
- Checks: `cargo test`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  `scripts/build-ui.sh`. `rustup` has no default toolchain here:
  `RUSTUP_TOOLCHAIN=<one of rustup toolchain list>`.

Commit and push `main`.

## 6. Build the runtimes

```bash
gh workflow run runtime.yml -R pieceofmindcloud/pom-plugin-strata --ref main \
  -f platforms=cuda,hip,metal,cuda-windows
gh run list -R pieceofmindcloud/pom-plugin-strata --workflow runtime.yml --limit 1
```

A new Strata commit compiles everything: count on two to four hours (Windows is
the slowest). Wait in the background, polling `gh run view <id> --json status`:
`gh run watch` gives up with exit 1 on a network error while the run goes on.

Metal and MSVC are compiled only here, so expect to fix something: a source
missing from `engine/metal/CMakeLists.txt`, MSVC's C1061 in `generate.cpp`. Fix it on the fork
(or the plugin's build script), push, and run it again; a backend that passed is
in the cache only if its engine key did not change, so gather the fixes of all
backends before the next push.

`gh run rerun <id> --failed` keeps what passed: use it when a job died for reasons
of GitHub's own (a macOS runner that was never assigned shows as "cancelled"). It
keeps the workflow of the first attempt, so a fix needs a new run.

GitHub takes no asset of 2 GiB or more, and Strata's engines grow with each sync.
The build stops on an archive that is too big. The Linux ones are zstd with a long
window (`scripts/build-runtime.sh`, `decompressor` in `src/runtime.rs`); Windows is
still gzip, at 1.46 GB, and would need the same.

When a step after the compilation fails (the runner images change under us), test
the fix by itself before the long build: push a temporary branch with a small
`on: push` workflow that runs only that script on the same `runs-on`, then delete
the branch. The engine and compiler caches are saved after a failure too, so the
next run starts from them.

## 7. Publish the release (last step)

First run what the CI built, not only the local build: download the Linux archives
of the `strata-runtime` release (`zstd -dc --long=31 | tar -x`; tar alone refuses
the window) and pass `<dir>/runtime` to `gpu-check.sh` for each family. A model
that is not in the disk cache loads from the HDD at about 100 MB/s: look at
`engine.log` before calling a slow start a hang.

```bash
$SKILL/scripts/release.sh            # shows the next version and what would be published
$SKILL/scripts/release.sh --publish  # dispatches "Publish release" and follows it
```

It refuses to run while `strata-runtime` does not hold the head of `pom` for
every backend. A release that is not a prerelease also goes to the license
server, which offers it to every POM: this is why the script asks for
`--publish`, and `--prerelease` keeps it on GitHub only.

Finish with the user's report: range merged, conflicts, silent breakage found,
what was checked and what was not, settings added and left out, links of the
runs and of the release, and the deploy command:
`./pom-cluster-config/scripts/plugin.sh pom-plugin-strata <ksia|salem|ambos>`.
Add what was new to `references/`.
