# Outside pull requests

How the project handles pull requests from people outside the team. Written
after the first ones arrived (2026-12); the review that shaped it is
`docs/reports/2026-12-10-first-outside-pull-requests.md`.

## Where they land

- Pull requests target **`develop`**, which becomes the next release. A pull
  request opened against `main` is retargeted to `develop` (the reviewer
  does it, and tells the author to target `develop` next time). Agents never
  merge into `main`; the release does.
- Plugin and engine repositories (`pom-plugin-*`) take pull requests on their
  own default branch, as their release flow says.

## How a pull request is reviewed

1. **Understand it first.** What it adds to the product, which issue it
   answers, and whether the need is real. Ask who the change is for (a
   library, an engine, a product of the author's) and look at that project:
   license, activity, maturity, where its ideas come from.
2. **Build and run the tests on the branch**, in a separate worktree: the
   node suite, the affected crates and the frontend (`tsc`, vitest). Mind a
   shared `CARGO_TARGET_DIR`: a stale artifact from another branch can fail a
   build for no reason (touch the crate and rebuild). Generated frontend
   files need `build-brand`, `build-docs` and `build-document-reader` first.
3. **Security review**, always, against the invariants in the root
   `AGENTS.md` and `docs/subsystems/security-model.md`. The questions that
   mattered the first time:
   - Does it open a route? Who can call it (key, scope, role, visitor)? Is
     it on the panel's origin, where the admin session cookie lives? Can a
     response serve active content (HTML, script, SVG)?
   - Does it consume GPU or other paid work outside the metering and the
     visitor credit gate?
   - Body and response limits, buffering, timeouts, concurrency (memory
     and denial of service).
   - Paths from outside input (descriptors, archives, model formats with
     external references): containment after symlinks, size caps on what is
     read.
   - Error strings, headers and internal addresses that leak.
   - Calls between machines: does the target check its own state, never the
     caller's word?
   - Compatibility: is it a contract between machines or programs, or a
     persisted format? Then it must stay compatible (root `AGENTS.md`,
     compatibility policy).
4. **Core or plugin?** The core stays generic and free of any one engine,
   product or library. Ask first whether the change can live in a plugin
   with the surfaces that exist (plugin screens, MCP tools, peer operations,
   the gateway, an engine plugin). When the core must grow, it grows by a
   **generic, declared** contract (what a plugin declares, with limits the
   node enforces), never by a raw proxy or engine-specific code.
5. **Write the decision down.** A non-trivial change gets a spec in
   `docs/superpowers/specs/` before code; the operator decides the open
   points there.

## Fixing a pull request

When a pull request is right in intent but needs changes, the team may do
them **on the author's branch** (when "allow edits by maintainers" is on)
instead of sending it back for rounds of review:

- our commits go **on top** of the author's; never rebase, squash or amend
  them, never force push. The author's commits keep their name, email and
  date;
- merge with a **merge commit**, never squash, so the history credits them;
- when done, comment on the pull request with what was changed and why,
  linking the spec.

Nothing is posted on GitHub (comments, reviews, merges of outside pull
requests) without the operator's go-ahead.
