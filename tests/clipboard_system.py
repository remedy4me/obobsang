"""Desktop smoke only. Use a disposable, dedicated X server without clipboard sharing.

Requires GTK 3, X11, XTest and xwininfo. Set OBOBSANG_DISPOSABLE_DISPLAY to the
dedicated DISPLAY. This test replaces the selections on that server.
"""
import ctypes as c
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if not os.environ.get("DISPLAY") or os.environ.get("OBOBSANG_DISPOSABLE_DISPLAY") != os.environ["DISPLAY"]:
    raise SystemExit("Requires an isolated X server. Never use a personal session.")
if os.environ.get("WAYLAND_DISPLAY") or not re.fullmatch(r":\d+", os.environ["DISPLAY"]):
    raise SystemExit("This test runs on local isolated X11 only.")

gtk = c.CDLL("libgtk-3.so.0")
xtest = c.CDLL("libXtst.so.6")
x = c.CDLL("libX11.so.6")
ptr, num, string = c.c_void_p, c.c_int, c.c_char_p


def function(lib, name, result, *args):
    f = getattr(lib, name)
    f.restype, f.argtypes = result, args
    return f


os.environ["GDK_BACKEND"] = "x11"
gtk.gtk_init(None, None)
atom = function(gtk, "gdk_atom_intern", ptr, string, num)
clip = function(gtk, "gtk_clipboard_get", ptr, ptr)(atom(b"CLIPBOARD", 0))
selected = function(gtk, "gtk_selection_data_get_target", ptr, ptr)
set_data = function(gtk, "gtk_selection_data_set", None, ptr, ptr, num, string, num)
read_data = function(gtk, "gtk_clipboard_wait_for_contents", ptr, ptr, ptr)
get_data = function(gtk, "gtk_selection_data_get_data_with_length", ptr, ptr, c.POINTER(num))
free_data = function(gtk, "gtk_selection_data_free", None, ptr)
clipboard_text = function(gtk, "gtk_clipboard_set_text", None, ptr, string, num)
display = function(gtk, "gdk_x11_get_default_xdisplay", ptr)()
set_focus = function(x, "XSetInputFocus", num, ptr, c.c_ulong, num, c.c_ulong)
code = function(x, "XKeysymToKeycode", c.c_ubyte, ptr, c.c_ulong)
key_event = function(xtest, "XTestFakeKeyEvent", num, ptr, c.c_uint, num, c.c_ulong)
sync = function(x, "XSync", num, ptr, num)
assert display and clip


class Entry(c.Structure):
    _fields_ = [("target", string), ("flags", c.c_uint), ("info", c.c_uint)]


@c.CFUNCTYPE(None, ptr, ptr, c.c_uint, ptr)
def send(_clip, selection, info, _data):
    content = ("<p><strong>跨程序</strong></p>" if info else "备用文本").encode()
    set_data(selection, selected(selection), 8, content, len(content))


@c.CFUNCTYPE(None, ptr, ptr)
def clear(_clip, _data):
    clear.copied = True


def read(target):
    data = read_data(clip, atom(target, 0))
    assert data, target
    try:
        n = num()
        raw = get_data(data, c.byref(n))
        assert raw and 0 < n.value < 100000, n.value
        return c.string_at(raw, n.value)
    finally:
        free_data(data)


def shortcut(window, key):
    set_focus(display, window, 2, 0)
    for keysym, pressed in [(0xffe3, 1), (ord(key), 1), (ord(key), 0), (0xffe3, 0)]:
        assert key_event(display, code(display, keysym), pressed, 0)
    sync(display, 0)


def wait_for(process, name, predicate):
    deadline = time.monotonic()+18
    while time.monotonic() < deadline and process.poll() is None:
        while gtk.gtk_events_pending():
            gtk.gtk_main_iteration_do(0)
        result = predicate()
        if result:
            return result
        time.sleep(.035)
    raise RuntimeError(name)


def window(title):
    tree = subprocess.check_output(["xwininfo", "-root", "-tree"], timeout=3)
    match = re.search(rb'(0x[0-9a-f]+) "' + title + rb'"', tree)
    return int(match[1], 16) if match else None


with tempfile.TemporaryDirectory(prefix="obobsang-clipboard-") as temp:
    env = dict(os.environ, OBOBSANG_PROFILE=temp, OBOBSANG_TEST_CLIPBOARD_SYSTEM="1")
    p = subprocess.Popen([Path(sys.argv[1]).resolve()], env=env)
    try:
        target = wait_for(p, "initial focus", lambda: window(b"OB-PASTE-HTML"))
        clear.copied = False
        types = (Entry*3)(Entry(b"UTF8_STRING", 0, 0), Entry(b"text/plain;charset=utf-8", 0, 0),
                          Entry(b"text/html", 0, 1))
        offer = function(gtk, "gtk_clipboard_set_with_data", num, ptr, ptr, c.c_uint, type(send), type(clear), ptr)
        assert offer(clip, types, len(types), send, clear, None)
        shortcut(target, "v")
        assert wait_for(p, "rich paste", lambda: window(b"OB-COPY-HTML")) == target
        shortcut(target, "c")
        wait_for(p, "copy selection", lambda: clear.copied)
        assert read(b"UTF8_STRING").decode() == "跨程序"
        html = read(b"text/html")
        assert b"strong" in html and "跨程序".encode() in html
        assert wait_for(p, "plain paragraph", lambda: window(b"OB-PASTE-TEXT")) == target
        clipboard_text(clip, "中文测试 Ω".encode(), -1)
        shortcut(target, "v")
        # GTK provides the plain UTF-8 target lazily. Continue servicing
        # selection requests while the WebKit process is reading it.
        deadline = time.monotonic()+18
        while p.poll() is None and time.monotonic() < deadline:
            while gtk.gtk_events_pending():
                gtk.gtk_main_iteration_do(0)
            time.sleep(.02)
        assert p.poll() == 0, p.returncode
        print("GTK ↔ WebKitGTK native HTML, UTF-8 and plain text shortcuts passed")
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=10)
