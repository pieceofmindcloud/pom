# The network is its principal's key - no trust document, no principal transfer

Status: proposed. Date: 2026-12-20. Ships with protocol 4 (not released yet,
see `docs/reports/2026-12-20-network-settings-release-notes.md`).

## 1. Context

A network today is defined by its **trust document** (`AdminTrustDocument`,
`crates/node/src/admin_trust.rs`): an anchor (the first principal's key and a
`cluster_id`), the principal history, the secondary admin grants, the signed
demotions, the pending and completed principal transfers, and a `setup`
block with the network's name and settings signed by the anchor key. Every
path that delivers a network carries it: the directory record, the lobby's
admission grant, the LAN answer, the manual export and import, and each
membership's `membership_trust_path`. Members keep it in step through
`publish_chain_version` and the chain keeper (`backend/admin.rs`, every 30 s).

Reviewing it against the current network model found:

1. **A network belongs to a node.** The first run wizard creates one network
   per machine, named with the machine, and joining another network is a
   remote membership. Moving a network to another node has almost no real use:
   - **A dead or wiped principal:** the transfer needs the old principal to
     sign the offer (`AdminTransferOffer`), so it cannot help.
   - **New hardware or an OS reinstall:** copying `.pom-node.key` moves the
     node, and with it the network. The node's identity is that key.
   - **A change of owner where the old owner is not trusted to delete the
     key:** this is the only case only a transfer covers. It is rare, and
     creating a new network covers it.
2. **The `setup` block is a stale copy.** The live settings already travel:
   - the directory record is built from `network_settings`
     (`gateway::local_network_view`);
   - the admission grant carries `network: Option<NetworkSettings>`, and its
     own comment says the document's copy is out of date;
   - discovery sends `network: Some(settings)`.

   The block is signed by the *anchor* key, so after a transfer nobody can
   update it (the limit of commit `006aee78`). It still uses the pre-remodel
   words (`visibility`, `access_policy`) and has no "how machines connect"
   question.
3. **The chain is machinery for one rarely used property.** Grants, demotions,
   the history, the counters, the reconciliation and the keeper exist so the
   admin set can survive a principal change. Without transfer, the
   principal's key alone can sign the admin list.
4. **`cluster_id` leaks the machine name.** `unique_cluster_id` builds it from
   the network name, which is the hostname on first run, and it travels in
   every vouch, revocation and envelope.

The roster vouches of the admin-hub line (`crates/node/src/membership.rs`)
already show the shape that fits: a small signed statement, checked against a
key every node knows.

## 2. Goals

- A network's identity is its principal's node key. Nothing else.
- Admins are named by one list the principal signs.
- Members keep no list of other members: a member asks an admin whether a
  machine that calls it is still a member. Vouches and the members'
  revocation ledgers go away.
- What the admins of a network must agree on lives in one database per
  network, synced between the admins only.
- The network's public settings travel as one card the principal signs,
  always current, carrying all three questions.
- Delete the trust document, the principal transfer, manual anchoring and the
  chain keeper, with no compatibility code.

## 3. Decisions

1. **The network key is the principal's node key.** `NetworkId` stays
   `sha256(hex(pubkey))`, the value `NetworkId::of_document` already computes
   from the anchor (`memberships.rs:44`). Every network that never transferred
   keeps its id, its `pk:` key and its LAN service name.
2. **`cluster_id` is deleted.** Every signed object names its network by
   `NetworkId` (field `net`): control envelopes, metering receipts, home
   statements, relay passes and the admins' shared rows (4.6). The network header
   already carries the `NetworkId`.
3. **No principal transfer, no resignation.** A network lives and dies with
   its principal's key. Moving the machine means moving `.pom-node.key`; the
   guides say so (decision 9).
4. **Admins are an `AdminRoster` signed by the principal.** It is not a vouch:
   - it never expires, so secondary admins keep working while the principal
     is away, as today;
   - `seq` grows with every change, and a node keeps the highest `seq` it has
     verified, so an older copy is refused;
   - the principal is always an admin and is not listed.
