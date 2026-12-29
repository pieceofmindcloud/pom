/**
 * The networks this machine joined besides its own (plan task 6.5), in two
 * pieces:
 * - `MembershipsPanel`: the list on the Joined networks screen
 *   (`/config/networks`), one row per network with its role, state and
 *   credit, each opening that network's page, and the credit total;
 * - `MembershipSettings`: on that network's page (`routes/JoinedNetwork.tsx`),
 *   what it may use on this machine - the disk limit for the models it brings
 *   (worker and validators) and, for the one network this machine works for,
 *   the delegation of its management - with the credit held there. Saved
 *   through `PUT /api/ui/memberships/{id}`, applied by the node at once, with
 *   the settings screens' `SaveBar`. Earnings as a worker are not recorded on
 *   this machine yet: shown as unknown, never as zero.
 */
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { ChevronRight } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import { useI18n } from "../i18n/provider";
import { STATUS_TONE } from "./VerificationPanel";
import { api } from "../lib/api";
import { keys, useMemberships, type RemoteMembershipView } from "../lib/queries";
import { useToast } from "../lib/toast";
import { Badge, Panel, PanelHeader, SaveBar } from "./ui";

const GIB = 1024 ** 3;

/** Micro-units of credit as a short amount. */
export function credit(micro: number): string {
  return (micro / 1_000_000).toFixed(2);
}

/** A quota field's text (GiB, empty for no limit) as bytes. */
export function quotaBytes(text: string): number | undefined {
  const value = Number(text.trim().replace(",", "."));
  return text.trim() === "" || !Number.isFinite(value) || value <= 0 ? undefined : Math.round(value * GIB);
}

function gib(bytes?: number): string {
  return bytes == null ? "" : String(Math.round((bytes / GIB) * 10) / 10);
}

/**
 * The role a membership's row and page name (`memberships.role.<this>`): a
 * validator is a worker that serves no slice, and an admin of a network this
 * machine joined is always a secondary one - that network's principal is its
 * own node.
 */
export function membershipRole(membership: Pick<RemoteMembershipView, "role" | "validator">): string {
  if (membership.role === "admin") return "secondaryAdmin";
  return membership.validator ? "validator" : membership.role;
}

function CreditFacts({ membership }: { membership: RemoteMembershipView }) {
  const { t } = useI18n();
  const balance = membership.credit.balance_micro;
  return (
    <dl className="grid grid-cols-3 gap-2 text-xs">
      <div><dt className="text-muted">{t("myMachine.creditBalance")}</dt><dd className="text-fg">{balance == null ? "-" : credit(balance)}</dd></div>
      <div><dt className="text-muted">{t("myMachine.creditSpent")}</dt><dd className="text-fg">{credit(membership.credit.spent_micro)}</dd></div>
      <div><dt className="text-muted">{t("myMachine.earnings")}</dt><dd className="text-fg">{membership.earnings_micro == null ? t("myMachine.earningsUnknown") : credit(membership.earnings_micro)}</dd></div>
    </dl>
  );
}

