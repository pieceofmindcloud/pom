// The Chat's live MCP session with its own node: connects once per mount,
// keeps the server's open plugins equal to the conversation's
// `openPlugins`, and exposes the plugin list, the tools and the events.
import { useCallback, useEffect, useRef, useState } from "react";
import { McpClient, type McpPluginInfo, type McpTool, type PluginEvent } from "./mcpClient";

export interface ChatMcp {
  client: McpClient | null;
  plugins: McpPluginInfo[];
  /**
   * The first connection settled: the plugin list is read, or there is no
   * MCP. A turn sent before it would go without the plugin tools.
   */
  ready: boolean;
  /** Resolves once the server's open set matches `openPlugins`, then lists the tools. */
  currentTools: () => Promise<McpTool[]>;
  /** The live client: a reconnection inside `currentTools` replaces `client` before React renders again. */
  getClient: () => McpClient | null;
  /** The model opened or closed a plugin itself: keep the synced set in step. */
  markOpened: (code: string) => void;
  markClosed: (code: string) => void;
  /**
   * Reads the plugin list again (the `@` list asks when it opens), and
   * connects again when the first connection failed: a node busy at mount
   * left the Chat without `@` until a reload.
   */
  refresh: () => void;
}

export function useChatMcp(openPlugins: string[], onEvent: (event: PluginEvent) => void): ChatMcp {
  const [client, setClient] = useState<McpClient | null>(null);
  const [plugins, setPlugins] = useState<McpPluginInfo[]>([]);
  const [attempt, setAttempt] = useState(0);
  const [ready, setReady] = useState(false);
  const clientRef = useRef<McpClient | null>(null);
  const opened = useRef(new Set<string>());
  const sync = useRef<Promise<void>>(Promise.resolve());
  const eventRef = useRef(onEvent);
  eventRef.current = onEvent;

  useEffect(() => {
    let alive = true;
    let connected: McpClient | null = null;
    McpClient.connect([])
      .then((c) => {
        if (!alive) return c.dispose();
        connected = c;
        clientRef.current = c;
        setClient(c);
      })
      .catch(() => {
        // no /mcp, no session: the Chat works without plugin tools
        if (alive) setReady(true);
      });
    return () => {
      alive = false;
      connected?.dispose();
      if (clientRef.current === connected) clientRef.current = null;
      opened.current = new Set();
    };
  }, [attempt]);

  useEffect(() => {
    if (!client) return;
    const refresh = () =>
      void client
        .plugins()
        .then(setPlugins)
        .catch(() => undefined)
        .finally(() => setReady(true));
    refresh();
    const offTools = client.onToolsChanged(refresh);
    const offEvents = client.onEvent((event) => eventRef.current(event));
    return () => {
      offTools();
      offEvents();
    };
  }, [client]);

  const wanted = openPlugins.join(",");
  const wantedRef = useRef<string[]>([]);
  wantedRef.current = wanted ? wanted.split(",") : [];
  useEffect(() => {
    if (!client) return;
    const want = new Set(wanted ? wanted.split(",") : []);
    sync.current = sync.current.then(async () => {
      for (const code of want) {
        if (opened.current.has(code)) continue;
        try {
          await client.open(code);
          opened.current.add(code);
        } catch {
          /* not a plugin with tools any more: left out */
        }
      }
      for (const code of [...opened.current]) {
        if (want.has(code)) continue;
        await client.close(code).catch(() => undefined);
        opened.current.delete(code);
      }
    });
  }, [client, wanted]);

  /**
   * The node restarted (an update) or dropped the idle session: every call
   * of the old client fails with an unknown session, and the Chat went on
   * sending its turns without tools until a reload. Connect again, open the
   * conversation's plugins on the new session and use it from now on.
   */
  const reconnect = useCallback(async (): Promise<McpClient | null> => {
    const fresh = await McpClient.connect([]).catch(() => null);
    if (!fresh) return null;
    clientRef.current?.dispose();
    clientRef.current = fresh;
    opened.current = new Set();
    for (const code of wantedRef.current) {
      try {
        await fresh.open(code);
        opened.current.add(code);
      } catch {
        /* not a plugin with tools any more: left out */
      }
    }
    setClient(fresh);
    return fresh;
  }, []);

  const currentTools = useCallback(async () => {
    const live = clientRef.current ?? client;
    if (!live) return [];
    await sync.current;
    try {
      return await live.listTools();
    } catch {
      const fresh = await reconnect();
      return fresh ? fresh.listTools() : [];
    }
  }, [client, reconnect]);

  const getClient = useCallback(() => clientRef.current, []);

  const markOpened = useCallback((code: string) => void opened.current.add(code), []);
  const markClosed = useCallback((code: string) => void opened.current.delete(code), []);

  const refresh = useCallback(() => {
    const current = clientRef.current;
    if (!current) {
      setAttempt((value) => value + 1);
      return;
    }
    void current.plugins().then(setPlugins).catch(() => undefined);
  }, []);

  return { client, plugins, ready, currentTools, getClient, markOpened, markClosed, refresh };
}