5. **The network card replaces the `setup` block and the transported
   document.** The principal signs the public subset of `NetworkSettings`. It
   travels wherever a trust document travels today. The full
   `NetworkSettings` keep reaching members over the membership feed, as
   today.
6. **The admin roster is for members only.** It travels in the admission
   grant and on the membership feed, never in the directory, a LAN answer or
   an export. A public listing no longer shows who the admins are; today it
   does, because the document names every grant.
7. **The lobby grant must carry the card and the roster.** The
   `Option`/fallback on the document's `setup` goes away.
8. **No migration code** (the operator's rule for this line). What survives a
   build change and what is lost is listed in section 6.
9. **Recovery is a machine backup.** The node key file *is* the machine and
   its network. This spec adds a passphrase-encrypted backup of it, plus the
   network's authority state, on My Machine, and a restore at first run
   (section 4.4). The guides say that losing both the machine and its backup
   loses the network.

10. **Members ask an admin, once per connection** (section 4.5). A member
    accepts a call from an admin by the admin list, and from any other
    machine only after an admin said it is a member, cached for the
    connection and checked again every few minutes. The vouch, the vouch
    ledger and the members' revocation ledger are deleted.
11. **The admins' shared state is a separate SQLite file per network,
    synced by the node itself** (section 4.6), not by a database
    replication tool. Each row is signed by the admin that wrote it, and
    every incoming row is checked against who may write that table.

Decisions 3 and 8 and section 6 were confirmed by the operator on
2026-12-20:
- memberships are re-joined;
- members ask an admin instead of holding vouches and revocations
  (decision 10);
- secondary admins are promoted again;
- the change ships inside protocol 4;
- a backup feature is part of this spec.

## 4. Design

### 4.1 The objects

```rust
/// What a network is: the principal's key. Its id is `NetworkId::of_key`.
pub(crate) struct NetworkKey(pub(crate) String); // hex Ed25519 public key

/// The admins besides the principal. Signed by the network key.
pub(crate) struct AdminRoster {
    pub(crate) net: NetworkId,
    pub(crate) seq: u64,          // grows with every change, starts at 1
    pub(crate) issued_at: i64,
    pub(crate) admins: Vec<AdminEntry>, // node_id + pubkey; never the principal
    pub(crate) signature: String,  // with its own domain label
}

/// What anyone may know about a network. Signed by the network key.
pub(crate) struct NetworkCard {
    pub(crate) key: NetworkKey,
    pub(crate) seq: u64,
    pub(crate) issued_at: i64,
    pub(crate) name: String,
    pub(crate) organization: String,
    pub(crate) listing: NetworkListing,
    pub(crate) admission: Admission,
    pub(crate) connections: Connections,
    pub(crate) relay_hints: Vec<String>, // pk: keys, never addresses
    pub(crate) signature: String,
}
```

- **Where the card's fields live.** The card holds only what identifies the
  network and what a joiner needs before admission. The directory's
  descriptive fields (description, rules, channels, location, open roles,
  stats) stay in the signed directory record. The record embeds the card, and
  `validate_public_directory_semantics` checks
  `record.publisher_pubkey == card.key`.
- **What replaces `AdminTrust`.** A smaller `NetworkAuthority` (new file
  `crates/node/src/network_authority.rs`) holds the key, the newest verified
  roster and card, the replay ledger, and the member status cache (4.5). On
  an admin it also opens the network's shared database (4.6). It keeps the
  read API the callers use where it still means something:
  - `is_admin_key`, `is_admin_node`, `control_issuer_is_admin`;
  - `current_primary`, renamed `principal`;
  - `effective_authority`;
  - `member_role(node_id, pubkey)`, which replaces `vouched_role` and
    `revoked_node_at`. On an admin it reads the shared database; on a member
    it reads the status cache and asks an admin on a miss.

  `AdminLevel`, `EffectiveAuthority::Principal/Admin` and the profile rules
  stay.

### 4.2 Flows

- **First run.** `bootstrap_local_network` creates no chain. The node's key is
  the network key, and the principal signs card `seq 1` from the wizard's
  name. The roster starts empty (`seq 0`, unsigned, meaning "no secondaries").
- **Saving settings.** `apply_network_settings_with_key` re-signs the card
  (`seq + 1`) when a card field changed. That replaces
  `refresh_setup_block`.
- **Promoting an admin.** `promote_node_to_admin`:
  - signs roster `seq + 1` with the subject added;
  - pushes it over the membership feed (a new `admins` frame) and to the
    target directly;
  - keeps today's "take it back when the target answers without becoming an
    admin" rule, as a new roster without the target.
- **Demoting an admin.** The principal signs a roster without the admin. The
  feed carries it to every member.
- **Admitting a member.** The admission grant carries the card, the roster,
  the connection key, the relay peers and the full `NetworkSettings`.
  - The joiner checks that `card.key` is the `pk:` key it asked for, and that
    both signatures verify.
  - It stores `{key, card, roster}` in the membership's authority file. This
    replaces `membership_trust_path`.
- **Bans and expiries.** These are an admission row's status (`banned`,
  `expired`) in the admins' shared database (4.6):
  - written by any admin and synced to the others, so a ban still holds
    while the principal is away;
  - pushed to the machines that asked about the member (4.5);
  - told to the member itself by a `removed` frame on its feed, or by the
    lobby's answer for a visitor that was away.
