#!/usr/bin/env python3
"""Exercise the installed Linux binaries against a session notification service."""
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

SERVICE = "org.freedesktop.Notifications"


class Notifications(dbus.service.Object):
    count = 0

    @dbus.service.method(SERVICE, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, summary, body, actions, hints, timeout):
        assert app == "Белладона"
        assert actions[0] == "open"
        self.count += 1
        return self.count

    @dbus.service.signal(SERVICE, signature="us")
    def ActionInvoked(self, notification, action):
        pass


def wait_until(predicate):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.05)
    raise RuntimeError("The expected desktop state did not appear")


def gui_pid(executable, directory):
    command = [os.fsencode(executable), b"--data-dir", os.fsencode(directory)]
    for process in Path("/proc").iterdir():
        if not process.name.isdecimal():
            continue
        try:
            args = (process / "cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        if args[:3] == command:
            return int(process.name)
    return None


def main():
    binaries = Path(sys.argv[1]).resolve()
    use_systemd = "--systemd" in sys.argv[2:]
    unit = "belladonna-check-" + uuid.uuid4().hex[:12]
    cli = binaries / "belladonna"
    gui = binaries / "belladonna-gui"
    with tempfile.TemporaryDirectory(prefix="Белладона проверка ") as folder:
        data = Path(folder) / "Хранилище"
        bus = dbus.SessionBus()
        name = dbus.service.BusName(SERVICE, bus, do_not_queue=True)
        notifications = Notifications(name, "/org/freedesktop/Notifications")
        loop = GLib.MainLoop()
        thread = threading.Thread(target=loop.run, daemon=True)
        thread.start()
        environment = dict(os.environ, QT_QPA_PLATFORM="offscreen")

        def run(*args):
            result = subprocess.run(
                [cli, "--data-dir", data, "--format", "json", *args],
                env=environment, check=True, capture_output=True, timeout=15,
            )
            return json.loads(result.stdout)["data"]

        try:
            run("init")
            minute = time.localtime().tm_min
            run("reminders", "set", f"{minute} * * * *")
            if use_systemd:
                subprocess.run([
                    "systemd-run", "--user", "--on-active=1s", "--timer-property=AccuracySec=100ms", "--unit=" + unit,
                    "--property=Type=oneshot", "--property=KillMode=process",
                    "--setenv=DBUS_SESSION_BUS_ADDRESS=" + environment["DBUS_SESSION_BUS_ADDRESS"],
                    "--setenv=QT_QPA_PLATFORM=offscreen",
                    cli, "--data-dir", data, "reminders", "tick",
                ], check=True, capture_output=True, timeout=10)
                wait_until(lambda: notifications.count == 1)
                wait_until(lambda: subprocess.run(
                    ["systemctl", "--user", "is-active", unit + ".service"],
                    capture_output=True, timeout=5,
                ).returncode != 0)
            else:
                assert run("reminders", "tick")["shown"]
            assert notifications.count == 1
            assert not run("reminders", "tick")["shown"]
            assert notifications.count == 1
            assert gui_pid(gui, data) is None

            GLib.idle_add(lambda: notifications.ActionInvoked(1, "open"))
            wait_until(lambda: gui_pid(gui, data) and (data / "window.lock").exists())
            original = gui_pid(gui, data)
            assert run("sync", "status") is None
            assert run("gui", "open")["opened"]
            wait_until(lambda: (data / "window.activate").exists())
            wait_until(lambda: not (data / "window.activate").exists())
            assert gui_pid(gui, data) == original
            assert run("sync", "status") is None
            print("tick завершился, действие открыло окно, повтор сохранил тот же процесс")
        finally:
            while pid := gui_pid(gui, data):
                os.kill(pid, 15)
                time.sleep(0.05)
            if use_systemd:
                subprocess.run(["systemctl", "--user", "stop", unit + ".timer", unit + ".service"],
                               capture_output=True, timeout=5)
            loop.quit()
            thread.join(timeout=3)


if __name__ == "__main__":
    DBusGMainLoop(set_as_default=True)
    main()
