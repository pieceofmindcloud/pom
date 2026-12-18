/**
 * Keeps OpenUI's development inspector off the panel.
 *
 * `@openuidev/react-lang` mounts its "Inspect" widget on the page when loaded
 * in a development build (`npm run dev`), unless this flag is already set. A
 * production build drops that code; the dev server would draw a floating tool
 * over the panel's own screens. Imported before any OpenUI module.
 */
(globalThis as Record<symbol, unknown>)[Symbol.for("openui.devtools.autoMount")] = true;

export {};
