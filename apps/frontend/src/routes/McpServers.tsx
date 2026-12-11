/**
 * Settings -> MCP servers (`/config/mcp-servers`): remote MCP servers (a
 * streamable HTTP URL) whose tools this node's `/mcp` offers as the tool group
 * `mcp-<id>` - to the Chat, the harness and every plugin agent of the node
 * (`crates/node/src/mcp_servers.rs`, `/api/ui/mcp-servers`). A server is
 * saved only after it answers; header values (credentials) are never shown
 * again, only their names.
 */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, ErrorState, Input, PageHeader, Panel, Skeleton } from "../components/ui";
import { api } from "../lib/api";
import { useI18n } from "../i18n/provider";

export interface McpServer {
  id: string;
  code: string;
  name: string;
  url: string;
  enabled: boolean;
  header_names: string[];
  needs_reentry: boolean;
  tools: number | null;
  error: string | null;
}

export interface McpServersListing {
  servers: McpServer[];
}

const SERVERS = ["mcp-servers"] as const;

interface HeaderRow {
  key: string;
  value: string;
}

function errorText(error: unknown, fallback: string): string {
  return error instanceof Error ? error.message : fallback;
}

/** The add or change form. `server` absent: a new server. */
function ServerForm({
  server,
  onSaved,
  onCancel,
}: {
  server?: McpServer;
  onSaved: (listing: McpServersListing) => void;
  onCancel?: () => void;
}) {
  const { t } = useI18n();
  const [name, setName] = useState(server?.name ?? "");
  const [url, setUrl] = useState(server?.url ?? "");
  const [enabled, setEnabled] = useState(server?.enabled ?? true);
  // A change keeps the saved headers unless the operator types new ones.
  const [replaceHeaders, setReplaceHeaders] = useState(!server || server.needs_reentry);
  const [headers, setHeaders] = useState<HeaderRow[]>(
    server ? server.header_names.map((key) => ({ key, value: "" })) : [{ key: "Authorization", value: "" }],
  );
  const save = useMutation({
    mutationFn: () => {
      const body: Record<string, unknown> = { name: name.trim(), url: url.trim(), enabled };
      if (replaceHeaders) {
        body.headers = Object.fromEntries(
          headers.filter((row) => row.key.trim() && row.value.trim()).map((row) => [row.key.trim(), row.value.trim()]),
        );
      }
      return server
        ? api.put<McpServersListing>(`/api/ui/mcp-servers/${encodeURIComponent(server.id)}`, body)
        : api.post<McpServersListing>("/api/ui/mcp-servers", body);
    },
    onSuccess: (listing) => {
      if (!server) {
        setName("");
        setUrl("");
        setHeaders([{ key: "Authorization", value: "" }]);
      }
      onSaved(listing);
    },
  });
  const setRow = (index: number, row: Partial<HeaderRow>) =>
    setHeaders((rows) => rows.map((current, i) => (i === index ? { ...current, ...row } : current)));
  const ready = name.trim() && url.trim();
  return (
    <form
      className="space-y-3"
      data-testid={server ? `mcp-server-form-${server.id}` : "mcp-server-form"}
      onSubmit={(event) => {
        event.preventDefault();
        if (ready) save.mutate();
      }}
    >
      <div className="grid gap-2 sm:grid-cols-[1fr_2fr]">
        <Input aria-label={t("mcpServers.name")} placeholder={t("mcpServers.name")} value={name} onChange={(e) => setName(e.target.value)} />
        <Input aria-label={t("mcpServers.url")} placeholder="https://example.com/mcp" value={url} onChange={(e) => setUrl(e.target.value)} />
      </div>
      <div className="space-y-2">
        <div className="flex items-center justify-between gap-2">
          <p className="text-sm font-medium text-fg">{t("mcpServers.headers")}</p>
          {server && !replaceHeaders && (
            <Button type="button" variant="outline" onClick={() => setReplaceHeaders(true)}>
              {t("mcpServers.replaceHeaders")}
            </Button>
          )}
        </div>
        {replaceHeaders ? (
          <>
            {headers.map((row, index) => (
              <div key={index} className="flex flex-wrap items-center gap-2">
                <Input
                  className="w-48"
                  aria-label={t("mcpServers.headerName")}
                  placeholder={t("mcpServers.headerName")}
                  value={row.key}
                  onChange={(e) => setRow(index, { key: e.target.value })}
                />
                <Input
                  className="min-w-0 flex-1"
                  type="password"
                  autoComplete="off"
                  aria-label={t("mcpServers.headerValue")}
                  placeholder={t("mcpServers.headerValue")}
                  value={row.value}
                  onChange={(e) => setRow(index, { value: e.target.value })}
                />
                <Button type="button" variant="outline" onClick={() => setHeaders((rows) => rows.filter((_, i) => i !== index))}>
                  {t("mcpServers.removeHeader")}
                </Button>
              </div>
            ))}
            <Button type="button" variant="outline" onClick={() => setHeaders((rows) => [...rows, { key: "", value: "" }])}>
              {t("mcpServers.addHeader")}
            </Button>
          </>
        ) : (
          <p className="text-sm text-muted">
            {server && server.header_names.length > 0 ? server.header_names.join(", ") : t("mcpServers.noHeaders")}
          </p>
        )}
      </div>
      <label className="flex items-center gap-2 text-sm text-fg">
        <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
        {t("mcpServers.enabled")}
      </label>
      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" variant="primary" disabled={save.isPending || !ready}>
          {save.isPending ? t("mcpServers.connecting") : server ? t("mcpServers.save") : t("mcpServers.add")}
        </Button>
        {onCancel && (
          <Button type="button" variant="outline" onClick={onCancel}>
            {t("mcpServers.cancel")}
          </Button>
        )}
      </div>
      {save.isError && (
        <p role="alert" className="text-sm text-rose">
          {errorText(save.error, t("mcpServers.failed"))}
        </p>
      )}
    </form>
  );
}

