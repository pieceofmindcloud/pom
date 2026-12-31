# What the POM adds to Strata, and where a merge breaks it

Read this before resolving conflicts, and again when reviewing the files that
merged without one. Most of the breakage of the 2026-12 sync had no conflict
marker.

## 1. Capabilities that must survive

| Capability | Where | Who uses it |
|---|---|---|
| Layer split across processes: `--stage-layers LO-HI`, `--stage-serve`, `--stage-prev` | `engine/src/program/stage_link.hpp`, `generate.cpp`, `qwen35/q36_engine.cu` | every split deployment (`src/engine.rs`: `serve_stage`, `qwen4_stage_args`) |
| Several GPUs inside one stage, middle stages | `generate.cpp` (`split_lo`, `split_hi()`, `main_hi0()`) | the same |
| Session files with a split's running state (v2, `stage_parts`), restored on another topology | `conversation_file.cpp`, `conversation_topology.cpp`, `conversation_state.cpp` | `runtime/pom_sessions.py` |
| Turn deltas (`STRSDLT`): `SAVE_DELTA` / `RESTORE_DELTA`, also per batch slot (`@<slot> <path>`) | `conversation_delta.cpp`, `generate.cpp` | prefill/decode split, session sync |
| Layers whose gate and up have different types (`f.u_type`, Unsloth UD quants) | `native_expert.*`, `iq_kernels.cu`, `verify.cpp`, `prefill.cpp`, `terminal/tools/iq_pack.py` (`gate/up`) | Qwen4 UD-IQ files |
| Experts of a stage only (`stage_subset`, `expert_layout_keep_layers`) | `expert_layout.*`, `expert_source.cpp` | split deployments |
| `keep_slot` / `turn_hook` on `Service.run`, `PROBE`, `INFO batch_slots=N`, empty thinking block kept in history | `terminal/serve/server.py`, `frontend.py` | `runtime/pom_strata_server.py` |
| `presence_penalty`, `reasoning_effort` editable | `terminal/serve/runconfig.py` | deployment settings |
| `pack_lock.py`, `iq_pack.py --layers` | `terminal/tools/` | packing on the node |

`git log --no-merges <merge-base>..pom/pom` is the full list.

## 2. Conflict rules

- **CMake source lists** (`strata_gpu_engine.cmake`, `metal/`, `sycl/`): union.
  A source missing from the Metal or SYCL list only fails in the macOS job.
- **A whole-file conflict** usually means upstream changed line endings
  (`engine/CMakeLists.txt` became CRLF): strip CR from the three versions,
  `git merge-file`, write back upstream's ending.
- **`generate.cpp`**: `main` is at MSVC's nesting limit (C1061), so the
  argument chain is split in several statements. A new flag goes in the chain
  upstream put it in; an argument an earlier chain took must not fall into the
  next one (`85111c0ed`).
- **Wire and pack formats** keep both readers. The pack's gate/up column is
  `gate/up` with a slash for our mixed types and `gate,up` with a comma for
  `hy_v4_flash`: do not unify them.

## 3. Breakage without a conflict marker

Check each of these by hand. The first column is what upstream did.

| Upstream change | What it breaks | Check |
|---|---|---|
| A new fast kernel path (v2k, tc_kq, nvfp4, fused gu, sh9, i8, layer-major) that looks only at `gu_type` | A mixed layer is read with the gate's type: wrong text, no error | `grep -n 'gu_type' verify.cpp prefill.cpp iq_kernels.cu`: every layout built with `f.u_type`; every one-format path refuses `native_mixed(f)` |
| A new `#if` branch that duplicates a block (`STRATA_HAVE_Q4S`) | Our change is only in the other branch | search the block's twin for each POM edit |
| New allocation or split code that starts at layer `0` or ends at `g.n_layers` | A stage allocates or prices layers it does not run | `grep -nE '\? 0 : (at\|cuts\|split_at)\|: g\.n_layers;' generate.cpp`: `split_lo`, `split_hi()`, `main_hi0()` |
| `Service.run` wrapped by a new method (`_run_opencc`) | `keep_slot` / `turn_hook` lost: `TypeError` in production only, unit tests pass | follow the keyword arguments from `run` to the engine call |
| A second validation loop for a new pack kind | Refuses a slice's absent layers | the loop accepts what `stage_subset` leaves out |
| A struct field moved into an `#if` branch | Compiles in one geometry only | build the default and `q4_lite` geometries |
| A new K/V storage mode (`STRATA_SHARED_KV_POOL`) | Slot sessions and deltas were never tested with it | keep it off in the plugin, or refuse the pair |

## 4. The plugin's side of the contract

- `src/engine.rs` passes flags by name: compare its `"--..."` strings with the
  engine's list (`fork-delta.sh` prints what was added and removed).
- `runtime/pom_strata_server.py` imports `serve.server` and calls
  `Service.run(ids, thinking, None, max_new, sampling, cancel, keep_slot=, turn_hook=)`,
  `engine.pick_slot`, `engine.slot_held`, `engine.probe_request`,
  `engine.last_probe`, `runconfig.apply`. Run the three bridge suites against
  the merged tree.
- The Python packages come from Strata's `terminal/requirements.txt`; the
  macOS build copies Metal kernels by folder: compare
  `tools/packaging/mac/build_engine.sh` with `scripts/build-runtime-macos.sh`.
- `strata.lock` follows the head of branch `pom`: pushing the fork changes what
  the next runtime build compiles, with no plugin commit.
