// One machine serving an image or audio component, drawn like a machine card of
// the LLM map (`ModelNetworkCanvas`): who it is, its state, and the same VRAM,
// memory and load meters with one temperature row per GPU, from the peer the
// cluster view already carries. The model kinds differ in what they serve, not
// in how a machine looks.
import clsx from "clsx";
import { MachineIcon, gpuDisplayName, machineKind } from "./MachineIcon";
import { GpuTemperature } from "./GpuTemperature";
import { Meter } from "./ModelNetworkCanvas";
import { servedSystem, sumVram } from "../lib/gpu";
import { useI18n } from "../i18n/provider";
import type { PeerView } from "../lib/types";

const statusTone: Record<string, string> = {
  ready: "bg-lime",
  loading: "bg-amber",
  starting: "bg-amber",
  error: "bg-rose",
  missing: "bg-faint",
};

export function ServingMachineCard({
  peer,
  hostname,
  status,
  statusLabel,
  device,
  detail,
  testId,
}: {
  /** The machine as `/api/ui/cluster` lists it; absent while the view has not caught up. */
  peer: PeerView | undefined;
  hostname: string;
  status: string;
  statusLabel: string;
  /** The device it runs on ("GPU 1", "CPU"), when one was chosen. */
  device?: string;
  /** One mono line under the meters: RTT, calls in flight. */
  detail?: string;
  testId?: string;
}) {
  const { t } = useI18n();
  const system = servedSystem(peer?.node?.system, peer?.node?.config);
  const gpus = system?.gpus ?? [];
  const vram = sumVram(gpus);
  const kind = machineKind(system);
  return (
    <article className="relative rounded-xl border border-line-strong bg-ink/95 p-3 shadow-panel" data-testid={testId}>
      <div className="absolute inset-x-3 top-0 h-px bg-iris/70" />
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-line bg-raised"><MachineIcon system={system} size="sm" /></span>
          <div className="min-w-0">
            <h3 className="truncate text-sm font-semibold text-fg">{hostname}</h3>
            <p className="truncate text-[10px] text-faint">{kind.label}</p>
          </div>
        </div>
        <div className="flex shrink-0 flex-col items-end gap-0.5">
          <span className="flex items-center gap-1.5 text-[11px] text-muted"><span className={clsx("h-2 w-2 rounded-full", statusTone[status] ?? "bg-faint")} />{statusLabel}</span>
          {device && <span className="font-mono text-[9px] font-semibold text-iris" data-testid={testId ? `${testId}-device` : undefined}>{device}</span>}
        </div>
      </div>
      <div className="mt-2 space-y-1.5">
        <Meter label={gpus.length > 1 ? t("canvas.vramTotal", { count: gpus.length }) : "VRAM"} used={vram ? vram.used / 1024 : null} total={vram ? vram.total / 1024 : null} unknown={!vram} />
        <Meter label={t("canvas.memory")} used={system ? system.ram.used_mb / 1024 : null} total={system ? system.ram.total_mb / 1024 : null} unknown={!system} />
        <Meter label={t("canvas.load")} used={peer?.load ?? null} total={8} detail={peer?.load == null ? t("canvas.meterUnknown") : t("canvas.inFlight", { count: peer.load })} />
      </div>
      {detail && <p className="mt-1.5 font-mono text-[0.58rem] text-faint">{detail}</p>}
      {gpus.map((g) => (
        <GpuTemperature key={g.index} gpuKind={system?.gpu_kind ?? "none"} temperature={g.temperature_c} policy={peer?.node?.thermal} label={gpus.length > 1 ? gpuDisplayName(g, gpus) : undefined} compact />
      ))}
    </article>
  );
}
