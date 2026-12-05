import postcss from "postcss";
import { describe, expect, it } from "vitest";
import containerScreens from "../../postcss-container-screens.js";

const run = (css: string) => postcss([containerScreens()]).process(css, { from: undefined }).css.replace(/\s+/g, " ").trim();

describe("container screens", () => {
  it("turns a width media query into a container query, keeping the media query for browsers without them", () => {
    expect(run("@media (min-width: 640px) { .sm\\:flex { display: flex } }")).toBe(
      "@supports not (container-type: inline-size) { @media (min-width: 640px) { .sm\\:flex { display: flex } } } " +
        "@supports (container-type: inline-size) { @container (min-width: 640px) { .sm\\:flex { display: flex } } }",
    );
  });

  it("rewrites Tailwind's max- variants as a negated container query", () => {
    expect(run("@media not all and (min-width: 768px) { .a { color: red } }")).toContain("@container not (min-width: 768px)");
  });

  it("leaves every other media query alone", () => {
    const css = "@media (prefers-reduced-motion: reduce) { .a { animation: none } }";
    expect(run(css)).toBe(css);
  });
});
