// Audio models (speech to text, the Whisper plugin): the Deploy screen's
// "Audio model" mode, the audio rows of the Deployments screen, the
// Dashboard's audio strip and the Models screen's Audio tab. A whisper
// file found on the network's machines (`GET /api/ui/audio-machines`) is
// served by every chosen machine that holds it (`POST /api/ui/audio-deploy`);
// one replica per machine, no stages. Each machine runs it on one device:
// one of its GPUs, its CPU, or the plugin's own pick (`devices`).
import { useQuery } from "@tanstack/react-query";
import { AudioLines, FolderSearch, PowerOff } from "lucide-react";
import { useMemo, useState } from "react";
import { useI18n } from "../i18n/provider";
import { api, ApiError } from "../lib/api";
import { megabytes } from "../lib/format";
import { useInvalidate, useNode } from "../lib/queries";
import { useToast } from "../lib/toast";
import { Confirm } from "./Confirm";
import { Badge, Button, Empty, Input, ScrollX, type Tone } from "./ui";

export interface AudioFile {
  path: string;
  name: string;
  size_bytes: number;
  whisper: { size: string; multilingual: boolean };
}

/** One GPU of a machine, as the node lists it (`plugin_engine::node_gpus`). */
export interface AudioGpu {
  index: number;
  vendor: string;
  name?: string;
  vram_total_mb?: number;
}

export interface AudioMachine {
  node_id: string;
  hostname: string;
  audio_files: AudioFile[];
  service_status: string | null;
  /** Absent from an older node: only Automatic and CPU are offered. */
  gpus?: AudioGpu[];
}

/** Where a replica runs: `cpu`, `gpu:<index>`, or "" for the plugin's own pick. */
export type AudioDevice = string;

export interface AudioDeployment {
  deploy_id: string;
  name: string;
  file: string;
  recorded: boolean;
  serving: boolean;
  replicas: Array<{
    node_id: string;
    hostname: string;
    status: string;
    in_flight: number | null;
    device?: AudioDevice | null;
  }>;
}

/** The own network's audio deployments; `enabled` is false where none is drawn (another network's Dashboard). */
export function useAudioDeployments(enabled = true) {
  return useQuery({
    queryKey: ["audio-deployments"],
    enabled,
    queryFn: () => api.get<{ deployments: AudioDeployment[] }>("/api/ui/audio-deployments"),
    refetchInterval: 10_000,
  });
}

