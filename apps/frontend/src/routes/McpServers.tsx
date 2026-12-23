/**
 * Settings -> MCP servers (`/config/mcp-servers`): remote MCP servers (a
 * streamable HTTP URL) whose tools this node's `/mcp` offers as the tool group
 * `mcp-<id>` - to the Chat, the harness and every plugin agent of the node
 * (`crates/node/src/mcp_servers.rs`, `/api/ui/mcp-servers`). A server is
 * saved only after it answers; header values (credentials) are never shown
 * again, only their names.
 */
import { SettingsScope } from "../components/SettingsScope";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, ErrorState, Input, PageHeader, Panel, Skeleton } from "../components/ui";
import { Modal } from "../components/Confirm";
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
  tool_list?: McpToolInfo[];
}

export interface McpToolInfo {
  name: string;
  description: string;
}

export interface PomToolInfo extends McpToolInfo {
  /** `pom` for the built-ins, else the plugin's or server's group code. */
  group: string;
}

export interface McpServersListing {
  servers: McpServer[];
  /** The node's own `/mcp` and every tool it offers. */
  pom?: { path: string; tools: PomToolInfo[] };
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

/** A folded list of tools: name in mono, description beside it. */
function ToolList({ tools, testId, label }: { tools: McpToolInfo[]; testId: string; label: string }) {
  if (tools.length === 0) return null;
  return (
    <details data-testid={testId} className="rounded-md border border-line bg-ink/40">
      <summary className="cursor-pointer select-none px-3 py-2 text-sm text-muted hover:text-fg">{label}</summary>
      <ul className="max-h-80 divide-y divide-line overflow-y-auto border-t border-line">
        {tools.map((tool) => (
          <li key={tool.name} className="px-3 py-2">
            <p className="font-mono text-xs text-fg">{tool.name}</p>
            {tool.description && <p className="mt-0.5 line-clamp-3 text-xs text-muted">{tool.description}</p>}
          </li>
        ))}
      </ul>
    </details>
  );
}

/** How to point a pi agent at this node's `/mcp`. */
function PiGuide({ open, onClose, url }: { open: boolean; onClose: () => void; url: string }) {
  const { t } = useI18n();
  const config = JSON.stringify(
    { mcpServers: { pom: { type: "streamable-http", url, headers: { Authorization: "Bearer sk-pom-..." } } } },
    null,
    2,
  );
  return (
    <Modal
      open={open}
      size="lg"
      title={t("mcpServers.pi.title")}
      onClose={onClose}
      footer={<Button variant="primary" onClick={onClose}>{t("common.close")}</Button>}
    >
      <div data-testid="pi-guide" className="space-y-4 text-sm text-fg">
        <p className="text-muted">{t("mcpServers.pi.intro")}</p>
        <div className="space-y-1">
          <p className="font-medium">{t("mcpServers.pi.harnessTitle")}</p>
          <p className="text-muted">{t("mcpServers.pi.harness")}</p>
        </div>
        <ol className="list-decimal space-y-3 pl-5">
          <li>
            <p className="font-medium">{t("mcpServers.pi.keyTitle")}</p>
            <p className="text-muted">{t("mcpServers.pi.key")}</p>
          </li>
          <li>
            <p className="font-medium">{t("mcpServers.pi.addressTitle")}</p>
            <code className="mt-1 block break-all rounded-md border border-line bg-ink px-3 py-2 font-mono text-xs">{url}</code>
            <p className="mt-1 text-muted">{t("mcpServers.pi.address")}</p>
          </li>
          <li>
            <p className="font-medium">{t("mcpServers.pi.adapterTitle")}</p>
            <p className="text-muted">{t("mcpServers.pi.adapter")}</p>
            <pre className="mt-2 overflow-x-auto rounded-md border border-line bg-ink p-3 font-mono text-xs leading-relaxed">{config}</pre>
          </li>
          <li>
            <p className="font-medium">{t("mcpServers.pi.useTitle")}</p>
            <p className="text-muted">{t("mcpServers.pi.use")}</p>
          </li>
        </ol>
      </div>
    </Modal>
  );
}

/** The node's own MCP: its address, every tool, and the pi guide. */
function PomMcpPanel({ pom }: { pom: NonNullable<McpServersListing["pom"]> }) {
  const { t } = useI18n();
  const [guide, setGuide] = useState(false);
  const url = `${window.location.origin}${pom.path}`;
  const groups = new Map<string, PomToolInfo[]>();
  for (const tool of pom.tools) groups.set(tool.group, [...(groups.get(tool.group) ?? []), tool]);
  return (
    <Panel>
      <div data-testid="pom-mcp" className="space-y-3 p-5">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="min-w-0">
            <p className="font-medium text-fg">{t("mcpServers.pomTitle")}</p>
            <p className="break-all font-mono text-xs text-muted">{url}</p>
            <p className="text-sm text-muted">{t("mcpServers.pomHint", { count: pom.tools.length })}</p>
          </div>
          <Button variant="outline" data-testid="pi-guide-open" onClick={() => setGuide(true)}>
            {t("mcpServers.pi.open")}
          </Button>
        </div>
        {[...groups.entries()].map(([group, tools]) => (
          <ToolList
            key={group}
            testId={`pom-tools-${group}`}
            tools={tools}
            label={`${group === "pom" ? t("mcpServers.builtIn") : group} · ${t("mcpServers.tools", { count: tools.length })}`}
          />
        ))}
      </div>
      <PiGuide open={guide} onClose={() => setGuide(false)} url={url} />
    </Panel>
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
      {server.enabled && !server.error && (
        <ToolList testId={`mcp-tools-${server.id}`} tools={server.tool_list ?? []} label={t("mcpServers.showTools")} />
      )}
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
      <SettingsScope kind="machine" />
      {list.isLoading ? (
        <Panel><div className="p-5"><Skeleton className="h-10" /></div></Panel>
      ) : list.isError ? (
        <ErrorState error={list.error} />
      ) : (
        <>
          {list.data!.pom && <PomMcpPanel pom={list.data!.pom} />}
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
