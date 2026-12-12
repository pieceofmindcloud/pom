# Jupyter with a remote GPU (`pom-plugin-jupyter`)

Status: design, awaiting the operator's approval. Builder check done; the
operator's answers are in section 7.

## 1. Intent

A member of a POM network (a visitor, and also a worker or an admin acting as
one) opens a Jupyter Notebook on **their own machine**, keeps notebooks and
data on **their own disk**, and runs the cells on a **GPU of another machine
of the network** - typically one that serves a model for POM. Uses: serving
models, training or fine-tuning, any GPU work an admin allows.

Why: the network's GPUs sit idle between inference requests; the operator
wants to lend them to the network's people without handing out shell access
to the GPU machine.

## 2. Goals, non-goals, anti-goals

Goals
- The Jupyter interface and the notebooks live on the user's machine; the
  kernels run on a GPU machine the admin released.
- Several users share one GPU machine at the same time, each isolated
  (files, processes, limits).
- An admin decides which GPU machines are lent and to whom (workers,
  visitors), and with what limits.
- A deployment option **"Yield the GPU to Jupyter"**: when on, an active
  Jupyter session unloads the LLM on that card and takes the machine out of
  the inference route; when off, kernels use only the VRAM left free.
- Admins and workers get the same interface and are treated as visitors of
  the GPU machine for this purpose.

