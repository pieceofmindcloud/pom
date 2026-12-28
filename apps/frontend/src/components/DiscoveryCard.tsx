/**
 * How a machine is found and finds others (`GET /api/ui/discovery`), on My
 * Machine: its pkarr record and the pkarr relays it falls back on, the iroh
 * relays its endpoint holds and how it reaches each peer, and the public
 * directory hosts it syncs with or serves. Each part says what it does now
 * and when it last worked or failed, naming the host or relay. An admin picks
 * another machine of the network; the node forwards the read, signed. The
 * events behind it are the Logs screen's Discovery source.
 */
import { Link } from "react-router-dom";
import { Compass } from "lucide-react";
import { useState } from "react";
import type { ReactNode } from "react";
import { Badge, Footnote, KeyValue, Mono, Panel, PanelHeader, Select } from "./ui";
import { useCluster, useDiscovery, useNode } from "../lib/queries";
import { useProfile } from "../lib/profile";
import { nodeLabel } from "../lib/peerName";
import { since } from "../lib/format";
import { DISCOVERY_SOURCE, sourceRoute } from "../lib/logsHub";
import type { DiscoveryOutcome, DiscoveryView } from "../lib/types";
import { useI18n } from "../i18n/provider";

type T = (key: string, values?: Record<string, string | number>) => string;

const ago = (ms: number | null | undefined) => (ms ? since(new Date(ms).toISOString()) : null);

/** One outcome as a short line: failing since, or last worked. */
export function outcomeText(outcome: DiscoveryOutcome, t: T): { text: string; failing: boolean } {
  if (outcome.failing_since_ms) {
    return {
      text: t("discovery.failingSince", { when: ago(outcome.failing_since_ms) ?? "", error: outcome.last_error ?? "" }),
      failing: true,
    };
  }
  if (outcome.last_ok_ms) return { text: t("discovery.workedAt", { when: ago(outcome.last_ok_ms) ?? "" }), failing: false };
  return { text: t("discovery.notYet"), failing: false };
}

function Outcome({ outcome, t, testId }: { outcome: DiscoveryOutcome; t: T; testId?: string }) {
  const { text, failing } = outcomeText(outcome, t);
  return <span data-testid={testId} data-failing={failing} className={failing ? "text-amber" : undefined}>{text}</span>;
}

function Section({ title, children, testId }: { title: string; children: ReactNode; testId: string }) {
  return (
    <section data-testid={testId} className="space-y-2">
      <h3 className="eyebrow">{title}</h3>
      {children}
    </section>
  );
}

function List({ children }: { children: ReactNode }) {
  return <ul className="divide-y divide-line rounded-md border border-line text-xs">{children}</ul>;
}

function Row({ name, children }: { name: ReactNode; children: ReactNode }) {
  return (
    <li className="grid grid-cols-1 gap-0.5 px-3 py-2 sm:grid-cols-[minmax(0,1fr)_auto] sm:gap-3">
      <span className="min-w-0 break-path font-mono text-fg">{name}</span>
      <span className="text-muted sm:text-right">{children}</span>
    </li>
  );
}

