#!/usr/bin/env bash
#
# Compiles the Linux release binaries (`pom`, `pom-plugin-host`) inside the Ubuntu 24.04
# toolchain of `packaging/linux-build/Dockerfile`, so they need only that release's glibc
# whatever the build machine runs. Used by `.github/workflows/release-linux.yml`; also runs
# by hand on any machine with Docker:
#
#     CARGO_FEATURES=embed-ui,desktop scripts/linux-release-build.sh
#
# The web interface must already be built (`apps/frontend/dist`, for `embed-ui`).
# Output: `$POM_RELEASE_TARGET_DIR/release/{pom,pom-plugin-host}` (default
# `target-linux-release/`). It is a target folder of its own on purpose: objects and build
# scripts compiled on the host link against the host's glibc, and cargo would reuse them.
#
# Environment: CARGO_FEATURES (required), CUDAARCHS (the wide release list; trimmed here
# when the toolkit is CUDA 13 or newer), LLAMA_SOURCE (the fork checkout, inside the
# repository or an absolute path), POM_RELEASE_VERSION, CARGO_BUILD_JOBS (default 4),
# POM_LINUX_BUILD_CUDA_VERSION (the toolkit of the image, default 13.4.1; 12.9.1 keeps
# compute_50/61/70), POM_RELEASE_TARGET_DIR, POM_CARGO_REGISTRY_CACHE.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
features="${CARGO_FEATURES:?set CARGO_FEATURES}"
cuda_version="${POM_LINUX_BUILD_CUDA_VERSION:-13.4.1}"
image="pom-linux-build:cuda${cuda_version}-ubuntu24.04"
target_dir="${POM_RELEASE_TARGET_DIR:-$root/target-linux-release}"
registry="${POM_CARGO_REGISTRY_CACHE:-$HOME/.cache/pom-release/cargo}"
mkdir -p "$target_dir" "$registry/registry" "$registry/git"

docker build --quiet --build-arg CUDA_VERSION="$cuda_version" -t "$image" "$root/packaging/linux-build" >/dev/null

# Every path the build reads is mounted at the same absolute path, so the ones cargo and
# CMake record stay valid between runs.
mounts=(-v "$root:$root" -v "$target_dir:$target_dir"
    -v "$registry/registry:/opt/cargo/registry" -v "$registry/git:/opt/cargo/git")
llama="${LLAMA_SOURCE:-}"
if [ -n "$llama" ]; then
    llama="$(cd "$llama" && pwd -P)"
    case "$llama" in "$root"/*) ;; *) mounts+=(-v "$llama:$llama") ;; esac
fi

docker run --rm --user "$(id -u):$(id -g)" "${mounts[@]}" -w "$root" \
    -e HOME=/tmp/home \
    -e CARGO_TARGET_DIR="$target_dir" \
    -e CARGO_FEATURES="$features" \
    -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" \
    -e CUDAARCHS="${CUDAARCHS:-}" \
    -e LLAMA_SOURCE="$llama" \
    -e POM_RELEASE_VERSION="${POM_RELEASE_VERSION:-}" \
    "$image" bash -euc '
        mkdir -p "$HOME"
        [ -n "$LLAMA_SOURCE" ] || unset LLAMA_SOURCE
        # CUDA 13 no longer builds compute_50/61/70 ("Unsupported gpu architecture").
        if [ -n "$CUDAARCHS" ]; then
            cuda_major=$(nvcc --version | sed -n "s/.*release \([0-9]*\)\..*/\1/p")
            if [ "${cuda_major:-0}" -ge 13 ]; then
                CUDAARCHS=$(printf "%s" "$CUDAARCHS" | tr ";" "\n" | grep -vE "^(50|61|70)-" | paste -sd ";" -)
            fi
            echo "nvcc ${cuda_major:-?}: CUDAARCHS=$CUDAARCHS"
            export CUDAARCHS
        else
            unset CUDAARCHS
        fi
        echo "glibc: $(ldd --version | head -n 1)"
        cargo build --release --locked -p node -p pom-plugin-host --features "$CARGO_FEATURES"
    '

# The check that would have caught v1.0.5: the binary must not need a newer glibc than
# the toolchain image has.
needed=$(objdump -T "$target_dir/release/pom" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -n 1)
echo "pom requires $needed"
floor=GLIBC_2.39
if [ "$(printf '%s\n%s\n' "$needed" "$floor" | sort -V | tail -n 1)" != "$floor" ]; then
    echo "the release binary requires $needed, newer than Ubuntu 24.04's $floor" >&2
    exit 1
fi
