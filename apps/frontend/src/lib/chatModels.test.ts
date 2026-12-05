import { describe, expect, it } from "vitest";
import { chatModelOptions, remoteLabel, remoteModels } from "./chatModels";

describe("chatModelOptions", () => {
  it("lists a deployment once, without its per-head aliases or deploy selectors", () => {
    expect(
      chatModelOptions(["Qwen_FlashNext", "Qwen_FlashNext@node-a", "Qwen_FlashNext@node-b", "other@d-1234abcd", "llama"]),
    ).toEqual(["Qwen_FlashNext", "llama"]);
  });
});

describe("remote models (plan task 6.3)", () => {
  const data = [
    { id: "llama" },
    { id: "llama@node-a" },
    { id: "llama@Lab", x_pom: { network: "Lab", network_id: "abcd", status: "available" } },
    { id: "qwen@Far", x_pom: { network: "Far", network_id: "ef01", status: "unreachable" } },
  ];
  const remote = remoteModels(data);

  it("keeps another network's model with the same name, after the own ones", () => {
    expect(chatModelOptions(data.map((d) => d.id), remote)).toEqual(["llama", "qwen@Far", "llama@Lab"]);
  });

  it("labels a remote model with its network and knows an unreachable one", () => {
    expect(remoteLabel("llama@Lab", remote)).toBe("Lab - llama");
    expect(remoteLabel("llama", remote)).toBe("llama");
    expect(remote.get("qwen@Far")?.status).toBe("unreachable");
  });
});