Non-goals (v1)
- JupyterLab extensions management, collaborative editing, JupyterHub.
- Multi-node training (one kernel uses one machine's GPUs).
- Windows/macOS GPU machines (the kernel side is Linux only; the interface
  side runs everywhere the node runs).

Anti-goals (a failure even if it works)
- A user reaching another user's files or processes, or the host's files
  beyond what the sandbox exposes.
- A kernel silently degrading or crashing inference when Yield is off (VRAM
  limits must hold).
- Any new port opened to the network: everything rides the node's existing
  mTLS peer channel.
- Losing a user's data because the GPU-side copy was the only one.

## 3. Constraints

- The plugin contract (`creating-pom-plugins`): a `cdylib` in
  `pom-plugin-host`, `query` answers within 3 s, peer calls are signed,
  request/response, body at most 256 KiB (recipe E), authorization decided in
  the plugin from `caller.role`.
- Compatibility policy: the new deployment flag and arbiter inputs are
  optional fields; older nodes ignore them.
- Third-party code (Jupyter, Python, CUDA wheels) is downloaded pinned and
  verified (recipe C), never vendored.

## 4. Approaches

Isolation of kernels on the GPU machine (operator picked **both 1 and 2**):
1. **POM sandbox (default).** Each kernel runs under the same mechanism the
   plugin host uses (`crates/plugin-host/src/sandbox.rs`: user/PID/mount
   namespaces, Landlock, seccomp), seeing only its user's work folder plus a
   read-only shared Python environment; cgroup limits for CPU/RAM/disk. No
   Docker needed. Linux only.
2. **Container per user (option).** Docker/Podman with `--gpus`, for admins
   who want custom images. Needs a container runtime and the NVIDIA container
   toolkit on the GPU machine.
3. Rejected: one Linux user per visitor (needs root, no memory/GPU limits).

GPU sharing with the served model (operator picked **2 default, 1 option**,
per deployment):
- Yield on: while any Jupyter session is active on the card, the LLM unloads
  and leaves the route; it returns when the last session ends or idles out.
- Yield off: the LLM stays; kernels are capped to the free VRAM.
- Rejected for now: time windows.

Files (operator agreed): the user's folder is the source of truth; the GPU
machine holds a synced working copy.

## 5. Design

### 5.1 Roles of the two sides (same plugin, both sides)

The plugin installs on both machines; each side activates what it needs.

**Client side (user's machine).**
- Downloads a pinned Python runtime + `jupyter_server`/`notebook` (recipe C)
  and supervises a local Jupyter Server (recipe B) bound to loopback, served
  inside the POM screen through `ui.upstream` (recipe A, WebSockets).
- The Jupyter Server runs in **gateway mode** (`--gateway-url`): contents
  (notebooks, files) are local, kernels are remote. The gateway URL points at
  a second loopback endpoint of the plugin that implements the Jupyter
  Gateway kernel API (REST for kernels/kernelspecs, WebSocket channels) and
  relays it to the chosen GPU machine over peer calls.
- Work folder: a folder the user picks under `workspace_root/.jupyter/` with
  a quota the user sets locally (it is their disk).

**GPU side (lending machine).**
- Answers `peer.*` operations: list offers (GPUs, limits, kernelspecs),
  open/close session, start/stop/interrupt/restart kernel, push/pull kernel
  messages, sync files.
- Runs each kernel (`ipykernel`) in a sandbox or container, bridges its ZMQ
  sockets to the peer message queue.
- Holds per-user working copies under
  `<plugin dir>/sessions/<node_id>/<session>/`, with a size cap, removed when
  the session closes (after the final sync back).

### 5.2 Kernel message transport

Peer calls are request/response. v1 carries kernel channels as **batched
long-poll**: the client posts outgoing messages (`peer.kernel_send`) and
holds a `peer.kernel_recv` that the GPU side answers as soon as messages
exist or after ~2 s (must answer within the 3 s IPC limit, so the plugin's
query returns from a queue its own thread fills). Messages over 256 KiB
(large outputs, images) are chunked. Expected latency: tens of ms on LAN,
acceptable for notebooks. A native peer stream in the node is a possible
later improvement, out of scope here.

### 5.3 File sync

- On session open and on every save through the local Jupyter Server, the
  client pushes changed files (content hash, chunked) to the working copy.
- Files the kernel creates or changes are pulled back periodically and on
  session close; conflicts keep both (`name (gpu).ext`).
- Files larger than a per-session limit, and patterns in a `.pomignore`, are
  not synced; the user is told.
- The kernel's cwd is the working copy, so `open("data.csv")` works.

### 5.4 Authorization and admin policy

- The GPU side decides from `caller.role` and `caller.node_id`; the admin's
  policy (which machines lend, to whom, limits) is set on the GPU machine's
  plugin screen by an admin (delegated management) or by its operator, and
  persisted by the plugin. The policy: enabled, allowed roles (worker,
  visitor), optional allow/deny list of node ids, max concurrent sessions,
  per-session CPU/RAM/disk/VRAM, idle timeout, isolation (sandbox/container,
  image).
- Every member that can use it, admins and workers included, uses the client
  side the same way (they are visitors of that GPU machine).

### 5.5 GPU arbitration (POM core change)

- New deployment flag `yield_gpu_to_jupyter` beside `yield_gpu_to_images`
  (`RuntimeParams`, `jobs.rs`, the deploy screen, the settings guide), off by
  default.
- The GPU side reports active sessions per card to the node (via
  `host.services`, a service of a new kind `gpu_lease`, with `gpu_ids` and
  `active`). `gpu_arbiter.rs` treats an active lease like an image component:
  yield on -> unload the LLM when quiet (`yield_for_images`' path), mark the
  node not routable while the lease holds; yield off -> no unload, and the
  plugin caps kernels to free VRAM (`CUDA_VISIBLE_DEVICES`, a VRAM budget via
  `PYTORCH_CUDA_ALLOC_CONF`/the container limits; enforcement is best-effort
  and documented as such).
- Unlike images, a running kernel cannot pause: **Jupyter holds the GPU while
  the session is active**; a chat request reroutes to other replicas or waits
  until the session ends or idles out (my call, from the operator's choice of
  "the LLM returns when the session ends").

### 5.6 Reaching a worker's GPU from a visitor: the admin is the proxy

A visitor never reaches a worker directly, and this does not change
(`security-model.md`, `Network::hides`). Every Jupyter call of a member goes
to an admin entry node, whose Jupyter plugin forwards it to the GPU machine
(`peer.*` admin -> worker) and returns the answer (operator). The admin's
plugin checks the lending grant (member Y may use machine X) before
forwarding; the GPU machine accepts Jupyter peer ops only from admins and
reads the original member from the forwarded call (`on_behalf_of`, the
member node id as the admin saw it in `caller`), which it uses for workspace
separation, limits and usage records. When the GPU machine is itself an
admin, the admin forwards to itself (no extra hop). The long-poll budget
(5.2) accounts for two hops: each hop answers within the IPC limit. No POM
core change is needed for this part; it is plugin-to-plugin over the
existing peer calls.

### 5.7 Idle, network, usage

- **Idle:** a session with no cell executing for the policy's idle timeout
  is closed: kernels stopped, final sync back, GPU released and the LLM may
  return. Variables in memory are lost; the screen warns before it happens
  (operator).
- **Network inside kernels:** outbound internet allowed by default
  (`pip install`, model and dataset downloads); the host's local network and
  loopback are blocked. Each user gets a writable Python environment layered
  over the shared read-only base, counted in their disk cap (operator).
- **Usage:** billing is later. v1 records per session: member node id, GPU
  machine, card ids, start, end, active execution time, peak VRAM, peak RAM,
  bytes synced. Kept in the plugin's store (recipe M) on the GPU side and
  shown to admins (operator).

### 5.8 Builder's calls already settled

- The kernel sandbox is applied by the plugin itself, as a second Landlock
  and seccomp layer stacked on the plugin's own sandbox in the kernel's
  `pre_exec` (Landlock layers stack without privileges). No
  `pom-plugin-host` change. In the published Docker image the baseline level
  (no PID namespace) applies, as for plugins today.
- Blocking the host's local network from kernels needs a network namespace;
  Landlock filters ports, not addresses. Where an unprivileged network
  namespace is available the kernel gets one with internet only; on the
  baseline (the published Docker image) the local network stays reachable
  and the lending screen says so.
- The container option uses **rootless** Podman (or rootless Docker): the
  containers isolate the users, and the runtime itself runs without root, so
  the plugin never holds a root-equivalent socket. A rootful Docker socket
  is refused (whoever controls it can start a privileged container that
  mounts the host). The option stays off until the operator enables it.
- With Yield off, the admin sets limits for the Jupyter service on that
  machine (operator): **RAM, VRAM and processing** (CPU cores and a GPU
  compute share), as a total for the service and per session. RAM and CPU
  are enforced with cgroups v2. VRAM and the GPU compute share are enforced
  with NVIDIA MPS (`CUDA_MPS_PINNED_DEVICE_MEM_LIMIT`,
  `CUDA_MPS_ACTIVE_THREAD_PERCENTAGE`) for the kernels' processes, or MIG
  when the card is partitioned; on a card with neither (or a non-NVIDIA
  card) the VRAM and compute limits fall back to best-effort and the screen
  says so. A session that would exceed the service total is refused at open.
- **Per card (operator):** the admin picks which cards of a machine are lent
  to Jupyter; the others are never touched. Kernels see only lent cards
  (`CUDA_VISIBLE_DEVICES` by UUID, and the container's device list). Yield
  and the limits are set per card, and a lease on one card takes out only
  the deployment ranges on that card (`gpu_ids`).

## 6. Left to the builder

- Exact peer op names and message framing; chunk sizes.
- Which pinned Python/Jupyter versions; how the shared environment is built
  (`uv`) and which kernelspecs are offered (Python + CUDA PyTorch at least).
- Whether the GPU side reuses `pom-plugin-host`'s sandbox code as a crate or
  replicates it; cgroup v2 delegation details.
- Screen layout: client (pick GPU machine, folder, open notebook), GPU side
  (policy, sessions list, kill session), with i18n and a guide per screen.

## 7. Operator decisions (2026-12-07)

| Question | Decision |
|---|---|
| Interface and files | Interface and notebooks on the user's machine; kernels on the GPU machine. |
| Isolation | POM sandbox by default, container as an option. |
| GPU sharing | "Yield the GPU to Jupyter" per deployment: on, sessions take the card; off, they use free VRAM. |
| Who uses it | Visitors, workers and admins alike, as visitors of the GPU machine. |
| Visitor to worker | Always through an admin, which proxies to the worker; no direct access. |
| Yield off | Admin-set RAM, VRAM and processing limits for the Jupyter service (total and per session). |
| Idle | Closed after the idle timeout without execution. |
| Network in kernels | Allowed outbound; per-user writable environment. |
| Cards | The admin chooses which cards of a machine are lent; yield and limits per card. |
| Container runtime | Rootless Podman/Docker only. |
| Billing | Later; usage recorded per session from v1. |

## 8. Out of scope

Billing, time windows, multi-node training, JupyterHub/collaboration, GPU
machines other than Linux, a native peer stream in the node.