- **Control envelopes.**
  - `cluster_id` becomes `net` and `authority_epoch` becomes `roster_seq`, the
    seq the issuer holds.
  - A receiver whose roster is behind `roster_seq` and does not find the
    issuer asks the issuer for its roster (a new internal route
    `POST /api/internal/network/admins`), verifies it against the network
    key, adopts it if newer, and checks again.
  - This replaces the chain keeper's fetch-from-whoever-is-ahead loop.
- **Keeping members in step.**
  - The membership feed sends `card` and `admins` frames when they change,
    like the other frames (`feed_changed`).
  - `publish_chain_version`, `spawn_trust_chain_keeper`, `chain_sources`,
    `/api/internal/admin-trust/{reconcile,chain}` and
    `/api/ui/network/trust-sync` are deleted.
  - `NodeInfo.cluster_version` becomes `{card_seq, roster_seq}`.
- **Directory, LAN, discovery.**
  - `PublicNetworkView.trust_document` becomes `card`.
  - The LAN answer (`discovery.rs:1916`) and the directory host's checks
    read the card.
  - The fingerprint the screens show is the `NetworkId`, the same value as
    today.
- **Manual export and import.**
  - `GET /api/ui/network/trust-share` becomes `GET /api/ui/network/card`
    (any profile on its own network; it shares only public data).
  - `POST /api/ui/networks/import` takes a card and verifies its signature
    against `card.key`.
  - The imported entry shows the card's name, listing, admission and
    connections. This fixes the original bug by construction, transfer
    included.
- **The principal leaves or is lost.** The network ends. Members see it as
  unreachable, as they do today when the principal is offline for good.

### 4.3 What is deleted

- From `admin_trust.rs`:
  - `TrustAnchor`, `TrustNetworkMetadata`, `AdminGrant`, `AdminDemotion`;
  - `AdminTransferOffer`, `AdminTransferAcceptance`, `CompletedTransfer`;
  - `AdminTrustDocument` and its validation, reconciliation and counters;
  - `refresh_setup_metadata`, `local_primary_document`, `parse_transported`,
    `adopt_anchor`, `install_document`, `fingerprint_matches`.

  The file goes away once `network_authority.rs` holds the rest.
