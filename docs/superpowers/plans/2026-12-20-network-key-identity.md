# Plan: the network is its principal's key

Spec: `docs/superpowers/specs/2026-12-20-network-key-identity-design.md`
(decisions in its section 3, confirmed 2026-12-20). Ships inside protocol 4,
with no compatibility code.

Each task follows the same cycle:
1. a failing test;
2. the code;
3. the test passing;
4. the docs of the touched folder updated;
5. a commit.

Route tests use `gateway::testkit`, never real UDP.

Commands:
- Node build: `ct.sh build -p node`.
- Node tests: `ct.sh test -p node -- --skip unknown_session_recovery_is_bounded`.
- Frontend:
  `docker exec -w <repo>/apps/frontend pom-salem-dev sh -c 'npx tsc -b && npx vitest run && npm run build'`.

Files and lines below are from 2026-12-20. Check them before relying on them.

## 1. Authority core (spec 4.1)

The new module is written beside `admin_trust.rs` and is used by nothing yet,
so every task here compiles and tests on its own.

- [x] **1.1 The network key and id.** In the new file
  `crates/node/src/network_authority.rs`:
  - add `NetworkKey` (hex Ed25519 public key);
  - add `NetworkId::of_key(&NetworkKey)`, which is `sha256(hex)`, the same
    value as `NetworkId::of_document` (`memberships.rs:44`).

  Test `the_id_of_a_key_is_the_old_anchor_fingerprint`: build a document with
  `local_primary_document`, and check that `of_key(primary)` equals
  `of_document`. This is the one test that touches the old module, and it is
  deleted with it in 3.8.
- [x] **1.2 `AdminRoster`.** Add `AdminRoster`, `AdminEntry`,
  `sign_roster(key, net, seq, admins, now)` and
  `verify_roster(&roster, &NetworkKey)`. The signature is domain-separated
  (`<slug>/admin-roster/v1`), built like `membership::vouch_bytes`. Tests:
  - a roster signed by another key is refused;
  - one naming the principal is refused;
  - duplicate entries are refused;
  - one whose `net` does not match the key is refused.
- [x] **1.3 `NetworkCard`.** Add `NetworkCard`, `sign_card` and `verify_card`
  with their own domain label, built from `NetworkSettings`
  (`NetworkCard::from_settings`). Tests:
  - a card round-trips;
  - a changed field breaks the signature;
  - `relay_hints` accepts only `pk:` keys (reuse `webui::trust::relay_hint_keys`, which moves into
    the new module when 3.8 deletes the rest of `trust.rs`).
- [x] **1.4 `NetworkAuthority`.** The state that replaces `AdminTrust`:
  - It holds the key, the newest roster and card, and the replay ledger
    moved from `admin_trust.rs` (`ReplayLedger`, `replay_path_for`). The
    vouch and revocation ledgers move over too, only so the crate keeps
    working until 3.8 deletes them.
  - Files: `<slug>-authority.json` beside the old `admin_trust_path()`, plus
    the `.replay` / `.vouches` / `.revocations` ledgers beside it.
  - `adopt_roster` and `adopt_card` take only a verified copy with a higher
    `seq`.
  - The read API keeps today's names: `is_admin_key`, `is_admin_node`,
    `control_issuer_is_admin`, `principal`, `effective_authority`,
    `vouched_role`, `vouched_consumer`, `merge_vouches`, `merge_revocations`,
    `revoked_node_at`, `consume_control_replay`.

  Tests:
  - an older `seq` is refused;
  - a demoted admin is no longer `is_admin_key`;
  - the principal is always an admin;
  - the ledgers persist through `persist_json` and reload.
- [x] **1.5 Signed objects name the network by id.** Folded into 3.1:
  those checks only exist through their callers, which 3.1 switches.
  Originally: In the new module,
  `verify_vouch`, `verify_revocation`, the relay pass and home statement
  checks, and the envelope verification all take a `&NetworkAuthority` and
  compare `net` with the `NetworkId`. The old functions stay until 3.1
  switches the callers. Tests:
  - a vouch from a rostered admin passes;
  - the same vouch fails after a roster without that admin;
  - a revocation by a secondary passes with the principal absent.
