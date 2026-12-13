/**
 * My Machine's networks panel (plan task 6.5): for each network this machine
 * joined, the disk limit for the models it brings (worker and validators),
 * the delegation of this machine's management to the one network it works
 * for, and the credit it holds there, with a total. Saved through `PUT /api/ui/memberships/{id}`, applied by the node at
 * once. Earnings as a worker are not recorded on this machine yet: shown as
 * unknown, never as zero.
 */
import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useI18n } from "../i18n/provider";
import { api } from "../lib/api";
import { keys, useMemberships, type RemoteMembershipView } from "../lib/queries";
import { useToast } from "../lib/toast";
import { Button, Panel, PanelHeader } from "./ui";
import { NetworkJournalDialog } from "./NetworkJournal";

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

function MembershipRow({ membership }: { membership: RemoteMembershipView }) {
  const { t } = useI18n();
  const toast = useToast();
  const queryClient = useQueryClient();
  const [disk, setDisk] = useState(gib(membership.quotas.disk_bytes));
  const [delegated, setDelegated] = useState(membership.delegated);
  const [saving, setSaving] = useState(false);
  const [timeline, setTimeline] = useState(false);
  useEffect(() => {
    setDisk(gib(membership.quotas.disk_bytes));
    setDelegated(membership.delegated);
  }, [membership.quotas.disk_bytes, membership.delegated]);
  // Disk limits apply to whatever brings models here (the worker and
  // validators); delegation only to the one network this machine works for.
  const worker = membership.role === "worker";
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

  const balance = membership.credit.balance_micro;
  return (
    <li data-testid={`membership-${membership.network_id}`} className="grid gap-3 border-t border-line px-5 py-4 first:border-t-0">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <p className="text-sm font-semibold text-fg">{membership.label}</p>
        <div className="flex items-center gap-2">
          <p className="text-xs text-muted">{t(`memberships.role.${membership.validator ? "validator" : membership.role}`)}{membership.serving ? ` · ${t("memberships.serving")}` : ""} · {t(`memberships.state.${membership.state}`)}</p>
          <Button size="sm" variant="ghost" data-testid={`membership-timeline-${membership.network_id}`} onClick={() => setTimeline(true)}>{t("networkJournal.open")}</Button>
        </div>
      </div>
      {timeline && <NetworkJournalDialog networkId={membership.network_id} name={membership.label} onClose={() => setTimeline(false)} />}
      {worker && (
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="grid gap-1 text-xs text-muted">
            {t("myMachine.quotaDisk")}
            <input data-testid={`quota-disk-${membership.network_id}`} inputMode="decimal" value={disk} placeholder={t("myMachine.quotaNone")} onChange={(e) => setDisk(e.target.value)} className="h-8 rounded-md border border-line bg-raised px-2 text-sm text-fg" />
          </label>
          {membership.serving && <label className="flex items-center gap-2 text-xs text-fg sm:col-span-2">
            <input type="checkbox" data-testid={`delegated-${membership.network_id}`} checked={delegated} onChange={(e) => setDelegated(e.target.checked)} />
            {t("myMachine.membershipDelegated")}
          </label>}
        </div>
      )}
      <dl className="grid grid-cols-3 gap-2 text-xs">
        <div><dt className="text-muted">{t("myMachine.creditBalance")}</dt><dd className="text-fg">{balance == null ? "-" : credit(balance)}</dd></div>
        <div><dt className="text-muted">{t("myMachine.creditSpent")}</dt><dd className="text-fg">{credit(membership.credit.spent_micro)}</dd></div>
        <div><dt className="text-muted">{t("myMachine.earnings")}</dt><dd className="text-fg">{membership.earnings_micro == null ? t("myMachine.earningsUnknown") : credit(membership.earnings_micro)}</dd></div>
      </dl>
      {worker && (
        <div>
          <Button size="sm" variant="primary" disabled={!changed} loading={saving} data-testid={`membership-save-${membership.network_id}`} onClick={() => void save()}>
            {t("myMachine.membershipSave")}
          </Button>
        </div>
      )}
    </li>
  );
}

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
        {remote.map((m) => <MembershipRow key={m.network_id} membership={m} />)}
      </ul>
      <p data-testid="memberships-total" className="border-t border-line px-5 py-3 text-xs text-muted">
        {t("myMachine.creditTotal", { balance: credit(balance), spent: credit(spent) })}
      </p>
    </Panel>
  );
}