- Routes:
  - `POST /admin/authority/resign`, and the authority offers in the offers
    feed (`/admin/transfer-offers` is file transfer and stays);
  - `/api/internal/admin-trust/*`;
  - `/api/ui/network/trust-sync`;
  - `GET/POST /api/ui/network/trust-anchor`;
  - the deprecated wizard's `/api/setup/trust-anchor` and
    `/api/setup/admin-anchor/preview`.
- The `pom admin-anchor` CLI command (`main.rs`) and manual re-anchoring
  (`--replace`).
- `webui/setup.rs`'s readers of the `setup` block and `network_from_trust_metadata`.
- `webui/standby.rs`'s trust-document reading (the one-time standby migration).
- The vouches and member revocations:
  - in `membership.rs`: `Vouch`, `Revocation`, `sign_vouch*`, `verify_vouch`,
    `revoke*`, `verify_revocation`;
  - in `webui/membership.rs`: `sign_vouches`, `publish_vouches`,
    `internal_vouches`, `spawn_vouch_keeper`, `refresh_own_vouch`,
    `push_revocations`, `internal_revocations`, `spawn_revocation_keeper`,
    `revocations_from_principal`, the roster mirror (`spawn_roster_keeper`,
    `internal_roster`, `ROSTER_SETTING`);
  - their routes (`VOUCHES_PATH`, `REVOCATIONS_PATH`, `ROSTER_PATH`) and
    the feed's revocation and vouch frames.
- In the frontend, the authority offer and resignation pieces:
  - `AdminTransferOffer`, `AdminResignationState` and `pending_transfer` in
    `lib/types.ts`;
  - `resign` in `lib/adminAuthority.ts`;
  - the resignation block of `components/AdminAuthorityPanel.tsx`;
  - the authority offer rows in `components/Notifications.tsx`;
  - their `adminAuthority.resign*` i18n keys.
- Docs to rewrite in the same commit:
  - `security-model.md` (trust chain section);
  - `p2p-network.md`, `http-api.md`, `web-ui.md`;
  - `backend/AGENTS.md`, `network/AGENTS.md`;
  - the root `AGENTS.md` invariants that say "trust chain";
  - `docs/guides/screens/{networks,administration,sharing}.md` and
    `concepts/profiles.md`.

### 4.4 Machine backup and restore

The backup holds what makes this machine itself and what makes it the
principal of its network:
- `.pom-node.key`;
- the own network's shared database (4.6): the signed card and roster, the
  admission list with its bans, the settings and the sidecar links;
- the connection key;
- the machine name.

It holds no models, no API keys (an API key never leaves its node), no
provider secrets, no conversation history and no remote memberships, which
the restored machine re-joins.

- **Format.** One JSON file, `<slug>-machine-backup.json`:
  `{version: 1, kdf: {alg: "argon2id", m, t, p, salt}, nonce, ciphertext}`.
  The payload is serialized JSON sealed with XChaCha20-Poly1305 under a key
  Argon2id derives from the passphrase. Both crates are already
  dependencies. The passphrase has at least 12 characters, and it is never
  stored or logged.
- **Making it.** `POST /api/ui/machine/backup {passphrase, password}`
  (`LocalOnly`) re-checks the operator's human password, because the session
  cookie alone must not be enough to take the machine's identity away. It
  answers the file as a download. My Machine gets a "Back up this machine"
  card that says:
  - what the file restores;
  - that the file plus its passphrase are the network;
  - that a restore must never run while the old machine still runs.
- **Restoring.** The first run wizard offers "Restore from a backup" beside
  naming the machine. `POST /api/ui/machine/restore` (multipart: the file
  and the passphrase) is accepted only while no `pom.json` exists, and only
  from loopback (`serve::PeerAddr`, never `admin_exposure` or
  `X-Forwarded-For`). It does three things:
  1. writes `.pom-node.key` and the state;
  2. signs a new card with `seq + 1`, so members prefer the restored copy;
  3. restarts the node the way the wizard's save does.

  A wrong passphrase or a damaged file is `400 backup_unreadable`, with no
  detail of which.
