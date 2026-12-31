"""Runs PDFrond in a private, invisible GNOME session and controls it with real mouse and keyboard input.

Used by test-desktop.py and bench-desktop.py. Call `isolate()` before anything else. Needs gnome-shell, dbus-run-session and the package `jeepney`.
"""
import json, os, shutil, subprocess, sys, tempfile, time
from jeepney import DBusAddress, DBusErrorResponse, new_method_call
from jeepney.io.blocking import open_dbus_connection

REMOTE = "org.gnome.Mutter.RemoteDesktop"
KEYS = {"f6": 0xffc3, "ctrl": 0xFFE3, "shift": 0xFFE1, "alt": 0xFFE9, "enter": 0xFF0D, "escape": 0xFF1B, "end": 0xFF57, "home": 0xFF50,
        "down": 0xFF54, "pagedown": 0xFF56, "tab": 0xFF09, "left": 0xFF51, "up": 0xFF52, "right": 0xFF53,
        "delete": 0xFFFF, "backspace": 0xFF08}


def isolate(seconds=300):
    """Runs the script again in a session and with folders of its own, and ends with it.

    Otherwise a PDFrond that somebody has open would get the files, and its settings would change. The folder is in PDFROND_TEST_HOME.
    """
    if "PDFROND_TEST_HOME" in os.environ:
        # What was printed before is of GNOME, and goes to its log.
        os.dup2(int(os.environ.pop("PDFROND_TEST_OUT")), 1)
        return
    home = tempfile.mkdtemp(prefix="pdfrond-test-")
    out = os.dup(1)
    env = dict(os.environ, PDFROND_TEST_HOME=home, PDFROND_TEST_OUT=str(out), GSETTINGS_BACKEND="keyfile")
    for name in ["RUNTIME_DIR", "CONFIG_HOME", "DATA_HOME", "CACHE_HOME", "STATE_HOME"]:
        env["XDG_" + name] = f"{home}/{name}"
        os.mkdir(env["XDG_" + name], 0o700)
    for name in ["DISPLAY", "WAYLAND_DISPLAY"]:
        env.pop(name, None)
    try:
        with open(home + "/log", "w") as log:
            command = ["dbus-run-session", "--", sys.executable, *sys.argv]
            code = subprocess.run(command, env=env, stdout=log, stderr=log, pass_fds=[out], timeout=seconds).returncode
        text = open(home + "/log").read()
        if "Traceback" in text:
            print(text[text.index("Traceback"):][:3000])
    finally:
        shutil.rmtree(home, ignore_errors=True)
    sys.exit(code)


