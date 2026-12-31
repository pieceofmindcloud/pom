#!/usr/bin/env bash
# Builds a Strata checkout for checking, outside every tree: nothing is written to the source or to the plugin's build/runtime.
#
#   build-check.sh <strata checkout> <work dir> <flash|q4_lite|hosttests> [jobs]
#
#   flash      strata and strata-inkling, the default geometry        -> <work>/flash/strata
#   q4_lite    strata for Qwen4-35B-A3B                               -> <work>/q4_lite/strata
#   hosttests  the C++ tests of the POM's features, CPU only, and runs them
# The three can run at the same time (about 5 jobs each on 16 cores). A first build of flash or q4_lite takes about ten
# minutes: run it in the background. CUDA_ARCH (default 120) is the card of this machine only.
set -euo pipefail
src=$(realpath "$1"); mkdir -p "$2/ccache"; work=$(realpath "$2"); kind=$3; jobs=${4:-5}
plugin=${PLUGIN_DIR:-/storage/nvme1/projects/pom-plugin-strata}
image=${STRATA_IMAGE:-pom-plugin-strata-runtime:cuda13.4.1}
common="-DCMAKE_BUILD_TYPE=Release -DSTRATA_PORTABLE=ON -DCMAKE_C_COMPILER_LAUNCHER=ccache -DCMAKE_CXX_COMPILER_LAUNCHER=ccache"
cuda="-DSTRATA_ENABLE_CUDA=ON -DSTRATA_BUILD_TESTS=OFF -DSTRATA_Q6K_EXPERTS=ON -DCMAKE_CUDA_ARCHITECTURES=${CUDA_ARCH:-120} -DCMAKE_CUDA_RUNTIME_LIBRARY=Static -DCMAKE_PROJECT_INCLUDE=/plugin/cmake/pom-static-cuda.cmake -DCMAKE_CUDA_COMPILER_LAUNCHER=ccache"
# STRATA_BUILD_CONVERSATION_TESTS is off by default, even with STRATA_BUILD_TESTS=ON: without it the session and delta tests do not exist.
tests="conversation_cache_test conversation_cache_publication_test conversation_segment_pool_test conversation_buffer_pool_test conversation_spill_test conversation_split_failure_test conversation_memory_test conversation_file_test session_save_reclaim_test conversation_delta_test conversation_delta_file_test conversation_topology_test stage_link_test gguf_split_test batch_read_test gdn_chunk_layout_test gguf_geometry_test split_rules_test split_part_price_test stage_reserve_test split_walk_test suffix_batch_test mtp_geometry_error_test batch_direct_slot_test staged_group_rule_test staged_fo_rule_test lm_stage_plan_test bench_blob_layout_test kv_auto_spill_test conversation_heap_test batch_telemetry_test"
case "$kind" in
  flash)     args="$common $cuda -DSTRATA_BUILD_INKLING=ON"; targets="strata strata-inkling"; after=true ;;
  q4_lite)   args="$common $cuda -DSTRATA_BUILD_INKLING=OFF -DSTRATA_GEOMETRY=q4_lite"; targets=strata; after=true ;;
  hosttests) args="$common -DSTRATA_ENABLE_CUDA=OFF -DSTRATA_BUILD_INKLING=OFF -DSTRATA_BUILD_TESTS=ON -DSTRATA_BUILD_CONVERSATION_TESTS=ON"
             targets=$tests; after="cd /b/hosttests && ctest -j 4 --output-on-failure -R '^(${tests// /|})\$'" ;;
  *) sed -n '2,14p' "$0" >&2; exit 2 ;;
esac
exec docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp -e CCACHE_DIR=/b/ccache -e CCACHE_NOHASHDIR=1 -e CCACHE_COMPILERCHECK=content \
  -v "$src:/src:ro" -v "$plugin:/plugin:ro" -v "$work:/b" --entrypoint bash "$image" -c \
  "set -e; cmake -G Ninja -S /src/engine -B /b/$kind $args > /b/$kind-configure.log 2>&1 || { tail -30 /b/$kind-configure.log; exit 1; }; cmake --build /b/$kind -j $jobs --target $targets -- -k 0; $after"
