/**
 * The tab row over the deploy screens, like the other screens' tabs: Deploy
 * (`/deploy`, the Deploy Studio) and History (`/deployments`). A demonstration
 * visitor gets both, read-only: History hides redeploy, default and undeploy.
 * A machine that administers a network it joined gets a network picker
 * under the tabs (`NetworkPicker`): both screens then work on that network.
 */
import { History, Rocket } from "lucide-react";
import type { ReactNode } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useI18n } from "../i18n/provider";
import { NetworkScopeProvider } from "../lib/networkScope";
import { useMemberships } from "../lib/queries";
import { NetworkPicker, useAdministeredNetwork } from "./NetworkPicker";
import { Tabs } from "./ui";

type Tab = "/deploy" | "/deployments";

export function DeployTabs({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const { pathname, search } = useLocation();
  const navigate = useNavigate();
  // A machine serves one network (single-network workers spec): while it
  // works for another, its own network deploys nothing here.
  const memberships = useMemberships();
  const working = memberships.data?.remote.find((m) => m.serving);
  // A network this machine administers (a secondary admin of a network it
  // joined) is deployed from here too: the picker chooses it and every call
  // below carries its header (`lib/networkScope.tsx`).
  const { network, administered, pick } = useAdministeredNetwork();
  if (working && pathname === "/deploy" && network === null) {
    children = (
      <div data-testid="deploy-serving-elsewhere" className="flex h-full items-center justify-center p-8">
        <div className="max-w-md text-center">
          <p className="font-display text-lg font-semibold text-fg">{t("deploy.servingElsewhereTitle", { name: working.label })}</p>
          <p className="mt-2 text-sm leading-relaxed text-muted">{t("deploy.servingElsewhereDetail", { name: working.label })}</p>
        </div>
      </div>
    );
  }
  const value: Tab = pathname === "/deployments" ? "/deployments" : "/deploy";
  return (
    <div className="flex h-full min-h-0 flex-col">
      <Tabs<Tab>
        label={t("nav.deployments")}
        value={value}
        onChange={(next) => navigate(next === "/deploy" && pathname === "/deploy" ? `/deploy${search}` : `${next}${keepNetwork(search)}`)}
        items={[
          { value: "/deploy", label: t("nav.deployments"), icon: <Rocket className="h-3.5 w-3.5" /> },
          { value: "/deployments", label: t("nav.history"), icon: <History className="h-3.5 w-3.5" /> },
        ]}
        className="shrink-0"
      />
      {administered.length > 0 && (
        <NetworkPicker testId="deploy-network-picker" memberships={administered} value={network} onPick={pick} />
      )}
      <div className="min-h-0 flex-1">
        <NetworkScopeProvider network={network}>
          {/* A new network starts the screen over: nothing of the other one's survey stays. */}
          <div key={network ?? "own"} className="h-full min-h-0">{children}</div>
        </NetworkScopeProvider>
      </div>
    </div>
  );
}

/** The `?network=` of the address, alone, so switching tabs keeps the network. */
function keepNetwork(search: string): string {
  const network = new URLSearchParams(search).get("network");
  return network === null ? "" : `?${new URLSearchParams({ network })}`;
}
