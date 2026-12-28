# Build and run

How the project compiles, packages and runs. The code is authoritative; this
document reflects the current state of the repository. The root `README.md`
is presentation, not a source of truth for architecture.

## Crate workspace

The root `Cargo.toml` defines a workspace with five members and
`default-members = ["crates/node"]`, so `cargo build`/`cargo test` at the root
build and test the node. For every public crate plus the node, use
`cargo test --workspace`. `resolver = "2"`; version and edition (0.1.0, 2021)
come from `[workspace.package]`; the shared dependencies are `anyhow`, `serde`
and `serde_json`.

- `node` - the only binary (`pom`), the whole product. It only depends on
  `routing-contract` (path dep). It is a single-root binary (`src/main.rs`)
  that declares its modules through `#[path]`; the `cuda`/`metal` features are
  passed on to `llama-cpp-sys-2`.
- `routing-contract` - serializable, versioned routing contract.
- `routing-base` - open deterministic planner (called by nobody today; see
  Defects).
- `config`, `types` - extraction points, empty scaffolding today (lib.rs with
  no content, nothing links them).

Note: the `crate::config` references inside `node` are its own module
`crates/node/src/utils/config.rs`, not the `config` crate.

## Cargo build

```bash
cargo build --release    # binary at target/release/pom
cargo build              # debug
cargo test               # node tests
```

- The release profile in `.cargo/config.toml` uses `opt-level = 3`,
  `lto = "fat"` and `codegen-units = 1` (measured ~30x in the sampler's hot
  loop), `debug = 0`. On Linux the linker is clang with `-fuse-ld=mold` to
  speed up the fat LTO link; **the `mold` package is a build dependency on
  Linux** (`apt-get install mold`). `BINDGEN_EXTRA_CLANG_ARGS` points
  llama-cpp-sys's bindgen at the GCC headers on Ubuntu (apt's clang does not
  bring them); on macOS it is harmless.
- **Features**: `cuda`/`metal` (empty default) passed on to `llama-cpp-sys-2`,
  which builds the native GGML with CUDA or Metal. E.g.
  `cargo build --release --features cuda`. They are used by the `Dockerfile`
  and by devupdate (`POM_BUILD_FEATURES`). In CUDA builds, CUDA Graphs are off
  by default to avoid the extra VRAM reservation that can fail in
  `cudaGraphLaunch` even after warm-up. To enable it, only when free VRAM is
  proven, use `POM_CUDA_GRAPHS=1 cargo build --release --features cuda`.
- sysmon queries the device descriptions in ggml's own backend registry after
  it is initialized. The common bridge `llama_rs_backend_devices_json`, in
  `vendor/llama-cpp-sys-2`, also includes the PCI `device_id` so the Vulkan
  description is matched with the right card. Linux still uses
  `/usr/share/misc/pci.ids` or `/usr/share/hwdata/pci.ids` as a fallback; macOS
  uses the Metal description and then `system_profiler`.
- The Hugging Face provider is native HTTP in Rust (`reqwest`): the POM build
  does not install `hf`, Python or any other external runtime.
- `crates/llama-engine/build.rs` reads, read-only, the same checkout prepared by
  `vendor/llama-cpp-sys-2/build.rs` to generate
  `OUT_DIR/mtp_graph_architectures.rs`. The first path is the Cargo metadata
  `DEP_LLAMA_LLAMA_SOURCE`, published after the dependency picks the source;
  there is a fallback to `LLAMA_SOURCE` and then to
  `vendor/llama-cpp-sys-2/llama.cpp`. On Windows that is the real directory
  installed by the earlier preparation, not the ignored `llama.cpp` folder at
  the root; Cargo runs the dependency's build script before the build script of
  the crate that generates the list. The extractor walks the effective
  `LLM_GRAPH_TYPE_DECODER_MTP` checks in `src/models`, crosses each class with
  the dispatch in `src/llama-model.cpp` and uses the `LLM_ARCH_NAMES` table in
  `src/llama-arch.cpp` to get the string compared with the GGUF's
  `general.architecture`. The check must be in the unambiguous scope of
  `build_arch_graph`; comments do not count. If the fork is missing, no check is
  found, the result has fewer than thirteen entries, or it is inconsistent, the
  build fails loudly.

### Cache shared between worktrees

For local builds, load the helper before calling Cargo:

```bash
brew install sccache             # once on macOS
source scripts/build-env.sh
cargo build --release --features metal
```

The helper only turns on the cache when it finds `sccache` in `PATH`. Without
the tool, it leaves the environment unchanged and the build goes the normal
way. When the cache is available, these are the defaults:

| Variable | Default | Effect |
|---|---|---|
| `SCCACHE_DIR` | `$HOME/.cache/sccache` | local content-addressed cache shared by the worktrees |
| `SCCACHE_CACHE_SIZE` | `80G` | compile cache ceiling |
| `SCCACHE_SERVER_UDS` | `$SCCACHE_DIR/server.sock` | socket of the server dedicated to the shared cache |
| `CARGO_TARGET_DIR` | `$HOME/.cache/pom-target` | Cargo output shared by the worktrees |
| `RUSTC_WRAPPER` | `sccache` | caches Rust compilations |
| `CMAKE_C_COMPILER_LAUNCHER` | `sccache` | caches C in llama.cpp's CMake |
| `CMAKE_CXX_COMPILER_LAUNCHER` | `sccache` | caches C++ in llama.cpp's CMake |
| `CMAKE_CUDA_COMPILER_LAUNCHER` | `sccache` | keeps the CUDA path consistent on the CUDA build server |
| `CCACHE` | `sccache` | wraps the `nvcc` called directly by `llama-engine` |

The values can be overridden before the `source`, for example
`CARGO_TARGET_DIR=/tmp/pom-target source scripts/build-env.sh`. The shared
target is a Cargo output, not sccache's CAS: for incompatible toolchains,
platforms or feature combinations, use a separate explicit target. sccache's
CAS is safe for concurrent compilations and avoids recompiling the same objects
in different worktrees. `vendor/llama-cpp-sys-2/build.rs` passes the three
`CMAKE_*_COMPILER_LAUNCHER` variables on to CMake and watches them as Cargo
rerun inputs.

To inspect and clear the cache, with no builds running:

```bash
source scripts/build-env.sh
sccache --show-stats
sccache --zero-stats
sccache --stop-server
rm -rf "$HOME/.cache/sccache"
```

`.cargo/config.toml` does not define the wrappers: that would make a wrapper
mandatory on machines without sccache and would not allow explicitly selecting
the shared server/socket.

### Cache in GitHub Actions

The Linux and both macOS release workflows resolve the current SHA of the
fork's `pom` branch before the build (the `ref` input of
`.github/actions/llama-cache`). The Windows workflow instead uses
a published fork tag, as described below. For the source builds, the fork
checkout lives in `.ci-cache/llama.cpp`, outside the versioned symlink, and is
stored by `actions/cache` with the key:

```text
llama-source-v1-<system>-<architecture>-<fork-sha>
```

After the restore, the preparation step confirms with `git rev-parse` that the
checkout has exactly that SHA. On a cache miss, it does the shallow clone and
refuses to continue if the branch moved between resolution and clone. The build
gets `LLAMA_SOURCE` to use that directory; so `actions/checkout`'s `git clean`
does not turn the vendored clone into an implicit dependency on the runner's
previous state.

The `llama-cpp-sys-2` wrappers use header names without a directory prefix.
`build.rs` explicitly adds to bindgen and to the C++ bridge the `include/`,
`ggml/include/`, `src/`, `common/`, `tools/mtmd/` and `vendor/` directories of
the selected tree. So the cache is not restored over
`vendor/llama-cpp-sys-2/llama.cpp`, avoiding a conflict with the placeholder
the Windows checkout materializes. The same path works with the local vendored
checkout, with `LLAMA_SOURCE` and inside the Dockerfile.

On Windows, `canonicalize()` can return the extended `\\?\` prefix. bindgen
accepts that path, but CMake/MSBuild and some MSVC versions do not. Before
handing the source, directories or files to `cmake::Config` or `cc::Build`,
`build.rs` strips the prefix; the paths reach the compilers as conventional
`D:\...` or UNC, even when the source came from `.ci-cache`.

The workflows also enable `mozilla-actions/sccache-action` with the GitHub
cache backend. `RUSTC_WRAPPER`, the three CMake launchers and `CCACHE` point
to `sccache`, so the same content-addressed cache covers the Rust units,
llama.cpp's C/C++ and the CUDA bridge when there is CUDA. Windows does **not**
use `sccache` (a wrapped `nvcc` on Windows is not worth the risk); there, where
the runner is ephemeral, only `Swatinem/rust-cache` covers `~/.cargo` and
`target/`; its extra key includes the fork SHA and `hashFiles('**/Cargo.lock')`.
Linux and the alternative macOS workflow use persistent self-hosted runners.
The self-hosted macOS workflow keeps Cargo output in
`$HOME/.cache/pom-target`, outside the checkout that `actions/checkout` cleans,
while `sccache` covers recompilations across revisions and worktrees.

That combination invalidates the checkout when the fork changes, invalidates
the Cargo cache when the lockfile changes and lets `sccache` itself separate
compilers, flags and source content. The first build of a key still pays for
clone, configure and compilation; on the following ones, the expectation is to
skip the minutes of unchanged C/C++ and Rust units. The final link, especially
release LTO, still runs, so the gain is not the total build time. The strategy
was validated offline by inspecting the workflows,
`vendor/llama-cpp-sys-2/build.rs` and the keys; no workflow run was triggered.

### Development Docker with a release or a local fork

The Compose files build with `POM_LLAMA_CPP_MODE=release` by default;
`scripts/build-docker.sh` called without the variable builds in `source`.
`build-docker.sh` queries the remote `pom` branch, derives the
same tag as `get-tag-name` in the workflow and passes the exact tag to Docker.
It also accepts `POM_LLAMA_CPP_RELEASE_TAG` to pin an already chosen release.
The fork's workflow must finish and publish the assets before this build: a
tag without the CPU x64, CUDA 13.4 x64, Vulkan x64 packages and the source
archive fails with no fallback. The manual dispatch must use the
`pom` branch; a push to that branch does not trigger the
automatic rule, which is restricted to `master`.

The tag's source archive provides the headers and sources used by bindgen, MTP
and POM's bridges; in the builder it sits at `/build/llama.cpp`, the target of
the vendored symlink, and an explicit `LLAMA_SOURCE` takes precedence over that
symlink. That keeps the release's empty named context from being mistaken for
an incomplete checkout. `POM_LLAMA_CPP_PREBUILT_LIB_DIR` makes
`vendor/llama-cpp-sys-2/build.rs` validate and copy `libllama.so`,
`libggml.so`, `libggml-base.so` and `libllama-common.so` (on Windows MSVC, the
`.lib` import libraries of the same four into `lib/` and their `.dll`s into
`bin/`, which the build copies next to the binary), and skip only llama.cpp's
CMake. The C++ wrapper, mtmd, bindgen and POM's own CUDA MoE
kernels stay in the local build. Every cluster machine uses the same `pom` executable,
built with CUDA and Vulkan; the GGML CPU, Vulkan and CUDA modules sit together
next to the binary and the runtime picks the backend from the visible devices.
The `CUDA_VERSION-runtime` image provides cudart/cuBLAS and the Vulkan/RADV
loader.

To build against a local checkout, even outside the POM root:

```bash
POM_LLAMA_CPP_MODE=source \
POM_LLAMA_CPP_SOURCE_DIR=/storage/nvme1/projects/llama.cpp \
  ./scripts/build-docker.sh