- **Two copies of one key.** If the old machine comes back, two endpoints
  hold one iroh id, which breaks dialing for both. The restore screen and the
  guide say to wipe or retire the old machine first. Detection is out of
  scope.
- **When the backup goes stale.** Admissions, bans and roster changes made
  after a backup are not in it. My Machine shows the date of the last backup,
  and a dot when the roster or admission list changed since then. That needs
  a `last_backup_at` in `local_settings` and a comparison of the card and
  roster `seq` with the values saved at backup time.

### 4.5 Members ask an admin

A member needs to know whether another non-admin may call it only for the
calls that do not go through an admin:
- pipeline hidden-state frames to the next worker;
- tensor parallel collectives between ranks;
- the hop probe;
- a projector or MTP draft copied from a holder;
- a worker relaying for members (`worker_relays`);
- plugin peer calls.

Everything else is a call to or from an admin, which the admin list
answers.

- **The question.** `POST /api/internal/network/member-status
  {node_id, pubkey}` returns `{member, role, consume}`.
  - Any admin of the network answers it, from the shared database (4.6),
    for a caller that is itself a member.
  - Every call goes over mTLS between members, so the answer needs no
    signature.
- **The cache.** `Network::is_member_key` (`network.rs:3851`) keeps the same
  shape:
  - an admin key or this machine's own key is a yes;
  - otherwise it uses a cached answer, and asks the admin it holds a feed
    with on a miss;
  - an answer holds for the connection it was asked for and is checked
    again every 5 minutes (`MEMBER_STATUS_TTL`).
- **Making a ban take effect at once.**
  - Each admin remembers, for the length of the TTL, who asked about whom.
  - When a member's status changes (banned, expired, role changed), the
    change syncs to the other admins first (4.6). Then each admin sends a
    `member_dropped {node_id}` frame on the feed to the machines that asked
    it about that member.
  - Those machines drop the cached answer and close the member's
    connections.
- **No wait on the first token.** When an admin launches or replans a
  deployment, it sends each hop the answers for its neighbours (its
  predecessor, its successor, its tensor parallel group) on that hop's feed,
  so the first frame does not wait for a question.
- **No admin answers.**
  - A new connection from a non-admin is refused. That loses nothing,
    because no request enters a network without an admin.
  - An answer already cached is kept until a re-check gets an explicit "not
    a member" or a `member_dropped` frame, so a request in flight when the
    last admin goes down finishes.
- **A member's own role** (worker or visitor, the consume right) comes in a
  `you` frame on its feed, replacing the member's own vouch
  (`refresh_own_vouch`, `vouched_consumer`).
- **Privacy.** A member learns about only the machines that call it. Today
  `publish_vouches` hands every member every vouch, which is the whole
  member list.

### 4.6 What the admins share

Today the admins keep a network's shared state in several places:
- the principal's admission list in `pom.db` (`save_lobby_admissions`);
- the secondaries' mirror of that list in `local_settings`
  (`ROSTER_SETTING`);
- the revocation and vouch ledgers beside the chain;
- the sidecar links in `pom.db` (`model_sidecar_links`).

All of it moves into one file per network and per admin:
`<slug>-network-<NetworkId>.db`, held for the own network and for every
membership where this machine is an admin.

- **Tables and who writes them.**

  | Table | Written by |
  |---|---|
  | `admissions` (one row per member: role, status `pending` / `approved` / `banned` / `expired`, flags, `decided_at`) | any admin |
  | `roster` (the signed `AdminRoster`) | the principal |
  | `card` (the signed `NetworkCard`) | the principal |
  | `settings` (the full `NetworkSettings`) | the principal |
  | `sidecar_links` | the principal |

  Data one admin observes (`last_seen_at`) stays local and is not synced.
