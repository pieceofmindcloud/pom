/**
 * The row of network buttons over a screen that can show another network
 * this machine joined: the own network first, then the memberships offered,
 * each with the role this machine holds there. The choice lives in
 * `?network=` and the screen below reads it through `NetworkScopeProvider`
 * (`lib/networkScope.tsx`). The Dashboard offers every membership; the
 * deploy screens offer only the networks this machine administers
 * (`useAdministeredNetwork`).
 */
import clsx from "clsx";
import type { ReactNode } from "react";
import { useSearchParams } from "react-router-dom";
import { useI18n } from "../i18n/provider";
import { useMemberships, type RemoteMembershipView } from "../lib/queries";
import { membershipRole } from "./MembershipsPanel";

export function NetworkPicker({
  memberships,
  value,
  onPick,
  note,
  testId,
}: {
  memberships: RemoteMembershipView[];
  /** The network shown, `null` for the own one. */
  value: string | null;
  onPick: (network: string | null) => void;
  note?: ReactNode;
  testId: string;
}) {
  const { t } = useI18n();
  const own = useMemberships().data?.own;
  const entries = [
    { id: "", label: own?.name || t("dashboard.ownNetwork"), role: null as string | null },
    ...memberships.map((m) => ({ id: m.network_id, label: m.label || m.name, role: membershipRole(m) })),
  ];
  return (
    <div data-testid={testId} className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line bg-surface/80 px-3 py-1.5 text-xs text-muted">
      <span className="eyebrow">{t("dashboard.networkPicker")}</span>
      <div role="group" aria-label={t("dashboard.networkPicker")} className="flex flex-wrap gap-1">
        {entries.map((entry) => {
          const on = (value ?? "") === entry.id;
          return (
            <button
              key={entry.id || "own"}
              type="button"
              aria-pressed={on}
              data-testid={`${testId}-${entry.id || "own"}`}
              onClick={() => onPick(entry.id || null)}
              className={clsx(
                "rounded-md border px-2.5 py-1 text-[0.72rem] font-medium transition-colors",
                on ? "border-iris/60 bg-iris/15 text-fg" : "border-line bg-raised/60 text-muted hover:border-iris/40 hover:text-fg",
              )}
            >
              {entry.label}
              {entry.role && <span className="ml-1.5 text-faint">{t(`memberships.role.${entry.role}`)}</span>}
            </button>
          );
        })}
      </div>
      {note}
    </div>
  );
}

/**
 * The network a deploy screen works on: `?network=` when it names a network
 * this machine administers, else - while this machine serves a network it
 * administers - that one, since its own network deploys nothing then; else
 * the own network (`null`).
 */
export function useAdministeredNetwork(): {
  network: string | null;
  administered: RemoteMembershipView[];
  pick: (network: string | null) => void;
} {
  const [params, setParams] = useSearchParams();
  const remote = useMemberships().data?.remote ?? [];
  const administered = remote.filter((m) => m.role === "admin");
  const asked = params.get("network");
  const serving = administered.find((m) => m.serving);
  const network =
    asked !== null
      ? administered.some((m) => m.network_id === asked) ? asked : null
      : serving?.network_id ?? null;
  const pick = (next: string | null) => {
    const copy = new URLSearchParams(params);
    // The own network is named explicitly ("") only where a served network
    // would otherwise take the screen back.
    if (next) copy.set("network", next);
    else if (serving) copy.set("network", "");
    else copy.delete("network");
    setParams(copy, { replace: true });
  };
  return { network, administered, pick };
}
