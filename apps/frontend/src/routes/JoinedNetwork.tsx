/**
 * The networks this machine joined besides its own:
 * - `JoinedNetworks` (`/config/networks`): the list, one row per network
 *   opening its page, with the credit total (`MembershipsPanel`);
 * - `JoinedNetwork` (`/config/networks/:networkId`): one network as its
 *   principal published it (name, description, rules, channels, listing,
 *   admission, connections, location), what its admins' rules give this
 *   machine's role there (the deployments list, using the models, metering,
 *   payments), this machine's link to it, what it may use here
 *   (`MembershipSettings`) and its timeline. Read-only except for that last
 *   editor: the network's settings are its principal's.
 * Both read `useMemberships`; the page adds `useJoinedNetwork`, the settings
 * the principal pushed over the membership feed.
 */
import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import { ArrowLeft, Check, History, LayoutDashboard, Minus, Network, Rocket } from "lucide-react";
import { ADMISSION_LABELS, CONNECTIONS_LABELS, LISTING_LABELS } from "../components/NetworkQuickSetup";
import { MembershipSettings, MembershipsPanel, membershipRole } from "../components/MembershipsPanel";
import { NetworkJournalDialog } from "../components/NetworkJournal";
import { Markdown } from "../components/Markdown";
import { VerificationPanel } from "../components/VerificationPanel";
import { Button, Empty, ErrorState, KeyValue, PageHeader, Panel, PanelHeader, Skeleton } from "../components/ui";
import { useI18n } from "../i18n/provider";
import { useJoinedNetwork, useMemberships } from "../lib/queries";

export function JoinedNetworks() {
  const { t } = useI18n();
  const memberships = useMemberships();
  const remote = memberships.data?.remote ?? [];
  return (
    <div className="mx-auto max-w-4xl">
      <PageHeader title={t("nav.joinedNetworks")} subtitle={t("joined.listSubtitle")} />
      {memberships.isLoading ? (
        <Skeleton className="h-32" />
      ) : remote.length === 0 ? (
        <Panel>
          <Empty icon={<Network className="h-5 w-5" />} title={t("joined.none")}>
            {t("joined.noneDetail")}{" "}
            <Link to="/public-networks" className="text-iris hover:underline">{t("joined.findNetworks")}</Link>
          </Empty>
        </Panel>
      ) : (
        <MembershipsPanel />
      )}
    </div>
  );
}

/** One of the network's rules for this role, said as yes or no. */
function Grant({ on, children, testId }: { on: boolean; children: string; testId: string }) {
  return (
    <li data-testid={testId} data-on={on} className="flex items-start gap-2 text-sm">
      {on
        ? <Check className="mt-0.5 h-4 w-4 shrink-0 text-lime" aria-hidden="true" />
        : <Minus className="mt-0.5 h-4 w-4 shrink-0 text-faint" aria-hidden="true" />}
      <span className={on ? "text-fg" : "text-muted"}>{children}</span>
    </li>
  );
}

