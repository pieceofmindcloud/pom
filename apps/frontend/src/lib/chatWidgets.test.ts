import { describe, expect, it } from "vitest";
import { fenceBareWidgets, isWidgetFence, plainFormValues, safeWidgetUrl, widgetTurn } from "./chatWidgets";

describe("chat widgets", () => {
  it("knows a widget block by its fence language", () => {
    expect(isWidgetFence("language-openui-lang")).toBe(true);
    expect(isWidgetFence("hljs language-openui")).toBe(true);
    expect(isWidgetFence("language-js")).toBe(false);
    expect(isWidgetFence("language-openui-langs")).toBe(false);
    expect(isWidgetFence(undefined)).toBe(false);
  });

  it("gives the model a form's values without the renderer's bookkeeping", () => {
    expect(
      plainFormValues({
        trip: { destination: { value: "Lisbon", componentType: "Input" }, days: { value: "3", componentType: "Select" } },
        $tab: "summary",
      }),
    ).toEqual({ trip: { destination: "Lisbon", days: "3" }, $tab: "summary" });
    expect(plainFormValues({})).toBeUndefined();
    expect(plainFormValues(undefined)).toBeUndefined();
  });

  it("shows the button's message and sends the form along", () => {
    expect(widgetTurn("Tell me more")).toEqual({ visibleText: "Tell me more", requestContent: "Tell me more" });
    expect(
      widgetTurn("Plan my trip", { trip: { destination: { value: "Lisbon", componentType: "Input" } } }, { source: "card" }),
    ).toEqual({
      visibleText: "Plan my trip",
      requestContent: 'Plan my trip\n\nForm values: {"trip":{"destination":"Lisbon"}}\nContext: {"source":"card"}',
    });
    expect(widgetTurn("  ")).toBeNull();
  });

  it("opens only web addresses", () => {
    expect(safeWidgetUrl("https://example.com/a")).toBe("https://example.com/a");
    expect(safeWidgetUrl("http://example.com")).toBe("http://example.com/");
    expect(safeWidgetUrl("javascript:alert(1)")).toBeNull();
    expect(safeWidgetUrl("data:text/html,hi")).toBeNull();
    expect(safeWidgetUrl("/admin-ui/config")).toBeNull();
    expect(safeWidgetUrl(42)).toBeNull();
  });

  it("fences a program the model wrote without its fence", () => {
    const bare = ['Oi!', '', 'root = Card([g])', '', 'g = TextCallout("neutral", "Tudo bem")', '', 'Até mais.'].join("\n");
    expect(fenceBareWidgets(bare)).toBe(
      ['Oi!', '', '```openui-lang', 'root = Card([g])', '', 'g = TextCallout("neutral", "Tudo bem")', '```', '', 'Até mais.'].join("\n"),
    );
  });

  it("takes the statements written before root into the program", () => {
    const bare = ['g = TextCallout("neutral", "Oi")', 'root = Card([g])'].join("\n");
    expect(fenceBareWidgets(bare)).toBe(['```openui-lang', 'g = TextCallout("neutral", "Oi")', 'root = Card([g])', '```'].join("\n"));
  });

  it("leaves fenced programs and plain text alone", () => {
    const fenced = ["```openui-lang", "root = Card([g])", "```"].join("\n");
    expect(fenceBareWidgets(fenced)).toBe(fenced);
    const code = ["```python", "root = Tk()", "```"].join("\n");
    expect(fenceBareWidgets(code)).toBe(code);
    expect(fenceBareWidgets("The root = the answer.")).toBe("The root = the answer.");
  });
});
