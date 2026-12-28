#!/usr/bin/env bash
# Builds the slim image (Dockerfile.slim): CPU only, no CUDA or Vulkan, for a
# relay or a visitor, on linux/amd64 or linux/arm64. See
# docs/subsystems/build-and-run.md, section "Slim image".
#
#   ./scripts/build-docker-slim.sh arm64                 # -> pom-slim:arm64
#   ./scripts/build-docker-slim.sh amd64                 # -> pom-slim:amd64
#   ./scripts/build-docker-slim.sh                       # the host's architecture
#   POM_SLIM_IMAGE=pom-slim:v1 ./scripts/build-docker-slim.sh arm64
#   POM_LLAMA_CPP_SOURCE_DIR=../llama.cpp ./scripts/build-docker-slim.sh amd64
#
# The architecture can also come from POM_SLIM_ARCH. Arguments after it go to
# `docker buildx build`. Ship the image to a machine without a registry:
#   docker save pom-slim:arm64 | gzip -1 | ssh <host> 'gunzip | docker load'
set -euo pipefail

cd "$(dirname "$0")/.."

arch=${POM_SLIM_ARCH:-}
case "${1:-}" in
  amd64|arm64) arch=$1; shift ;;
esac
if [ -z "$arch" ]; then
  case "$(uname -m)" in
    x86_64|amd64) arch=amd64 ;;
    aarch64|arm64) arch=arm64 ;;
    *) echo "unknown host architecture $(uname -m): pass amd64 or arm64" >&2; exit 1 ;;
  esac
fi
case "$arch" in
  amd64|arm64) ;;
  *) echo "unsupported architecture: $arch (amd64 or arm64)" >&2; exit 1 ;;
esac

image=${POM_SLIM_IMAGE:-pom-slim:$arch}

# Commit and release are read on the host, like scripts/build-docker.sh: the
# build context has no .git.
commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ -n "$(git status --porcelain --untracked-files=no 2>/dev/null)" ]; then
  commit="${commit}-dirty"
fi
if [ -z "${POM_RELEASE_VERSION:-}" ]; then
  timeout 20 git fetch --tags --quiet 2>/dev/null || true
  POM_RELEASE_VERSION=$(git tag --list 'v[0-9]*' --sort=-v:refname 2>/dev/null | head -n 1)
fi
echo "image: $image  arch: $arch  commit: $commit  release: ${POM_RELEASE_VERSION:-<crate version>}"

# The llama.cpp fork is compiled from source for both architectures (the
# published release packages are x64 only and carry the GPU backends). It has
# to be the fork's revision the pinned pom-plugin-llama.cpp builds against, as
# for `cargo build`.
llama_source_dir=${POM_LLAMA_CPP_SOURCE_DIR:-llama.cpp}
if ! llama_source_dir=$(cd "$llama_source_dir" 2>/dev/null && pwd -P); then
  echo "cannot find POM_LLAMA_CPP_SOURCE_DIR=${POM_LLAMA_CPP_SOURCE_DIR:-llama.cpp}" >&2
  exit 1
fi
if [ ! -d "$llama_source_dir/ggml" ]; then
  echo "POM_LLAMA_CPP_SOURCE_DIR must contain ggml/: $llama_source_dir" >&2
  exit 1
fi
llama_context=$(mktemp -d "${TMPDIR:-/tmp}/pom-slim-llama.XXXXXX")
trap 'rm -rf "$llama_context"' EXIT
(
  cd "$llama_source_dir"
  tar --exclude=.git --exclude=build --exclude='./build-*' --exclude='./models' \
    --exclude='*.gguf' --exclude=node_modules --exclude='*.key' \
    --exclude='*.pem' --exclude='*.p12' --exclude='*.pfx' \
    --exclude='.env' --exclude='.env.*' -cf - .
) | (cd "$llama_context" && tar -xf -)

docker buildx build --load \
  --platform "linux/$arch" \
  -f Dockerfile.slim \
  --build-context llama-fork="$llama_context" \
  --build-arg POM_BUILD_COMMIT="$commit" \
  --build-arg POM_RELEASE_VERSION="${POM_RELEASE_VERSION:-}" \
  -t "$image" \
  "$@" \
  .

docker image inspect "$image" --format 'built {{index .RepoTags 0}}: {{.Architecture}}, {{.Size}} bytes'
