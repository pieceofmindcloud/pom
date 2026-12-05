/**
 * Turns the width media queries of the built CSS (Tailwind's `sm:`, `md:`,
 * `lg:`... and any `@media (min-width/max-width: Npx)` of `src/index.css`)
 * into container queries, so a screen drawn inline in a dock window follows
 * the window's width instead of the browser's (`src/lib/inlineWindow.tsx`).
 *
 * `body` is a size container (`index.css`), so outside a window the nearest
 * container is the viewport's width and nothing changes; a window's body is a
 * container of its own. A browser without container queries (the WebKit of
 * macOS 12) keeps the original media query, through `@supports`, and its
 * windows stay in iframes (`windows.tsx`).
 */
const WIDTH_ONLY = /^(not all and )?\(\s*(min|max)-width:\s*[\d.]+px\s*\)(\s*and\s*\(\s*(min|max)-width:\s*[\d.]+px\s*\))*$/;
const MODERN = "(container-type: inline-size)";
const LEGACY = "not (container-type: inline-size)";

export default function containerScreens() {
  return {
    postcssPlugin: "container-screens",
    OnceExit(root, { AtRule }) {
      root.walkAtRules("media", (rule) => {
        const parent = rule.parent;
        if (parent?.type === "atrule" && parent.name === "supports" && parent.params.includes("container-type")) return;
        const params = rule.params.trim();
        if (!WIDTH_ONLY.test(params)) return;
        const container = new AtRule({ name: "container", params: params.replace(/^not all and /, "not ") });
        rule.each((node) => {
          container.append(node.clone());
        });
        const modern = new AtRule({ name: "supports", params: MODERN });
        modern.append(container);
        const legacy = new AtRule({ name: "supports", params: LEGACY });
        rule.before(legacy);
        legacy.after(modern);
        rule.remove();
        legacy.append(rule);
      });
    },
  };
}
containerScreens.postcss = true;