```

The script prepares a temporary named context without `.git`, model data in
`models/` at the root, credentials or build directories, but keeps uncommitted
local sources, including `src/models/` and `build-*` files inside `cmake/` and
`common/`. The target cache is isolated by that checkout's commit and delta.
In `source`, the Dockerfile keeps the normal CMake build and picks the CUDA
`base` image. In `release`, it uses the cache keyed by the tag and the
`runtime` image. Besides development Docker, `release-windows.yml` uses the
prebuilt mode; the other GitHub Actions builds still compile the fork from
source.
`scripts/test-docker-build-mode.sh` tests the selection without real Docker.

**The two modes do not run on the same processors.** In `release` the GGML CPU
backend is a set of modules built with `GGML_CPU_ALL_VARIANTS`, and the runtime
loads the one the processor supports. In `source` (and in every plain
`cargo build`) the CPU backend is linked into the binary and compiled with
ggml's defaults for x86-64 - SSE 4.2, AVX, AVX2, BMI2, FMA and F16C - with no
check before using them: on a processor without AVX2 (an old one, or a virtual
machine given a generic CPU model) the first vector instruction is SIGILL.
`vendor/llama-cpp-sys-2/build.rs` sets the `ggml_cpu_linked` cfg when the CPU
backend is linked, `ggml_cpu_built_with()` reads what it was compiled for, and
`llm::init_backend` (`crates/llama-engine/src/llm/config.rs`) compares that
with the processor before every `llama_backend_init`: the load is refused with
the missing instruction sets named and the node stays up. A machine like that
needs a `release` mode image, or the host processor exposed to the guest.

### Measurement on macOS

Measurement taken on 2026-09-09, Apple Silicon, release profile and
`--features metal`, with a local `llama.cpp` checkout. The baseline was a clean
worktree without wrappers, with `GGML_CCACHE=OFF`; the numbers after the helper
use the shared target and the cache in `~/.cache/sccache`.

| Scenario | Time | Cargo output | Cache |
|---|---:|---|---|
| Before, clean build | 6m39s | `target/`: 1.4G in the worktree | no sccache requests |
| After, cold cache | 6m33s | `$HOME/.cache/pom-target`: 1.4G; local `target/` unused | 732 misses, 224 MiB |
| After, warm cache after `cargo clean` | 6m39s | `$HOME/.cache/pom-target`: 1.4G; local `target/` unused | 728 cumulative hits, 42.47% of requests |

The fat LTO link is still the largest share of the time and is not cached by
sccache; the measured gain is in the Rust/C/C++ compilations. In a second
worktree on the same commit, the shared target also lets Cargo find the binary
already built, without creating another 1.4G tree. The cold cache recorded four
errors on sccache's C/C++ path, but the compiler recovered and the final binary
passed; llama.cpp's existing warnings still show up.

To validate Vulkan on this macOS, the host needed `vulkan-headers`,
`vulkan-loader`, `shaderc`, `molten-vk`, `spirv-headers` and `glslang`. Since
Homebrew does not expose a monolithic SDK, CMake got the paths explicitly and
the SPIR-V headers were added to the include path:

```bash
brew install vulkan-headers vulkan-loader shaderc molten-vk spirv-headers glslang
source scripts/build-env.sh
export CMAKE_Vulkan_INCLUDE_DIR=/opt/homebrew/opt/vulkan-headers/include
export CMAKE_Vulkan_LIBRARY=/opt/homebrew/opt/vulkan-loader/lib/libvulkan.dylib
export CMAKE_PREFIX_PATH=/opt/homebrew/opt/vulkan-loader:/opt/homebrew/opt/vulkan-headers:/opt/homebrew/opt/shaderc:/opt/homebrew/opt/molten-vk:/opt/homebrew/opt/spirv-headers:/opt/homebrew/opt/glslang
export CPATH=/opt/homebrew/opt/spirv-headers/include
cargo build --features vulkan
```

That validation passed on the dev profile in 13.35s. Without those
dependencies, the attempt fails at configure with `Vulkan_LIBRARY`,
`Vulkan_INCLUDE_DIR` or `glslc` missing; that is a host precondition, not a
change to this wiring.

### Isolated CUDA validation on the CUDA build server

CUDA validation must not write to the served checkout nor to the directory the
deployment script uses. The validation checkout is `/data/ftk-cuda-src`, with
`llama.cpp` pointing to `/data/ftk-cuda-llama`, and the separate target is
`/data/ftk-cuda-target`. On that server, `nvcc` lives in `/usr/local/cuda-12/bin`, but
does not enter the `PATH` of a non-interactive SSH session. The reproducible
invocation is:

```bash
ssh <cuda-server> 'bash -lc "cd /data/ftk-cuda-src && \
  export PATH=/usr/local/cuda-12/bin:\$PATH && \
  export CUDAARCHS=120 && \
  export CUDACXX=/usr/local/cuda-12/bin/nvcc && \
  export NCCL_ROOT=/usr && \
  export GGML_CUDA_NCCL=ON && \
  export CCACHE=ccache && \
  CARGO_TARGET_DIR=/data/ftk-cuda-target \
  cargo build --release --features vulkan,cuda"'
