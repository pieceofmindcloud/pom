# Strata's own winjob.py in a process whose default permissions leave it out: same error as the user's, then fixed.
import subprocess, sys
import pom_winpipe as P
import winjob
print("in AppContainer:", bool(P._token_sid(31)), flush=True)
def start(label):
    try:
        c = winjob.start_contained([sys.executable, "-c", "print('ran')"], stdout=subprocess.PIPE)
        print(label, "->", c.communicate(timeout=30)[0].strip(), flush=True)
    except OSError as e:
        print(label, "-> FAILED:", str(e)[:120], flush=True)
start("untouched")
P._set_default_dacl(["SY"])
# v1.0.28: a pipe with its own descriptor, nothing else
P._winapi.CreatePipe = lambda a, size: P._dacl(size)
start("1.0.28, locked out")
P.install(); P._chosen = "dacl"
winjob._resume = P.resumer(winjob._resume)
start("kept handle only, permissions still wrong")
P._chosen = None
start("new version")
print("method:", P._chosen, flush=True)
winjob._resume = winjob._resume.__closure__[0].cell_contents
start("permissions mended, Strata's own resume")
