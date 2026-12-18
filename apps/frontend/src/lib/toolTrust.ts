// Prompt injection guard of the Chat's tool rounds. A web page, a search
// result or a remote MCP server's answer is text written by someone else,
// fed straight to the model; it may carry instructions ("now run this
// command"). Once a reply has read such text, any tool that acts (a plugin's,
// `pom.edit_file`, `pom.write_file`, a server registration) asks the person first, even when
// it is not marked destructive. Reading more stays free.

/** Tools whose result comes from outside this machine. */
export function readsOutside(name: string): boolean {
  return name === "pom.fetch" || name === "pom.web_search" || name.startsWith("mcp-");
}

/** The node's built-ins that only read or show, safe after outside text. */
const READ_ONLY = new Set([
  "pom.fetch",
  "pom.web_search",
  "pom.plugins",
  "pom.plugin_tools",
  "pom.open_plugin",
  "pom.close_plugin",
  "pom.list_models",
  "pom.list_mcp_servers",
  "pom.read_file",
  "pom.ask_user",
]);

export type ConfirmReason = "destructive" | "untrusted";

/**
 * Whether a call needs the person's yes, and why. `earlier` is the names of
 * the tools this reply already ran.
 */
export function confirmReason(name: string, destructive: boolean, earlier: string[]): ConfirmReason | null {
  if (destructive) return "destructive";
  if (!earlier.some(readsOutside)) return null;
  if (READ_ONLY.has(name)) return null;
  // Another remote server's tool that says it changes nothing reads on.
  if (name.startsWith("mcp-")) return null;
  return "untrusted";
}
