# Temporary probe: what a process inside the plugin AppContainer may do with pipes and NUL.
import ctypes, os, subprocess, sys
from ctypes import wintypes as w
k = ctypes.WinDLL("kernel32", use_last_error=True); a = ctypes.WinDLL("advapi32", use_last_error=True)
class SA(ctypes.Structure): _fields_ = [("n", w.DWORD), ("sd", ctypes.c_void_p), ("inherit", w.BOOL)]
k.CreateFileW.restype = k.CreateNamedPipeW.restype = k.GetCurrentProcess.restype = w.HANDLE
k.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, ctypes.c_void_p, w.DWORD, w.DWORD, w.HANDLE]
k.CreateNamedPipeW.argtypes = [w.LPCWSTR] + [w.DWORD] * 6 + [ctypes.c_void_p]
k.CreatePipe.argtypes = [ctypes.POINTER(w.HANDLE), ctypes.POINTER(w.HANDLE), ctypes.c_void_p, w.DWORD]
a.OpenProcessToken.argtypes = [w.HANDLE, w.DWORD, ctypes.POINTER(w.HANDLE)]
a.GetTokenInformation.argtypes = [w.HANDLE, ctypes.c_int, ctypes.c_void_p, w.DWORD, ctypes.POINTER(w.DWORD)]
a.ConvertStringSecurityDescriptorToSecurityDescriptorW.argtypes = [w.LPCWSTR, w.DWORD, ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p]
a.ConvertSecurityDescriptorToStringSecurityDescriptorW.argtypes = [ctypes.c_void_p, w.DWORD, w.DWORD, ctypes.POINTER(w.LPWSTR), ctypes.c_void_p]
a.ConvertSidToStringSidW.argtypes = [ctypes.c_void_p, ctypes.POINTER(w.LPWSTR)]
a.SetSecurityDescriptorDacl.argtypes = [ctypes.c_void_p, w.BOOL, ctypes.c_void_p, w.BOOL]
BAD = w.HANDLE(-1).value; tag = sys.argv[1] if len(sys.argv) > 1 else "top"
def show(name, fn):
    try: print(f"[{tag}] ok   {name}: {fn()}", flush=True)
    except BaseException as e: print(f"[{tag}] FAIL {name}: {type(e).__name__} {e}", flush=True)
def need(ok):
    if not ok: raise ctypes.WinError(ctypes.get_last_error())
def dacl():
    t = w.HANDLE(); need(a.OpenProcessToken(k.GetCurrentProcess(), 8, ctypes.byref(t)))
    b = ctypes.create_string_buffer(4096); n = w.DWORD(); need(a.GetTokenInformation(t, 6, b, 4096, ctypes.byref(n)))
    sd = ctypes.create_string_buffer(64); a.InitializeSecurityDescriptor(sd, 1)
    need(a.SetSecurityDescriptorDacl(sd, True, ctypes.c_void_p.from_buffer(b), False))
    s = w.LPWSTR(); need(a.ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, 4, ctypes.byref(s), None)); return s.value
def pipe(sddl=None):
    sa = None
    if sddl:
        sd = ctypes.c_void_p(); need(a.ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, 1, ctypes.byref(sd), None))
        sa = ctypes.byref(SA(ctypes.sizeof(SA), sd, False))
    r, x = w.HANDLE(), w.HANDLE(); need(k.CreatePipe(ctypes.byref(r), ctypes.byref(x), sa, 0)); return "created"
def named(prefix):
    n = rf"\\.\pipe\{prefix}pom-{os.getpid()}"
    h = k.CreateNamedPipeW(n, 1 | 0x80000, 8, 1, 65536, 65536, 0, None); need(h not in (None, BAD))
    c = k.CreateFileW(n, 0x40000000, 0, None, 3, 0, None); need(c not in (None, BAD)); return "both ends"
def opened(name, access):
    h = k.CreateFileW(name, access, 3, None, 3, 0, None); need(h not in (None, BAD)); return "opened"
def run(**kw): return subprocess.run([sys.executable, "-c", "print('hi')"], timeout=20, **kw)
show("windows", lambda: sys.getwindowsversion())
def in_box():
    t = w.HANDLE(); need(a.OpenProcessToken(k.GetCurrentProcess(), 8, ctypes.byref(t)))
    v, n = w.DWORD(), w.DWORD(); need(a.GetTokenInformation(t, 29, ctypes.byref(v), 4, ctypes.byref(n))); return bool(v.value)
show("IN APPCONTAINER", in_box)
show("python", lambda: sys.version)
show("default DACL", dacl)
show("CreatePipe default", pipe)
show("CreatePipe everyone + packages", lambda: pipe("D:(A;;GA;;;WD)(A;;GA;;;AC)"))
show("named pipe", lambda: named("")); show("named pipe LOCAL", lambda: named("LOCAL\\"))
for n in ("NUL", r"\\.\NUL"):
    show(n + " read", lambda: opened(n, 0x80000000)); show(n + " write", lambda: opened(n, 0x40000000))
    show(n + " attributes", lambda: opened(n, 0x80))
show("run inherit", lambda: run().returncode)
show("run PIPE", lambda: run(stdout=subprocess.PIPE).stdout)
show("run stdin PIPE only", lambda: run(input=b"x", stdout=None).returncode)
show("run PIPE no window", lambda: run(stdout=subprocess.PIPE, creationflags=0x08000200).stdout)
show("run DEVNULL", lambda: run(stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL).returncode)
def sid_of(cls):
    t = w.HANDLE(); need(a.OpenProcessToken(k.GetCurrentProcess(), 8, ctypes.byref(t)))
    b = ctypes.create_string_buffer(512); n = w.DWORD(); need(a.GetTokenInformation(t, cls, b, 512, ctypes.byref(n)))
    s = w.LPWSTR(); need(a.ConvertSidToStringSidW(ctypes.c_void_p.from_buffer(b), ctypes.byref(s))); return s.value
def fix():
    a.GetSecurityDescriptorDacl.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p]
    a.SetTokenInformation.argtypes = [w.HANDLE, ctypes.c_int, ctypes.c_void_p, w.DWORD]
    text = f"D:(A;;GA;;;SY)(A;;GA;;;{sid_of(1)})(A;;GA;;;{sid_of(31)})"
    sd = ctypes.c_void_p(); need(a.ConvertStringSecurityDescriptorToSecurityDescriptorW(text, 1, ctypes.byref(sd), None))
    present, defaulted, acl = w.BOOL(), w.BOOL(), ctypes.c_void_p()
    need(a.GetSecurityDescriptorDacl(sd, ctypes.byref(present), ctypes.byref(acl), ctypes.byref(defaulted)))
    t = w.HANDLE(); need(a.OpenProcessToken(k.GetCurrentProcess(), 0x80 | 8, ctypes.byref(t)))
    need(a.SetTokenInformation(t, 6, ctypes.byref(acl), 8)); return dacl()
if tag == "top":
    print(subprocess.run(["whoami", "/groups", "/fo", "csv", "/nh"], timeout=20).returncode, flush=True)
    show("child process", lambda: subprocess.run([sys.executable, __file__, "child"], timeout=60).returncode)
    show("FIX default DACL", fix)
    show("after fix CreatePipe", pipe); show("after fix run PIPE", lambda: run(stdout=subprocess.PIPE).stdout)
    show("after fix child", lambda: subprocess.run([sys.executable, __file__, "fixedchild"], timeout=60).returncode)