class Desktop:
    def __init__(self, size="1920x1200"):
        home = tempfile.mkdtemp(prefix="pdfrond-desktop-")
        self.env = dict(os.environ, WAYLAND_DISPLAY="pdfrond-test", XDG_CURRENT_DESKTOP="GNOME",
                        XDG_SESSION_TYPE="wayland", GSETTINGS_BACKEND="keyfile")
        self.env.pop("DISPLAY", None)
        self.log = open(home + "/log", "w+")
        self.shell = subprocess.Popen(
            ["gnome-shell", "--headless", "--wayland", "--no-x11", "--unsafe-mode", "--virtual-monitor", size + "@60",
             "--wayland-display", "pdfrond-test"], env={**self.env, "WAYLAND_DISPLAY": ""}, stdout=self.log, stderr=self.log)
        self.bus = open_dbus_connection(bus="SESSION")
        names = ["WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE", "GSETTINGS_BACKEND"]
        subprocess.run(["dbus-update-activation-environment"] + [f"{n}={self.env[n]}" for n in names], check=True)
        self.wait(lambda: self.eval("1") == 1, 20)
        # Windows stay invisible while the session starts, and while its overview shows.
        self.wait(lambda: self.eval("Main.layoutManager._startingUp") is False, 20)
        self.eval("Main.overview.hide()")
        self.wait(lambda: self.eval("Main.overview.visible") is False)
        time.sleep(1)
        self.session = self.call(REMOTE, "/org/gnome/Mutter/RemoteDesktop", REMOTE, "CreateSession")[0]
        self.remote("Start")
        self.app = None

    def call(self, name, path, interface, method, types="", *args):
        """`types` are those of the arguments, as D-Bus writes them."""
        message = new_method_call(DBusAddress(path, bus_name=name, interface=interface), method, types or None, args)
        answer = self.bus.send_and_get_reply(message, timeout=30)
        if answer.header.message_type.name == "error":
            raise DBusErrorResponse(answer)
        return answer.body

    def remote(self, method, types="", *args):
        self.call(REMOTE, self.session, REMOTE + ".Session", method, types, *args)

    def eval(self, code):
        """Runs JavaScript in GNOME Shell."""
        try:
            ok, text = self.call("org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "Eval", "s", code)
        except (DBusErrorResponse, TimeoutError):
            return None
        if not ok:
            raise RuntimeError(text)
        return json.loads(text) if text else None

    def set_scale(self, scale):
        name, path = "org.gnome.Mutter.DisplayConfig", "/org/gnome/Mutter/DisplayConfig"
        serial, monitors, _, _ = self.call(name, path, name, "GetCurrentState")
        (connector, *_), modes, _ = monitors[0]
        config = (serial, 1, [(0, 0, scale, 0, True, [(connector, modes[0][0], {})])], {})
        self.call(name, path, name, "ApplyMonitorsConfig", "uua(iiduba(ssa{sv}))a{sv}", *config)
        time.sleep(1)

    def wait(self, test, seconds=8):
        end = time.time() + seconds
        while time.time() < end:
            if value := test():
                return value
            time.sleep(0.1)
        return None

    def windows(self):
        return self.eval("""global.get_window_actors().map(a => a.meta_window).filter(w => w.get_window_type() == 0 || w.get_window_type() == 3 || w.get_window_type() == 4).map(w => {
            const r = w.get_frame_rect();
            return {title: w.title, x: r.x, y: r.y, w: r.width, h: r.height, max: w.get_maximized(), min: w.minimized, focus: w.has_focus()}})""") or []

    def window(self, title="PDFrond"):
        return next((w for w in self.windows() if title in (w["title"] or "")), None)

    def start(self, binary, *args):
        self.app = subprocess.Popen([binary, *args], env=self.env, stdout=self.log, stderr=self.log)
        assert self.wait(self.window), "no window"
        time.sleep(1.2)
        # The session loses the first key that is sent.
        self.key("shift")

    def move(self, x, y):
        self.at = (x, y)
        px, py = self.eval("global.get_pointer().slice(0, 2)")
        for _ in range(4):
            self.remote("NotifyPointerMotionRelative", "dd", float(x - px), float(y - py))
            time.sleep(0.04)
            px, py = self.eval("global.get_pointer().slice(0, 2)")
            if abs(px - x) < 1 and abs(py - y) < 1:
                break

    def button(self, down, which=0x110):
        self.remote("NotifyPointerButton", "ib", which, down)
        time.sleep(0.03)

    def click(self, x, y, times=1, which=0x110):
        self.move(x, y)
        for _ in range(times):
            self.button(True, which)
            self.button(False, which)
        time.sleep(0.35)

    def drag(self, a, b, steps=8, hold=0):
        self.move(*a)
        self.button(True)
        for i in range(1, steps + 1):
            self.move(a[0] + (b[0] - a[0]) * i / steps, a[1] + (b[1] - a[1]) * i / steps)
        time.sleep(hold)
        self.button(False)
        time.sleep(0.35)

    def scroll(self, steps):
        for _ in range(abs(steps)):
            self.remote("NotifyPointerAxisDiscrete", "ui", 0, 1 if steps > 0 else -1)
        time.sleep(0.4)

    def key(self, keys):
        codes = [KEYS.get(k) or ord(k) for k in (keys.split("-") if len(keys) > 1 else [keys])]
        for code, down in [(c, True) for c in codes] + [(c, False) for c in reversed(codes)]:
            self.remote("NotifyKeyboardKeysym", "ub", code, down)
            time.sleep(0.02)
        time.sleep(0.35)

    def type(self, text):
        for c in text:
            self.key(c)

    def clipboard(self):
        self.eval("global._clip = null; const St = imports.gi.St; St.Clipboard.get_default().get_text(St.ClipboardType.CLIPBOARD, (_, t) => { global._clip = t || ''; })")
        self.wait(lambda: self.eval("global._clip") is not None, 3)
        return self.eval("global._clip")

    def shot(self, path):
        self.call("org.gnome.Shell", "/org/gnome/Shell/Screenshot", "org.gnome.Shell.Screenshot", "Screenshot",
                  "bbs", True, False, path)

    def stop_app(self):
        if self.app and self.app.poll() is None:
            self.app.terminate()
            self.app.wait()

    def close(self):
        self.stop_app()
        self.shell.terminate()
        self.shell.wait()
