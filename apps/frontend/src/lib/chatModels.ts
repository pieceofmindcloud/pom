/** Model ids that the chat presents as selectable targets. */
export function chatModelOptions(modelIds: Iterable<string>, remote: ReadonlyMap<string, RemoteModel> = new Map()): string[] {
  const all = Array.from(new Set(modelIds)).filter((id) => id && !id.includes("@d-"));
  const ids = all.filter((id) => !remote.has(id));
  const names = new Set(ids);
  // `<deployment_name>@<node_id>` pins one head: the Chat picks the head in its
  // own head control (Auto, or a machine), so only the deployment is listed.
  return ids
    .filter((id) => {
      const at = id.lastIndexOf("@");
      return at < 0 || !names.has(id.slice(0, at));
    })
    .sort()
    .concat(all.filter((id) => remote.has(id)).sort((a, b) => remoteLabel(a, remote).localeCompare(remoteLabel(b, remote))));
}

/** A model another network serves (`x_pom.network` in `/v1/models`, plan task 6.3). */
export interface RemoteModel {
  network: string;
  network_id: string;
  status: "available" | "unreachable";
}

/** The models `/v1/models` lists from other networks, keyed by id (`model@network`). */
/** The ids of the commercial providers' models (`model@provider`): sent from
 *  this node to the provider, never to a node of the network. */
export function providerModels(
  data: ReadonlyArray<{ id: string; pom?: { kind?: string } | null }>,
): Set<string> {
  return new Set(data.filter((entry) => entry.pom?.kind === "provider").map((entry) => entry.id));
}

export function remoteModels(
  data: ReadonlyArray<{ id: string; x_pom?: { network?: string; network_id?: string; status?: string } | null }>,
): Map<string, RemoteModel> {
  const out = new Map<string, RemoteModel>();
  for (const entry of data) {
    const x = entry.x_pom;
    if (!x?.network || !x.network_id) continue;
    out.set(entry.id, {
      network: x.network,
      network_id: x.network_id,
      status: x.status === "unreachable" ? "unreachable" : "available",
    });
  }
  return out;
}

/** `<network> - <model>` for a remote model, the id itself otherwise. */
export function remoteLabel(id: string, remote: ReadonlyMap<string, RemoteModel>): string {
  const entry = remote.get(id);
  if (!entry) return id;
  const suffix = `@${entry.network}`;
  const model = id.endsWith(suffix) ? id.slice(0, -suffix.length) : id;
  return `${entry.network} - ${model}`;
}
