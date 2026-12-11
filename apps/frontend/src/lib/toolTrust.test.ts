import { describe, expect, it } from "vitest";
import { confirmReason } from "./toolTrust";

describe("confirmReason", () => {
  it("lets tools run freely until the reply read outside text", () => {
    expect(confirmReason("harness.run_command", false, ["pom.list_models"])).toBeNull();
    expect(confirmReason("pom.edit_file", true, [])).toBe("destructive");
  });

  it("after a page, a search or a remote server, acting asks first and reading does not", () => {
    for (const earlier of [["pom.fetch"], ["pom.web_search"], ["mcp-deepwiki.ask_question"]]) {
      expect(confirmReason("harness.run_command", false, earlier)).toBe("untrusted");
      expect(confirmReason("openmausbot.run", false, earlier)).toBe("untrusted");
      expect(confirmReason("pom.add_mcp_server", false, earlier)).toBe("untrusted");
      expect(confirmReason("pom.fetch", false, earlier)).toBeNull();
      expect(confirmReason("pom.open_plugin", false, earlier)).toBeNull();
      expect(confirmReason("mcp-deepwiki.read_wiki_contents", false, earlier)).toBeNull();
    }
  });
});