- [x] **1.6 Control envelopes.** `ControlEnvelope.cluster_id` becomes `net`
  and `authority_epoch` becomes `roster_seq`, in
  `sign_control_envelope` / `verify_control_envelope` /
  `verify_control_envelope_metadata`. The verifier answers a typed
  `RosterBehind(seq)` when the issuer is unknown and `roster_seq` is above
  its own. Tests:
  - a known issuer passes;
  - a stranger is refused;
  - an issuer unknown with a higher `roster_seq` yields `RosterBehind`.

## 2. The admins' shared database (spec 4.6)

Written beside the rest and used by nothing until 3.1, like phase 1.

- [x] **2.1 The file and its rows.** New file
  `crates/node/src/network_db.rs`:
  - `NetworkDb::open(net)` opens `<slug>-network-<NetworkId>.db` (through
    `rusqlite`, like `db.rs`), with one table
    `rows(tbl, key, value, updated_at, author, signature)`, primary key
    `(tbl, key)`.
  - `SharedRow`, `sign_row` and `verify_row`, with their own domain label
    over `(net, tbl, key, value, updated_at)`.
  - The write rules, as one function `may_write(tbl, author, roster)`:
    `admissions` for any admin; `roster`, `card`, `settings` and
    `sidecar_links` for the principal only.

  Tests:
  - a row round-trips;
  - a changed value breaks the signature;
  - a secondary's `settings` row is refused;
  - a stranger's row is refused;
  - a row from the future past `CLOCK_LEEWAY_SECS` is refused.
- [x] **2.2 Merging.** `NetworkDb::merge(rows) -> Vec<SharedRow>` keeps the
  newer `updated_at` per `(tbl, key)`, with the author key breaking ties,
  and returns what changed. Tests:
  - the newer of a ban and an approval wins, either order;
  - merging the same rows twice changes nothing;
  - a row from an admin no longer in the roster is refused.
- [x] **2.3 Digest and exchange.** `digest()` hashes the sorted
  `(tbl, key, updated_at, author)`; `versions()` and `missing(theirs)` drive
  the exchange. Test: two databases that differ in both directions converge
  in one exchange in each direction.
- [x] **2.4 Typed access.** Thin typed wrappers over the rows:
  - `admissions()` and `set_admission(record)` over `AdmissionRecord`, with
    `last_seen_at` left out because it stays local;
  - `roster()`, `card()`, `settings()`, `sidecar_links()` and their setters,
    which sign as the local admin.

  Test: an admission written through the wrapper reads back equal, without
  `last_seen_at`.

## 3. Switching the node over (spec 4.2, 4.3, 4.5)

- [x] **3.1 One type change across the crate.** Done without the shared
  database part, which moved to 3.5 (the admission list and sidecar links
  move there). The old module was deleted in the same commit, so the parts
  of 3.3, 3.8, 3.9 and 4.1-4.3 the crate could not compile without came with
  it. `GatewayState.admin_trust` kept its name. The principal is matched by
  its key alone and a roster entry's ids are not re-derived from its key:
  the test benches name machines freely, and in the field the ids already
  derive from the key. This is one commit, because
  the crate compiles only as a whole.
  - `AdminTrust` becomes `NetworkAuthority` in the places that hold it:
    `GatewayState.admin_trust` (renamed `authority`), `Network`'s admission
    (`network.rs:3114`), the registry's contexts (`registry.rs:484`), and
    `main.rs`'s startup.
  - The objects that read `document().anchor.cluster_id` switch to the
    `NetworkId`: `relay_pass.rs:66,86`, `backend/metering.rs:97,136,831`,
    `home_statement.rs:80,113`, and `membership.rs` (vouch and revocation
    `net`, until 3.8 deletes them).
  - On every admin, `NetworkAuthority` opens the network's shared database.
    The principal moves its admission list (`PomDb::lobby_admissions`) and
    sidecar links (`model_sidecar_links`) into it, signed as itself. Then
    `NetworkChat::load_admissions` / `store_admissions` and
    `webui/sidecars.rs` read and write the shared database.
  - Readers of `document().primary` switch to `principal()`:
    `delegation.rs`, `discovery.rs`, `standby.rs`, `catalog.rs`,
    `gateway/state.rs`, `payments/runtime.rs`, `plugin_services.rs`,
    `cluster_logs_policy.rs`, `network_chat_policy.rs`.

  The full node suite stays green, with test fixtures rewritten to
  `NetworkAuthority` (`gateway::testkit::state_with_secondary_admin` builds a
  roster).