function ServerRow({ server, onSaved }: { server: McpServer; onSaved: (listing: McpServersListing) => void }) {
  const { t } = useI18n();
  const [editing, setEditing] = useState(false);
  const refresh = useMutation({
    mutationFn: () => api.post<McpServersListing>(`/api/ui/mcp-servers/${encodeURIComponent(server.id)}/refresh`, {}),
    onSuccess: onSaved,
  });
  const remove = useMutation({
    mutationFn: () => api.del<McpServersListing>(`/api/ui/mcp-servers/${encodeURIComponent(server.id)}`),
    onSuccess: onSaved,
  });
  return (
    <li data-testid={`mcp-server-${server.id}`} className="space-y-2 px-5 py-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <p className="font-medium text-fg">
            {server.name} <span className="font-mono text-xs text-faint">{server.code}</span>
          </p>
          <p className="truncate font-mono text-xs text-muted">{server.url}</p>
          <p className="text-sm text-muted">
            {!server.enabled
              ? t("mcpServers.disabled")
              : server.error
                ? null
                : server.tools === null
                  ? t("mcpServers.notListed")
                  : t("mcpServers.tools", { count: server.tools })}
          </p>
        </div>
        {!editing && (
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="outline" disabled={refresh.isPending || !server.enabled} onClick={() => refresh.mutate()}>
              {t("mcpServers.test")}
            </Button>
            <Button variant="outline" onClick={() => setEditing(true)}>{t("mcpServers.change")}</Button>
            <Button variant="outline" disabled={remove.isPending} onClick={() => remove.mutate()}>{t("mcpServers.remove")}</Button>
          </div>
        )}
      </div>
      {server.needs_reentry && <p className="text-sm text-amber">{t("mcpServers.reentry")}</p>}
      {server.enabled && server.error && <p className="text-sm text-rose">{server.error}</p>}
      {editing && (
        <ServerForm
          server={server}
          onCancel={() => setEditing(false)}
          onSaved={(listing) => {
            setEditing(false);
            onSaved(listing);
          }}
        />
      )}
      {(refresh.isError || remove.isError) && (
        <p role="alert" className="text-sm text-rose">
          {errorText(refresh.error ?? remove.error, t("mcpServers.failed"))}
        </p>
      )}
    </li>
  );
}

export function McpServers() {
  const { t } = useI18n();
  const client = useQueryClient();
  const list = useQuery({ queryKey: SERVERS, queryFn: () => api.get<McpServersListing>("/api/ui/mcp-servers") });
  const adopt = (listing: McpServersListing) => client.setQueryData(SERVERS, listing);
  return (
    <div className="mx-auto w-full max-w-3xl space-y-5 p-5">
      <PageHeader title={t("mcpServers.title")} subtitle={t("mcpServers.subtitle")} />
      {list.isLoading ? (
        <Panel><div className="p-5"><Skeleton className="h-10" /></div></Panel>
      ) : list.isError ? (
        <ErrorState error={list.error} />
      ) : (
        <>
          {list.data!.servers.length > 0 && (
            <Panel>
              <ul className="divide-y divide-line">
                {list.data!.servers.map((server) => (
                  <ServerRow key={server.id} server={server} onSaved={adopt} />
                ))}
              </ul>
            </Panel>
          )}
          <Panel>
            <div className="space-y-3 p-5">
              <p className="font-medium text-fg">{t("mcpServers.new")}</p>
              <ServerForm onSaved={adopt} />
              <p className="text-sm text-muted">{t("mcpServers.chatHint")}</p>
            </div>
          </Panel>
        </>
      )}
    </div>
  );
}