- **A row.** Each row is
  `{table, key, value (JSON), updated_at, author, signature}`.
  - The author signs `(net, table, key, value, updated_at)` with its node
    key, so any admin can relay a row it did not write.
  - A receiver checks the signature, checks that the author is an admin of
    the newest roster, and checks that the author may write that table.
    Otherwise the row is refused.
  - A secondary therefore cannot change settings, the roster or the card, on
    the screen or between nodes, which keeps the root `AGENTS.md`
    invariant.
- **Conflicts.**
  - The newer `updated_at` wins, and the author key breaks ties. A ban
    newer than an approval wins, and an approval newer than a ban lifts it,
    the same rule as today's revocations.
  - `updated_at` is the writer's clock, bounded on receipt by
    `CLOCK_LEEWAY_SECS` (a row from the future is refused).
- **The sync.**
  - A write is pushed at once to every admin in sight
    (`POST /api/internal/network/rows`).
  - A keeper runs every 30 s with one admin: it compares digests (a hash
    over the sorted `(table, key, updated_at, author)`), and only when they
    differ trades the keys and versions and sends the missing rows.
  - This runs over the same mTLS calls and p2p tunnel as every other
    admin-to-admin call, so it crosses NAT and relays like they do.
- **Demoted admins.**
  - Rows a demoted admin wrote stay; only rows that arrive later fail
    verification.
  - When it demotes an admin, the principal re-signs that admin's `banned`
    rows as its own, so a later node verifies them.
- **Why not a replication tool.** LiteSync, LiteFS, Litestream, rqlite,
  dqlite and cr-sqlite were considered. They do not fit because:
  - **Single writer or quorum.** LiteFS and Litestream allow one writer.
    rqlite and dqlite need a majority, so with a principal and one
    secondary nobody could write while the principal is away.
  - **Their own networking.** They dial addresses over their own TCP. Here
    an address is never an identity, and admins reach each other through
    iroh, hole punching and relays.
  - **No per-row write rules.** They replicate whatever any peer writes, so
    a compromised secondary could rewrite the settings or the admin list.
  - **Licensing and upkeep.** LiteSync is a commercial, closed library that
    replaces SQLite. cr-sqlite has had no release since 2024.

  The rows are few (one per member plus four singletons), so a digest and
  a row exchange are enough.
- **Backup.** The machine backup (4.4) carries the own network's file.

## 5. What this gives up (the gaps, accepted)

1. **A change of owner that revokes the old owner.** Not possible: the old
   owner keeps the key. The answer is a new network.
2. **A lost principal key loses the network** when there is no backup. That
   is true today too: a transfer needs the old key. The backup (4.4) covers a
   dead machine, and its passphrase is one more secret the operator keeps.
3. **Freshness by counter, without history.** A node that missed a roster
   change keeps trusting a demoted admin until it hears a newer `seq`. That is
   the same window as today's chain. It cannot be rolled back, because
   `seq` only grows.
4. **One more frame on the feed and one internal route.** These replace the
   chain keeper, the reconciliation and two internal routes.
5. **Member-to-member calls depend on an admin.** A new connection between
   two members needs an admin's answer. Without any admin no request enters
   anyway, and cached answers keep running requests alive.
6. **One question per new member-to-member connection, and admins see who
   connects to whom.** They already do, because they plan the routes.
7. **Rows trust the writer's clock**, within `CLOCK_LEEWAY_SECS`. An admin
   with a clock far ahead writes rows that win conflicts until then; one far
   behind loses them. That is the same exposure as today's `revoked_at`.

## 6. Persisted state and the protocol

This ships inside protocol 4, which is already a break, so the machines of a
network move together. No code reads the old files.

