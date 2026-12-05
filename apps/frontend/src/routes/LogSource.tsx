/**
 * One log source of the Logs screen: llama.cpp, or a plugin service that
 * publishes a log (`lib/logsHub.ts`). An admin picks the machine (`?node=`);
 * another machine's log is read through this node, which forwards it signed.
 * The lines are drawn on the shared `Terminal`.
 */
import { useLocation, useSearchParams } from "react-router-dom";
import { Badge, Select } from "../components/ui";
import { Terminal } from "../components/Terminal";
import { useLogSources } from "../components/LogsTabs";
import { LLAMA_CPP_SOURCE, sourceOfPath } from "../lib/logsHub";
import { useLogSource } from "../lib/queries";
import { useI18n } from "../i18n/provider";
import { num } from "../lib/format";

export function LogSource() {
  const { t } = useI18n();
  const { pathname } = useLocation();
  const [params, setParams] = useSearchParams();
  const code = sourceOfPath(pathname) ?? LLAMA_CPP_SOURCE;
  const { sources, selfId } = useLogSources();
  const source = sources.find((entry) => entry.code === code);
  const machines = source?.machines ?? [];
  const asked = params.get("node");
  const nodeId =
    (asked && machines.some((m) => m.nodeId === asked) && asked) ||
    (machines.some((m) => m.nodeId === selfId) ? selfId : machines[0]?.nodeId);
  const remote = nodeId && nodeId !== selfId ? nodeId : undefined;
  const log = useLogSource(code, remote, Boolean(nodeId));
  const name = source?.name ?? code;
  const machineName = machines.find((m) => m.nodeId === nodeId)?.name;

  function pick(next: string) {
    const copy = new URLSearchParams(params);
    copy.set("node", next);
    setParams(copy, { replace: true });
  }

  // All log: the tab already names the source, so the machine, the state and
  // the engine's facts ride the terminal's bar instead of a title and a panel.
  const engine = log.data?.engine;
  return (
    <div className="flex h-full min-h-0 flex-col bg-black">
      <Terminal
        testId="log-source-terminal"
        lines={log.data?.lines ?? []}
        loading={log.isLoading}
        error={log.isError}
        notice={log.isError ? String((log.error as Error)?.message ?? log.error) : log.data?.previous_run ? t("logs.previousRun") : undefined}
        empty={{ title: t("logs.emptyTitle", { name }), hint: t("logs.emptyHint") }}
        toolbar={
          <>
            {log.data && (
              <Badge tone={log.data.running ? "aqua" : "neutral"}>
                {log.data.running ? t("logs.running") : log.data.stopped ? t("logs.stopped") : t("logs.notRunning")}
              </Badge>
            )}
            {machines.length > 1 ? (
              <label className="min-w-[10rem] max-w-[16rem]">
                <span className="sr-only">{t("logs.machine")}</span>
                <Select compact aria-label={t("logs.machine")} value={nodeId ?? ""} onChange={(event) => pick(event.target.value)}>
                  {machines.map((m) => (
                    <option key={m.nodeId} value={m.nodeId}>
                      {m.name}
                      {m.nodeId === selfId ? ` (${t("logs.thisMachine")})` : ""}
                    </option>
                  ))}
                </Select>
              </label>
            ) : (
              machineName && <span className="font-mono text-slate-400">{machineName}</span>
            )}
            {engine && (
              <dl data-testid="engine-facts" className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-0.5 font-mono text-[0.7rem] text-slate-400">
                <div className="flex min-w-0 gap-1"><dt className="text-slate-600">{t("logs.factModel")}</dt><dd className="truncate text-slate-300">{engine.model || "—"}</dd></div>
                <div className="flex gap-1"><dt className="text-slate-600">{t("logs.factContext")}</dt><dd className="text-slate-300">{engine.n_ctx != null ? num(engine.n_ctx) : "—"}</dd></div>
                <div className="flex gap-1"><dt className="text-slate-600">{t("logs.factInFlight")}</dt><dd className="text-slate-300">{engine.in_flight ?? "—"}</dd></div>
                <div className="hidden gap-1 sm:flex"><dt className="text-slate-600">{t("logs.factRuntime")}</dt><dd className="text-slate-300">{engine.runtime || "—"}</dd></div>
              </dl>
            )}
          </>
        }
      />
    </div>
  );
}