/** The distinct files of the network: name + size is the identity across machines. */
export function filesOf(machines: AudioMachine[]): Array<AudioFile & { key: string }> {
  const seen = new Map<string, AudioFile & { key: string }>();
  for (const machine of machines) {
    for (const file of machine.audio_files) {
      const key = `${file.name}:${file.size_bytes}`;
      if (!seen.has(key)) seen.set(key, { ...file, key });
    }
  }
  return [...seen.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/** The device as words: "CPU", "GPU 1", or nothing for the plugin's pick. */
export function deviceLabel(device: AudioDevice | null | undefined, t: (key: string, values?: Record<string, string | number>) => string): string {
  if (device === "cpu") return t("audioDeploy.deviceCpu");
  const index = device?.startsWith("gpu:") ? device.slice(4) : null;
  return index ? t("audioDeploy.deviceGpuShort", { index }) : "";
}

/** The devices the request sends: only the machines whose choice is not Automatic. */
export function devicesOf(choices: Record<string, AudioDevice>, machines: string[]): Record<string, AudioDevice> {
  const out: Record<string, AudioDevice> = {};
  for (const node of machines) {
    const device = choices[node];
    if (device) out[node] = device;
  }
  return out;
}

export function AudioDeployStudio({ modeBar }: { modeBar: React.ReactNode }) {
  const { t } = useI18n();
  const toast = useToast();
  const invalidate = useInvalidate();
  const machines = useQuery({
    queryKey: ["audio-machines"],
    queryFn: () => api.get<{ machines: AudioMachine[] }>("/api/ui/audio-machines"),
  });
  const list = machines.data?.machines ?? [];
  const files = useMemo(() => filesOf(list), [list]);
  const [fileKey, setFileKey] = useState("");
  const [name, setName] = useState("");
  const [chosen, setChosen] = useState<string[]>([]);
  const [devices, setDevices] = useState<Record<string, AudioDevice>>({});
  const [busy, setBusy] = useState(false);
  const file = files.find((f) => f.key === fileKey) ?? null;
  const holders = file
    ? list.filter((m) => m.audio_files.some((f) => f.name === file.name && f.size_bytes === file.size_bytes))
    : [];

  async function deploy() {
    if (!file) return;
    setBusy(true);
    try {
      const answer = await api.post<{ deploy_id: string; failed: Array<{ hostname: string; error: string }> }>(
        "/api/ui/audio-deploy",
        {
          name: name.trim() || file.name,
          file: file.name,
          size_bytes: file.size_bytes,
          node_ids: chosen,
          devices: devicesOf(devices, chosen.length > 0 ? chosen : holders.map((m) => m.node_id)),
        },
      );
      if (answer.failed.length > 0) {
        toast.warning(t("audioDeploy.partial"), answer.failed.map((f) => `${f.hostname}: ${f.error}`).join("; "));
      } else {
        toast.success(t("audioDeploy.done"));
      }
      invalidate();
    } catch (error) {
      toast.error(t("audioDeploy.failed"), error instanceof ApiError ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* The mode bar sits on the left, where the pipeline and image studios keep it. */}
      <div className="border-b border-line bg-surface/90 px-4 py-3 sm:px-5">
        <div className="flex flex-wrap items-center gap-2">{modeBar}</div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto p-5">
        <div className="panel max-w-3xl space-y-4 p-5" data-testid="audio-deploy">
          <div>
            <h1 className="font-display text-lg font-semibold text-fg">{t("audioDeploy.title")}</h1>
            <p className="mt-1 text-sm text-muted">{t("audioDeploy.subtitle")}</p>
          </div>
          {machines.isLoading ? (
            <p className="text-sm text-muted">{t("audioDeploy.loading")}</p>
          ) : files.length === 0 ? (
            <p className="text-sm text-muted">{t("audioDeploy.noFiles")}</p>
          ) : (
            <>
              <label className="block text-sm">
                <span className="eyebrow">{t("audioDeploy.file")}</span>
                <select
                  className="mt-1 h-9 w-full rounded-md border border-line bg-ink px-2 text-sm text-fg"
                  value={fileKey}
                  onChange={(e) => {
                    setFileKey(e.target.value);
                    setChosen([]);
                  }}
                >
                  <option value="">{t("audioDeploy.pickFile")}</option>
                  {files.map((f) => (
                    <option key={f.key} value={f.key}>
                      {f.name} - {f.whisper.size}
                      {f.whisper.multilingual ? "" : " (en)"} - {megabytes(f.size_bytes)}
                    </option>
                  ))}
                </select>
              </label>
              <label className="block text-sm">
                <span className="eyebrow">{t("audioDeploy.name")}</span>
                <Input value={name} placeholder={file?.name ?? ""} onChange={(e) => setName(e.target.value)} />
              </label>
              {file && (
                <fieldset className="space-y-1">
                  <legend className="eyebrow">{t("audioDeploy.machines")}</legend>
                  <p className="text-[0.7rem] text-faint">{t("audioDeploy.machinesHint")}</p>
                  {holders.map((m) => (
                    <label key={m.node_id} className="flex items-center gap-2 text-sm">
                      <input
                        type="checkbox"
                        disabled={!m.service_status}
                        checked={chosen.includes(m.node_id)}
                        onChange={(e) =>
                          setChosen(e.target.checked ? [...chosen, m.node_id] : chosen.filter((id) => id !== m.node_id))
                        }
                      />
                      <span className="text-fg">{m.hostname}</span>
                      {m.service_status ? (
                        <Badge tone={m.service_status === "error" ? "rose" : "lime"}>{m.service_status}</Badge>
                      ) : (
                        <span className="text-[0.7rem] text-faint">{t("audioDeploy.noPlugin")}</span>
                      )}
                      {m.service_status && (
                        <select
                          aria-label={t("audioDeploy.deviceFor", { machine: m.hostname })}
                          className="ml-auto h-8 rounded-md border border-line bg-ink px-2 text-xs text-fg"
                          value={devices[m.node_id] ?? ""}
                          onChange={(e) => setDevices({ ...devices, [m.node_id]: e.target.value })}
                        >
                          <option value="">{t("audioDeploy.deviceAuto")}</option>
                          {(m.gpus ?? []).map((gpu) => (
                            <option key={gpu.index} value={`gpu:${gpu.index}`}>
                              {t("audioDeploy.deviceGpu", { index: gpu.index, name: gpu.name ?? gpu.vendor })}
                              {gpu.vram_total_mb ? ` · ${megabytes(gpu.vram_total_mb)}` : ""}
                            </option>
                          ))}
                          <option value="cpu">{t("audioDeploy.deviceCpu")}</option>
                        </select>
                      )}
                    </label>
                  ))}
                </fieldset>
              )}
              <Button variant="primary" disabled={!file || busy} onClick={() => void deploy()}>
                {t("audioDeploy.deploy")}
              </Button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

/** A replica's state as a badge tone: ready serves, loading is on its way, the rest is a fault. */
export function replicaTone(status: string): Tone {
  if (status === "ready") return "lime";
  if (status === "loading" || status === "starting") return "amber";
  return "rose";
}

/** Undeploy one audio deployment on every machine, behind a confirmation naming them. */
export function AudioUndeployButton({ deployment }: { deployment: AudioDeployment }) {
  const { t } = useI18n();
  const toast = useToast();
  const invalidate = useInvalidate();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);

  async function undeploy() {
    setBusy(true);
    try {
      await api.post("/api/ui/audio-undeploy", { deploy_id: deployment.deploy_id });
      toast.success(t("audioTable.undeployed", { name: deployment.name }));
      invalidate();
      setOpen(false);
    } catch (error) {
      toast.error(t("audioTable.undeployFailed"), error instanceof ApiError ? error.message : String(error));
    } finally {
      setBusy(false);
    }
  }

  const machines = deployment.replicas.map((r) => r.hostname).join(", ") || "-";
  return (
    <>
      <Button size="sm" variant="outline" onClick={() => setOpen(true)}>
        <PowerOff className="h-3.5 w-3.5" />
        {t("undeploy.button")}
      </Button>
      <Confirm
        open={open}
        title={t("audioTable.confirmTitle", { name: deployment.name })}
        description={t("audioTable.confirmDetail", { machines })}
        confirmLabel={t("audioTable.undeploy")}
        tone="danger"
        busy={busy}
        onConfirm={() => void undeploy()}
        onCancel={() => setOpen(false)}
      />
    </>
  );
}

export function AudioDeploymentsTable({ deployments }: { deployments: AudioDeployment[] }) {
  const { t } = useI18n();
  if (deployments.length === 0) return null;

  return (
    <section className="border-t border-line" data-testid="audio-deployments">
      <p className="eyebrow px-5 pt-4">{t("audioTable.title")}</p>
      <table className="w-full min-w-[72rem] text-sm">
        <tbody>
          {deployments.map((d) => (
            <tr key={d.deploy_id} className="border-b border-line align-top">
              <td className="px-5 py-3 font-mono text-[0.7rem] text-faint">{d.deploy_id}</td>
              <td className="px-5 py-3">
                <div className="flex items-center gap-2">
                  <span className="text-fg">{d.name}</span>
                  <Badge tone="aqua">
                    <AudioLines className="mr-1 inline h-3 w-3" />
                    {t("audioTable.badge")}
                  </Badge>
                </div>
                <p className="mt-1 text-[0.7rem] text-muted">{d.file}</p>
              </td>
              <td className="px-5 py-3 text-[0.75rem] text-muted">
                {d.replicas
                  .map((r) => `${r.hostname} (${[r.status, deviceLabel(r.device, t)].filter(Boolean).join(" · ")})`)
                  .join(", ") || "-"}
              </td>
              <td className="px-5 py-3">
                <Badge tone={d.serving ? "lime" : "amber"}>
                  {d.serving ? t("audioTable.serving") : t("audioTable.notServing")}
                </Badge>
              </td>
              <td className="px-5 py-3">
                <AudioUndeployButton deployment={d} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

/** One whisper file of the network and the machines that hold it. */
export interface AudioCatalogRow extends AudioFile {
  key: string;
  machines: string[];
}

/** The network's whisper files with their holders (name + size is the identity). */
export function audioCatalogOf(machines: AudioMachine[]): AudioCatalogRow[] {
  const rows = new Map<string, AudioCatalogRow>();
  for (const machine of machines) {
    for (const file of machine.audio_files) {
      const key = `${file.name}:${file.size_bytes}`;
      const row = rows.get(key) ?? { ...file, key, machines: [] };
      if (!row.machines.includes(machine.hostname)) row.machines.push(machine.hostname);
      rows.set(key, row);
    }
  }
  return [...rows.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/**
 * The Models screen's Audio tab: the whisper files (`ggml-*.bin`, found by
 * header). An admin sees every machine's (`/api/ui/audio-machines`), anyone
 * else this machine's (`/api/ui/audio/files`).
 */
export function AudioModelTable({ isAdmin }: { isAdmin: boolean }) {
  const { t } = useI18n();
  const hostname = useNode().data?.hostname ?? "";
  const files = useQuery({
    queryKey: ["audio-catalog", isAdmin],
    queryFn: async (): Promise<AudioCatalogRow[]> => {
      if (isAdmin) {
        const answer = await api.get<{ machines: AudioMachine[] }>("/api/ui/audio-machines");
        return audioCatalogOf(answer.machines);
      }
      const local = await api.get<{ audio_files: AudioFile[]; service_status: string | null }>("/api/ui/audio/files");
      return audioCatalogOf([{ node_id: "", hostname, audio_files: local.audio_files, service_status: local.service_status }]);
    },
  });
  const rows = files.data ?? [];
  if (files.isLoading) return <p className="p-5 text-sm text-muted">{t("audioDeploy.loading")}</p>;
  if (rows.length === 0) {
    return (
      <Empty icon={<FolderSearch className="h-5 w-5" />} title={t("audioModels.emptyTitle")}>
        {t("audioModels.emptyDetail")}
      </Empty>
    );
  }
  return (
    <ScrollX>
      <table className="w-full text-sm lg:min-w-[56rem]" data-testid="audio-models">
        <thead className="sticky top-0 z-10 bg-surface/95 backdrop-blur-sm">
          <tr className="text-left text-xs text-faint">
            <th className="px-5 py-2">{t("models.columnName")}</th>
            <th className="px-5 py-2">{t("audioModels.columnWhisper")}</th>
            <th className="hidden px-5 py-2 md:table-cell">{t("audioModels.columnMachines")}</th>
            <th className="px-5 py-2">{t("models.size")}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.key} className="border-b border-line align-top">
              <td className="px-5 py-3">
                <div className="flex items-center gap-2">
                  <AudioLines className="h-3.5 w-3.5 text-aqua" />
                  <span className="text-fg">{row.name}</span>
                </div>
                <p className="mt-1 break-all font-mono text-[0.7rem] text-faint">{row.path}</p>
              </td>
              <td className="px-5 py-3">
                <span className="text-fg">{row.whisper.size}</span>{" "}
                <Badge tone={row.whisper.multilingual ? "aqua" : "neutral"}>
                  {row.whisper.multilingual ? t("audioModels.multilingual") : t("audioModels.englishOnly")}
                </Badge>
              </td>
              <td className="hidden px-5 py-3 text-[0.75rem] text-muted md:table-cell">{row.machines.join(", ")}</td>
              <td className="px-5 py-3 text-muted">{megabytes(row.size_bytes)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </ScrollX>
  );
}
