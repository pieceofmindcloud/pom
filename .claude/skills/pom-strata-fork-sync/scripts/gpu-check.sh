#!/usr/bin/env bash
# One GPU check of a Strata runtime, in the plugin's runtime image.
#
#   gpu-check.sh <old|new> <runtime dir> <flash|qwen4|qwen36> <whole|split> <out dir> [sessions]
#
# Run one at a time: two on the same card distort each other, and may not fit. Then gpu-compare.py <out dir>.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
label=$1 runtime=$(realpath "$2") family=$3 mode=$4; mkdir -p "$5"; out=$(realpath "$5"); sessions=${6:-}
image=${STRATA_IMAGE:-pom-plugin-strata-runtime:cuda13.4.1}
# --init: Strata's server ends an engine whose parent is PID 1 as a leftover, and without it the check itself is PID 1,
# so the first stage would be killed when the second one starts.
exec docker run --rm --init --gpus all --name "strata-check-$label-$family-$mode" --user "$(id -u):$(id -g)" -e HOME=/tmp \
  -v /storage:/storage:ro -v "$runtime:$runtime:ro" -v "$here:/check:ro" -v "$out:$out" --entrypoint python3 "$image" \
  /check/gpucheck.py "$runtime" "$family" "$mode" "$out/$label-$family-$mode${sessions:+-s}.json" ${sessions:+sessions}
