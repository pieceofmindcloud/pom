import { describe, expect, it } from "vitest";
import { defaultEngineRunsModel, serviceGpus, inferenceServicesOf, serviceCutsRanges, serviceRunsModel, serviceRunsSlices, serviceTakesDraft, type InferenceServiceEntry } from "./inferenceServices";
import type { PeerView } from "./types";

const peer = (node_id: string, services: unknown[]) =>
  ({ node_id, node: { plugin_services: services } }) as unknown as PeerView;

describe("inferenceServicesOf", () => {
  it("groups inference services by plugin and keeps the machines that can take a model", () => {
    const services = inferenceServicesOf([
      peer("a", [
        { plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "ready", architectures: ["qwen4exp"] },
        { plugin_code: "qdrant", id: "rag", kind: "rag", name: "Qdrant", status: "ready" },
      ]),
      peer("b", [{ plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "error" }]),
      peer("c", [{ plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "starting" }]),
      peer("d", []),
    ]);
    expect(services).toEqual([
      { code: "strata", name: "Strata", architectures: ["qwen4exp"], settings: [], pomSettings: [], nodeIds: ["a", "c"], stages: false, stageArchitectures: [], stageRanges: [], draftArchitectures: [],
        hfArchitectures: [], folderFormats: [], basaltArchitectures: [], gpuComputeCapabilities: [], vision: false },
    ]);
    expect(serviceRunsModel(services[0], "qwen4exp")).toBe(true);
    expect(serviceRunsModel(services[0], "llama")).toBe(false);
    expect(serviceRunsModel(services[0], null)).toBe(false);
  });

  it("offers the settings of every machine when the plugin versions differ", () => {
    const [vllm] = inferenceServicesOf([
      peer("old", [{ plugin_code: "vllm", id: "vllm", kind: "inference", name: "vLLM", status: "ready",
        settings: [{ key: "cpu_offload_gb" }] }]),
      peer("new", [{ plugin_code: "vllm", id: "vllm", kind: "inference", name: "vLLM", status: "ready",
        settings: [{ key: "cpu_offload_gb" }, { key: "ngram_table" }] }]),
    ]);
    expect(vllm.settings.map((setting) => setting.key)).toEqual(["cpu_offload_gb", "ngram_table"]);
  });

  it("marks a service whose engine runs slices", () => {
    const services = inferenceServicesOf([
      peer("a", [{ plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "ready" }]),
      peer("b", [{ plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "ready", stages: true, pom_settings: ["hidden_state_dtype"] }]),
    ]);
    expect(services[0].stages).toBe(true);
    expect(services[0].pomSettings).toEqual(["hidden_state_dtype"]);
    expect(services[0].nodeIds).toEqual(["a", "b"]);
  });

  it("takes a drafter file only for the architectures the service names", () => {
    const [strata] = inferenceServicesOf([
      peer("a", [{ plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "ready",
        architectures: ["qwen4exp", "deepseek41"], draft_architectures: ["deepseek41"] }]),
    ]);
    expect(serviceTakesDraft(strata, "deepseek41")).toBe(true);
    expect(serviceTakesDraft(strata, "qwen4exp")).toBe(false);
    expect(serviceTakesDraft(strata, null)).toBe(false);
  });

  it("runs slices only of the architectures the service names for them", () => {
    const [strata] = inferenceServicesOf([
      peer("a", [{ plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "ready", stages: true,
        architectures: ["qwen4exp", "qwen35moe"], stage_architectures: ["qwen4exp"] }]),
    ]);
    expect(strata.stageArchitectures).toEqual(["qwen4exp"]);
    expect(serviceRunsSlices(strata, "qwen4exp")).toBe(true);
    // Qwen3.6 runs on Strata as the whole model only
    expect(serviceRunsModel(strata, "qwen35moe")).toBe(true);
    expect(serviceRunsSlices(strata, "qwen35moe")).toBe(false);
    // a service that names no stage architectures runs every one of its architectures in slices
    expect(serviceRunsSlices({ ...strata, stageArchitectures: [] }, "qwen35moe")).toBe(true);
  });

  it("does not offer a service no machine can run now", () => {
    expect(
      inferenceServicesOf([
        peer("a", [{ plugin_code: "strata", id: "strata", kind: "inference", name: "Strata", status: "error" }]),
      ]),
    ).toEqual([]);
  });

  it("is empty without peers", () => {
    expect(inferenceServicesOf(undefined)).toEqual([]);
  });

  it("cuts ranges of the whole model only for the architectures the service names", () => {
    const [strata] = inferenceServicesOf([peer("a", [{ plugin_code: "strata", name: "Strata", kind: "inference", status: "ready",
      stages: true, architectures: ["qwen4exp", "qwen35moe"], stage_ranges: ["qwen4exp"] }])]);
    expect(strata.stageRanges).toEqual(["qwen4exp"]);
    expect(serviceCutsRanges(strata, "qwen4exp")).toBe(true);
    expect(serviceCutsRanges(strata, "qwen35moe")).toBe(false);
    expect(serviceCutsRanges(strata, null)).toBe(false);
  });

  it("serves ranges the node cuts for a service that runs slices and names no stage_ranges", () => {
    const [avalon] = inferenceServicesOf([peer("a", [{ plugin_code: "avalon", name: "Avalon", kind: "inference", status: "ready",
      stages: true, architectures: ["qwen4exp"], stage_architectures: ["qwen4exp"] }])]);
    expect(serviceCutsRanges(avalon, "qwen4exp")).toBe(true);
    expect(serviceCutsRanges(avalon, "deepseek4")).toBe(false);
    expect(serviceCutsRanges(avalon, null)).toBe(false);
  });
});

