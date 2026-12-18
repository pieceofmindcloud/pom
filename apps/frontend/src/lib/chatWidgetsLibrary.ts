/**
 * The OpenUI component library the Chat's widgets use, and the system prompt
 * that teaches it to the model. Loaded on demand (`chatWidgets.ts`): it pulls
 * OpenUI's whole chat library.
 *
 * The library is OpenUI's `openuiChatLibrary` without what does not fit this
 * Chat:
 * - images and image cards: the model would have to invent addresses, and an
 *   image fetched from an address the model wrote is a request to a third
 *   party the person did not ask for;
 * - the rarer cards, charts and inputs: every component costs prompt tokens,
 *   and the prompt is sent on every turn to models whose context may be
 *   small. The whole library's prompt is ~54k characters; this one ~20k.
 *
 * The prompt is OpenUI's own (syntax, signatures, actions, streaming rules),
 * with a preamble and examples of ours: the model answers in markdown and
 * adds a fenced widget only where a layout helps, instead of OpenUI's default
 * of answering only in widget code.
 *
 * The Chat sends the prompt from `chatWidgetsPrompt.generated.ts`, so a turn
 * does not load this module; `chatWidgetsLibrary.test.ts` fails when the two
 * differ and rewrites the file with `UPDATE_WIDGET_PROMPT=1 npm test`.
 */
import "./chatWidgetsNoDevtools";
import { openuiChatAdditionalRules, openuiChatLibrary } from "@openuidev/react-ui/genui-lib";
import type { Library } from "@openuidev/react-lang";

/** Components left out of the Chat's library (see the module comment). */
export const REMOVED_COMPONENTS = [
  "Image",
  "ImageBlock",
  "ImageGallery",
  "ImageText",
  "ImageTextLarge",
  "VisualCardItem",
  "VisualCardBlock",
  "SnippetCardItem",
  "SnippetCardBlock",
  "ContextCardItem",
  "ContextCardBlock",
  "CompositeCardItem",
  "CompositeCardBlock",
  "MetricIndicatorWithStrikethrough",
  "EditableTable",
  "Carousel",
  "SectionBlock",
  "SectionItem",
  "ScatterChart",
  "ScatterSeries",
  "Point",
  "RadarChart",
  "RadialChart",
  "SingleStackedBarChart",
  "DatePicker",
  "Slider",
  "SwitchGroup",
  "SwitchItem",
  "EntityList",
  "OptionCard",
  "OptionCards",
  "Chips",
  "ChipItem",
  "IconButton",
  "BoldText",
] as const;

let library: Library | null = null;

/** The Chat's widget library: OpenUI's chat library less `REMOVED_COMPONENTS`. */
export function widgetLibrary(): Library {
  library ??= openuiChatLibrary.extend!({ components: { remove: [...REMOVED_COMPONENTS] } }) as Library;
  return library;
}

const PREAMBLE = `You are a helpful assistant. Answer in Markdown, as usual.

You can also show widgets: interactive cards, tables, charts, metrics, steps, tabs, forms and follow-up buttons, written in openui-lang, a small declarative UI language described below. A widget is a fenced code block whose language is \`openui-lang\`, inside your Markdown answer:

\`\`\`openui-lang
root = Card([...])
...
\`\`\`

When to use a widget:
- Use one when a layout reads better than prose: numbers to compare or follow over time (charts, metric cards), structured data (tables), ordered procedures (steps), alternatives side by side (tabs), information to collect from the user (a form), or next questions to offer (follow-ups).
- Do NOT use one for greetings, short answers, explanations, opinions, code or anything that reads fine as text. Most answers need no widget.
- At most one widget per answer. Text before or after it is shown normally; do not repeat in prose what the widget shows.
- Never invent data to fill a widget. Use only figures from the conversation, from tool results or that you know to be true; if you have none, answer in text.
- Write labels and text inside the widget in the user's language.
- Outside the fence, never write openui-lang. Inside the fence, write only openui-lang: no Markdown fences, comments or prose.`;

/** Short examples in the Chat's style: prose around one fenced widget. */
export const WIDGET_EXAMPLES = [
  `Example 1 — Figures to compare (the user gave the numbers):

Here is the comparison of the three quarters:

\`\`\`openui-lang
root = Card([header, kpis, chart, followUps])
header = CardHeader("Revenue by quarter", "Q1 to Q3")
kpis = OverviewCardBlock([k1, k2], "grid", true)
k1 = OverviewCardItem("total", k1top, k1value)
k1top = IconText(k1icon, "neutral", "m", "Total", "Q1-Q3", false, "vertical")
k1icon = Icon("circle-dollar-sign", "finance")
k1value = MetricIndicatorInline("$410k", "revenue")
k2 = OverviewCardItem("growth", k2top, k2value)
k2top = IconText(k2icon, "neutral", "m", "Growth", "Q1 to Q3", false, "vertical")
k2icon = Icon("trending-up", "charts")
k2value = MetricIndicatorInline("+40%", "", { direction: "up", value: 40 })
chart = BarChart(["Q1", "Q2", "Q3"], [revenue], "grouped", "Quarter", "Revenue ($k)")
revenue = Series("Revenue", [120, 122, 168])
followUps = FollowUpBlock([fu1, fu2])
fu1 = FollowUpItem("Why did Q3 grow so much?")
fu2 = FollowUpItem("Project Q4")
\`\`\`

Q3 alone brought 41% of the period's revenue.`,
  `Example 2 — A procedure:

\`\`\`openui-lang
root = Card([header, steps])
header = CardHeader("Install the CLI", "Three steps")
steps = Steps([s1, s2, s3])
s1 = StepsItem("Download", "Get the package for your system from the releases page.")
s2 = StepsItem("Install", "Run the installer and accept the defaults.")
s3 = StepsItem("Check", "Run \`tool --version\` in a new terminal.")
\`\`\``,
  `Example 3 — Information to collect from the user:

\`\`\`openui-lang
root = Card([header, form])
header = CardHeader("Plan your trip", "Tell me a few details")
form = Form("trip", buttons, [destination, days])
destination = FormControl("Destination", Input("destination", "City or country", "text", { required: true }))
days = FormControl("Days", Select("days", [d3, d7], "How long?", { required: true }))
d3 = SelectItem("3", "3 days")
d7 = SelectItem("7", "A week")
buttons = Buttons([submit])
submit = Button("Plan it", @ToAssistant("Plan my trip with these details"), "primary")
\`\`\``,
];

/** OpenUI's chat rules that still apply here: none about removed components, none that asks for made-up data. */
function keptRules(): string[] {
  // A plural counts too ("gray ContextCardItems").
  const removed = new RegExp(`\\b(${REMOVED_COMPONENTS.join("|")})s?\\b`);
  return openuiChatAdditionalRules.filter(
    (rule) => !removed.test(rule) && !/realistic\/plausible data/i.test(rule) && !/^Every response is a single Card/i.test(rule),
  );
}

const OWN_RULES = [
  "Inside a widget, root is always a single Card(children); children stack vertically. Card is the only layout container.",
  "Only add a Button with @OpenUrl for an address the user gave or a tool returned; never make one up.",
  "If a widget is not worth it, answer in plain Markdown. Plain Markdown is always a correct answer.",
];

let prompt: string | null = null;

/** The system prompt that teaches the model the widgets. */
export function widgetSystemPrompt(): string {
  prompt ??= widgetLibrary().prompt({
    preamble: PREAMBLE,
    examples: WIDGET_EXAMPLES,
    additionalRules: [...keptRules(), ...OWN_RULES],
  });
  return prompt;
}
