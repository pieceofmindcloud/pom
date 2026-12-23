/**
 * Settings -> Providers (`/config/providers`): the API keys of commercial
 * model providers and the fallback model, for this node (or, signed in, for
 * the business pack user). Their models join `/v1/models` as
 * `<model>@<provider>`; requests go from this node only and are never
 * logged (`crates/node/src/providers`, `/api/ui/providers`). A saved key is
 * never shown again, only its last four characters.
 */
import { SettingsScope } from "../components/SettingsScope";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, ErrorState, Input, PageHeader, Panel, Skeleton } from "../components/ui";
import { api } from "../lib/api";
import { useI18n } from "../i18n/provider";

export interface ProviderEntry {
  code: string;
  name: string;
  keys_url: string;
  configured: boolean;
  last4: string | null;
  needs_reentry: boolean;
  updated_at: string | null;
}

export interface ProvidersListing {
  providers: ProviderEntry[];
  fallback_model: string | null;
  models: string[];
}

const PROVIDERS = ["providers"] as const;

function ProviderCard({ entry, onSaved }: { entry: ProviderEntry; onSaved: (listing: ProvidersListing) => void }) {
  const { t } = useI18n();
  const [key, setKey] = useState("");
  const [editing, setEditing] = useState(false);
  const save = useMutation({
    mutationFn: () => api.put<ProvidersListing>(`/api/ui/providers/${encodeURIComponent(entry.code)}`, { api_key: key.trim() }),
    onSuccess: (listing) => {
      setKey("");
      setEditing(false);
      onSaved(listing);
    },
  });
  const remove = useMutation({
    mutationFn: () => api.del<ProvidersListing>(`/api/ui/providers/${encodeURIComponent(entry.code)}`),
    onSuccess: onSaved,
  });
  const showInput = !entry.configured || editing;
  return (
    <li data-testid={`provider-${entry.code}`} className="space-y-2 px-5 py-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <p className="font-medium text-fg">{entry.name}</p>
          <p className="text-sm text-muted">{t(`providers.desc.${entry.code}`)}</p>
        </div>
        {entry.configured && !editing && (
          <div className="flex items-center gap-2">
            <span className="font-mono text-xs text-faint">•••• {entry.last4}</span>
            <Button variant="outline" onClick={() => setEditing(true)}>{t("providers.change")}</Button>
            <Button variant="outline" disabled={remove.isPending} onClick={() => remove.mutate()}>{t("providers.remove")}</Button>
          </div>
        )}
      </div>
      {entry.needs_reentry && <p className="text-sm text-amber">{t("providers.reentry")}</p>}
      {showInput && (
        <form
          className="flex flex-wrap items-center gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (key.trim()) save.mutate();
          }}
        >
          <Input
            className="min-w-0 flex-1"
            type="password"
            autoComplete="off"
            value={key}
            placeholder={t("providers.paste")}
            onChange={(event) => setKey(event.target.value)}
          />
          <Button type="submit" variant="primary" disabled={save.isPending || !key.trim()}>{t("providers.save")}</Button>
          <a className="text-sm text-iris hover:underline" href={entry.keys_url} target="_blank" rel="noreferrer">
            {t("providers.getKey")}
          </a>
        </form>
      )}
      {(save.isError || remove.isError) && (
        <p role="alert" className="text-sm text-rose">
          {(save.error ?? remove.error) instanceof Error ? (save.error ?? remove.error)!.message : t("providers.failed")}
        </p>
      )}
    </li>
  );
}

export function Providers() {
  const { t } = useI18n();
  const client = useQueryClient();
  const list = useQuery({ queryKey: PROVIDERS, queryFn: () => api.get<ProvidersListing>("/api/ui/providers") });
  const adopt = (listing: ProvidersListing) => client.setQueryData(PROVIDERS, listing);
  const fallback = useMutation({
    mutationFn: (model: string | null) => api.put<ProvidersListing>("/api/ui/providers-fallback", { model }),
    onSuccess: adopt,
  });
  return (
    <div className="mx-auto w-full max-w-3xl space-y-5 p-5">
      <PageHeader title={t("providers.title")} subtitle={t("providers.subtitle")} />
      <SettingsScope kind="machine" />
      {list.isLoading ? (
        <Panel><div className="p-5"><Skeleton className="h-10" /></div></Panel>
      ) : list.isError ? (
        <ErrorState error={list.error} />
      ) : (
        <>
          <Panel>
            <ul className="divide-y divide-line">
              {list.data!.providers.map((entry) => (
                <ProviderCard key={entry.code} entry={entry} onSaved={adopt} />
              ))}
            </ul>
          </Panel>
          <Panel>
            <div className="space-y-2 p-5">
              <label htmlFor="providers-fallback" className="font-medium text-fg">{t("providers.fallback")}</label>
              <select
                id="providers-fallback"
                className="w-full rounded-md border border-line bg-surface px-3 py-2 text-sm text-fg"
                value={list.data!.fallback_model ?? ""}
                disabled={fallback.isPending}
                onChange={(event) => fallback.mutate(event.target.value || null)}
              >
                <option value="">{t("providers.none")}</option>
                {list.data!.models.map((model) => (
                  <option key={model} value={model}>{model}</option>
                ))}
              </select>
              <p className="text-sm text-muted">{t("providers.fallbackHint")}</p>
              {fallback.isError && <p role="alert" className="text-sm text-rose">{t("providers.failed")}</p>}
            </div>
          </Panel>
        </>
      )}
    </div>
  );
}