```

The `PATH` is needed because `build.rs` runs the `nvcc` program directly;
`CUDACXX` must also be set for the sub-builds that follow the CMake
convention. `CUDAARCHS=120` limits the CUDA build to that server's GPU.
`NCCL_ROOT=/usr` points `FindNCCL` at the host install, and
`GGML_CUDA_NCCL=ON` is needed to opt into the collective path. `build.rs` also
reads the resolved library from `CMakeCache.txt` and emits the dynamic link for
the Rust executable; without it, llama.cpp's static archive leaves `nccl*`
symbols unresolved at the final link. `CCACHE=ccache` makes `build.rs` run
`ccache nvcc`; the Rust target stays in `/data/ftk-cuda-target`.
The served binary's own target directory is reserved for it and is never used to
validate a revision.

## Product identity (`brand.json`)

`brand.json`, at the root, is the single source of the name, the slogan and the
logo files. Renaming the product means editing that file - and, only for the
executable, the `[[bin]]` in `crates/node/Cargo.toml`, which cargo requires as
a literal.

- **Binary**: embeds the file at compile time (`crates/brand/src/lib.rs`,
  `include_str!`), so the name travels inside the executable and there is no
  file to ship next to it. Everything that carried the old name now derives
  from the `slug`: `brand::config_filename()` (`pom.json`),
  `brand::env_var("HOME")` (`POM_HOME`), the identity key (`.pom-node.key`,
  the node's only key), `brand::gguf_key("start_layer")` (`pom.start_layer`) and
  `brand::dns_record()` (`_pom`, the pkarr TXT). A test breaks if any of them
  stops deriving.
- **UI**: `apps/frontend/scripts/build-brand.mjs` runs before dev/build/test
  (npm pre-hooks), copies the manifest to `src/brand/` and the images to
  `public/brand/` - both folders are generated and ignored by git.
  `src/lib/brand.ts` exposes `brand` and `storageKey()`, which gives the prefix
  of the `localStorage` keys (`pom.theme`, `pom.locale`, ...). `index.html`
  cannot import anything, so the `brandHtml` plugin in `vite.config.ts`
  replaces `%BRAND_NAME%`, `%BRAND_SLUG%` and the icons at build time - that is
  what keeps the browser tab from announcing an old name.
- **Images**: `assets/brand/` holds the full logo (`pom-logo.png`, the lockup
  with lettering and slogan), the icon art (`pom-icon-src.png`, the source), the
  square 1024 mark (`pom-mark.png`), the PNGs from 16 to 512 and `favicon.ico`.
  The copies served by the UI carry a **content hash in the name**
  (`pom-icon-512.f95e6ea3.png`), because `webapp.rs` serves everything that is
  not `index.html` as `immutable` for a year - with a fixed name, a new logo
  would not reach anyone who already opened the screen.
- **The lockup has two artworks, one per theme**: `logo.light` and `logo.dark`
  in `brand.json`, so it needs no plate behind it - each theme gets the art drawn
  for its background. The dark one is **derived** from the light one by
  `scripts/derive-dark-logo.py`: the lettering (flat petrol blue, made for a
  light background) gets its luminance mirrored, and the brain illustration is
  left alone, because recoloring it flattened the volume. When a real dark
  artwork exists, overwriting `assets/brand/pom-logo-dark.png` is the whole
  change - and the script can be deleted.
- **Language selector flags**: `assets/brand/flags/{us,br}.svg`, mapped by
  locale in `brand.json` (`flags`). They are SVG because the target is a 24x16
  icon in the sidebar and a small stretched PNG looks dirty; swapping the art
  means replacing the file and running the UI build.

### Application icon, per platform

A Unix executable carries no icon; each system solves that its own way, and all
three come from the same `brand.json` (`app_icons`):

| System | File | How it gets in |
|---|---|---|
| Windows | `assets/brand/pom.ico` | a resource **inside the `.exe`**, written by `crates/node/build.rs` (`embed_windows_icon`, via `winresource`). The `cfg(windows)` there is the host's: the release builds the Windows target on a Windows runner. Cross-building from Linux comes out without an icon, silently, instead of breaking the build. The binary uses `windows_subsystem = "windows"`; `crates/node/src/windows_status.rs` opens `/admin-ui/chat` in WebView2 and keeps the window reachable from the notification area. |
| macOS | `assets/brand/pom.icns` + `assets/brand/macos/pom-status-template{,@2x,@3x}.png` | the bundle shows the icon, not the binary: `scripts/make-macos-app.sh` builds `POM.app` around the already compiled executable (Info.plist, `LSUIElement`, Finder icon in `Resources/` and the `NSStatusItem` template image, generated by `scripts/derive-macos-status-icon.py`). The `.icns` is the only icon that is not square: macOS does not round an app icon, so `scripts/generate-brand-assets.py` bakes in an opaque rounded 824 tile on a 1024 canvas with fully transparent margins. `Info.plist` declares the microphone and speech recognition texts the Chat's native dictation needs, with `assets/brand/macos/pt-BR.lproj/InfoPlist.strings` translating them. The binary turns on the AppKit/WebKit bridge only on that target - `cc` is a build-dependency only for a macOS host; the release runs the script and ships the `.app` in the macOS package. |
| Linux | `assets/brand/linux/hicolor/**` + `pom.desktop` | `hicolor` tree from 16 to 512 and the `.desktop` entry, packaged in `share/` in the tarball. Installing means copying to `~/.local/share/{icons,applications}`. |

**The `.app` must find the UI.** Inside the bundle the binary sits in
`Contents/MacOS/`, where walking up from the executable never reaches a project,
so `project_root()` would fall back to `~/.pom` and the interface would not be
there. `config::bundled_ui_dist()` resolves `Contents/Resources/apps/frontend/dist`
before trying the project root; the release script copies `dist` there.

To rename the product again: edit `brand.json`, change the `[[bin]]`, produce
the new images in `assets/brand/` and rename the config and keys already
written to disk on each machine, because they still carry the previous name.

## Commit stamp (crates/node/build.rs)

The commit shown in `/api/ui/node` (`build_commit`) identifies a peer without
a shell. `build.rs` compiles a fallback: `git rev-parse --short HEAD` + the
suffix `-dirty` if `git status --porcelain` shows changes, or
`desconhecido` ("unknown") if git cannot be read. At runtime, `build_commit()`
prefers `POM_BUILD_COMMIT` when it is not empty. Docker injects that variable in
the final stage from the commit read on the host; it does not enter the build
environment and invalidates neither Cargo nor npm. `rerun-if-changed` on
`.git/HEAD` and `.git/index` refreshes the fallback of local builds.

## Updating POM from its own releases

`crates/node/src/pom_core_update.rs` (separate from `crates/node/src/plugins.rs`
and from `devupdate.rs`) looks for a newer POM in the GitHub releases of
`pieceofmindcloud/pom`, read as a public repository with no token, and falls
back to the site's listing (`<license server>/v1/pom/latest`) when GitHub does
not answer. Neither needs a plugin license. The release a binary is comes from
`POM_RELEASE_VERSION`, which `crates/node/build.rs` stamps: the release
workflows and `scripts/release-ksia.sh` set it to the tag being published, and
any other build takes the newest `v*` tag the checkout knows (falling back to
`v<CARGO_PKG_VERSION>`). The asset is picked by platform and build: the
AppImage when the process runs from one (`APPIMAGE`), the
`unknown-linux-gnu-{cuda|cpu}` tarball (or AppImage, for the ksia AppImages; the
CUDA + Vulkan AppImage of `release-linux.yml` keeps the bare `-x86_64.AppImage`), the `pc-windows-msvc[-cuda-vulkan]`
zip, or the macOS disk image. A node in a container (`/.dockerenv`) is never
updated in place: rebuild its image.

Installing is the operator's act (`POST /api/ui/pom-update/apply`). The asset
is downloaded into `.pom-update/` next to the installation, checked against its
size and, when the source gives one, its SHA-256, and unpacked (`tar`, also
used for the Windows zip; `hdiutil` + `ditto` for the disk image). The node then
copies `pom-plugin-host` into that folder, writes a plan and starts it detached
with `--apply-update` (`crates/plugin-host/src/update.rs`), and exits. The host
waits for the node to be gone, moves each installed entry the package carries
aside, moves the new one in its place (so the host, the interface and the
libraries of a package are updated with the binary; files the package does not
carry, such as `pom.json`, stay), and starts POM with the original arguments.
Any failed move puts back what was already swapped and starts the old release.
Under a service manager that kills the whole process group on exit the
detached host may not survive; such an installation should be updated by its
package manager. See `docs/subsystems/enterprise-licensing.md`,
"POM updates".

## Updating a node from its own UI (development only)

`backend/devupdate.rs`. Each peer's card gets "Update and restart" when **that
process** started with `POM_DEV_UPDATE=1` - it is an environment variable, per
process, because the config is rewritten by the UI itself and a field there
would leave the gate switchable over the network. `POM_BUILD_FEATURES=cuda` (or
`metal`) says which features the machine builds with; without it a GPU machine
loses offload on the first click.

- **Acting on another peer is forwarding**: the panel only talks to its own node
  (relative paths in `apps/frontend/src/lib/api.ts`), so
  `POST /api/ui/dev/update` with `{"node_id": "..."}` makes the local node
  forward. The gate is checked **on the target**, never on the forwarder.
- **No destructive command**: the sequence refuses a branch other than `main`,
  a detached HEAD and a dirty tree, and only then runs `git pull --ff-only` and
  `cargo build --release`. There is no `reset`, `checkout`, `clean` or `stash`,
  so on a machine where someone is coding the button fails and explains. If any
  step fails, nobody restarts.
- **Each node restarts itself** (`/api/ui/dev/restart`): none can respawn its
  sibling, because it knows neither its `POM_CONFIG` nor its `POM_NODE_KEY`. A
  sibling is a peer with the same hostname **and** the same network host
  (`same_machine`) - hostname alone would match two VMs called `ubuntu`; a peer
  with `addr` `0.0.0.0`/`::` is discarded, because that unrewritten address
  points to the node itself.
- `devupdate` does **not** write the last-slice record: that lifecycle belongs
  to `runtime.rs` (see `deployment.md`), and a write here could only lie.

## Docker

- **`Dockerfile`**: independent stages for dependencies, Rust, frontend and
  runtime. The build base `nvidia/cuda:13.4.1-devel-ubuntu24.04` installs the
  native tools; the Rust stage builds a single `pom` with
  `--features cuda,vulkan` and `pom-plugin-host`, while the frontend stage
  installs npm and runs `npm run build`. CPU stays available through the GGML
  CPU module; CUDA and Vulkan are modules of the same executable, discovered
  according to the hardware. **nvcc 13.2.0 and 13.2.1 generate wrong code for
  the IQ1_S/IQ2_S/IQ3_S kernels on sm_120**: every GGUF with those tensors (for
  example GSQ-RCO and UD-Q3) produces nonsense text on Blackwell, and K-quant
  models are not affected. That is why the base moved off 13.2.1; 13.2.2, which
  already fixes it, has no published `nvidia/cuda` image. The fork also works
  around the defect since commit `8dd48c3dd` of `pom-tensor-parallel` (a port of
  ggml-org/llama.cpp#28784, which upstream closed without merging), which
  protects any toolchain. In `release` mode the `libggml-cuda` module comes from
  the fork's `cuda-13.4` package, built by its CI (`release.yml`, CUDA 13.4.1)
  and not by this image's base; a fork tag without that package fails at
  download. To check, run `test-backend-ops test -o MUL_MAT -b CUDA0` and see
  that no `iq*_s` fails. Every cluster machine's release build uses the same
  `runtime` target, so they neither repeat CPU-only and Vulkan-only builds nor
  select distinct binaries per node. This repository's local Compose uses
  `dev-runtime` to allow plugin rebuilds without changing the release artifact.
  In `release`, the core and the modules come from a published fork tag; in
  `source`, CMake builds the checkout chosen by `POM_LLAMA_CPP_SOURCE_DIR`. The
  runtime uses the CUDA `runtime` image for cuBLAS in release mode (`base` in
  source), keeps the Vulkan loader and RADV, sets `POM_HOME=/app` and uses
  `docker-entrypoint.sh`. `POM_BUILD_COMMIT` is exported as an `ENV` only in
  the runtime. There are two final images. `runtime` is the distribution
  image and has no compiler. `dev-runtime` is the development image: its
  toolchain (Rust/Cargo under world-readable directories, native compilers,
  Node, the OpenSSH client so those agents reach Git remotes over SSH with
  keys the cluster mounts in the node's home, plus Google Chrome for the
  agents in the plugin terminals - the
  stage's first layer, amd64 only, run as root with `--no-sandbox`, and the
  Compose gives it `shm_size: 1gb`) is installed in the `dev-os` stage, on top of the operating system
  stage `runtime-os` and before any POM file, and the POM files are then
  copied from `runtime`. A POM build therefore reuses the toolchain layers
  from cache; only `RUST_TOOLCHAIN` or the package list reruns them. The cluster's optional development overlays use this target
  and give non-root nodes a writable `CARGO_HOME` in the project data volume;
  plugin build output stays in
  `<project_root>/.pom-dev-plugin-builds`, not in
  the mounted source. The `dev-os` stage also installs `file` and `xxd` for
  agents running inside plugin terminals; a missing shell command there is a
  container package issue, not a tool-call parser failure. The release
  `runtime` target still has no toolchain.
- **Image context and content**: the main context ignores the local
  `llama.cpp/` copy; the fork only enters as a named context, and the build
  script removes `.git`, builds, models, credentials and dotenv files from that
  context. `.dockerignore` also excludes the Compose fixtures at the root, GGUFs,
  logs, virtual environments and artifacts generated by the frontend. It does
  not exclude `crates/**/tests` as a directory because Cargo resolves a support
  binary declared in the node's `Cargo.toml` even in the release build. The
  final image gets no Rust/C++ sources, `node_modules` or build tools. It only
  gets `pom`, `pom-plugin-host`, the GGML/llama.cpp libraries, the entrypoint
  and the frontend `dist`. Copying `dist` is the last runtime instruction/layer,
  so a UI-only change does not redo the backend assembly layers nor Cargo.
  `vulkan-tools` is installed only for operational diagnostics with
  `vulkaninfo`; POM does not depend on it for inference.
- **The builder's layer order is the cache contract**, and each `COPY` names
  exactly what the step below it reads - there is no `COPY . .`. With one, any
  single file in the tree reset both the Rust build key and the UI build key at
  once, and both ran again with nothing of theirs changed. Measured on a
  development checkout, with the real context: dropping an `infer_server_*.log` next to
  `crates/node` - a file a node started from the checkout writes on its own -
  was enough to rerun `cargo build`; a UI-only edit did the same. The Rust and
  frontend stages are siblings, with separate inputs, and what the structure
  guarantees is:
  - nothing changed -> nothing recompiles;
  - only local artifacts appeared (log, `tsbuildinfo`, `src/docs`, tests,
    models, credentials or the fork's primary tree) -> nothing recompiles,
    because they stay outside the context;
  - `apps/frontend` changed -> rebuilds the UI, reuses backend and fork;
  - `apps/frontend` and the backend changed -> rebuilds both, reuses the fork;
  - fork, CUDA architecture, Rust toolchain or the app stamp changed -> does not
    rebuild the UI; changing the CUDA toolkit changes the base and invalidates
    the stages.

  `bash scripts/test-docker-build-cache.sh` proves these scenarios against the
  `Dockerfile` itself, with real BuildKit when there is a daemon (see
  `scripts/AGENTS.md`). An `ARG` in scope enters the key of every `RUN` below
  it, even if the command does not mention it. That is why `POM_BUILD_COMMIT`
  only exists in the runtime stage, while fork, architecture and toolchain only
  exist in the Rust stage. A change only to the stamp redoes just the image's
  final layer, without running Cargo or npm. The POM binary has a single Cargo
  target (`cuda-vulkan`); the plugin host has a separate target. The common
  build runs one compilation of the executable for every cluster machine, without
  switching features in the same cache nor recompiling `llama-engine`/MoE for
  the Vulkan-only and CPU variants that no longer exist as separate binaries.
- **PID 1 is `tini`** (`ENTRYPOINT ["/usr/bin/tini", "--", ...]` in both
  images): it forwards signals to `pom` and reaps every orphan. With `pom` as
  PID 1, whatever a plugin detaches (an agent's gateway daemon, a terminal's
  children) was reparented to it and stayed a zombie, since POM waits only on
  its own children; reaping inside POM would steal the exit status tokio waits
  for. `bash scripts/test-docker-entrypoint.sh` checks every `ENTRYPOINT`.
- **`docker-entrypoint.sh`**: validates the binary selected by `POM_BIN` and
  `pom-plugin-host`, exports `POM_PLUGIN_HOST=/usr/local/bin/pom-plugin-host`
  and `exec`s the path in `POM_BIN` (default `/usr/local/bin/pom`) with the
  arguments received. The Compose files pass the same `/usr/local/bin/pom` on
  every node; it includes the CPU/Vulkan/CUDA modules to choose from according
  to the visible devices. `pom` starts the host as a child only when a plugin
  is installed, passing the artifact as an argument and connecting stdin/stdout
  through length-prefixed JSON frames. So there is no Unix socket and no extra
  IPC volume. Before that it takes `/usr/local/cuda/compat` off
  `LD_LIBRARY_PATH` when the kernel driver (`/proc/driver/nvidia/version`) is
  as new as or newer than the compat folder's `libcuda.so.<version>`: that
  folder is CUDA forward compatibility for an older host driver, and an older
  copy ahead of a newer kernel driver made every CUDA program (a plugin's
  engine included) fail with error 803, "system has unsupported display driver
  / cuda driver combination". `bash scripts/test-docker-entrypoint.sh` covers the entrypoint's
  forwarding and that choice; `python3 scripts/test-docker-compose.py` validates the variant
  selection and the resulting Compose devices.
- The `target/` cache also keeps `CMakeCache.txt` and llama.cpp's native tree.
  Since the fork collects `src/models/*.cpp` through `file(GLOB ...)` without
  `CONFIGURE_DEPENDS`, a tree generated before a model file existed produces a
  `libllama.a` without the matching object and only fails at the Rust link
  (`undefined symbol: vtable for llama_model_*`). `llama-cpp-sys-2`'s
  `build.rs` calls `always_configure(true)`, but that only acts when Cargo
  reruns the build script - with the persistent cache mount it does not rerun,
  and the old `libllama.a` is relinked on every build. That is why the
  `Dockerfile` keys the `id` of the `/build/target` cache mount on
  `pom-target-v2-${LLAMA_CPP_CACHE_KEY}-${CUDA_VERSION}-${POM_CUDA_ARCH_CACHE_KEY}-${RUST_TOOLCHAIN}`:
  the `v2` prefix gives a clean mount after the previous concurrent use;
  `LLAMA_CPP_CACHE_KEY` is the published tag in `release` or the local folder's
  commit/delta in `source`; CUDA toolkit, Rust selector and architecture also
  get isolated native trees. Compose can start simultaneous builds of the same
  image for several services, so `sharing=locked` serializes access to that
  shared target and keeps two Cargo processes from writing the same artifact.
  Cargo also checks fingerprints of sources, manifests, dependencies and rustc.
  Old IDs keep taking space until a `docker builder prune`
  (`--filter type=exec.cachemount` only cleans the mounts).
  `docker compose build --no-cache` does **not** fix it: cache mounts survive
  `--no-cache`.
- **kache** is the Rust stage's compile cache. `cargo install --locked kache`
  runs right after rustup, in a layer source edits do not invalidate;
  `kache init --no-service` runs in the same `RUN` as `cargo build`, before it,
  and writes the `rustc-wrapper` and the C/C++ `[env]` keys of the build scripts
  (the fork's CMake) into the Cargo config. `--no-service` because the build
  container has no service manager. `XDG_CACHE_HOME=/build/target` puts the
  store in `/build/target/kache`, inside the `target/` cache mount: it survives
  between builds, inherits the same `id` (fork, CUDA, architecture, toolchain)
  and sits on the same file system as the targets, which lets kache link the
  artifacts instead of copying them. `KACHE_PRESERVE_INCREMENTAL=1` keeps
  Cargo's incremental compilation on under the wrapper. A build can skip the
  cache with `KACHE_DISABLED=1`.
- **`POM_CARGO_PROFILE`** (build argument, default `release`) picks the Cargo
  profile of the image's Rust build. Both profiles live in `.cargo/config.toml`.
  `release` is opt-level 3 with `lto = "fat"` and `codegen-units = 1`: its
  `incremental = true` saves little, because fat LTO re-optimizes the whole
  program as one unit on every change (a one-line edit to `node` measured
  7m 38s). `release-dev` inherits it with `lto = false` and
  `codegen-units = 256`, so a rebuild re-optimizes only what changed, at the
  cost of some cross-crate inlining in the Rust code; the engine (llama.cpp,
  CUDA) is not affected. Development images use `release-dev`; published
  images keep `release`.
- **`scripts/build-docker.sh`**: reads the commit **on the host**
  (`git rev-parse --short HEAD`, suffix `-dirty` if the tree has changes),
  resolves the fork mode (published release by default or local source),
  prepares a temporary named context and exports `POM_BUILD_COMMIT`,
  `LLAMA_CPP_CACHE_KEY`, the release tag/repo and `POM_CUDA_ARCH_CACHE_KEY`
  before calling `docker compose build`. `POM_LLAMA_CPP_SOURCE_DIR` can point to
  another local Git clone; the context folder excludes `.git` and large
  data/builds. The per-cluster compose files (the `pom-cluster-config`
  repository) call the same script with `COMPOSE_FILE`. It does not run
  `npm run build`: the UI is built in its own stage. Failing to read the fork's
  commit **aborts** instead of falling back to `unknown` - that value is a cache
  mount id like any other, and two different checkouts that failed the read
  would share the same native tree, which is exactly the stale `libllama.a` the
  id exists to avoid. Build the image through this script; a manual
  `docker compose build` stamps "desconhecido" (unknown) on every container, on
  purpose.
- **`docker-compose.yml`**: four services shared between the cluster machines:
  `node-gpu`, `node-gpu2`, `node-gpu-3` and `node-cpu`. All inherit the same
  common definition in `docker-compose.common.yml`, which centralizes build,
  the `pom:latest` image, context, image target, volumes and
  `network_mode: host`. The local Compose uses `dev-runtime` by default;
  `POM_DOCKER_TARGET=runtime` selects the image without the toolchain. The
  default is a mixed-GPU topology, with NVIDIA 0 and Radeon on `node-gpu`,
  NVIDIA 0 on `node-gpu2`, Radeon on `node-gpu-3` and no reservation on
  `node-cpu`. The CUDA server's
  compose left this repository and lives in `pom-cluster-config`; device IDs, volumes
  and data are runtime configuration, not distinct build requirements. That
  external repository also generates the remote Compose with GPU reservations
  for the CUDA server. The services keep the model and state volumes in
  `tests/fixtures/<name>`. Each service sets `POM_HOME=/data`,
  `POM_UI_DIST=/app/apps/frontend/dist`, `POM_DEV_MODE=1` and the explicit path
  `POM_PLUGIN_HOST=/usr/local/bin/pom-plugin-host` (the UI would not be under
  the mounted data directory). `POM_DEV_PLUGINS_DIR` (default `..`, the
  workspace directory containing the sibling plugin repositories) mounts the
  local sources at `/opt/pom/dev-plugins`. The optional cluster overlay in
  `pom-cluster-config` (one Compose file per host) mounts
  those sources read-only, selects `dev-runtime` and keeps Cargo's writable
  cache in the project data volume. Rust artifacts are written to
  `<project_root>/.pom-dev-plugin-builds`.
  The downloaded plugin and `enterprise.db` live in the `/data` volume; there
  is no socket volume, since
  the IPC is through child-parent pipes. Configured nodes use the ports
  persisted in `pom.json`, hence the generator below. For the first boot without
  `/data/pom.json`, `node-cpu` passes `--port 42807 --gateway-port 8083`: these
  are the ports the local network created at first boot is written with, and
  avoid fighting over the default listeners of the first GPU node on the
  `host` network. The gateway binds to `[::]`. The generator
  writes to `tests/fixtures/node-<N>`; the services keep mounting the
  directories named by hardware role to preserve the state already persisted.
  Do not change those paths when aligning service names; see
  `scripts/AGENTS.md`.
- **`scripts/gen-node-configs.py`**: generates one `pom.json` per node in
  `tests/fixtures/node-<N>` (node 1 = principal, keeps `connection_key` and
  `api_keys`; the others = node with bootstrap to `127.0.0.1:42777`). It refuses
  to generate without a `connection_key` (inherited from the `--base` config,
  it never generates the key), `--force` overwrites and `--advertise-addr` only
  updates the advertised address, even on existing configs. If the value comes
  as `HOST:PORT`, `HOST` is shared and each config keeps its `p2p_port`; four
  processes must not announce the same socket. The ports follow the series:
  gateway 8080+, p2p 42777+, inference 8181+ (node 1 inherits the historical
  8092).
- `.dockerignore` cuts `**/target/`, `target-*/`, `.fm-secondmate/`, `.git/`,
  `venv/`, `models*/`, `source-models*/`, `*.gguf`, `*.key`, `pom.json` and
  `docs/superpowers/` from the build context - that is why the commit arrives
  through a variable and the local configuration does not enter the image. The
  `llama.cpp/` directory stays in the context because
  `vendor/llama-cpp-sys-2/llama.cpp` points to that source during the image
  build, but its `.git/` does **not**: it was 396 MB on a development machine, changes on every
  fetch in the fork and nobody reads it (the builder image has no `git`, and
  llama.cpp's `cmake/git-vars.cmake` only runs git when `find_package(Git)`
  finds one). The fork key, including local changes, arrives through
  `LLAMA_CPP_CACHE_KEY`. A `.dockerignore` pattern matches the **whole** path
  and `*` stops at `/`: it is not `.gitignore`. That is why `*.log` alone only
  covered the root, and every artifact a build or a local run leaves deeper
  needs `**/` - `**/*.log` (the `infer_server_<pid>.log` next to
  `crates/node`), `**/*.tsbuildinfo`, `**/node_modules/` and the folders
  `npm run build` generates on the host (`apps/frontend/src/docs/`,
  `apps/frontend/src/brand/`, `apps/frontend/public/brand/`). Each one left out
  entered the context and invalidated the layer that copies its directory. With
  that, the context dropped from 605 MB to about 194 MB on that machine.
- **Unnamed GPU groups in the container.** The NVIDIA runtime adds to the
  processes the groups that own the host's devices (on the CUDA server, `video` 44 and
  `render` 992); 992 does not exist in the image's `/etc/group`. The `sudo` hint
  in Ubuntu's `/etc/bash.bashrc` runs `groups` in every interactive shell and
  printed `groups: cannot find name for group id 992` in the plugins' terminals
  (harness). The image replaces that call with `groups 2>/dev/null`; nothing
  else depends on the group name.

### Published image (Docker Hub)

`packaging/docker/` builds a second, unrelated image: the Linux AppImage of a
GitHub release unpacked onto a clean Ubuntu 24.04, with no POM build at all.
`.github/workflows/docker-hub.yml` builds it on a GitHub-hosted runner (the
self-hosted runner's user has no Docker access), after each Linux release
workflow or on demand, smoke-tests it without a GPU and pushes
`<repository>:<release tag>` and `:latest`. Without a release named it takes the
newest release that has a Linux AppImage, preferring the CUDA + Vulkan one.
Secrets `DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN`; the variable
`DOCKERHUB_REPOSITORY` overrides the image name. Details and how to run it are
in `packaging/docker/README.md`. The published image includes `file` and
`xxd` for agent terminals too. The image sets `POM_NO_TLS=1` for Coolify's
HTTPS-terminating proxy: its upstream is plain HTTP on private port 8080,
while the node-to-node connections remain mTLS. Do not publish the unencrypted
UI port to the internet. What the image has to work around:

- **The AppImage is the desktop build.** Without a display the node runs as a
  server (`linux_window::available`, also forced by `POM_HEADLESS=1`, which the
  image sets). A release from before that fallback dies in GTK init; the
  Dockerfile probes the binary once and, only then, installs Xvfb and the
  entrypoint runs the node under a virtual display.
- **The notices come from the AppImage.** The image copies the AppImage's
  `usr/share/doc/pom/` (`LICENSE`, `THIRD-PARTY-NOTICES.txt`) and refuses to
  build from an AppImage that has none (releases before the notices existed).
- **No NVIDIA library in the image.** The Linux release builds CUDA with the
  `cuda-no-vmm` feature (`crates/node/Cargo.toml`: ggml's legacy memory pool
  instead of the driver's VMM), so `pom` links no `libcuda.so.1` and starts
  without the driver; the image carries no NVIDIA stub (the CUDA Toolkit's stub
  is not a redistributable file) and refuses an AppImage that still links
  libcuda. With `--gpus all` the NVIDIA Container Toolkit mounts the host
  driver's libcuda (`NVIDIA_DRIVER_CAPABILITIES=compute,utility`) and the node
  uses CUDA; without it the node runs on the CPU or Vulkan.

### Slim image (amd64 or arm64, no GPU)

`Dockerfile.slim` builds a third image: CPU only, with no CUDA, Vulkan or GPU
engine, for `linux/amd64` or `linux/arm64`. It is for a machine that serves no
model, in one of two roles:

- **A relay** that also hosts the public directory and runs the pkarr relay
  for a network (an AWS Graviton instance with half a gigabyte of RAM runs it
  at about 40 MB). Run it with `docker-compose.relay.yml` (set
  `POM_RELAY_PUBLIC_IP`, and `POM_RELAY_GATEWAY_PORT` / `POM_RELAY_DATA_DIR`
  if not the defaults, in a `.env` beside it; its default image is
  `pom-slim:arm64`).
- **A visitor** that uses a network's models through the panel and the API.
  Run it with `docker-compose.visitor.yml` (`POM_VISITOR_GATEWAY_PORT` /
  `POM_VISITOR_DATA_DIR`; its default image is `pom-slim:amd64`), open the
  panel on `https://<machine>:<gateway port>/` and ask to join from the
  Networks screen. It needs no open port: the node dials out and iroh punches
  the NAT or goes through a relay.

