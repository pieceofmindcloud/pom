"""gpu-compare.py <folder>: the old runtime's answers beside the new one's (old-*.json, new-*.json of gpu-check.sh)."""
import json,sys,glob,os
g=sys.argv[1]
for f in sorted(glob.glob(g+"/new-*.json")):
    o=f.replace("/new-","/old-"); n=json.load(open(f)); b=json.load(open(o)) if os.path.isfile(o) else None
    print("==",os.path.basename(f)[4:-5],"load",(b or {}).get("load_s"),"->",n.get("load_s"),"| err",(b or {}).get("error"),"->",n.get("error"))
    for i,a in enumerate(n["answers"]):
        x=b["answers"][i] if b and i<len(b["answers"]) else {}
        print("  %-10s %s cached %s->%s pp %s->%s tg %s->%s %s"%(a["name"],"SAME" if x.get("text")==a["text"] else "DIFF",x.get("cached"),a["cached"],x.get("pp_tps"),a["pp_tps"],x.get("tg_tps"),a["tg_tps"],a["error"] or ""), "" if x.get("text")==a["text"] else "\n     old: %r\n     new: %r"%((x.get("text") or "")[:260],a["text"][:260]))
    for k in ("session_files","restore"):
        if k in n: print("  ",k,(b or {}).get(k),"->",n[k])
