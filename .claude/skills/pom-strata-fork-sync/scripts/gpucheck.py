"""gpucheck.py <runtime> <family> <whole|split> <out.json> [sessions]   (started by gpu-check.sh, in the runtime image)

Starts the engine the way the plugin does (src/engine.rs), whole or as two stages of one machine, asks fixed prompts
greedily through the bridge and records text, token counts and speed. The model and pack paths below are the ones of
the machine this was written on (Ksia): change them, not the arguments, when a model moves."""
import json, os, signal, subprocess, sys, time, urllib.request
from pathlib import Path
rt, family, mode, out = Path(sys.argv[1]), sys.argv[2], sys.argv[3], Path(sys.argv[4])
sessions = len(sys.argv) > 5
PK = "/storage/nvme1/projects/pom-cluster-config/shared/strata/packs/"
M = {
 "flash": dict(m="/storage/nvme1/models_full/Strata/IQ3_XXS/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_XXS-0000%d-of-00002.gguf", pack=PK+"qwen3_8-flash-next-gsq-rco-iq3_xxs-00001-of-00002-8e2e8f40", exe="strata", cut=24, last=47),
 "qwen4": dict(m="/storage/nvme1/models_full/UD-IQ3_XXS/Qwen4-35B-A3B-UD-IQ3_XXS-0000%d-of-00002.gguf", pack=PK+"qwen4-35b-a3b-ud-iq3_xxs-00001-of-00002-73c50328", exe="strata-q4-lite", cut=20, last=39),
 "qwen36": dict(m="/storage/hd1/models_full/Qwen3.6-35B-A3B-UD-IQ3_XXS.gguf", pack=PK+"qwen3_6-35b-a3b-ud-q6_k-ef4ee24d", exe="strata", cut=20, last=39),
}[family]
pack, ctx = M["pack"], "16384"
def model_args(lo=None, hi=None):
    st = [] if lo is None else ["--stage-layers", f"{lo}-{hi}"]
    if family == "qwen36":
        return ["--native", M["m"], *st, "--max-context", ctx, "--prefill", "auto"]
    if family == "flash":
        a = ["--pack", pack, "--native", M["m"] % 1, *st]
        if lo is None or lo <= 1: a += ["--ple-gguf", M["m"] % 2]
        return a + ["--expert-profile", str(rt / "strata/data/expert-profile.bin"), "--expert-cache", "auto", "--prefill", "auto", "--max-context", ctx]
    t = pack + "/trunk40.gguf"
    a = ["--pack", pack, "--native", t, "--native-dense-gguf", t, *st]
    if lo is None or lo <= 1: a += ["--ple-gguf", M["m"] % 2]
    return a + ["--expert-profile", pack + "/expert-profile-40x256.bin", "--expert-cache", "auto", "--prefill", "4096", "--kv", "int8", "--max-context", ctx]
def draft_args():
    return {"flash": ["--spec", "4", "--spec-min-p", "0.5", "--mtp", "/storage/nvme1/projects/Strata-data/mtp/rt"], "qwen4": ["--spec", "2"], "qwen36": ["--mtp", "2"]}[family]
run = Path(str(out) + ".run"); run.mkdir(parents=True, exist_ok=True)
env = dict(os.environ, POM_STRATA_SESSIONS=str(run / "sessions"))
procs, res = [], {"runtime": str(rt), "family": family, "mode": mode, "answers": []}
def spawn(cmd, log, **kw):
    f = open(run / log, "w"); p = subprocess.Popen([str(c) for c in cmd], stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, cwd=run, start_new_session=True, **kw); procs.append(p); return p