Build it with `scripts/build-docker-slim.sh <amd64|arm64>` (without the
argument, or `POM_SLIM_ARCH`, it builds for the host's architecture; the image
is `pom-slim:<arch>`, `POM_SLIM_IMAGE` renames it, and in the compose files
`POM_SLIM_IMAGE` picks the image of the other architecture; extra arguments go
to `docker buildx build`) and ship it with
`docker save pom-slim:arm64 | gzip -1 | ssh <host> 'gunzip | docker load'`.
How it is built:

- **No emulation.** Every stage that compiles or installs runs on
  `linux/amd64`, and only the runtime stage takes the target platform (the
  script passes `--platform linux/<arch>`, so `TARGETARCH` picks the Rust
  target and the packages). For arm64, `pom` and `pom-plugin-host` are
  cross-compiled to `aarch64-unknown-linux-gnu` with the cross gcc (the workspace's clang +
  mold linker stays for the host build scripts; bindgen gets the cross
  headers through `BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu`); for
  amd64 they are built natively for `x86_64-unknown-linux-gnu`. The runtime
  packages the base image lacks (`tini`, `iproute2`,
  `libgomp1`, `libssl3t64` and their dependencies) are downloaded with
  multiarch apt for the target architecture and unpacked with `dpkg -x`. Their maintainer scripts never
  run, so the CA bundle is copied from the build stage, and a package's real
  `/bin` or `/lib` is folded into `/usr` (Ubuntu 24.04 has them as links;
  the `COPY` fails otherwise). A cold build takes minutes, not the hours an
  emulated arm64 compile does.