describe("serviceRunsModel and Hugging Face folders", () => {
  const service = { architectures: ["qwen35"], hfArchitectures: ["qwen3_5"] } as unknown as InferenceServiceEntry;
  it("matches a folder by its model_type and a GGUF by its architecture", () => {
    expect(serviceRunsModel(service, "qwen3_5", "safetensors")).toBe(true);
    expect(serviceRunsModel(service, "qwen35", "safetensors")).toBe(false);
    expect(serviceRunsModel(service, "qwen35", null)).toBe(true);
    expect(defaultEngineRunsModel("safetensors")).toBe(false);
    expect(defaultEngineRunsModel("basalt")).toBe(false);
    expect(defaultEngineRunsModel(null)).toBe(true);
  });
});

describe("serviceRunsModel and model package folders", () => {
  const service = { architectures: ["qwen35"], hfArchitectures: ["qwen3_5"], folderFormats: ["s1s2"] } as unknown as InferenceServiceEntry;
  it("matches a package by its format, whatever its architecture says", () => {
    expect(serviceRunsModel(service, "s1s2", "s1s2")).toBe(true);
    expect(serviceRunsModel(service, "qwen35", "s1s2")).toBe(true);
    expect(serviceRunsModel(service, "s1s2", "other")).toBe(false);
    expect(serviceRunsModel(service, "s1s2", null)).toBe(false);
    expect(defaultEngineRunsModel("s1s2")).toBe(false);
  });

  it("collects the formats of every machine that runs the service", () => {
    const [entry] = inferenceServicesOf([
      peer("a", [{ plugin_code: "s1s2", id: "s1s2", kind: "inference", name: "S1S2", status: "ready", folder_formats: ["s1s2"] }]),
      peer("b", [{ plugin_code: "s1s2", id: "s1s2", kind: "inference", name: "S1S2", status: "ready" }]),
    ]);
    expect(entry.folderFormats).toEqual(["s1s2"]);
  });
});

describe("serviceRunsModel and Basalt packs", () => {
  const service = { architectures: ["qwen4exp"], hfArchitectures: [], basaltArchitectures: ["gemma4"] } as unknown as InferenceServiceEntry;
  it("matches a pack by basalt_architectures only", () => {
    expect(serviceRunsModel(service, "gemma4", "basalt")).toBe(true);
    expect(serviceRunsModel(service, "qwen4exp", "basalt")).toBe(false);
  });
});

describe("serviceGpus", () => {
  const gpus = [
    { index: 0, compute_capability: "8.6" },
    { index: 1, compute_capability: "12.0" },
    { index: 2 },
  ];
  it("keeps the listed capabilities and the unknown ones", () => {
    expect(serviceGpus({ gpuComputeCapabilities: ["12.0", "12.1"] }, gpus).map((g) => g.index)).toEqual([1, 2]);
    expect(serviceGpus({ gpuComputeCapabilities: [] }, gpus)).toHaveLength(3);
    expect(serviceGpus(null, gpus)).toHaveLength(3);
  });
});
