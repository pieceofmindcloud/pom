# syntax=docker/dockerfile:1
#
# The toolchain the Linux release is compiled in (`scripts/linux-release-build.sh`).
# A binary needs at least the glibc it was linked against, so the release is built on
# the oldest Ubuntu it supports, not on whatever the build machine runs: built on the
# machine itself, the AppImage of v1.0.5 required glibc 2.43 and failed to start in the
# Ubuntu 24.04 Docker image (`packaging/docker/Dockerfile`) and on every older system.
# Keep this base and `UBUNTU` in `packaging/docker/Dockerfile` on the same release.
ARG CUDA_VERSION=13.4.1
FROM nvidia/cuda:${CUDA_VERSION}-devel-ubuntu24.04

ENV DEBIAN_FRONTEND=noninteractive

# What the release job used to require on the machine: the llama.cpp build (cmake,
# clang, libclang for bindgen, mold that `.cargo/config.toml` forces as linker), the
# Vulkan backend (headers and glslc) and the desktop window (GTK 3, WebKitGTK 4.1).
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential \
    ca-certificates \
    clang \
    cmake \
    curl \
    git \
    glslc \
    libclang-dev \
    libgtk-3-dev \
    libshaderc-dev \
    libsoup-3.0-dev \
    libssl-dev \
    libvulkan-dev \
    libwebkit2gtk-4.1-dev \
    mold \
    pkg-config \
    && rm -rf /var/lib/apt/lists/*

# Rust for any user: the build runs as the runner's own uid so the files it leaves in the
# workspace stay removable by the runner. The registry is mounted from the host at run time.
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable \
    && chmod -R a+rwX /opt/rustup /opt/cargo