- **The fork from source.** The published llama.cpp packages are x64 only
  and carry the GPU backends, so the fork is compiled for the target with
  `GGML_NATIVE` off: the binary runs on any CPU of its architecture. The script copies
  `./llama.cpp` (or `POM_LLAMA_CPP_SOURCE_DIR`) into the `llama-fork` named
  context the same way `build-docker.sh` does; it has to be the fork's
  revision the pinned `pom-plugin-llama.cpp` builds against.
- **Thin LTO.** `CARGO_PROFILE_RELEASE_LTO=thin` and 16 codegen units keep
  the build short; a machine that serves no model spends its time on the
  network, not in the sampler. The cache mount of the Rust target is per
  architecture.
- **The panel** is built in its own stage from the same inputs as the main
  Dockerfile's `frontend` stage. The image sets `POM_HOME=/data` (mount the
  node's state there) and `POM_UI_DIST`.
- **Host networking** in both compose files: the node is reached on the
  host's own ports, sees the LAN (mDNS) as a node outside a container does,
  and its outbound DNS and HTTPS leave as the host's. On a machine shared with other services a bridged container is
  subject to the host's NAT rules; a `PREROUTING` DNAT of ports 53 or 443 to
  another service, seen on a real host, left a bridged node with no DNS and
  its HTTPS calls redirected.
- **Ports to open on a relay:** the gateway port (TCP; it serves the panel, the
  directory routes and the pkarr relay) and `p2p_port + 10000` = 52777 (TCP
  for the relay server, UDP for the iroh endpoint); 6881/udp optionally, so
  the node answers the Mainline DHT. The node also binds 42777/udp and
  44777/udp, which need not be open.
- **After the first start** the panel password is the first access default
  (`admin`); on a relay that is a port the internet reaches: change it at once
  (`POST /api/ui/access/password` over loopback, or the panel).
- **`POM_PUBLIC_ROLES=1`** (`--public-roles`) in the relay's compose file: the
  public roles (relaying for everyone, which `POM_SERVE_RELAY` asks for,
  hosting the directory and the pkarr relay) normally need an admin of a
  public network, and the node's own first network is private, closed and
  memberless, which would also keep it off the network with no pkarr record.
  The flag lifts both for this machine. The project's own relay machines are
  built in as directory seeds (`DEFAULT_DIRECTORY_RELAYS` in
  `network/network_lobby.rs`, by pkarr key: the key in the node's
  `Pkarr address` startup line) and as default relays (`PROJECT_RELAYS` in
  `network/p2p.rs`, by relay URL, `http://<public IP>:52777`): a new
  official relay is added to both, and changing its address or its node key
  needs a release.

## No Python runtime

The supported runtime is **Rust** (`crates/node/src/inference/infer_server/`
is the inference server; `crates/node/src/models/splitter.rs` the slicer).
The old Python scripts (`inference_server.py`, `split_model.py`) and the
legacy launchers were removed from the repository together with the `old/`
folder. The ggml type table in the engine's `gguf` module is checked against `GGML_TRUTH` in the
file itself (a build test), not against any Python environment. The Python
scripts that remain in `scripts/` are operational tools (for example
`gen-node-configs.py`), not part of the build.

## Cluster scripts

The bring-up procedure is in `operations.md`; the node takes no model or layer
flags on the command line.

## Important environment variables

