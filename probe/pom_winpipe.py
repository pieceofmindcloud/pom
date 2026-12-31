"""Pipes for the runtime's Python on a Windows that refuses CreatePipe.

The POM runs a plugin, and so this Python and the engine, inside an
AppContainer. On some Windows 11 machines CreatePipe answers "access denied"
there, and `subprocess` makes every pipe with it: Strata's server could start
neither the image encoder nor the engine. `install()` keeps CreatePipe as the
first choice and, only when it is refused, tries in order:

1. CreatePipe with a security descriptor that names this user and this
   AppContainer, instead of the token's default one;
2. a named pipe under `\\\\.\\pipe\\LOCAL\\`, the names an AppContainer may use;
3. a connected pair of loopback sockets, which a child reads and writes as a
   file like any pipe.

The first one that works is used from then on, and the choice is written to
stderr (the Strata log) once. `subprocess.DEVNULL` gets the same care: where the
null device is refused, an empty temporary file stands in for it.

scripts/build-runtime.sh puts this file and a `sitecustomize.py` that calls
`install()` in the Windows runtime's site-packages, so every Python process of
the runtime has it. Elsewhere nothing here runs.
"""

from __future__ import annotations

import os
import subprocess
import sys

METHODS = ("dacl", "named", "socket")
_chosen: str | None = None

