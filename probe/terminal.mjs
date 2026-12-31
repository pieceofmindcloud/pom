import { createRequire } from "node:module";
import path from "node:path";
const require = createRequire(path.join(process.cwd(), "x.js"));
const WebSocket = require("ws");
const { port, token } = JSON.parse(process.argv[2]);
const headers = { "x-pom-plugin-token": token };
const h = await fetch(`http://127.0.0.1:${port}/health`, { headers });
console.log("health", h.status, await h.text());
for (let i = 0; i < 90; i++) {
  const a = await (await fetch(`http://127.0.0.1:${port}/agents`, { headers })).json();
  if (["ready", "error"].includes(a.state) || i === 89) { console.log("agents", JSON.stringify(a)); break; }
  await new Promise((r) => setTimeout(r, 1000));
}
const ws = new WebSocket(`ws://127.0.0.1:${port}/terminal?cols=100&rows=30`, { headers });
let out = "";
ws.on("message", (d) => { out += d; });
ws.on("close", (c, r) => console.log("ws closed", c, String(r)));
ws.on("error", (e) => console.log("ws error", e.message));
await new Promise((r) => setTimeout(r, 15000));
const text = out.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, "").replace(/\x1b\][^\x07]*\x07/g, "");
console.log("terminal bytes", out.length, "\n", text.slice(-1500));
process.exit(out.length > 200 ? 0 : 1);