| Variable | Effect |
|---|---|
| `POM_HOME` | First step of `project_root()` resolution: config, `models/`, UI. Without it: a cwd that looks like the project, then walking up from the executable's directory, then the default home: `~/.pom` (created on the first database open), or on Windows the folder of `pom.exe`. Two nodes on the same machine need distinct homes (the `node_id` identity also lives in the project root). |
| `POM_PORT`, `POM_BOOTSTRAP`, `POM_ADVERTISE_ADDR`, `POM_OLLAMA_URL`, `POM_GATEWAY_PORT`, `POM_PKARR_PEERS`, `POM_PKARR_RELAYS`, `POM_PUBLIC_ADDR`, `POM_RELAY_PEERS`, `POM_SERVE_RELAY`, `POM_NO_CLUSTER_RELAY`, `POM_NO_RELAY_TRANSFERS`, `POM_NO_DEFAULT_RELAYS`, `POM_NO_DISCOVERY`, `POM_NO_PKARR`, `POM_DIRECTORY_HOST`, `POM_PUBLIC_ROLES`, `POM_TRUST_CA_SYSTEM_WIDE` | One per command line option (`--port`, `--bootstrap`, ...; the `ARG_ENV` table in `main.rs`). The flag beats the variable, which beats the default; the booleans accept `1/0`, `true/false`, `yes/no`, `on/off`. The variable beats `pom.json`: `POM_PORT` and `POM_GATEWAY_PORT` replace the stored port, unlike `--port`/`--gateway-port`, which only apply while there is no `pom.json` (a desktop build moves a busy saved port by itself and saves the new one; a server fails naming the port); `POM_BOOTSTRAP` and `POM_RELAY_PEERS` add to the config lists, like the flags. |
| `POM_RETURN_MODE` | `direct` or `ring` forces the gateway's reply return mode (planner and decision), to test a path the planner would not pick - for example direct delivery to a gateway behind NAT, which the ring would hide. Absent or `auto`, the planner picks. With `direct`, a missing return path becomes an inference failure. See `parallelism.md`. |
| `POM_VIRTUAL_SLICES` | `1` makes a node serve its range of a whole model it holds through a header-only virtual slice (`plan::write_virtual_shard`, under `<project root>/virtual-slices/`) instead of cutting a real slice. A mixture-of-experts model split in several files keeps real slicing only under the `moe` or `auto` inference mode, whose external executor reads one source file; under `dense` it is served through a virtual slice too. Needs `pom-plugin-llama.cpp` at the pinned revision or later, which builds against the llama.cpp fork's `pom` branch (it has the external tensor data loader); with an older released engine the load fails. With it the node also announces `model/range-load-v1`, so a deploy charges it no disk for such a range. See `deployment.md` sections 1.1.1 and 8. |
| `POM_SLICE_BENCH` | `0` turns off the slice speed test when the model loads (`infer_server/perf.rs`). |
| `POM_CONFIG` | Path of `pom.json` (default `<project_root>/pom.json`). |
| `POM_DB_DIR` | Directory of `pom.db` and its WAL/SHM files. If absent or empty, uses `<project_root>`; the directory is created at startup. |
| `POM_DEV` | The common Compose sends `1` for development configuration; it is not the flag that enables local rebuilds. |
| `POM_DEV_MODE` | Only the exact value `1` enables the panel and the PrincipalOnly plugin rebuild/reinstall routes. The local Compose sends that value. |
| `POM_LOBBY_DIAL` | Development mode only: `<pk:key>=<ip:port>,...` dials those publisher keys at those addresses instead of resolving them through pkarr (lobby and membership dial loop), for live tests sealed from the internet. |
| `POM_DEV_PLUGINS_DIR` | Host directory with known plugin sources (`..` by default, the workspace containing the sibling plugin repositories), mounted at `/opt/pom/dev-plugins` in the local Compose. |
| `POM_UI_DIST` | Where `webapp.rs` reads the UI bundle (default `<project_root>/apps/frontend/dist`). The Docker image sets it explicitly. |
| `POM_MODEL_DIRS` / `POM_SHARD_DIR` | Whole-model folders (several, separated like `PATH`: `:` on Unix, `;` on Windows) and the slice folder. They beat `model_dirs`/`shard_dir` in `pom.json` and are not persisted; empty counts as absent. The Storage screen locks the field set by one of them. |
| `POM_SLOT_SAVE_PATH` | KV cache snapshot directory (llama-server's `--slot-save-path`). Beats the `slot_save_path` field of `pom.json`. Per process, not persisted. With neither set, the default is `~/.pom/kv-slots`; an empty value turns off `POST /v1/session/slot` and `/admin/slots`. See `inference.md` §3.1.1. |
| `POM_SLOT_PERSIST_PREFIX_CACHE` | Persistent prefix cache (the gateway writes/restores the retained KV across restarts): `1`/`true`/`yes`/`on` turns it on, any other value turns it off. Beats `slot_persist_prefix_cache` in `pom.json`; requires `slot_save_path` on every hop. On by default. See `inference.md` §3.1.1. |
| `POM_RAG` | `0` turns transparent retrieval off on this gateway. `POM_RAG_TIMEOUT_MS` (default 300), `POM_RAG_PASSAGES` (default 1), `POM_RAG_MIN_SCORE` (default 0.8), `POM_RAG_REWRITE` (`0` keeps long messages away from the model), `POM_RAG_REWRITE_MIN_CHARS` (default 400), `POM_RAG_DECISION` (`1` first asks the model whether the message needs documents; off by default) and `POM_RAG_DECISION_MIN` (default 0.3) tune it. See `plugins-ui.md`, "Transparent retrieval (RAG)". |
| `POM_CACHE_RAM` | Host-memory KV cache in MiB (llama-server's `--cache-ram`): a positive ceiling, `0` for off, `-1` or unset for as much as the machine allows. Beats `cache_ram_mib` in `pom.json`. Half of the host RAM always stays available to the user and a host with less than 12 GiB caches nothing. See `inference.md` §3.1.2. |
| `POM_SLOT_AUTO_TTL_SECS` | TTL of an unused automatic prefix snapshot, in seconds (default 7 days). Beats `slot_auto_ttl_secs` in `pom.json`. Read at gateway startup. |
| `POM_HEADLESS` | Linux `desktop` build (the AppImage): `=1` (`true`/`yes`/`on`) never opens the window and runs the node as a server, as happens anyway when neither `DISPLAY` nor `WAYLAND_DISPLAY` is set. |
| `POM_NO_TLS` | Boolean equivalent of `--no-tls`: allows HTTP for remote browser UI and client API behind an HTTPS reverse proxy; peer-only requests stay refused and mutual TLS between nodes is unchanged. Off by default in the binary, on by default in the published Docker image. Never publish the plain HTTP port directly to the internet. |
| `DEMO_MODE_ACTIVE` / `POM_DEMO_MODE_ACTIVE` | `true` on the network's principal lets its members run as demonstrations: the principal sends `demo_mode_active` in the network settings its members fetch. Unset or false, a member with `DEMO_MODE` does not start as one. Read once per process. |
| `DEMO_MODE` / `POM_DEMO_MODE` | `1` asks for the node to be a public demonstration, which starts only while the network's principal allows it (`DEMO_MODE_ACTIVE`): a person signed in through a plugin's provider reads the dashboard with every address and node id redacted and cannot mint API keys. The operator session is unaffected. See `security-model.md`, "People signed in through a plugin". |
| `DEMO_MAX_SESSIONS` / `POM_DEMO_MAX_SESSIONS` | Demo mode only: how many signed-in people use the node at once (default 10); the rest wait in a queue. |
| `DEMO_SESSION_TIME` / `POM_DEMO_SESSION_TIME` | Demo mode only: minutes each seat lasts (default 20). |
| `DEMO_PLUGINS` / `POM_DEMO_PLUGINS` | Demo mode only: comma-separated plugin codes a signed-in person reaches besides the sign-in plugin; unset, every active plugin. `docker-compose.demo.yml` brings up such a node with visitors' folders on the host's `/tmp`. |
| `DEMO_NO_AUTH` / `POM_DEMO_NO_AUTH` | Demo mode only (ignored without `DEMO_MODE`): `1` opens the page with no sign-in. The login screen sends the visitor to the guest route of a plugin that offers guests (`pom-plugin-logs`, `/auth/logs/guest/start`), which creates one person per visitor fingerprint (a hash of address, `User-Agent` and `Accept-Language`) with the plan in the plugin's `POM_GUEST_PLAN` (default `demo`). The visitor then takes a seat like any signed-in person. |
| `DEMO_GUEST_COOLDOWN` / `POM_DEMO_GUEST_COOLDOWN` | `DEMO_NO_AUTH` only: minutes a guest whose time ran out waits before the same fingerprint gets a new session (default `DEMO_SESSION_TIME`). In memory: a restart clears it. |
| `POM_OPERATOR_PATH` | Path where the node password opens an operator session once a plugin offers sign-in (for example `/_k7q-console`). Unset, a random path is made on first start, kept in `.pom-operator-path` under the project root and printed in the start-up log. |
| `POM_OAUTH_REDIRECT_BASE` | Public origin used for the sign-in callbacks (`https://demo.example`); unset, the request's own origin. |
| `POM_OAUTH_<n>_*` | Sign-in providers read by the logs plugin (`ID`, `PRESET`, `LABEL`, `ISSUER`, `CLIENT_ID`, `CLIENT_SECRET`, `SCOPES`, `AUTHORIZE_URL`, `TOKEN_URL`, `USERINFO_URL`, `ALLOWED_DOMAINS`, `DEFAULT_PLAN`, `ENABLED`), n = 1..32. The node only passes its environment to the plugin host. |
| `POM_INSECURE_ADMIN_UI` | `=1` serves the admin UI in plain HTTP to remote browsers too, instead of redirecting them to https. Development only, for machines reached by IP with no trusted certificate; read once at startup. Peer-only routes stay refused in plain text and plain node-to-node calls still prove no membership. Loopback never needs it. |
| `POM_TLS_NAMES` | Comma-separated DNS names this node is reached by besides its host name (`localhost` is always in), for a node in a container whose host name is not the one browsers use. They go into the local CA's name constraints when the CA is created and into the web certificate. A name added after the CA exists stays out of the certificate until the CA files (`.pom-ca.key`, `.pom-ca.crt`) are deleted and the new CA trusted again. |
| `POM_DEV_AUTO_ACCEPT_TRANSFERS` | `=1` makes the **receiving** node accept every transfer offer without a click. Development only; read once at startup. The sender cannot ask for it. |
| `POM_DEV_UPDATE` | `=1` turns on the "Update and restart" gate on the peer card (`devupdate.rs`). Per process, never in the config. |
| `POM_BUILD_FEATURES` | Features the machine builds with in devupdate (`cuda`/`metal`); without it a CUDA machine loses the GPU on the first click. |
| `POM_CUDA_GRAPHS` | `=1`, `true`, `yes` or `on` enables CUDA Graphs in the CUDA build. Off by default to reduce the risk of OOM at graph launch. It is a compile option, so it requires rebuilding the binary. |
| `POM_BUILD_COMMIT` | Commit shown in `/api/ui/node`; in Docker it is passed by `build-docker.sh` as a runtime variable, outside the Cargo/npm cache. Without it, uses the fallback compiled by `build.rs`. |
| `POM_RELEASE_VERSION` | At build time, the release `build.rs` compiles in (else the newest `v*` tag of the checkout, else `v` + the crate version). At run time it overrides the compiled one (`pom_core_update::release_version`): the release the footer, `/api/ui/node`, the announce and the update check use. A Docker build has no `.git`, so `build-docker.sh` fetches the tags, reads the newest on the host and passes it to the runtime stages, like `POM_BUILD_COMMIT`; without it a container reported `v0.1.0`. |
| `LLAMA_SOURCE` | An already prepared local `llama.cpp` checkout; must contain `ggml`, is normalized to an absolute path and avoids copying the fork into the worktree. |
| `POM_LLAMA_CPP_REPOSITORY` / `POM_LLAMA_CPP_REF` | Remote and branch used by the automatic preparation when the fork is missing. The defaults are the public fork and `pom`. |
| `POM_LLAMA_CPP_AUTOCLONE` | Use `=0` to block the automatic download and only get the message with the manual procedure. |
| `VITE_API_TARGET` | Proxy target of the UI dev server (default `http://127.0.0.1:8080`). |

## Tests in CI

`.github/workflows/test.yml` runs on pushes to `develop` and `main` and on pull
requests, on a GitHub-hosted Ubuntu runner. A first `changes` job
(`dorny/paths-filter`) decides which suites the change needs: the Rust job runs when
something under `crates/` other than Markdown changes, or `Cargo.toml`/`Cargo.lock`,
`.cargo/`, `brand.json`, `assets/brand/`, `assets/geo/` (the files the build embeds) or
the workflow itself. The frontend job runs for `apps/frontend/`, the guides
(`docs/guides/`, `docs/human/`), `docs/subsystems/`, any `AGENTS.md`, `README.md`,
`brand.json` and `assets/brand/`, because `build-docs.mjs` embeds them in the bundle the
tests import. Other documentation runs neither. A manual run (`workflow_dispatch`) runs
both. A skipped job counts as passed. The `rust` job installs `cmake`,
`clang`, `mold` and `libclang-dev`, prepares the llama.cpp fork through
`.github/actions/llama-cache` (branch `pom`) and runs `cargo test --workspace --locked`
on the CPU, with no feature flags. The `frontend` job runs `npm test` (vitest) in
`apps/frontend`. No secret is needed: the engine and the fork are public and fetched
over HTTPS.

`.github/workflows/plugin-sandbox-windows.yml` runs on any push or pull request that
touches the plugin sandbox (`crates/appcontainer`, `crates/plugin-host`,
`crates/enterprise-protocol`, the fixture, the node's `plugins.rs`,
`plugin_sandbox_windows.rs` and `windows_firewall.rs`) and by hand, on a hosted
`windows-2022` runner: `sandbox` runs the tests of `pom-appcontainer`,
`enterprise-protocol` and `pom-plugin-host` (the real host inside a real
AppContainer; the runner's administrator account lets the network test add the
loopback exemption), and `node` runs `cargo clippy` of the node for Windows on the
CPU, with llama.cpp from the fork's release as the Windows release takes it.

## Release through GitHub Actions

The platform package workflows are manual only (`workflow_dispatch`). macOS has
two equivalent alternatives: the original GitHub-hosted build and a copy for
the local self-hosted runner.

| File | Target | Runs on | Inputs |
|---|---|---|---|
| `.github/workflows/release-linux.yml` | Linux x86_64 AppImage (CUDA + Vulkan, one file, embedded interface) | self-hosted Linux runner (label `ksia`) | `version`, `prerelease` |
| `.github/workflows/release-macos.yml` | macOS universal (arm64 + x86_64), Metal | hosted (`macos-14`) | `version`, `prerelease` |
| `.github/workflows/release-macos-self-hosted.yml` | Same macOS package | self-hosted macOS runner (label `macbook`) | `version`, `prerelease` |
| `.github/workflows/release-windows.yml` | Windows x86_64, CUDA + Vulkan and/or CPU | hosted (`windows-2022`) | `version`, `variantes` (`gpu`/`cpu`/`ambos` - "both"), `prerelease` |

Every package carries POM's `LICENSE` and `THIRD-PARTY-NOTICES.txt` (generated
and versioned by `apps/frontend/scripts/build-licenses.mjs`, see
`apps/frontend/AGENTS.md`): beside `pom.exe` in the Windows zip, in
`Contents/Resources/` of the macOS app, in `usr/share/doc/pom/` of the AppImage
and of both Docker images. The notices hold NVIDIA's terms for the CUDA
runtime the CUDA packages include; the development image built on
`nvidia/cuda` also keeps NVIDIA's own `/NGC-DL-CONTAINER-LICENSE`.

The packages are uploaded as artifacts only to pass between jobs of the same
run, with a `retention-days` of 1 or 2 days; the final ones are attached to
the release. The 90-day default once exhausted the account's artifact storage
quota and blocked new releases.

**They are separate so they can run alone.** Publishing only macOS should not
cost a Windows build, and a target that breaks does not take the others down.
Each platform publishes its package **on the same tag**: the first workflow to
run creates the release, and the others attach their files. The two macOS
workflows produce the same asset and are alternatives, so run only one of them
for a given version.

### Releasing plugins from here

`.github/workflows/release-plugins.yml` (manual) has one checkbox per plugin
(every `pom-plugin-*` repository with a release workflow; an input
name turns `.` and `-` into `_`, `llama.cpp` -> `llama_cpp`), plus `prerelease` and
`dry_run`. `scripts/release-plugins.sh` starts each ticked plugin's own release
workflow (`publish-release.yml`, else `release.yml`) one patch version past the
newest release that plugin published (`v1.0.12` -> `v1.0.13`; `v0.0.1` when it
has none), with every platform the workflow declares turned on and the version
in the form it asks (`version_<os>`, or `version`, bare when its description
says "without the v"). The plugin's workflow builds and publishes the GitHub
release and its license server entry with its own secrets
(`POM_RELEASE_TOKEN`); this run only starts it. Starting a workflow in another
repository needs the secret `PLUGINS_RELEASE_TOKEN` here: a GitHub token with
Actions (write) and Contents (read) on the plugin repositories, since this
run's `GITHUB_TOKEN` reaches only this repository. A `workflow_dispatch`
workflow is listed in the Actions tab only once it is on the default branch.
Locally: `GH_TOKEN=... scripts/release-plugins.sh [--prerelease] [--dry-run] <plugin>...`.

### The llama.cpp fork is the step that cannot be missing

The engine lives in the public repository `pom-plugin-llama.cpp`
(`llama-engine` and `llama-cpp-sys-2`). The POM depends on it by git, pinned to
a `rev` in `Cargo.toml` (`[patch.crates-io]`) and in `crates/node/Cargo.toml`.
Cargo fetches it over HTTPS through the system `git`, enabled by
`[net] git-fetch-with-cli = true` in `.cargo/config.toml`; no key or token is
needed, locally, in Docker or in the workflows. Changing the engine means: commit and push
`pom-plugin-llama.cpp`, then move both `rev`s.

The fork of llama.cpp is not in either repository. `llama-cpp-sys-2` finds it
through `LLAMA_SOURCE`, which `.cargo/config.toml` sets to `llama.cpp`
relative to the POM root (`[env]`, `force = false`). So the fork is the root's
`llama.cpp` (a checkout or a symlink, ignored by git), and a `LLAMA_SOURCE` set
by the environment (CI, Docker) wins. If the source is missing or has no `ggml`,
the build stops with the manual clone command. The branch is
`pom` of the fork. The project does not version the fork's
content, so updating it is part of updating the dependency.

The binding's build also applies a local fix to `common_fit_params`: free
memory is captured before the dry context, because the recurrent state buffers
are real even with `no_alloc=true`.

Before the native build, `release-windows.yml` locates `build_support.rs` in the
checkout cargo fetched for `llama-cpp-sys-2` (`cargo metadata`) and runs it with
the runner's `rustc`. That smoke test confirms on Windows that a versioned
symlink does not become the root walked by `WalkDir` and that the Unix target
stays preserved.

### Preparing a local worktree

A new worktree needs a `llama.cpp` at its root, with `ggml`, for
`LLAMA_SOURCE` to find it. Point the variable at another checkout to reuse one:

```bash
LLAMA_SOURCE=/path/to/llama.cpp cargo build -p node
```

`POM_LLAMA_CPP_REPOSITORY` and `POM_LLAMA_CPP_REF` belong to the
`llama-cpp-sys-2` preparation and are only read when no source is available,
so tests can point it at another remote or branch.

### The UI must go in the package

The UI is read from disk at runtime (`config::ui_dist_dir`), not embedded in
the binary: without `apps/frontend/dist` in the package, the node starts and
answers 500 on the screen.

The Linux and both macOS workflows build it in the build job itself. In the
Windows workflow, the `ui` job stays on `ubuntu-latest`: there a Windows minute
counts 2x and building the same UI there would cost double for the same `dist`.

All platform workflows pin Node with `actions/setup-node` instead of using the
system one. This is particularly important on self-hosted runners: they record
a **snapshot of the PATH of whoever configured them**, and that snapshot ages.
The Linux runner has Node 18, and on macOS Node comes from nvm, whose path
changes when the default version changes.

### Self-hosted runners

Linux and macOS run on our own machines, so they **use no quota**:

| Runner | Machine | Labels | Service |
|---|---|---|---|
| Linux (CUDA build server) | Ubuntu 26.04 x86_64, 8 cores, 46 GB | `self-hosted, Linux, X64, ksia, cuda` | systemd, user `github-runner` |
| macOS (Apple Silicon laptop) | macOS arm64 | `self-hosted, macOS, ARM64, macbook, metal` | LaunchAgent, at the user's login |

**The Linux runner runs as `github-runner`, without sudo, and that is
deliberate.** A self-hosted runner executes whatever is in the workflow of any
branch of the repository; as root, anyone able to open a branch here would get
root on the machine. Without sudo, the damage is limited to the runner's user.
For the same reason dependencies are provisioned **once on the machine** and the
workflow only checks they are there, instead of installing on every run.

**The machine's glibc is not the release's.** A Linux binary needs at least the
glibc it was linked against, and this runner moved to a newer Ubuntu than the
one the packages support: the v1.0.5 AppImage, compiled on the machine, asked
for `GLIBC_2.43` and did not start in the Docker Hub image (Ubuntu 24.04) nor
on any older system. `release-linux.yml` and the Linux variants of
`release-ksia.sh` therefore compile in the Ubuntu 24.04
toolchain image of `packaging/linux-build/Dockerfile` (CUDA devel base, the
llama.cpp, Vulkan and WebKitGTK build packages, rustup), through
`scripts/linux-release-build.sh`: the runner's user only needs Docker. The
script runs the container with the runner's uid (files in the workspace stay
removable), mounts every path at its own absolute path, writes to its own
target folder (`target-linux-release/`, since objects and build scripts built on
the host would be reused by cargo and need the host's glibc), and fails when
`objdump -T` shows the binary asking for a glibc newer than `GLIBC_2.39`. `POM_LINUX_BUILD_CUDA_VERSION` picks the image's CUDA toolkit
(default 13.4.1; `release-ksia.sh` uses 12.9.1). Keep
the toolchain base and `UBUNTU` of `packaging/docker/Dockerfile` on the same
Ubuntu release. sccache is not used inside the container.

On macOS the runner runs in the user's own account - inherent to self-hosted on
a personal machine: a workflow has the same access as the logged-in user. That
holds as long as whoever can push a branch to this repository is trusted.

Maintenance commands:

```bash
# Linux runner
ssh root@<linux-runner> '~github-runner/actions-runner/svc.sh status'
ssh root@<linux-runner> '~github-runner/actions-runner/svc.sh stop'
# macOS runner
~/actions-runner/svc.sh status
```

If the machine is off, the job **stays queued** instead of failing.

To remove a runner: `./svc.sh uninstall` and then `./config.sh remove
--token <removal token>` (`gh api --method POST
/repos/<owner>/<repo>/actions/runners/remove-token`).

### Hosted workflow quota

Actions is free and unlimited on a **public** repository. On this one, which is
private, the plan's monthly quota applies (2,000 minutes on Free) with a
multiplier per system: Linux 1x, Windows 2x, macOS 10x. `release-macos.yml` and
`release-windows.yml` consume that quota. The self-hosted macOS copy and the
Linux workflow do not consume hosted-runner minutes.

A clean build from scratch - including native llama.cpp - was measured at
**3m33s** on Apple Silicon; a `target/` of this project measures **~9 GB**,
which matters on the Linux runner, where disk is the tight resource. The Linux workflow
warns (without failing) when less than 15 GB is left.

### GPU architectures: wide for release, narrow for development

llama.cpp's CMake compiles **each `.cu` file for ten architectures**
(`compute_50` to `121a`). Measured on the CUDA build server: 186 objects at ~3/min, more than
twenty minutes on that alone - and nine of the ten architectures are for cards
that machine does not have.

The two situations want opposite things, so they are configured in different
places:

- **Release** (these workflows): the wide list, because the binary will run on
  machines other than the one that built it. The Linux workflow and
  `scripts/release-ksia.sh` **write the list out** in `CUDAARCHS`. The job runs on a
  self-hosted runner, and a development machine may have `CUDAARCHS` in its
  environment to shorten the local build; inheriting that value would silently
  produce a release that only works on the builder's GPU.
- **Development** (the operator's local build script, outside the repository): only the machine's
  architecture, through `CUDAARCHS`. CMake >= 3.20 initializes
  `CMAKE_CUDA_ARCHITECTURES` from that environment variable, so `build.rs` does
  not need to be touched.

**The wide list does not go through `sccache`**, which fails on it with `Missing
"cubin" file output`. The Linux build step clears both wrappers of `nvcc`:
`CMAKE_CUDA_COMPILER_LAUNCHER` for llama.cpp and `CCACHE`. C, C++
and Rust keep the cache.

**An empty `CUDAARCHS` is not the wide list for a release.** llama.cpp's CMake
takes empty as unset and picks its wide list; the list a release writes is the
one llama.cpp's `CMakeLists.txt` derives for that toolkit, written out so a
builder's environment cannot narrow it.

| Toolkit | Release list |
|---|---|
| CUDA 12.9 (Linux) | `50-virtual;61-virtual;70-virtual;75-virtual;80-virtual;86-real;89-real;90-virtual;120a-real;121a-real` |
| CUDA 13.x (Windows, and Linux when the runner's nvcc is 13+) | `75-virtual;80-virtual;86-real;89-real;90-virtual;120a-real;121a-real` |

CUDA 13 dropped the three oldest. A `-virtual` entry ships PTX, which the driver
compiles on first use, so a card of that generation pays for it once, and a card
newer than the list can still run. A `-real` entry is ready machine code. Moving
a release to another toolkit means updating its list; the Linux workflow
already switches to the CUDA 13 list on its own when the runner's `nvcc` reports 13 or newer. The local Docker build's
`86;120` is a development value; the published image comes from the Linux AppImage.

Note the `a` suffix of `120a`/`121a` in llama.cpp's list: it enables
architecture-specific instructions. CMake only accepts that suffix from 3.30
on, so on a machine with an older CMake the possible value is `120`, without
the `a`.

**What the wide list costs.** Measured on the CUDA build server on 2026-08-25, same code, same
machine, ~141 CUDA objects generated once per architecture:

| Configuration | Time |
|---|---|
| ten architectures (no `CUDAARCHS`) | 24+ min, still not finished |
| `CUDAARCHS=120` | 10m29s |
| `CUDAARCHS=120` with ccache already populated | 6m00s |

In other words: **building without `CUDAARCHS` is almost always a waste**. The
wide list is only justified for a binary that will be distributed to unknown
hardware - the release case.

Architecture of each cluster machine:

| Machine | GPU | `CUDAARCHS` |
|---|---|---|
| CUDA build server | RTX 5060 Ti | `120` |
| mixed-GPU machine | two architectures | `"120;86"` |

The CUDA build server is `compute_120` and nothing else. The mixed-GPU machine
has **two** architectures and
needs both together - `86` alone does not work there. For validation and local
development - the common case - use the value of the machine you are building
on.

`ccache` is installed on the CUDA build server, with the cache in `/data/ccache`, and llama.cpp's
build system detects it on its own. It does **not** speed up the Rust part;
only C/C++/CUDA, which is exactly the expensive step.

**Gotcha** (also noted in the operator's local build script, outside the
repository): changing the `CUDAARCHS` value invalidates the previous native
build, and cargo alone does not notice the change - llama.cpp's native build
has to be redone by hand.

### Release on the self-hosted Linux runner (`release-ksia.yml`)

A separate, manual workflow (`workflow_dispatch`) that builds **everything on
the self-hosted Linux runner** and uses no GitHub minutes or storage. The workflows that build on GitHub
still exist; this is the quota-free alternative. Inputs: `version` (tag, e.g.
`v0.4.0`), `linux_cpu`, `linux_cuda`, `windows_cpu` (each turns on one job, all
`true` by default) and `prerelease`.

| Job | Package | Timeout |
|---|---|---|
| `linux-cpu` | `pom-<v>-x86_64-unknown-linux-gnu-cpu.AppImage` | 4 h |
| `linux-cuda` | `pom-<v>-x86_64-unknown-linux-gnu-cuda.AppImage` | 24 h |
| `windows-cpu` | `pom-<v>-x86_64-pc-windows-msvc.zip` | 4 h |

All three run on `[self-hosted, Linux, X64, ksia]` and in sequence
(`concurrency: release-ksia`, a single runner). Each job calls
`scripts/release-ksia.sh --variant ... --version ...` and publishes its own file
with `softprops/action-gh-release` on the same tag; the jobs are independent, so
one that fails does not stop the others. **There is no `upload-artifact`,
`actions/cache` or `setup-node` npm cache**: all of that lives in GitHub storage,
which has a quota. The only traffic to GitHub is the checkout and the upload of
the final package to the release. `scripts/test-release-ksia.sh` checks that and
the dry run of each variant.

- **The Linux packages are AppImages**, built like the one of
  `release-linux.yml`: `--features embed-ui,desktop` (plus `cuda` for
  linux-cuda), packed by `scripts/make-linux-appimage.sh` with appimagetool
  (1.9.1, kept in `tools/` of the cache). Their names keep
  the `unknown-linux-gnu-{cpu|cuda}` suffix of the old tarballs, so they never
  collide with the bare `pom-<v>-x86_64.AppImage` of `release-linux.yml` on the
  same tag, and the updater picks each one by build (see "Updating POM from its
  own releases"). They are compiled in the Ubuntu 24.04 toolchain container
  of `scripts/linux-release-build.sh` (see "Self-hosted runners"), into
  `target-linux-{cpu|cuda}-ubuntu24.04` of the cache, so they run on Ubuntu
  24.04 whatever the runner's own Ubuntu is; the runner needs only Docker.
- **linux-cuda** builds with CUDA 12.9 (the container image's toolkit,
  `POM_RELEASE_CUDA_VERSION`, default `12.9.1`), the toolkit with the widest list
  of architectures, with llama.cpp's full list written in `CUDAARCHS` and
  `CMAKE_CUDA_ARCHITECTURES` removed (see "GPU architectures"). Hence the 24 h
  timeout.
- **windows-cpu** is a **cross-compilation** from Linux: `cargo xwin` downloads
  the Windows SDK and the MSVC CRT (`XWIN_ACCEPT_LICENSE=1`), and llama.cpp's
  CMake uses `clang-cl`/`lld-link`/`llvm-lib`/`llvm-rc` from LLVM 20
  (`POM_RELEASE_LLVM_BIN`, default `/usr/lib/llvm-20/bin`). **It must be Clang
  19 or newer**: the MSVC STL xwin downloads (14.44) refuses older versions with
  `error STL1000: Unexpected compiler version, expected Clang 19.0.0 or newer`,
  and Ubuntu 24.04's default LLVM 18 hit that. The script checks the version
  before building and puts that LLVM first in `PATH` through symlinks in
  `tools/msvc-shims`, because Ubuntu only installs `clang-cl` and `lld-link`
  inside `/usr/lib/llvm-N/bin`. CUDA on Windows needs the Windows toolkit and
  cannot be built from here: this package is CPU only. **It has not been run
  end to end yet**; the first run may need script adjustments.

**State that survives between runs** lives in `POM_RELEASE_CACHE` (default
`~/.cache/pom-release` of the `github-runner` user): a shallow clone of the
llama.cpp fork (redone when the remote sha of the `pom` branch changes), a
`target-<variant>` per variant, the Windows tools (`cargo-xwin`, `ninja`,
shims), the `xwin` cache and the `ccache` cache (`CCACHE_DIR` is forced to
`ccache/` in there: a `cache_dir` in `ccache.conf` the user cannot write made
every native object fail with `Permission denied`). Count **~10 GB per variant**
plus ~3 GB for the SDK; the Linux jobs warn when the disk has less than 15 GB.
To free space, delete the whole folder - the next run rebuilds from scratch.

**One-time provisioning (root).** Already installed on the Linux runner: `clang`, `mold`,
`cmake`, `zip`, CUDA 12.9 and LLVM 20 (`apt install clang-20 lld-20 llvm-20`,
from Ubuntu 24.04's default repository, installed on 2026-09-28). The rest
(`cargo-xwin`, `ninja`, SDK) the script downloads into the user's space. If
something is missing, the script stops with the list of what is missing, before
building.

Locally, without Actions: `scripts/release-ksia.sh --variant linux-cpu
--version v0.4.0 --dry-run` shows the commands; without `--dry-run` it builds
and writes to `dist-release-ksia/` (ignored by Git). `POM_RELEASE_SKIP_UI=1`
skips the UI build.

`--debug-symbols` (`windows-cpu` only) produces a diagnostic build with
`pom.pdb` in the zip: full debuginfo, `/Z7` in C/C++ so the PDB covers
llama.cpp, LTO off and 16 codegen-units (`fat` LTO with full symbols blows the
linker's memory). It uses `target-windows-cpu-debug`, separate from the
optimized target. Cross-built from Linux, the `.exe` comes out **without an
icon** (`embed_windows_icon` depends on the host's `cfg(windows)`).

### The package

The macOS package is a disk image, `pom-<v>-aarch64-apple-darwin.dmg`, built on
the runner by `packaging/macos/make-dmg.sh` with `create-dmg`. It holds the
`POM.app` bundle, an Applications shortcut (the window background, from
`make-dmg-background.py`, shows the arrow between them) and `README.txt`
(installation steps: Gatekeeper, Applications, Local Network). The guide is
plain text so a clean macOS installation opens it in TextEdit before the user
authorizes the non-notarized app. Its default step is
`xattr -dr com.apple.quarantine /Applications/POM.app` (for an official or
self-built app only), with **Open Anyway** as the alternative without Terminal.
The site's download dialog for macOS shows the same steps, so change both together.
The binaries are universal (arm64 and x86_64, `lipo`), built with
`MACOSX_DEPLOYMENT_TARGET=11.0`, so the app runs on macOS 11 (Big Sur) and later. The bundle's `Info.plist` declares
`NSLocalNetworkUsageDescription`, the text macOS shows in the Local Network prompt.
The binary is `Contents/MacOS/pom`, the
plugin host sits beside it in the same folder, and the interface is in
`Contents/Resources/apps/frontend/dist`. It is signed ad hoc after the last file
goes in (`codesign --force --deep --sign -`): any change to the bundle after
that breaks the seal, and Gatekeeper then reports it as "damaged". An ad hoc
signature is not notarization, so a browser-downloaded DMG remains quarantined
and needs the guide's **Open Anyway** procedure. While macOS waits for that
approval, the process can exist without reaching Rust startup or opening a
window. Without `POM_HOME` it keeps its state in `~/.pom`. The Windows package works the same way, but its default home is the folder that contains `pom.exe`, so the package keeps its own data.

To test a change in the packaged app, `packaging/macos/build-local-dmg.sh
[output.dmg]` builds the same disk image on a developer Mac: UI, release build
with Metal and `MACOSX_DEPLOYMENT_TARGET=11.0`, bundle, ad hoc signature and
`make-dmg.sh`, for the host architecture only (no `lipo`). It needs
Rust >= 1.88 (`RUSTUP_TOOLCHAIN` picks a non-default one), `create-dmg`, Node >= 20 on PATH and the `llama.cpp` fork at the root; the
default output is `dist-release/pom-local-<arch>-apple-darwin.dmg`.

Linux packages put the binary at the package root with `apps/` next to it, so
`project_root()` finds the UI from the executable's directory - the unpacked
folder works anywhere, without `POM_HOME`. The Windows package has no `apps/`
folder: the build enables the `embed-ui` feature, which compiles
`apps/frontend/dist` into `pom.exe`, so the `ui` job has to finish before the
`build` job compiles (the workflow downloads its artifact first). `pom-plugin-host`
(`pom-plugin-host.exe` on Windows) goes **next to the binary** in every package:
the workspace's `default-members` is only `crates/node`, so every release build
asks for `-p node -p pom-plugin-host` explicitly, and pom only starts plugins
through that sibling (`plugin_host::host_executable`, or `$POM_PLUGIN_HOST`). A
package without it refuses to install any plugin with "pom-plugin-host not
found next to ...". On top of that, per system: macOS ships only the `POM.app`
bundle (the interface is inside it, so it survives being dragged into
`/Applications`), Linux ships `share/hicolor` and the `.desktop`, and Windows
ships nothing extra because the icon is already inside the `.exe`. Linux packs
with `tar czf`, Windows with `7z`.

**Windows is the least exercised target.** It fails on its own, without
affecting the other two. `release-windows.yml` has two variants (input
`variantes`), each a matrix job and a package:

- **llama.cpp comes from the fork's release**, not from a source build: the
  job takes `llama-<tag>-bin-win-cuda-13.5-vulkan-x64.zip` (gpu) or
  `llama-<tag>-bin-win-cpu-x64.zip` (cpu) from `pieceofmindcloud/llama.cpp`
  (input `llama_tag`; empty picks the newest `pom-b*` release that has the
  combined CUDA 13.5 + Vulkan package and was built from the fork commit in the
  pinned engine's `llama-cpp.lock`, or from a later commit that changed only
  `.github/`; with none the job stops and asks for the fork's Release to run on
  its `pom` branch, instead of failing later inside the engine's wrapper), links the `.lib` import libraries in it
  (`POM_LLAMA_CPP_PREBUILT_LIB_DIR`) and ships its DLLs next to `pom.exe`,
  except the llama.cpp tools' `*-impl.dll`. The tag's source archive is
  `LLAMA_SOURCE`, for the headers. The zips are unpacked with `7z`, because
  the runner's Git Bash has no `unzip`.
- **`gpu`** (default): `--features cuda,vulkan` in the same `pom.exe`, package
  `pom-<v>-x86_64-pc-windows-msvc-cuda-vulkan.zip`. CUDA 13.5 for NVIDIA, the
  same as the fork package; Vulkan covers NVIDIA, AMD
  (e.g. RX 7800 XT) and Intel. The job installs only the CUDA components in
  use (`nvcc`, `libnvvm`, `cudart`, `cccl`, `cublas`...), downloaded from
  NVIDIA's "redist" archives through the version manifest (`CUDA_VERSION`), and
  LunarG's Vulkan SDK (`VULKAN_VERSION`). It builds with Ninja inside the MSVC
  environment (`ilammy/msvc-dev-cmd`), because CUDA with the Visual Studio
  generator requires the MSBuild integration. Architectures: `ggml-cuda.dll` arrives
  ready from the fork with llama.cpp's wide list, and `POM_WINDOWS_CUDAARCHS`
  repeats that list (see "GPU architectures"). On Windows CUDA is linked **dynamically**
  (`llama-cpp-sys-2/build.rs`), so the package ships `cudart64_*.dll`,
  `cublas64_*.dll` and `cublasLt64_*.dll` from the fork release's cudart
  package next to `pom.exe` (redistributable under NVIDIA's license); `vulkan-1.dll` comes with the video driver.
- **`cpu`**: no features, package `pom-<v>-x86_64-pc-windows-msvc.zip`.

The GitHub build no longer produces `pom.pdb`; to diagnose a crash on Windows,
use `scripts/release-ksia.sh --variant windows-cpu --debug-symbols` (see
"Release on the self-hosted Linux runner"). **The `gpu` variant has not been run yet**.

## Defects noted

- DEFECT NOTED: the engine's `build.rs` (`pom-plugin-llama.cpp`) compiles
  `tools/mtmd` with MSVC without `_USE_MATH_DEFINES`, so the fork's audio code
  fails on `M_PI` (C2065). `release-windows.yml` works around it with
  `CL=/D_USE_MATH_DEFINES`; the define belongs in the engine's build.
- DEFECT NOTED: the engine's `build.rs` finds `target/<profile>` as the third
  ancestor of `OUT_DIR` (`get_cargo_target_dir`). Rust 1.100 moved `OUT_DIR`
  one level deeper, so on Windows (shared libraries) the DLL hard links go to
  `target/<profile>/build/deps` and fail with NotFound. `release-windows.yml`
  pins Rust 1.99.1 until the engine stops guessing the path.
- DEFECT NOTED: `routing-base::plan` (its only real logic) is called by nobody -
  the node's planner (`crates/node/src/routing/pipeline.rs::plan_pipeline`)
  makes its own greedy plan. `routing-base` is dead code kept alive only by its
  own tests. Postponed until the open-core decision.
