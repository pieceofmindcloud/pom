const { port, token } = JSON.parse(process.argv[2]);
const headers = { "x-pom-plugin-token": token, "x-forwarded-prefix": "/api/ui/plugins/x/proxy" };
let last;
for (let i = 0; i < 150; i++) {
  try {
    const r = await fetch(`http://127.0.0.1:${port}/`, { headers });
    const t = await r.text();
    const now = `${r.status} ${t.length} bytes ${t.slice(0, 160).replace(/\s+/g, " ")}`;
    if (now !== last) console.log("GET /", i, now);
    last = now;
    if (r.status < 400) process.exit(0);
  } catch (e) { if (last !== e.message) console.log(i, last = e.message); }
  await new Promise((r) => setTimeout(r, 1000));
}
process.exit(1);
