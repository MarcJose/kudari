#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Smoke test of the Windows front end, on Linux or Windows, without a screen: it opens its
window with a terminal, saves the window as an image and quits; a second start hands over to
the first, and `mcp` reaches the running one. Nothing touches the configuration of the user.

    cargo build -p kudari-windows
    tests/windows/run.py [path/to/kudari-windows]
"""

import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
WINDOWS = os.name == "nt"
QML_ERROR = re.compile(r"(io/github/marcjose/kudari.*(TypeError|ReferenceError|is not a type"
                       r"|Cannot assign|is not defined)|Unable to create)")
MCP = "".join(line + "\n" for line in (
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}',
    '{"jsonrpc":"2.0","id":2,"method":"tools/list"}',
    '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_terminals",'
    '"arguments":{}}}',
))


def default_binary():
    target = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    return target / "debug" / ("kudari-windows.exe" if WINDOWS else "kudari-windows")


class Kudari:
    """Starts the program with a configuration, a home and a runtime directory of its own,
    on the offscreen platform of Qt."""

    def __init__(self, binary, work):
        self.binary, self.work = binary, work
        self.env = {name: value for name, value in os.environ.items()
                    if name not in ("WAYLAND_DISPLAY", "DISPLAY", "APPDATA")}
        self.env.update(XDG_CONFIG_HOME=str(work / "config"), HOME=str(work / "home"),
                        XDG_RUNTIME_DIR=str(work / "run"), SHELL="/bin/sh",
                        QT_QPA_PLATFORM="offscreen", QT_QUICK_BACKEND="software",
                        QT_FORCE_STDERR_LOGGING="1")

    def start(self, *args, log):
        return subprocess.Popen([str(self.binary), *args], cwd=self.work / "home", env=self.env,
                                stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)

    def run(self, seconds, *args, log):
        """Runs it to its end, or ends it after so many seconds; its exit status, or None
        when it had to be ended."""
        process = self.start(*args, log=log)
        try:
            return process.wait(seconds)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            return None

    def mcp(self, answer, log):
        """An agent through `mcp`: the tools, and a refusal, as the settings allow agents
        nothing."""
        with open(answer, "w", encoding="utf-8") as out, open(log, "w", encoding="utf-8") as err:
            process = subprocess.Popen([str(self.binary), "mcp"], cwd=self.work / "home",
                                       env=self.env, stdin=subprocess.PIPE, stdout=out,
                                       stderr=err, text=True)
            try:
                process.communicate(MCP, timeout=20)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def read(path):
    return path.read_text(encoding="utf-8", errors="replace") if path.exists() else ""


def main(args):
    binary = Path(args[0]) if args else default_binary()
    if not (binary.is_file() and os.access(binary, os.X_OK)):
        print(f"No kudari-windows at {binary}; build it with: cargo build -p kudari-windows",
              file=sys.stderr)
        return 2
    # The test changes into a directory of its own.
    binary = binary.resolve()
    # On Windows a file that a program still holds cannot go; that is no failure of the test.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as temporary:
        work = Path(temporary)
        (work / "config").mkdir()
        (work / "home").mkdir()
        (work / "run").mkdir(mode=0o700)
        (work / "config" / "kudari-windows.ini").write_text(
            "[Behavior]\nOpenAfterStart=true\n[Dialogs]\nFirstRun=false\n", encoding="utf-8")
        kudari = Kudari(binary, work)

        with open(work / "log", "w", encoding="utf-8") as log:
            status = kudari.run(60, f"--screenshot={work / 'window.png'}", log=log)

        # A second start hands over to the first and ends at once.
        with open(work / "first.log", "w", encoding="utf-8") as first_log, \
                open(work / "second.log", "w", encoding="utf-8") as second_log:
            first = kudari.start(log=first_log)
            time.sleep(3)
            second = kudari.run(20, log=second_log)
            running = first.poll() is None
            kudari.mcp(work / "mcp.json", work / "mcp.log")
            first.terminate()
            try:
                first.wait(10)
            except subprocess.TimeoutExpired:
                first.kill()
                first.wait()
        kudari.mcp(work / "alone.json", work / "alone.log")

        log = read(work / "log")
        results = [
            ("the program ends by itself", status == 0),
            ("the window is saved as an image",
             (work / "window.png").exists() and (work / "window.png").stat().st_size > 0),
            ("the QML reports no errors", not QML_ERROR.search(log)),
            ("a second start ends at once", second == 0),
            ("the first one keeps running", running),
            ("an agent finds the tools", '"list_terminals"' in read(work / "mcp.json")),
            ("an agent hears that agents are switched off",
             "Reading terminals is switched off" in read(work / "mcp.json")),
            ("an agent hears when Kudari is not running",
             "Kudari is not running" in read(work / "alone.json")),
        ]
        failures = 0
        for name, passed in results:
            print(f"{'ok  ' if passed else 'FAIL'}  {name}")
            failures += not passed
        for line in [line for line in log.splitlines() if QML_ERROR.search(line)][:5]:
            print(f"Error in QML: {line}")
        if failures:
            print(f"Exit status {status}; the end of the log:")
            print("\n".join(log.splitlines()[-30:]))
            print("What mcp answered:")
            for name in ("mcp.json", "mcp.log", "alone.json", "alone.log"):
                sys.stdout.write(read(work / name))
        print(f"{failures} failed")
        return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