/** What a joined network may use on this machine, edited on its own page. */
export function MembershipSettings({ membership }: { membership: RemoteMembershipView }) {
  const { t } = useI18n();
  const toast = useToast();
  const queryClient = useQueryClient();
  const [disk, setDisk] = useState(gib(membership.quotas.disk_bytes));
  const [delegated, setDelegated] = useState(membership.delegated);
  const [saving, setSaving] = useState(false);
  const reset = () => {
    setDisk(gib(membership.quotas.disk_bytes));
    setDelegated(membership.delegated);
  };
  useEffect(reset, [membership.quotas.disk_bytes, membership.delegated]); // eslint-disable-line react-hooks/exhaustive-deps
  // Disk limits apply to whatever brings models here (the worker and
  // validators); delegation only to the one network this machine works for.
  // A secondary admin there keeps the disk limit; delegation is a worker's.
  const worker = membership.role === "worker" || membership.role === "admin";
  const delegable = membership.serving && membership.role === "worker";
  const changed =
    quotaBytes(disk) !== membership.quotas.disk_bytes ||
    delegated !== membership.delegated;

  const save = async () => {
    setSaving(true);
    try {
      await api.put(`/api/ui/memberships/${encodeURIComponent(membership.network_id)}`, {
        quotas: { disk_bytes: quotaBytes(disk) },
        delegated,
      });
      await queryClient.invalidateQueries({ queryKey: keys.memberships });
      toast.success(t("myMachine.membershipSaved", { name: membership.label }));
    } catch (error) {
      toast.fromError(t("myMachine.membershipSaveFailed"), error);
    } finally {
      setSaving(false);
    }
  };

  return (
    <Panel data-testid={`membership-${membership.network_id}`}>
      <PanelHeader title={t("joined.machineTitle")} subtitle={t("joined.machineSubtitle")} />
      <div className="grid gap-4 px-5 py-4">
        {worker && (
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="grid gap-1 text-xs text-muted">
              {t("myMachine.quotaDisk")}
              <input data-testid={`quota-disk-${membership.network_id}`} inputMode="decimal" value={disk} placeholder={t("myMachine.quotaNone")} onChange={(e) => setDisk(e.target.value)} className="h-8 rounded-md border border-line bg-raised px-2 text-sm text-fg" />
            </label>
            {delegable && <label className="flex items-center gap-2 text-xs text-fg sm:col-span-2">
              <input type="checkbox" data-testid={`delegated-${membership.network_id}`} checked={delegated} onChange={(e) => setDelegated(e.target.checked)} />
              {t("myMachine.membershipDelegated")}
            </label>}
          </div>
        )}
        <CreditFacts membership={membership} />
      </div>
      <SaveBar dirty={worker && changed} saving={saving} saveLabel={t("myMachine.membershipSave")} onSave={() => void save()} onDiscard={reset} />
    </Panel>
  );
}

/** The verification statuses worth naming on the list: a check ran. */
const SHOWN_STATUS = new Set(["verified", "suspicious", "failing"]);

export function MembershipsPanel() {
  const { t } = useI18n();
  const memberships = useMemberships();
  const remote = memberships.data?.remote ?? [];
  if (remote.length === 0) return null;
  const spent = remote.reduce((sum, m) => sum + m.credit.spent_micro, 0);
  const balance = remote.reduce((sum, m) => sum + (m.credit.balance_micro ?? 0), 0);
  return (
    <Panel data-testid="memberships-panel">
      <PanelHeader
        title={t("myMachine.membershipsTitle")}
        subtitle={t(memberships.data?.worker_network_id ? "myMachine.membershipsSubtitleWorking" : "myMachine.membershipsSubtitle")}
      />
      <ul>
        {remote.map((m) => (
          <li key={m.network_id} className="border-t border-line first:border-t-0">
            <Link
              to={`/config/networks/${encodeURIComponent(m.network_id)}`}
              data-testid={`membership-link-${m.network_id}`}
              className="grid gap-2 px-5 py-4 transition-colors hover:bg-fg/5"
            >
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <p className="flex items-center gap-2 text-sm font-semibold text-fg">
                  {m.label}
                  {m.verification_status && SHOWN_STATUS.has(m.verification_status) && (
                    <Badge tone={STATUS_TONE[m.verification_status]} data-testid={`membership-verification-${m.network_id}`}>
                      {t(`verification.status.${m.verification_status}`)}
                    </Badge>
                  )}
                </p>
                <p className="flex items-center gap-1 text-xs text-muted">
                  {t(`memberships.role.${membershipRole(m)}`)}{m.serving ? ` · ${t("memberships.serving")}` : ""} · {t(`memberships.state.${m.state}`)}
                  <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
                </p>
              </div>
              <CreditFacts membership={m} />
            </Link>
          </li>
        ))}
      </ul>
      <p data-testid="memberships-total" className="border-t border-line px-5 py-3 text-xs text-muted">
        {t("myMachine.creditTotal", { balance: credit(balance), spent: credit(spent) })}
      </p>
    </Panel>
  );
}