function PkarrPart({ view, t }: { view: DiscoveryView; t: T }) {
  const pkarr = view.pkarr;
  if (!pkarr.enabled || view.direct_only || view.detached) {
    const reason = view.direct_only ? t("discovery.offDirectOnly") : view.detached ? t("discovery.offDetached") : t("discovery.pkarrOff");
    return <Section title="pkarr" testId="discovery-pkarr"><p className="text-xs text-muted">{reason}</p></Section>;
  }
  const via = pkarr.published_via === "dht" ? t("discovery.viaDht") : pkarr.published_via;
  return (
    <Section title="pkarr" testId="discovery-pkarr">
      {pkarr.key && <KeyValue label={t("discovery.key")}><Mono className="break-path">{pkarr.key}</Mono></KeyValue>}
      <KeyValue label={t("discovery.record")}>
        <Outcome outcome={pkarr.publish} t={t} testId="discovery-publish" />
        {via && !pkarr.publish.failing_since_ms && <span className="text-muted"> · {t("discovery.through", { via })}</span>}
      </KeyValue>
      {pkarr.record?.a && pkarr.record.a.length > 0 && (
        <KeyValue label={t("discovery.addresses")}><Mono className="break-path">{pkarr.record.a.join(", ")}</Mono></KeyValue>
      )}
      <KeyValue label={t("discovery.dht")}>
        {pkarr.dht_reachable === false
          ? <span className="text-amber">{t("discovery.dhtUnreachable")}</span>
          : pkarr.dht_reachable ? t("discovery.dhtReachable") : t("discovery.notYet")}
      </KeyValue>
      {pkarr.relays.length > 0 && (
        <List>
          {pkarr.relays.map((relay) => (
            <Row key={relay.url} name={relay.url}>
              <Badge tone="neutral">{t(`discovery.source.${relay.source}`)}</Badge>{" "}
              <Outcome outcome={relay} t={t} />
            </Row>
          ))}
        </List>
      )}
      {pkarr.lookups.length > 0 && (
        <details>
          <summary className="cursor-pointer text-xs text-muted">{t("discovery.lookups", { count: pkarr.lookups.length })}</summary>
          <List>
            {pkarr.lookups.slice(0, 10).map((lookup) => (
              <Row key={`${lookup.at_ms}-${lookup.key}`} name={lookup.key}>
                <span className={lookup.found ? undefined : "text-amber"}>
                  {lookup.found ? t("discovery.found") : t("discovery.notFound")}
                </span>{" "}
                · {lookup.via === "dht" ? t("discovery.viaDht") : lookup.via} · {lookup.ms} ms · {ago(lookup.at_ms)}
              </Row>
            ))}
          </List>
        </details>
      )}
    </Section>
  );
}

function RelayPart({ view, t }: { view: DiscoveryView; t: T }) {
  const relay = view.relay;
  const missing = relay.expected && relay.connected.length === 0;
  const routes = ["http", "p2p_direct", "relayed", "none"]
    .filter((kind) => relay.routes[kind])
    .map((kind) => t(`discovery.route.${kind}`, { count: relay.routes[kind] }));
  return (
    <Section title={t("discovery.relays")} testId="discovery-relay">
      <KeyValue label={t("discovery.connectedTo")}>
        {relay.connected.length > 0
          ? <Mono className="break-path">{relay.connected.join(", ")}</Mono>
          : <span className={missing ? "text-amber" : undefined} data-testid="discovery-no-relay">
              {missing ? t("discovery.noRelaySince", { when: ago(relay.no_relay_since_ms) ?? "" }) : t("discovery.noRelayNeeded")}
            </span>}
      </KeyValue>
      <KeyValue label={t("discovery.nat")}>{t(`network.traversalNat.${relay.nat}`)}</KeyValue>
      {routes.length > 0 && <KeyValue label={t("discovery.peers")}>{routes.join(" · ")}</KeyValue>}
      {relay.relayed_peers.length > 0 && (
        <KeyValue label={t("discovery.relayedPeers")}>
          <span className="text-amber">{relay.relayed_peers.map((peer) => peer.hostname || peer.node_id.slice(0, 8)).join(", ")}</span>
        </KeyValue>
      )}
      <KeyValue label={t("discovery.holePunches")}>{relay.hole_punch_ok}</KeyValue>
      <KeyValue label={t("discovery.relayServer")}>
        {relay.server.serving
          ? t(relay.server.everyone ? "discovery.serverEveryone" : "discovery.serverNetwork")
          : t("discovery.serverOff")}
        {relay.server.url && <Mono className="ml-1 break-path">{relay.server.url}</Mono>}
      </KeyValue>
    </Section>
  );
}