cfg_env = {}
try:
    t0 = time.time()
    if mode == "split":
        spawn([rt / "engine" / M["exe"], "--serve", "--stage-serve", "127.0.0.1:7101", *model_args(0, M["cut"] - 1), "--vram-reserve-mib", "8200"], "stage0.log", env=dict(env, STRATA_STAGE_TOKEN="t" * 32))
        args = model_args(M["cut"], M["last"]) + draft_args() + ["--stage-prev", "127.0.0.1:7101"]; cfg_env = {"STRATA_STAGE_TOKEN": "t" * 32}
        for _ in range(170):
            if "READY" in (run / "stage0.log").read_text(errors="replace") or "listening" in (run / "stage0.log").read_text(errors="replace"): break
            if procs[0].poll() is not None: raise RuntimeError("stage 0 ended")
            time.sleep(1)
    else:
        args = model_args() + draft_args()
    cfg = {"exe": str(rt / "engine" / M["exe"]), "args": args, "cwd": str(run), "tokenizer": pack + "/tokenizer", "model_name": family, "log": str(run / "engine.log"), "lib_dirs": [], "port": 7100, "host": "127.0.0.1", "api_key": "k", "open_browser": False, "tool_call_recovery": True, "env": cfg_env}
    if family != "flash": cfg["arch"] = {"qwen4": "qwen4exp_q4_lite", "qwen36": "qwen35moe"}[family]
    if sessions: cfg["parallel"] = 2; cfg["pom_settings"] = {"session_save": True}
    (run / "strata.json").write_text(json.dumps(cfg))
    srv = spawn([sys.executable, rt / "pom_strata_server.py", "--engine", "strata", "--config", run / "strata.json", "--port", 7100], "server.log", env=dict(env, PYTHONPATH=f"{rt}/pylib"))
    def call(path, body=None, timeout=100):
        r = urllib.request.Request("http://127.0.0.1:7100" + path, data=None if body is None else json.dumps(body).encode(), headers={"Authorization": "Bearer k", "Content-Type": "application/json"})
        return urllib.request.urlopen(r, timeout=timeout).read().decode()
    while True:
        if srv.poll() is not None or time.time() - t0 > 260: raise RuntimeError("server not ready")
        try:
            if json.loads(call("/pom/status", timeout=5)).get("loaded"): break
        except OSError: pass
        time.sleep(1)
    res["load_s"] = round(time.time() - t0, 1)
    long = " ".join(f"Item {i}: the warehouse {i % 7} holds {i * 13 % 101} boxes of part {i * 31 % 997}." for i in range(260))
    prompts = [("short", "What is 17 * 23? Answer with the number only.", 24), ("code", "Write a Python function that returns the n-th Fibonacci number iteratively.", 96),
               ("pt", "Explique em duas frases o que é fotossíntese.", 80), ("long", long + "\n\nHow many boxes does Item 100 hold? Answer with the number only.", 24)]
    if sessions:
        base = " ".join(f"Item {i}: the warehouse {i % 7} holds {i * 13 % 101} boxes of part {i * 31 % 997}." for i in range(420))
        prompts.append(("session-1", base + "\n\nHow many boxes does Item 200 hold? Number only.", 24))
        prompts.append(("session-2", base + "\n\nHow many boxes does Item 200 hold? Number only.", 24))
    for name, prompt, n in prompts:
        body = {"prompt": prompt, "chat_template": True, "thinking": False, "max_tokens": n, "temperature": 0}
        if name.startswith("session"): body["session"] = "conv-check"
        t = time.time(); text, done, err = "", None, None
        for line in call("/pom/generate", body).splitlines():
            j = json.loads(line); text += j.get("t", ""); done = j.get("done", done); err = j.get("error", err)
        d = done or {}
        res["answers"].append({"name": name, "text": text, "error": err, "prompt": d.get("prompt_tokens"), "cached": d.get("cached_tokens"), "out": d.get("completion_tokens"), "session": d.get("session"),
            "pp_tps": (d.get("timings") or {}).get("prompt_per_second"), "tg_tps": (d.get("timings") or {}).get("predicted_per_second"), "s": round(time.time() - t, 2)})
        if name == "session-1": time.sleep(4)
    if sessions:
        res["session_files"] = sorted(f"{p.name}:{p.stat().st_size}" for p in (run / "sessions").glob("*"))
        for action in ("restore",):
            try: res[action] = json.loads(call("/pom/session", {"action": action, "filename": "conv-check.strsess"}))
            except urllib.error.HTTPError as e: res[action] = f"{e.code} {e.read().decode()[:200]}"
except Exception as e:
    res["error"] = repr(e)
finally:
    for p in reversed(procs):
        try: os.killpg(p.pid, signal.SIGTERM)
        except ProcessLookupError: pass
    for p in procs:
        try: p.wait(20)
        except subprocess.TimeoutExpired: os.killpg(p.pid, signal.SIGKILL)
    out.write_text(json.dumps(res, indent=1, ensure_ascii=False))
    print(json.dumps(res, indent=1, ensure_ascii=False)[:3500])