export function JoinedNetwork() {
  const { t } = useI18n();
  const { networkId = "" } = useParams();
  const memberships = useMemberships();
  const info = useJoinedNetwork(networkId);
  const [journal, setJournal] = useState(false);
  const membership = memberships.data?.remote.find((m) => m.network_id === networkId);
  const back = (
    <Link to="/config/networks" className="mb-3 inline-flex items-center gap-1 text-xs text-muted hover:text-fg">
      <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
      {t("nav.joinedNetworks")}
    </Link>
  );

  if (memberships.isLoading) return <div className="mx-auto max-w-4xl">{back}<Skeleton className="h-48" /></div>;
  if (!membership) {
    return (
      <div className="mx-auto max-w-4xl">
        {back}
        <Panel><Empty icon={<Network className="h-5 w-5" />} title={t("joined.notAMember")}>{t("joined.notAMemberDetail")}</Empty></Panel>
      </div>
    );
  }

  const data = info.data;
  const name = data?.name || membership.label;
  const role = membershipRole(membership);
  const visitor = membership.role === "visitor";
  // A secondary admin of that network: it deploys there from this panel.
  const admin = membership.role === "admin";
  const place = [data?.city, data?.country_name].filter(Boolean).join(", ");

  return (
    <div className="mx-auto max-w-4xl space-y-5">
      <div>
        {back}
        <PageHeader
          className="mb-2"
          title={name}
          subtitle={data?.organization || t("joined.subtitle")}
          actions={
            <>
              <Button variant="ghost" size="sm" icon={<History className="h-4 w-4" />} onClick={() => setJournal(true)}>{t("networkJournal.open")}</Button>
              {admin && (
                <Link to={`/deploy?network=${encodeURIComponent(networkId)}`} data-testid="joined-deploy">
                  <Button variant="outline" size="sm" icon={<Rocket className="h-4 w-4" />}>{t("joined.deploy")}</Button>
                </Link>
              )}
              <Link to={`/?network=${encodeURIComponent(networkId)}`} data-testid="joined-dashboard">
                <Button variant="outline" size="sm" icon={<LayoutDashboard className="h-4 w-4" />}>{t("joined.dashboard")}</Button>
              </Link>
            </>
          }
        />
        <p data-testid="settings-scope" data-scope="joined" className="flex items-center gap-1.5 text-xs text-muted">
          <Network className="h-3.5 w-3.5 shrink-0 text-faint" aria-hidden="true" />
          {t("scope.joined", { name })}
        </p>
      </div>

      <Panel>
        <PanelHeader title={t("joined.linkTitle")} />
        <div className="grid gap-x-6 gap-y-2 px-5 py-4 sm:grid-cols-2">
          <KeyValue label={t("joined.role")}>{<span data-testid="joined-role">{t(`memberships.role.${role}`)}{membership.serving ? ` · ${t("memberships.serving")}` : ""}</span>}</KeyValue>
          <KeyValue label={t("joined.state")}>{t(`memberships.state.${membership.state}`)}</KeyValue>
          {membership.peers != null && <KeyValue label={t("joined.peers")}>{t("memberships.peers", { count: membership.peers })}</KeyValue>}
          {membership.loaded && <KeyValue label={t("joined.loaded")}>{membership.loaded}</KeyValue>}
          <KeyValue label={t("joined.since")}>{new Date(membership.joined_at * 1000).toLocaleDateString()}</KeyValue>
        </div>
      </Panel>

      {info.isError ? (
        <ErrorState error={info.error} />
      ) : !data ? (
        <Skeleton className="h-40" />
      ) : (
        <>
          <Panel>
            <PanelHeader title={t("joined.rulesTitle")} subtitle={t("joined.rulesSubtitle")} />
            <ul className="grid gap-2 px-5 py-4">
              {admin && (
                <Grant testId="grant-administers" on>
                  {t("joined.grant.administers")}
                </Grant>
              )}
              <Grant testId="grant-models" on={data.may_use_models}>
                {t(data.may_use_models ? "joined.grant.models" : "joined.grant.noModels")}
              </Grant>
              <Grant testId="grant-deployments" on={data.sees_all_deployments}>
                {t(data.sees_all_deployments ? "joined.grant.allDeployments" : "joined.grant.ownDeployments")}
              </Grant>
              {visitor && (
                <Grant testId="grant-chat" on={data.chat_open_to_visitors}>
                  {t(data.chat_open_to_visitors ? "joined.grant.chat" : "joined.grant.noChat")}
                </Grant>
              )}
              <Grant testId="grant-metering" on={data.metering}>
                {t(data.metering ? "joined.grant.metering" : "joined.grant.noMetering")}
              </Grant>
              <Grant testId="grant-payments" on={data.payments}>
                {t(data.payments ? "joined.grant.payments" : "joined.grant.noPayments")}
              </Grant>
              {visitor && (
                <Grant testId="grant-attestations" on={data.attestations === true}>
                  {t(data.attestations ? "joined.grant.attestations" : "joined.grant.noAttestations")}
                </Grant>
              )}
            </ul>
          </Panel>

          <Panel>
            <PanelHeader title={t("joined.aboutTitle")} subtitle={t("joined.aboutSubtitle")} />
            <div className="grid gap-4 px-5 py-4">
              <div className="grid gap-x-6 gap-y-2 sm:grid-cols-2">
                <KeyValue label={t("joined.listing")}>{t(LISTING_LABELS[data.listing])}</KeyValue>
                <KeyValue label={t("joined.admission")}>{t(ADMISSION_LABELS[data.admission])}</KeyValue>
                <KeyValue label={t("joined.connections")}>{t(CONNECTIONS_LABELS[data.connections])}</KeyValue>
                {place && <KeyValue label={t("joined.location")}>{place}</KeyValue>}
              </div>
              {data.description && <section><h3 className="eyebrow mb-1">{t("joined.description")}</h3><Markdown compact>{data.description}</Markdown></section>}
              {data.rules && <section data-testid="joined-rules"><h3 className="eyebrow mb-1">{t("joined.rules")}</h3><Markdown compact>{data.rules}</Markdown></section>}
              {data.channels && <section><h3 className="eyebrow mb-1">{t("joined.channels")}</h3><Markdown compact>{data.channels}</Markdown></section>}
            </div>
          </Panel>
        </>
      )}

      <VerificationPanel networkId={networkId} visitor={visitor} />
      <MembershipSettings membership={membership} />
      <NetworkJournalDialog networkId={journal ? networkId : null} name={name} onClose={() => setJournal(false)} />
    </div>
  );
}
