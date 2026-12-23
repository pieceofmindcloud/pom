/**
 * The line under a settings screen's header that says what the screen
 * governs, now that a machine can be in several networks:
 * - `own`: the own network, named, with a pointer to the joined networks'
 *   pages when there are any (`/config/networks`);
 * - `machine`: this machine in every network it is in, said only when it is
 *   in more than one (with the own network alone there is nothing to tell
 *   apart).
 * A joined network's own page (`routes/JoinedNetwork.tsx`) says it itself.
 */
import { Laptop, Network } from "lucide-react";
import { Link } from "react-router-dom";
import { useI18n } from "../i18n/provider";
import { useMemberships } from "../lib/queries";

export function SettingsScope({ kind }: { kind: "own" | "machine" }) {
  const { t } = useI18n();
  const memberships = useMemberships();
  const data = memberships.data;
  // Drawn on many screens: an answer of another shape draws nothing.
  if (!data?.own || !Array.isArray(data.remote)) return null;
  const joined = data.remote.length;
  if (kind === "machine") {
    if (joined === 0) return null;
    return (
      <p data-testid="settings-scope" data-scope="machine" className="-mt-2 mb-4 flex items-center gap-1.5 text-xs text-muted">
        <Laptop className="h-3.5 w-3.5 shrink-0 text-faint" aria-hidden="true" />
        {t("scope.machine")}
      </p>
    );
  }
  const name = data.own.name || t("memberships.ownNetwork");
  return (
    <p data-testid="settings-scope" data-scope="own" className="-mt-2 mb-4 flex flex-wrap items-center gap-1.5 text-xs text-muted">
      <Network className="h-3.5 w-3.5 shrink-0 text-faint" aria-hidden="true" />
      <span>{t("scope.ownNetwork", { name })}</span>
      {joined > 0 && (
        <span>
          {t("scope.ownNetworkJoined")}{" "}
          <Link to="/config/networks" className="text-iris hover:underline">{t("nav.joinedNetworks")}</Link>
        </span>
      )}
    </p>
  );
}