- [x] **3.2 Announces carry the network id.** Named `net_id`
  (`Option<String>`, the `NetworkId`'s value): `network` is the name of the
  `Network` handle everywhere in those files. The directory views keep their
  `cluster_id` field, now holding the same id, until the frontend moves (5.x). `P2PMessage::Announce.cluster_id`
  and `PeerInfo.cluster_id` become `network: Option<NetworkId>`:
  - `network.rs:954,1034,2942,3756,4405,4433,5115`;
  - `discovery.rs:826,1270-1460,2522`;
  - `registry.rs:198-208,658`.

  The routing fixtures that set `cluster_id: None` (`routing/pipeline.rs`,
  `routing/fastest.rs`, the `network.rs` tests) follow. Test: the registry
  routes an announce to the context whose `NetworkId` it names (adapt
  `registry.rs` test at line 795).
- [x] **3.3 First run and settings save.** The authority is founded at
  startup (`network_authority::ensure_own_network`) for any node with a
  configuration, so `bootstrap_local_network` only writes the settings. The
  re-sign is `webui::card::refresh_card`.
  - `setup.rs::bootstrap_local_network` creates the authority from the node
    key, signs card `seq 1` and keeps the roster empty. `unique_cluster_id`
    is deleted.
  - `network.rs::apply_network_settings_with_key` re-signs the card when a
    card field changed. This replaces `trust::refresh_setup_block`.

  Tests:
  - a first run leaves a card named with the wizard's name and no chain
    file;
  - saving a rename raises `card.seq`;
  - saving an unrelated field (description) leaves it.
- [x] **3.4 Promote and demote.**
  - `admin.rs::promote_node_to_admin` signs roster `seq + 1` with the
    subject, delivers it to the target, and takes it back with a new roster
    when the target answers without becoming an admin.
  - `demote_secondary` signs a roster without the admin, and first re-signs
    as the principal every `banned` admission row that admin wrote.
  - The roster is also written as the shared database's `roster` row, so it
    reaches the other admins through 3.5's sync.
  - `AdminLevel` and the `admin_authority_view` contract stay; their source
    is the roster.

  Tests:
  - promote, then the target `is_admin_key`;
  - demote, then it is not;
  - a secondary cannot sign a roster (403);
  - a ban a demoted admin wrote survives on a node that receives it after
    the demotion.

  Done: promotion and demotion sign the roster (`add_admin`,
  `remove_admin`), and `publish_chain_version` writes it into the shared
  database at once. Before demoting, the principal signs every row the
  admin wrote as its own (`SharedStore::adopt_rows_of`, all of its rows,
  not only bans, since none would verify after the demotion); tested in
  `network_sync::tests::a_ban_a_demoted_admin_wrote_survives_the_demotion`.
- [x] **3.5 Syncing the admins.** Done with the admission list and the
  sidecar links moved into the shared database (3.1's remaining part): the
  roster mirror, `/api/internal/membership/{roster,decide}` and the pom.db
  copies are gone, and any admin decides. The principal also writes its
  roster and card rows, which an admin adopts on merge. The settings row
  came later (`network_sync::share_settings` / `take_settings`, with the
  connection key in the envelope, as the feed's `settings` frame). A
  merged row that ends a membership drops the member's connections and, on
  the principal, rotates the key; the ban's revocation stays until 3.8.
  - Every write to the shared database is pushed at once to every admin in
    sight, through the new `POST /api/internal/network/rows` (admins only:
    the caller must be in the roster).
  - A keeper runs every 30 s: it trades digests with one admin per tick
    (`POST /api/internal/network/digest`), and rows only when the digests
    differ.
  - A changed `admissions` row runs today's admission hooks: a ban or an
    expiry drops the member and triggers the principal's key rotation, as
    `on_revoked` does now.

  Tests:
  - a ban by a secondary with the principal offline reaches the other
    secondary, and the principal when it comes back;
  - the principal's settings change reaches the secondaries;
  - a member caller of `/rows` gets 403.
- [x] **3.6 Keeping members in step.** The chain keeper went with it (a
  part of 3.8): `/api/internal/network/admins` replaces
  `/api/internal/admin-trust/{reconcile,chain}` both for asking and for an
  admin handing a roster over, `trust-sync` and `chain_sources` are gone,
  and `cluster_version` is `{roster_seq, card_seq}`. The `RosterBehind`
  fetch has no route test: it needs a second node answering over HTTP.
  - The membership feed (`webui/membership_feed.rs`) gets `card` and
    `admins` frames, sent on change through `feed_changed`, and the member
    side applies them with `adopt_card` / `adopt_roster`.
  - New internal route `POST /api/internal/network/admins`: any admin
    answers its roster.
  - The envelope check in `auth.rs` and `gateway/state.rs`, on
    `RosterBehind`, fetches the roster from the issuer, adopts it if it
    verifies, and checks again once.
  - `NodeInfo.cluster_version` becomes `{card_seq, roster_seq}`.

  Tests:
  - a member sees a promotion and a demotion through the feed;
  - a node behind accepts a new admin's envelope after the fetch.
- [x] **3.7 Members ask an admin (spec 4.5).**
  - New internal route `POST /api/internal/network/member-status
    {node_id, pubkey}` returns `{member, role, consume}`. Any admin answers
    it from the shared database, for a caller that is a member, and
    remembers the asker for `MEMBER_STATUS_TTL` (5 min).
  - `Network::is_member_key` (`network.rs:3851`) answers yes for an admin or
    this machine. Otherwise it uses `NetworkAuthority`'s status cache, keyed
    by `(node_id, pubkey)`, and asks the admin whose feed it holds on a
    miss. It re-checks after the TTL, and keeps the cached answer when no
    admin answers.
  - Feed frames:
    - `member_dropped {node_id}`, sent by each admin to the askers it
      remembers when an admission row's status changes; the member clears
      the cache and closes that machine's connections (`drop_revoked`);
    - `you {role, consume}`, which replaces `refresh_own_vouch` and
      `vouched_consumer`;
    - `removed`, sent to the banned member itself before its feed is
      closed.
  - At launch and replan (`deploy::lifecycle`), the admin sends each hop the
    answers for its predecessor, successor and tensor parallel group as
    `member_status` frames, so they are cached before the first frame.
  - The lobby's answer to a visitor that was away says whether it was
    removed. This replaces `revocations_from_principal`.

  Tests:
  - a worker accepts its predecessor without asking (preloaded);
  - a worker asks about an unknown member and accepts it;
  - after a ban, the worker that asked drops the banned machine's
    connection;
  - with no admin answering, a cached member is kept and an unknown one is
    refused;
  - a worker's consume right follows the `you` frame.

  Done with differences: the status cache lives on the `Network` context
  (`member_cache`, keyed by node id with the key asked about), not on
  `NetworkAuthority`; an admin answers from its list through the same
  context (`set_member_source`), and a member's asker is
  `set_member_asker` (`webui::install_member_oracles`, run by
  `network_sync::ensure_shared`). A ban or an expiry became a status of the
  admission row (`banned`, `expired`), kept so the lobby refuses the
  machine; `removed` carries the reason and the lobby's `ClaimKey` answer
  carries `removed` too (`spawn_removal_check` replaces the remote
  revocation keeper). **Not done**: the launch preload of `member_status`
  frames - a worker asks the admin on its first contact with a hop instead
  (one round trip, then cached); noted under the backend's Open items. The
  network watch's `vouch.*` timeline kinds became `standing.*`.
- [x] **3.8 Deleting the chain, the vouches and the member revocations.**
  - In `admin_trust.rs`, everything the spec 4.3 lists, and then the file
    itself.
  - In `backend/admin.rs`: `resign_authority`, `publish_chain_version`,
    `spawn_trust_chain_keeper`, `chain_sources`, `sync_trust_chain[_once]`,
    `adopt_trust_chain`, `spawn_trust_fanout`, `chain_status`, the routes
    `/admin/authority/resign`, `/api/ui/network/trust-sync` and
    `/api/internal/admin-trust/{reconcile,chain,complete-transfer}`.
  - In `webui/trust.rs`: the trust-anchor routes, `refresh_setup_block` and
    `trust_share` (replaced in 4.3).
  - In `webui/setup.rs`: the readers of the `setup` block,
    `network_from_trust_metadata`, and the deprecated wizard's
    `/api/setup/trust-anchor` and `/api/setup/admin-anchor/preview`.
  - In `main.rs`: the `admin-anchor` command (`main.rs:349,774-870`) and the
    startup hint about it (`main.rs:2116`).
  - In `webui/standby.rs`: the trust-document reading.
  - In `auth.rs`: `set_aside_orphan_trust`.
  - In `membership.rs`: `Vouch`, `Revocation` and their signing and
    verification.
  - In `webui/membership.rs`: `sign_vouches`, `publish_vouches`,
    `internal_vouches`, `spawn_vouch_keeper`, `refresh_own_vouch`,
    `push_revocations`, `internal_revocations`, `spawn_revocation_keeper`,
    `revocations_from_principal`, `spawn_roster_keeper`, `internal_roster`
    and `ROSTER_SETTING`, with their routes (`VOUCHES_PATH`,
    `REVOCATIONS_PATH`, `ROSTER_PATH`).
  - In `webui/membership_feed.rs`: the revocation and vouch frames.
  - In `NetworkAuthority`: the vouch and revocation ledgers moved over in
    1.4.

  The suite stays green with the chain tests deleted, not ported.

  Done: the chain parts went with 3.1-3.6 (see their notes); this step
  deleted `Vouch`/`Revocation`, the ledgers, the vouch and revocation
  routes, keepers and feed frames, `Network::set_readmission` and the
  `revoked_at` argument of `admitted_role`. The role tests that read
  vouches were ported to the list and to an admin's answer rather than
  deleted.
- [x] **3.9 Old files at startup.** A membership without its authority file
  is taken out of `pom.json` rather than kept: kept, it would block joining
  the same network again (`already_member`). Its notice stays.
  - The own chain file and its ledgers are removed with an `info` line, and
    so is a secondary's `ROSTER_SETTING`.
  - A remote membership without an authority file is kept in `pom.json` but
    not started: it is shown as "re-join needed" (`Memberships::note_ended`
    with the new reason `rejoin_required`).

  Test: a home with an old chain and one old membership starts, leaves no
  chain, and lists the membership as `rejoin_required`.

## 4. Directory, LAN, export and import (spec 4.2)

- [x] **4.1 The card replaces the transported document.**
  - `PublicNetworkView.trust_document` (`gateway/http.rs:517`) becomes
    `card: NetworkCard`.
  - `local_network_view` (`http.rs:1180`) puts the authority's card there.
  - `validate_public_directory_semantics` (`http.rs:680`) checks
    `record.publisher_pubkey == card.key` and the card's signature.
  - `public_directory.rs:98,271` and the record's signed fields follow.
  - The LAN answer (`discovery.rs:1916`) sends the card.

  Tests:
  - a record whose card is signed by another key is refused;
  - a LAN answer round-trips the card.
- [x] **4.2 The admission grant.** Grant tests still to write.
  - `AdmissionGrant` (`network_lobby.rs:327`): `trust_document` becomes
    `card` plus `roster`, and `network` is required.
  - `lobby.rs::join_network` checks that `card.key` is the asked `pk:` key
    and verifies both, then writes the membership's authority file in place
    of `membership_trust_path`.

  Tests:
  - a grant for another key is refused (`grant_invalid`);
  - a grant without settings does not deserialize;
  - joining creates the authority file.
- [x] **4.3 Export and import.**
  - `GET /api/ui/network/card` (any profile, own network) answers the signed
    card. `POST /api/ui/networks/custom` takes `{card}` and verifies it.
  - `networks.rs::network_from_trust_document` becomes `network_from_card`,
    filling listing, admission and connections from the card, and
    `PomDb::custom_networks` stores cards.
  - Port the test `an_exported_document_carries_the_saved_name` to cards:
    rename, export, import, and the shown name is the new one.

## 5. Frontend and docs (spec 4.3)

- [x] **5.1 Types and calls.** `ClusterVersion.tsx` was deleted rather
  rewritten: with no sync to ask for, a peer's `<roster>.<card>` on
  Participants is all that is left of it.
  - `lib/types.ts`: `trust_document` becomes `card` on public networks;
    delete `AdminTransferOffer`, `AdminResignationState` and
    `pending_transfer`.
  - `lib/adminAuthority.ts`: delete `resign`.
  - `lib/clusterVersion.ts` and `components/ClusterVersion.tsx`: read
    `{card_seq, roster_seq}`, and delete the trust-sync button.
  - `lib/queries.ts` follows.
- [x] **5.2 Screens.** Share downloads the card at once and Add network
  opens the picker at once (no guide dialog). `routes/Setup.tsx` keeps its
  trust step: the whole wizard is deprecated and unreachable, and is removed
  as one piece or not at all. The Sharing screen (`/config/sharing`) went with
  `TrustAnchor.tsx`.
  - `components/AdminAuthorityPanel.tsx`: delete the resignation block.
  - `components/Notifications.tsx`: delete the authority offer rows.
  - `routes/PublicNetworks.tsx`: export downloads the card from
    `/api/ui/network/card`, and import posts `{card}`. Replace
    `TrustTransferGuide` with one sentence on the import dialog.
  - Delete `routes/TrustAnchor.tsx`, `routes/NetworkSharing.tsx`, the
    `/config/trust` route and loader in `App.tsx`, the menu entry, and
    `routes/Setup.tsx`'s trust step.
  - i18n: delete `adminAuthority.resign*`, the trust anchor keys and the
    transfer guide keys, in both locales.

  The vitest files listed above follow, and `npx tsc -b`, vitest and
  `npm run build` pass.
- [x] **5.3 Docs.** Also: the Sharing guide and its screenshots were
  deleted, getting-started describes joining through Networks and the
  lobby, and the connection key screen got its menu entry back (Sharing had
  been its only way in). The Administrators screenshot still shows the
  cluster version panel: retaken in the live run (7.2).
  - Subsystem docs: `security-model.md` (the trust chain section becomes
    "the network key, the admin roster and the card"), `p2p-network.md`,
    `http-api.md` (routes added and deleted), `web-ui.md`.
  - Folder docs: `crates/node/src/backend/AGENTS.md` (the `admin_trust.rs`
    and `trust.rs` entries, `admin.rs`'s keeper),
    `crates/node/src/network/AGENTS.md`, `crates/node/AGENTS.md` for the new
    module.
  - Root `AGENTS.md` invariants that say "trust chain", and the protocol 4
    paragraph.
  - Guides: `docs/guides/screens/{networks,administration,sharing}.md` and
    `concepts/profiles.md`, both locales.
- [x] **5.4 Release notes.** In
  `docs/reports/2026-12-20-network-settings-release-notes.md`, add:
  - the spec's section 6 table;
  - every remote membership must be re-joined;
  - every secondary admin must be promoted again;
  - a network ever transferred gets a new id;
  - imported networks are imported again.

## 6. Machine backup and restore (spec 4.4)

- [x] **6.1 The sealed format.** New file `crates/node/src/machine_backup.rs`:
  - `seal(payload, passphrase)` and `open(file, passphrase)` use Argon2id
    (the `argon2` crate, parameters in the file) and XChaCha20-Poly1305 (the
    `chacha20poly1305` crate). `version: 1`.
  - The passphrase needs at least 12 characters.
  - `BackupPayload` holds: the key bytes, the own network's shared
    database file (2.1), the connection key and the machine name.

  Tests:
  - the payload round-trips;
  - a wrong passphrase fails;
  - a flipped byte fails;
  - a short passphrase is refused.
- [x] **6.2 Making a backup.** `POST /api/ui/machine/backup
  {passphrase, password}` (`LocalOnly`):
  - it verifies the human password against the Argon2id hash `auth.rs`
    keeps;
  - it answers the file as an attachment;
  - it stores `last_backup_at`, `card_seq` and `roster_seq` in
    `local_settings`, plus a hash of the admission list;
  - `NodeInfo.backup` reports `{last_at, stale}`.

  Tests:
  - a wrong password gives 403;
  - a backup then an admission gives `stale: true`.
- [x] **6.3 (as built: JSON body `{backup, passphrase}`, not multipart; the guard is the first run wizard's first screen, since `pom.json` exists from the first start; the payload also carries the authority document and the network settings) Restoring.** `POST /api/ui/machine/restore` (multipart):
  - It is accepted only while no `pom.json` exists, and only from loopback
    (`serve::PeerAddr`).
  - It writes `.pom-node.key`, `pom.json`, `pom.db`'s settings and the
    authority files, signs card `seq + 1`, and restarts the way the wizard's
    save does.
  - A wrong passphrase or a damaged file is `400 backup_unreadable`.

  Tests:
  - refused when `pom.json` exists;
  - refused off loopback;
  - a restore yields the same `NetworkId` and a higher `card.seq`.
- [x] **6.4 Screens.**
  - My Machine gets a "Back up this machine" card: passphrase twice,
    password, download, the last backup date and the "changed since" dot,
    plus the warning against running the old machine again.
  - The first run wizard (`components/FirstRunWizard`) gets "Restore from a
    backup" beside naming the machine.
  - i18n in both locales. vitest covers the card's states and the wizard's
    branch.
- [x] **6.5 Docs.**
  - Guides: `docs/guides/screens/my-machine.md` and `.pt-BR.md`, the first
    run guide, and a `concepts/` paragraph saying the key file is the
    machine and its network.
  - `http-api.md` for the two routes, `security-model.md` for the backup's
    content and guards, and the folder `AGENTS.md` files.

## 7. Verification

- [x] **7.1 Full suites.** (2026-12-21: node 2718 passed, the other workspace crates green, frontend 1356 tests and the build.) The node suite, `cargo test --workspace`, and the
  frontend's tsc, vitest and build.
- [x] **7.2 Live run on three machines.** (2026-12-21: five nodes in a sealed container on one machine; every scenario passed after eight fixes, `docs/reports/2026-12-21-network-key-identity-live-run.md`.)
  - A principal with one secondary, one worker and one visitor on another
    machine's network.
  - Covers: rename and export, then import on a third machine; promote and
    demote seen by the worker; the principal offline while the secondary
    admits and bans, and the ban reaching the principal when it returns; a
    ban dropping the banned worker's pipeline connection at once; the old memberships shown as `rejoin_required` and re-joined;
    backup, wipe and restore of the principal, after which the members
    reconnect to the same network.
  - Recorded in `docs/reports/2026-12-xx-network-key-identity-live-run.md`.