| State | After the update |
|---|---|
| Own network id, `pk:` key, LAN service name | Kept: same key, same `NetworkId` (unless it was transferred) |
| `pom.json` / `pom.db` network settings | Kept; the first start signs card `seq 1` from them |
| The own chain file and its `.replay`, `.vouches`, `.revocations` ledgers | Ignored and removed at startup |
| The principal's admission list (`pom.db`) | Moved into the network's shared database at first start, signed by the principal. This is a move within one machine's own state, not a read of an old format. |
| A secondary's roster mirror (`local_settings`) | Dropped; the secondary is promoted again and syncs |
| Secondary admins | Lost: the principal promotes them again (roster `seq 1`) |
| Remote memberships (`memberships.remote`) | Kept in `pom.json`, but their `membership_trust_path` files are ignored, so each must be re-joined from Networks. The admission list on the other side still has them, so a re-join is approved like the first one. |
| Imported networks (`custom_networks`) | Dropped; import a fresh card |
| A network that was transferred | Its id changes (it was the anchor's); its members re-join |

Re-joining remote memberships is the costliest line. A one-time reader that
takes `primary.pubkey` from each old membership file would have kept them
working, at about 30 lines. The operator chose re-joining. The release notes
must say every membership is re-joined and every secondary admin promoted
again.

Note: `network::NETWORK_PROTOCOL` stays 4. A protocol-4 build from before this
change never shipped.

## 7. Phases

1. **Authority core.** Add `network_authority.rs` with `NetworkKey`,
   `AdminRoster`, `NetworkCard`, signing and verification, and the replay
   ledger moved over; switch envelopes, receipts, statements and passes to
   `net = NetworkId`.
   - Tests: a stranger's roster or card is refused; an older `seq` is
     refused; an envelope from a newer admin triggers the roster fetch and
     then passes.
2. **The admins' shared database (4.6).** The file, the tables, the signed
   rows with their write rules, conflicts, the push and the digest keeper;
   the principal's admission list moved in.
   - Tests: a secondary's settings row is refused; the newer of a ban and an
     approval wins; two admins converge after a partition; a demoted admin's
     bans survive because the principal re-signs them.
3. **Flows and the member check (4.2, 4.5).** First run, settings save,
   promote and demote, the admission grant, the feed frames
   (`card`, `admins`, `you`, `member_dropped`, `removed`), the member-status
   question and cache; delete transfer, resignation, anchoring, the chain
   keeper, the vouches, the member revocations and the trust routes. Route
   tests on `gateway::testkit`:
   - join with a grant whose card key differs from the asked key: refused;
   - promote, then demote, seen by a member through the feed;
   - a secondary keeps admitting and banning with the principal offline;
   - a ban drops the banned worker's connection on the worker that asked.
4. **Directory, LAN, export and import.** The card in `PublicNetworkView`, the
   record's check, the LAN answer, `GET /api/ui/network/card` and the import.
   - Test: rename, export, import, and the name shown is the new one.
5. **Frontend and docs.**
   - Frontend: remove the offer and resign UI, show the roster's admins on
     the administration screen as today, and switch the export button to the
     card. Then `npx tsc -b`, vitest and `npm run build`.
   - Docs: every file in 4.3, plus the protocol 4 release notes (section 6
     table).
6. **Machine backup and restore (4.4).**
   - Backend: the sealed format, the two routes and their guards.
   - Tests:
     - a backup round-trips the key and the state;
     - a wrong passphrase is refused;
     - restore is refused once `pom.json` exists, and refused off loopback;
     - the restored card's `seq` is higher.
   - Frontend: the My Machine card, the wizard's restore step, and the
     "changed since the last backup" dot.
   - Guides: `docs/guides/screens/my-machine*.md`, the first run guide and
     `concepts/`.

## 8. Out of scope

- Detecting two running copies of one machine key.
- Backing up models, API keys, provider secrets, conversations or remote
  memberships.
- Several principals or threshold signatures.
- Syncing deployment records, audit or chat through the admins' shared
  database: they keep their own paths.
- Hiding the principal's key from public listings: the `pk:` key is how a
  network is reached.
