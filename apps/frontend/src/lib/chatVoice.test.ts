import { describe, expect, it } from "vitest";
import { splitVoice } from "./chatVoice";

describe("splitVoice", () => {
  it("takes the spoken parts out of the text", () => {
    expect(splitVoice("Achei o projeto.\n\n[voice] Achei. [/voice]")).toEqual({ text: "Achei o projeto.", voice: ["Achei."] });
    expect(splitVoice("[voice]Um.[/voice]\n\n\n\nmeio\n[VOICE]Dois.[/VOICE]")).toEqual({ text: "meio", voice: ["Um.", "Dois."] });
  });

  it("hides an open part and a tag still being written", () => {
    expect(splitVoice("Texto [voice] falando agora")).toEqual({ text: "Texto", voice: ["falando agora"] });
    expect(splitVoice("Texto [vo")).toEqual({ text: "Texto", voice: [] });
    expect(splitVoice("[voice] Fim. [/voi")).toEqual({ text: "", voice: ["Fim."] });
    expect(splitVoice("Texto [")).toEqual({ text: "Texto", voice: [] });
  });

  it("leaves a reply without parts as it is", () => {
    expect(splitVoice("Sem marca [link](x)")).toEqual({ text: "Sem marca [link](x)", voice: [] });
  });
});
