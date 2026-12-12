// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { unknownToolText } from "./Chat";

describe("unknownToolText", () => {
  it("names the tools that match what the model asked for first", () => {
    const text = unknownToolText("DeepWiki", ["pom__plugins", "mcp-deepwiki__ask_question", "pom__open_plugin", "mcp-deepwiki__read_wiki_contents"]);
    expect(text).toContain('for "DeepWiki": mcp-deepwiki__ask_question, mcp-deepwiki__read_wiki_contents');
    expect(text).toContain("pom__open_plugin");
  });

  it("without a match lists what it has", () => {
    const text = unknownToolText("Weather", ["pom__plugins"]);
    expect(text).not.toContain("for \"Weather\"");
    expect(text).toContain("Tools: pom__plugins.");
  });
});