if os.name == "nt":
    import _winapi
    import ctypes
    import socket
    import tempfile
    import uuid
    from ctypes import wintypes as w

    _k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _adv = ctypes.WinDLL("advapi32", use_last_error=True)
    _ws2 = ctypes.WinDLL("ws2_32", use_last_error=True)
    _INVALID = ctypes.c_void_p(-1).value

    class _SecurityAttributes(ctypes.Structure):
        _fields_ = [("length", w.DWORD), ("descriptor", ctypes.c_void_p), ("inherit", w.BOOL)]

    _k32.GetCurrentProcess.restype = w.HANDLE
    _k32.CloseHandle.argtypes = [w.HANDLE]
    _k32.LocalFree.argtypes = [ctypes.c_void_p]
    _k32.CreatePipe.argtypes = [ctypes.POINTER(w.HANDLE), ctypes.POINTER(w.HANDLE), ctypes.c_void_p, w.DWORD]
    _k32.CreateNamedPipeW.argtypes = [w.LPCWSTR] + [w.DWORD] * 6 + [ctypes.c_void_p]
    _k32.CreateNamedPipeW.restype = w.HANDLE
    _k32.CreateFileW.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, ctypes.c_void_p, w.DWORD, w.DWORD, w.HANDLE]
    _k32.CreateFileW.restype = w.HANDLE
    _adv.OpenProcessToken.argtypes = [w.HANDLE, w.DWORD, ctypes.POINTER(w.HANDLE)]
    _adv.GetTokenInformation.argtypes = [w.HANDLE, ctypes.c_int, ctypes.c_void_p, w.DWORD, ctypes.POINTER(w.DWORD)]
    _adv.ConvertSidToStringSidW.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
    _adv.ConvertStringSecurityDescriptorToSecurityDescriptorW.argtypes = [
        w.LPCWSTR, w.DWORD, ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p]
    _ws2.WSASocketW.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_void_p, w.DWORD, w.DWORD]
    _ws2.WSASocketW.restype = ctypes.c_void_p

    def _need(ok) -> None:
        if not ok:
            raise ctypes.WinError(ctypes.get_last_error())

    def _token_sid(information: int) -> str | None:
        """The SID a TOKEN_* structure starts with: 1 is the user, 31 the AppContainer (none outside one)."""
        token = w.HANDLE()
        _need(_adv.OpenProcessToken(_k32.GetCurrentProcess(), 0x8, ctypes.byref(token)))
        try:
            buffer = (ctypes.c_void_p * 64)()
            size = w.DWORD()
            _need(_adv.GetTokenInformation(token, information, buffer, ctypes.sizeof(buffer), ctypes.byref(size)))
        finally:
            _k32.CloseHandle(token)
        if not buffer[0]:
            return None
        text = ctypes.c_void_p()
        _need(_adv.ConvertSidToStringSidW(buffer[0], ctypes.byref(text)))
        try:
            return ctypes.wstring_at(text.value)
        finally:
            _k32.LocalFree(text)

    class _Security:
        """SECURITY_ATTRIBUTES open to this user, SYSTEM and this AppContainer; the handles are not inherited."""

        def __init__(self):
            sids = ["SY", _token_sid(1), _token_sid(31)]
            sddl = "D:" + "".join(f"(A;;GA;;;{sid})" for sid in sids if sid)
            self.descriptor = ctypes.c_void_p()
            _need(_adv.ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl, 1, ctypes.byref(self.descriptor), None))
            self.attributes = _SecurityAttributes(ctypes.sizeof(_SecurityAttributes), self.descriptor, False)

        def __enter__(self):
            return ctypes.byref(self.attributes)

        def __exit__(self, *_):
            _k32.LocalFree(self.descriptor)

    def _dacl(size: int) -> tuple[int, int]:
        read, write = w.HANDLE(), w.HANDLE()
        with _Security() as security:
            _need(_k32.CreatePipe(ctypes.byref(read), ctypes.byref(write), security, size))
        return read.value, write.value

    def _named(size: int) -> tuple[int, int]:
        name = rf"\\.\pipe\LOCAL\pom-strata-{os.getpid()}-{uuid.uuid4().hex}"
        size = size or 65536
        with _Security() as security:
            # PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE; bytes, blocking, no remote clients; one instance
            read = _k32.CreateNamedPipeW(name, 0x1 | 0x80000, 0x8, 1, size, size, 0, security)
            _need(read not in (None, _INVALID))
            write = _k32.CreateFileW(name, 0x40000000, 0, security, 3, 0, None)   # GENERIC_WRITE, OPEN_EXISTING
            if write in (None, _INVALID):
                error = ctypes.get_last_error()
                _k32.CloseHandle(read)
                raise ctypes.WinError(error)
        return read, write

    def _plain_socket() -> socket.socket:
        # no WSA_FLAG_OVERLAPPED (a child uses it with plain ReadFile/WriteFile); WSA_FLAG_NO_HANDLE_INHERIT
        handle = _ws2.WSASocketW(socket.AF_INET, socket.SOCK_STREAM, socket.IPPROTO_TCP, None, 0, 0x80)
        if handle in (None, _INVALID):
            raise ctypes.WinError(ctypes.get_last_error())
        return socket.socket(socket.AF_INET, socket.SOCK_STREAM, socket.IPPROTO_TCP, fileno=handle)

    def _socket(_size: int) -> tuple[int, int]:
        with _plain_socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen(1)
            listener.settimeout(10)
            write = _plain_socket()
            try:
                write.connect(listener.getsockname())
                read, peer = listener.accept()
                if peer != write.getsockname():
                    read.close()
                    raise ConnectionError("another program connected to the pipe's socket")
            except BaseException:
                write.close()
                raise
        read.setblocking(True)
        write.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        return read.detach(), write.detach()

    _MAKERS = {"dacl": _dacl, "named": _named, "socket": _socket}
    _create_pipe = _winapi.CreatePipe

    def _say(text: str) -> None:
        try:
            print(f"[pom] {text}", file=sys.stderr, flush=True)
        except (OSError, ValueError, AttributeError):
            pass

    def create_pipe(attributes, size):
        """`_winapi.CreatePipe`, or the first substitute that works when Windows refuses it."""
        global _chosen
        if _chosen:
            return _MAKERS[_chosen](size)
        try:
            return _create_pipe(attributes, size)
        except PermissionError as error:
            # the words only: the exception's traceback would keep the caller's frame alive, and with it the pipe end
            # that must close for the child's output to end
            refused, winerror = str(error), getattr(error, "winerror", None) or 5
        failures = []
        for method in METHODS:
            try:
                pair = _MAKERS[method](size)
            except OSError as error:
                failures.append(f"{method}: {error}")
                continue
            _chosen = method
            _say(f"Windows refused CreatePipe ({refused}); using the {method} pipe instead"
                 + (f" (also refused: {'; '.join(failures)})" if failures else ""))
            return pair
        _say(f"Windows refused CreatePipe ({refused}) and every substitute: {'; '.join(failures)}")
        raise ctypes.WinError(winerror)

    def _get_devnull(self):
        """`Popen._get_devnull`, with an empty file that goes away when closed where the null device is refused."""
        if not hasattr(self, "_devnull"):
            try:
                self._devnull = os.open(os.devnull, os.O_RDWR)
            except PermissionError:
                path = os.path.join(tempfile.gettempdir(), f"pom-null-{uuid.uuid4().hex}")
                self._devnull = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_TEMPORARY | os.O_NOINHERIT)
        return self._devnull


def install() -> bool:
    """Puts the substitutes behind `subprocess`; False where there is nothing to do."""
    if os.name != "nt":
        return False
    _winapi.CreatePipe = create_pipe
    subprocess.Popen._get_devnull = _get_devnull
    return True
