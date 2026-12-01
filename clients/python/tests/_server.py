# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""A scratch tfmd server for the integration tests.

Makes a data directory (short path: a Unix socket path is limited to about 100 bytes), a database
``main``, a developer, a plain user and four API tokens with made-up values, then runs
``tfmd serve`` on a Unix socket.  ``stop()`` ends the server and deletes the directory.

The binary: ``$TFMD_BIN``, else the newer of ``<repo>/tfmd/target/release/tfmd`` and the debug build.  The scratch parent:
``$TFMD_TEST_TMP``, else ``/tmp/claude-1000`` when it exists, else the system temporary directory.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
TARGET = HERE.parents[2] / "tfmd" / "target"
DEFAULT_BIN = TARGET / "release" / "tfmd"


def binary() -> Path | None:
    env = os.environ.get("TFMD_BIN")
    found = [p for p in ([Path(env)] if env else [DEFAULT_BIN, TARGET / "debug" / "tfmd"]) if p.is_file() and os.access(p, os.X_OK)]
    # the newest build wins (a stale release build must not hide a fresh debug one)
    return max(found, key=lambda p: p.stat().st_mtime) if found else None


class ScratchServer:
    def __init__(self) -> None:
        self.bin = binary()
        if self.bin is None:
            raise FileNotFoundError("no tfmd binary: build it, or set TFMD_BIN")
        parent = os.environ.get("TFMD_TEST_TMP") or ("/tmp/claude-1000" if os.path.isdir("/tmp/claude-1000") else None)
        self.root = Path(tempfile.mkdtemp(prefix="pyc", dir=parent))
        os.chmod(self.root, 0o700)
        self.data = self.root / "d"
        self.sock = str(self.root / "s.sock")
        self.admin_sock = str(self.root / "a.sock")
        self.log = self.root / "server.log"
        self.proc: subprocess.Popen[bytes] | None = None
        self.tokens: dict[str, str] = {}
        try:
            self._provision()
            self._start()
        except BaseException:
            self.stop()
            raise

    def _tfmd(self, *args: str) -> str:
        r = subprocess.run(
            [str(self.bin), *args, "--data-dir", str(self.data)],
            capture_output=True,
            text=True,
            timeout=60,
            stdin=subprocess.DEVNULL,
        )
        if r.returncode != 0:
            raise RuntimeError(f"tfmd {' '.join(args)} failed: {r.stderr or r.stdout}")
        return r.stdout

    def _token(self, user: str, role: str, name: str, scopes: str) -> str:
        out = self._tfmd("token", "create", "--user", user, "--db", "main", "--role", role, "--scopes", scopes, "--name", name, "--days", "1")
        for line in out.splitlines():
            if line.startswith("tfmd_"):
                return line.strip()
        raise RuntimeError("no token in the answer of 'token create'")

    def _provision(self) -> None:
        self._tfmd("db", "create", "main")
        # --generate-password prints a random one-time password; nothing here signs in with it.
        self._tfmd("user", "add", "dev1", "--generate-password")
        self._tfmd("user", "role", "dev1", "developer", "--db", "main")
        self._tfmd("user", "add", "usr1", "--generate-password")
        self._tfmd("user", "role", "usr1", "user", "--db", "main")
        # Token access is closed as delivered: the two switches an administrator turns on first.
        self._tfmd("db", "api", "main", "on")
        self._tfmd("user", "api", "dev1", "on")
        self._tfmd("user", "api", "usr1", "on")
        self.tokens["rw"] = self._token("dev1", "developer", "rw", "read,create,update,delete,run,deploy")
        self.tokens["rw2"] = self._token("dev1", "developer", "rw2", "read,create,update,delete")
        self.tokens["ro"] = self._token("dev1", "developer", "ro", "read")
        self.tokens["user"] = self._token("usr1", "user", "usr", "read")

    def _start(self) -> None:
        self._log = open(self.log, "wb")
        self.proc = subprocess.Popen(
            [str(self.bin), "serve", "--data-dir", str(self.data), "--socket", self.sock, "--admin-socket", self.admin_sock],
            stdout=self._log,
            stderr=subprocess.STDOUT,
            stdin=subprocess.DEVNULL,
        )
        deadline = time.time() + 20
        while time.time() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError(f"tfmd serve exited early: {self.log.read_text(errors='replace')}")
            if os.path.exists(self.sock):
                try:
                    from tfmd import Client

                    if Client(self.sock).health():
                        return
                except Exception:
                    pass
            time.sleep(0.1)
        raise RuntimeError("tfmd serve did not come up")

    def stop(self) -> None:
        if self.proc is not None and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        log = getattr(self, "_log", None)
        if log is not None:
            log.close()
        # Delete only the directory this object made.
        if self.root.name.startswith("pyc") and self.root.exists():
            shutil.rmtree(self.root, ignore_errors=True)