function DirectoryPart({ view, t }: { view: DiscoveryView; t: T }) {
  const directory = view.directory;
  const hosts = Object.entries(directory.hosts);
  const served = directory.served;
  return (
    <Section title={t("discovery.directory")} testId="discovery-directory">
      <KeyValue label={t("discovery.hosting")}>{directory.hosting ? t("discovery.hostingYes") : t("discovery.hostingNo")}</KeyValue>
      <KeyValue label={t("discovery.hostsKnown")}>{directory.hosts_known}</KeyValue>
      {directory.no_host_since_ms && (
        <Footnote icon={<Compass className="h-3.5 w-3.5" />} className="text-amber">{t("discovery.noHostSince", { when: ago(directory.no_host_since_ms) ?? "" })}</Footnote>
      )}
      {directory.last_push_ms && (
        <KeyValue label={t("discovery.lastPush")}>
          {t("discovery.pushedTo", { count: directory.last_push_hosts.length, when: ago(directory.last_push_ms) ?? "" })}
        </KeyValue>
      )}
      {hosts.length > 0 && (
        <List>
          {hosts.map(([id, host]) => (
            <Row key={id} name={<>{id}{host.address && <span className="text-muted"> · {host.address}</span>}</>}>
              {t("discovery.sync")} <Outcome outcome={host.sync} t={t} />
              {(host.push.last_ok_ms || host.push.last_error_ms) && <> · {t("discovery.push")} <Outcome outcome={host.push} t={t} /></>}
            </Row>
          ))}
        </List>
      )}
      {directory.hosting && (
        <KeyValue label={t("discovery.served")}>
          <span data-testid="discovery-served">
            {t("discovery.servedRecords", { taken: served.records.taken, refused: served.records.refused + served.records.rate_limited + served.records.full })}
            {" · "}
            {t("discovery.servedPkarr", { puts: served.pkarr_relay.puts, gets: served.pkarr_relay.gets, refused: served.pkarr_relay.refused + served.pkarr_relay.rate_limited })}
          </span>
        </KeyValue>
      )}
    </Section>
  );
}

export function DiscoveryCard() {
  const { t } = useI18n();
  const { profile } = useProfile();
  const node = useNode();
  const admin = profile === "admin";
  const cluster = useCluster();
  const selfId = node.data?.node_id;
  const [picked, setPicked] = useState<string | undefined>(undefined);
  const machines = admin ? (cluster.data?.peers ?? []).map((peer) => ({ nodeId: peer.node_id, name: nodeLabel(peer.node_id, peer.node?.hostname, 8) })) : [];
  const remote = picked && picked !== selfId ? picked : undefined;
  const allowed = profile === "admin" || profile === "worker";
  const discovery = useDiscovery(remote, allowed);
  if (!allowed) return null;
  const view = discovery.data;
  return (
    <Panel data-testid="discovery-card">
      <PanelHeader
        title={t("discovery.title")}
        subtitle={t("discovery.subtitle")}
        actions={machines.length > 1 ? (
          <label className="min-w-[10rem] max-w-[16rem]">
            <span className="sr-only">{t("logs.machine")}</span>
            <Select compact aria-label={t("logs.machine")} value={picked ?? selfId ?? ""} onChange={(event) => setPicked(event.target.value)}>
              {machines.map((machine) => (
                <option key={machine.nodeId} value={machine.nodeId}>
                  {machine.name}{machine.nodeId === selfId ? ` (${t("logs.thisMachine")})` : ""}
                </option>
              ))}
            </Select>
          </label>
        ) : undefined}
      />
      <div className="space-y-5 px-5 py-4">
        {discovery.isError && <p className="text-xs text-rose">{String((discovery.error as Error)?.message ?? discovery.error)}</p>}
        {!view && !discovery.isError && <p className="text-xs text-muted">{t("discovery.loading")}</p>}
        {view && (
          <>
            <PkarrPart view={view} t={t} />
            <RelayPart view={view} t={t} />
            <DirectoryPart view={view} t={t} />
          </>
        )}
        <Footnote icon={<Compass className="h-3.5 w-3.5" />}>
          {t("discovery.logHint")}{" "}
          <Link className="text-iris hover:underline" to={`${sourceRoute(DISCOVERY_SOURCE)}${remote ? `?node=${encodeURIComponent(remote)}` : ""}`}>
            {t("discovery.openLog")}
          </Link>
        </Footnote>
      </div>
    </Panel>
  );
}
