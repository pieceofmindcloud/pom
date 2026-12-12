// An audio deployment on the Dashboard, drawn like the image map: the model
// bar on top (LLMs, image and audio models, each with its icon) and one card
// per machine serving the whisper file, with the same machine meters as the
// LLM map (VRAM, memory, load, temperature).
import clsx from "clsx";
import { useI18n } from "../i18n/provider";
import type { PeerView } from "../lib/types";
import { deviceLabel, type AudioDeployment } from "./AudioDeployStudio";
import { ModelChips, type ChipModel } from "./ImagePipelineMap";
import { ServingMachineCard } from "./ServingMachineCard";

/** The chip id of an audio deployment in the map's bar. */
export function audioModelId(deployId: string): string {
  return `audio:${deployId}`;
}

/** The deploy id an `audio:` chip names, or null for any other chip. */
export function deployIdOfAudioModel(model: string | null | undefined): string | null {
  return model?.startsWith("audio:") ? model.slice("audio:".length) : null;
}

export function AudioPipelineMap({
  deployment,
  models,
  onModelChange,
  peers = [],
}: {
  deployment: AudioDeployment;
  models: ChipModel[];
  onModelChange: (id: string) => void;
  peers?: PeerView[];
}) {
  const { t } = useI18n();
  const ready = deployment.replicas.filter((r) => r.status === "ready").length;
  return (
    <section className="relative flex h-full min-h-0 w-full flex-col overflow-auto bg-[radial-gradient(circle_at_1px_1px,rgba(91,78,255,.16)_1px,transparent_0)] p-4" style={{ backgroundSize: "18px 18px" }} data-testid="audio-pipeline-map">
      <div className="mb-4 flex flex-wrap items-center gap-2 self-start rounded-xl border border-line bg-ink/90 p-1.5 shadow-panel">
        <ModelChips models={models} selected={audioModelId(deployment.deploy_id)} onChange={onModelChange} />
        <span className={clsx("rounded-md px-2 py-1 text-[0.68rem]", deployment.serving ? "bg-aqua/15 text-aqua" : "bg-amber/15 text-amber")}>
          {t("audioMap.coverage", { ready, total: deployment.replicas.length })}
        </span>
      </div>
      <div className="w-[17rem] rounded-xl border border-line bg-surface/80 p-3">
        <p className="eyebrow">{t("audioMap.stage")}</p>
        <p className="mb-2 truncate font-mono text-[0.66rem] text-muted" title={deployment.file}>{deployment.file}</p>
        <div className="space-y-2">
          {deployment.replicas.map((replica) => (
            <ServingMachineCard
              key={replica.node_id}
              testId={`audio-replica-${replica.node_id}`}
              peer={peers.find((p) => p.node_id === replica.node_id)}
              hostname={replica.hostname}
              status={replica.status}
              statusLabel={replica.status}
              device={replica.device ? deviceLabel(replica.device, t) : undefined}
              detail={replica.in_flight != null ? t("canvas.inFlight", { count: replica.in_flight }) : undefined}
            />
          ))}
          {deployment.replicas.length === 0 && <p className="text-[0.66rem] text-rose">{t("imageMap.noReplica")}</p>}
        </div>
      </div>
      <p className="mt-3 text-[0.66rem] text-faint">{t("audioMap.routing")}</p>
    </section>
  );
}
