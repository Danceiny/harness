#!/usr/bin/env python3
"""Lease-managed interactive resources: ports, browser profiles, watchers and dev servers.

Everything here goes through the real `harness` binary (`lease add/list/release`, `gc`,
`task`) in a scratch `HARNESS_HOME`; nothing reads or writes the real `~/.harness` and
nothing scans the host for processes to kill. The rules:

* A resource is registered as a lease with its task, its checkout (`root`), and its
  environment (`--env`). The same port or profile name in two environments is two things.
* A port is leased only when no live lease in this project holds it (any environment or
  checkout) and no listener is bound to it. A port held for another environment or checkout
  is refused, never shared.
* A browser profile lives at `<checkout>/.harness/local/browser/<task>/<env>/profile`, so
  two tasks, checkouts or environments never read each other's cookies.
* Reclaiming (`harness gc`) never touches a lease with an active consumer: a live process,
  an unexpired lease, an open task. A crashed owner (its pid is gone) is due at once; its
  recorded cleanup runs (for a dev server: kill the process group, so no listener stays).
* Harness only reclaims what this engineer leased and registered; it never searches for
  processes or paths to delete.

Standard library only; local 127.0.0.1 sockets only.
"""

from __future__ import annotations

import errno
import json
import os
import re
import signal
import socket
import subprocess
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path
from uuid import uuid4

HERE = Path(__file__).resolve().parent
FIXTURES = HERE / "fixtures"
DEV_SERVER = FIXTURES / "devserver.py"
WATCHER = FIXTURES / "watcher.py"
BROWSER = FIXTURES / "browser.py"
PORT_FREE = FIXTURES / "port_free.py"
STOP_GROUP = FIXTURES / "stop_group.py"

# Ends what hangs, and says nothing else: how long a service that starts or stops takes is the machine's business.
HANG_SECONDS = 600

LEASE_ID = re.compile(r"LS-\d{8}-[0-9a-f]{6}")


class HarnessError(RuntimeError):
    pass


class IsolationError(RuntimeError):
    pass


def port_in_use(port: int, host: str = "127.0.0.1") -> bool:
    """True when something is listening on host:port (a bind with SO_REUSEADDR fails)."""
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        probe.bind((host, port))
        return False
    except OSError as error:
        return error.errno == errno.EADDRINUSE
    finally:
        probe.close()


def listening(port: int, host: str = "127.0.0.1", timeout: float = 0.5) -> bool:
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def free_port(host: str = "127.0.0.1") -> int:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.bind((host, 0))
        return sock.getsockname()[1]
    finally:
        sock.close()


def wait_until(predicate, timeout: float = HANG_SECONDS, interval: float = 0.05, what: str = "condition") -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(interval)
    raise TimeoutError("timed out waiting for %s" % what)


def alive(pid: int) -> bool:
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    # A zombie holds nothing.
    try:
        state = Path("/proc/%d/stat" % pid).read_text().split(") ", 1)[1].split()[0]
        return state not in ("Z", "X")
    except (OSError, IndexError):
        pass
    result = subprocess.run(
        ["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True
    )
    if result.returncode != 0:
        return False
    text = result.stdout.strip()
    return bool(text) and not text.startswith("Z")


def stop_process_group(pgid: int, grace: float = 1.0) -> None:
    """Stop a process group this experiment started (never a group it did not)."""
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(pgid, sig)
        except ProcessLookupError:
            return
        except PermissionError:
            return
        deadline = time.monotonic() + grace
        while time.monotonic() < deadline:
            try:
                os.killpg(pgid, 0)
            except ProcessLookupError:
                return
            except PermissionError:
                return
            time.sleep(0.05)


def group_cleanup_command(pgid: int) -> str:
    """The recorded cleanup command for a process-group owner.

    Stops the whole group and waits for it to disappear, so a following lease (the port)
    sees it free. Runs as `python3 <fixture> <pgid>`: no shell quoting, same on Linux.
    """
    return "%s %s %d" % (sys.executable, STOP_GROUP, pgid)


class Sandbox:
    """A scratch machine home, engineer, checkout and task set, driven by the real binary."""

    def __init__(self, binary: str, root: Path):
        self.binary = str(binary)
        self.root = Path(root)
        self.home = self.root / "home"
        self.user_home = self.root / "user-home"
        self.user_home.mkdir(parents=True, exist_ok=True)
        self.env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.user_home),
            "HARNESS_HOME": str(self.home),
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
        }
        self._setup_engineer()
        self.checkouts: dict[str, Path] = {}
        self.tasks: dict[str, str] = {}
        self.spawned: list[int] = []

    def track(self, pgid: int) -> None:
        """Remember a process group this sandbox started, so close() can stop it."""
        if pgid and pgid not in self.spawned:
            self.spawned.append(pgid)

    def close(self) -> None:
        """Stop every process group this sandbox started and remove its scratch tree."""
        import shutil

        for pgid in reversed(self.spawned):
            stop_process_group(pgid, grace=0.3)
        for entry in sorted((self.root / "cache").glob("entries/*")) if (self.root / "cache").exists() else []:
            try:
                for base, dirs, files in os.walk(entry):
                    os.chmod(base, 0o755)
                    for name in files:
                        os.chmod(os.path.join(base, name), 0o644)
            except OSError:
                pass
        shutil.rmtree(self.root, ignore_errors=True)

    def _run(
        self,
        args: list[str],
        cwd: Path | None = None,
        extra: dict | None = None,
        check: bool = True,
        now: str | None = None,
    ):
        env = dict(self.env)
        if extra:
            env.update(extra)
        if now is not None:
            env["HARNESS_NOW"] = now
        result = subprocess.run(
            [self.binary] + args,
            cwd=str(cwd or self.root),
            env=env,
            capture_output=True,
            text=True,
        )
        if check and result.returncode != 0:
            raise HarnessError(
                "harness %s exited %d\nstdout: %s\nstderr: %s"
                % (" ".join(args), result.returncode, result.stdout, result.stderr)
            )
        return result

    def _setup_engineer(self) -> None:
        self._run(
            ["setup", "--id", "host104-test", "--name", "Host 104", "--role", "test engineer"]
        )
        engineer = self.home / "engineers" / "default" / "engineer.toml"
        text = engineer.read_text(encoding="utf-8")
        if "[auth]" not in text:
            engineer.write_text(text + '\n[auth]\nchannels = ["test"]\n', encoding="utf-8")

    def run(
        self,
        args: list[str],
        cwd: Path | None = None,
        extra: dict | None = None,
        check: bool = True,
        now: str | None = None,
    ):
        return self._run(args, cwd=cwd, extra=extra, check=check, now=now)

    def checkout(self, name: str, project: str | None = None) -> Path:
        """A git checkout of its own with an adopted project contract.

        With `project`, a sibling worktree of that checkout's repository: the two share
        a project id and a place, as sibling worktrees of one repository do.
        """
        if name in self.checkouts:
            return self.checkouts[name]
        git = ["git", "-c", "user.name=test", "-c", "user.email=test@example.invalid"]
        if project is not None:
            main = self.checkout(project)
            path = self.root / "checkouts" / name
            subprocess.run(
                git + ["-C", str(main), "worktree", "add", "-q", "-b", "branch-%s" % name, str(path)],
                check=True,
                capture_output=True,
            )
            self.checkouts[name] = path
            return path
        path = self.root / "checkouts" / name
        path.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "init", "-q", "-b", "main", str(path)], check=True, capture_output=True)
        (path / "README.md").write_text("# %s\n" % name, encoding="utf-8")
        subprocess.run(git + ["-C", str(path), "add", "-A"], check=True, capture_output=True)
        subprocess.run(git + ["-C", str(path), "commit", "-q", "-m", "initial"], check=True, capture_output=True)
        self._run(
            ["init", "--id", "host104-%s" % name, "--name", "Host104 %s" % name, "--verify", "true"],
            cwd=path,
        )
        subprocess.run(git + ["-C", str(path), "add", "-A"], check=True, capture_output=True)
        subprocess.run(
            git + ["-C", str(path), "commit", "-q", "-m", "adopt harness"],
            check=True,
            capture_output=True,
        )
        self.checkouts[name] = path
        return path

    def task(self, title: str, checkout: str = "checkout-a") -> str:
        """Create a real task in this engineer's home and return its id."""
        path = self.checkout(checkout)
        result = self._run(
            ["task", "new", title, "--dod", "ok", "--check", "ok :: true", "--due", "2h"],
            cwd=path,
            extra={"HARNESS_HUMAN_CHANNEL": "test"},
        )
        for line in result.stdout.splitlines():
            token = line.rsplit(" (", 1)[-1].rstrip(")").split(" — ", 1)[0].strip()
            if token.startswith("T-"):
                self.tasks[token] = checkout
                return token
        raise HarnessError("could not read the task id from:\n%s" % result.stdout)

    def cancel_task(self, task_id: str) -> None:
        path = self.checkouts[self.tasks[task_id]]
        self._run(
            ["task", "cancel", task_id, "--why", "host-104 test cleanup"],
            cwd=path,
            extra={"HARNESS_HUMAN_CHANNEL": "test"},
        )

    # --- leases ------------------------------------------------------------------------------

    def lease_add(
        self,
        kind: str,
        ref: str,
        *,
        task: str = "",
        env: str = "",
        ttl: str = "2h",
        cleanup: str = "",
        note: str = "",
        checkout: str = "checkout-a",
        now: str | None = None,
    ) -> dict:
        path = self.checkout(checkout)
        args = ["lease", "add", kind, str(ref), "--ttl", ttl]
        if task:
            args += ["--task", task]
        if env:
            args += ["--env", env]
        if cleanup:
            args += ["--cleanup", cleanup]
        if note:
            args += ["--note", note]
        result = self._run(args, cwd=path, now=now)
        match = LEASE_ID.search(result.stdout)
        if not match:
            raise HarnessError("no lease id in:\n%s" % result.stdout)
        lease_id = match.group(0)
        return self.lease_get(lease_id)

    def leases(self, *, checkout: str = "checkout-a") -> list[dict]:
        path = self.checkout(checkout)
        listed = self._run(["lease", "list"], cwd=path).stdout
        ids = LEASE_ID.findall(listed)
        book = self._leases_book()
        return [book[lease_id] for lease_id in ids if lease_id in book]

    def _leases_book(self) -> dict:
        path = self.home / "engineers" / "default" / "leases.json"
        if not path.is_file():
            return {}
        return json.loads(path.read_text(encoding="utf-8"))

    def lease_get(self, lease_id: str) -> dict:
        return self._leases_book()[lease_id]

    def lease_release(
        self, lease_id: str, *, checkout: str = "checkout-a", check: bool = True, now: str | None = None
    ):
        path = self.checkout(checkout)
        return self._run(["lease", "release", lease_id], cwd=path, check=check, now=now)

    def gc(
        self,
        *,
        checkout: str = "checkout-a",
        extra: list[str] | None = None,
        check: bool = True,
        now: str | None = None,
    ):
        path = self.checkout(checkout)
        return self._run(["gc"] + list(extra or []), cwd=path, check=check, now=now)

    def release_all(self, *, checkout: str = "checkout-a") -> None:
        path = self.checkout(checkout)
        self._run(["gc", "--release-all"], cwd=path, check=False)


@dataclass
class Resource:
    kind: str
    reference: str
    lease_id: str
    task: str
    checkout: str
    env: str
    pid: int | None = None
    pgid: int | None = None
    path: Path | None = None
    extra: dict = field(default_factory=dict)


class Services:
    """Leases for the interactive resources a checkout's frontend work starts."""

    def __init__(self, sandbox: Sandbox):
        self.sandbox = sandbox

    # --- ports -------------------------------------------------------------------------------

    def port_holders(self, checkout: str, port: int) -> list[dict]:
        """Every lease in this project holding `port`, from any checkout or environment."""
        return [
            lease
            for lease in self.sandbox.leases(checkout=checkout)
            if lease["kind"] == "other" and lease["ref"] == "port:%d" % port
        ]

    def check_port(self, *, task: str, checkout: str, env: str, port: int) -> None:
        """Refuse a port another lease (or another environment) holds, or a listener no lease owns."""
        holders = self.port_holders(checkout, port)
        if holders:
            holder = holders[0]
            same = (
                holder.get("env", "") == env
                and holder.get("task", "") == task
                and holder.get("root", "") == self._root(checkout)
            )
            if same:
                raise IsolationError(
                    "port %d in %s/%s is already leased to %s" % (port, checkout, env, holder["task"])
                )
            other_env = holder.get("env", "")
            other_root = holder.get("root", "")
            if other_env and other_env != env:
                raise IsolationError(
                    "port %d belongs to environment %r (%s); not shared with %r"
                    % (port, other_env, holder["id"], env)
                )
            if other_root and other_root != self._root(checkout):
                raise IsolationError(
                    "port %d belongs to checkout %s (%s); not shared with %s"
                    % (port, other_root, holder["id"], checkout)
                )
            raise IsolationError(
                "port %d in %s/%s is already leased to %s" % (port, checkout, env, holder["task"])
            )
        if port_in_use(port):
            raise IsolationError(
                "port %d is already listening on 127.0.0.1 and no %s lease owns it" % (port, env)
            )

    def _root(self, checkout: str) -> str:
        return os.path.realpath(self.sandbox.checkout(checkout))

    def add_port_lease(self, *, task: str, checkout: str, env: str, port: int, ttl: str = "2h") -> dict:
        return self.sandbox.lease_add(
            "other",
            "port:%d" % port,
            task=task,
            env=env,
            ttl=ttl,
            cleanup="%s %s %d" % (sys.executable, PORT_FREE, port),
            note="host104 role=port",
            checkout=checkout,
        )

    def reserve_port(
        self,
        *,
        task: str,
        checkout: str,
        env: str,
        port: int | None = None,
        ttl: str = "2h",
    ) -> dict:
        """Take a port for one task/checkout/environment, or refuse.

        Refused when another environment's lease in this checkout holds the port, or
        when a listener is already bound to it and no lease of this environment owns it.
        """
        if port is None:
            port = free_port()
        self.check_port(task=task, checkout=checkout, env=env, port=port)
        return self.add_port_lease(task=task, checkout=checkout, env=env, port=port, ttl=ttl)

    # --- browser profiles --------------------------------------------------------------------

    def profile_dir(self, *, task: str, checkout: str, env: str) -> Path:
        root = self.sandbox.checkout(checkout)
        if not task or not env:
            raise IsolationError("a browser profile needs a task and an environment")
        for part in (task, env):
            if "/" in part or part in (".", ".."):
                raise IsolationError("bad profile path segment %r" % part)
        return root / ".harness" / "local" / "browser" / task / env / "profile"

    def reserve_profile(self, *, task: str, checkout: str, env: str, ttl: str = "2h") -> dict:
        profile = self.profile_dir(task=task, checkout=checkout, env=env)
        profile.parent.mkdir(parents=True, exist_ok=True)
        return self.sandbox.lease_add(
            "path",
            str(profile),
            task=task,
            env=env,
            ttl=ttl,
            note="host104 role=browser-profile",
            checkout=checkout,
        )

    # --- processes: dev servers and watchers -------------------------------------------------

    def start_dev_server(
        self,
        *,
        task: str,
        checkout: str,
        env: str,
        port: int | None = None,
        ttl: str = "2h",
        state_dir: Path | None = None,
        root: Path | None = None,
    ) -> Resource:
        """Start a dev server (fixture) in its own process group and lease it.

        The lease records the process and a cleanup command that stops the whole
        process group, so a crashed owner still leaves no listener after reclaim.
        """
        if port is None:
            port = free_port()
        self.check_port(task=task, checkout=checkout, env=env, port=port)
        root = Path(root) if root else self.sandbox.checkout(checkout)
        state_dir = Path(state_dir) if state_dir else self.sandbox.root / "state"
        state_dir.mkdir(parents=True, exist_ok=True)
        state_file = state_dir / ("devserver-%s-%s-%d.json" % (task, env, port))
        process = subprocess.Popen(
            [
                sys.executable,
                str(DEV_SERVER),
                "--port",
                str(port),
                "--state",
                str(state_file),
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        wait_until(lambda: state_file.is_file() and listening(port), what="dev server on %d" % port)
        state = json.loads(state_file.read_text(encoding="utf-8"))
        pgid = state["pgid"]
        # Process lease first, then the port: gc releases in creation order, so the
        # server stops before the port lease's cleanup checks that the port is free.
        self.sandbox.track(pgid)
        process_lease = self.sandbox.lease_add(
            "process",
            str(process.pid),
            task=task,
            env=env,
            ttl=ttl,
            cleanup=group_cleanup_command(pgid),
            note="host104 role=devserver port=%d pgid=%d" % (port, pgid),
            checkout=checkout,
        )
        port_lease = self.add_port_lease(task=task, checkout=checkout, env=env, port=port, ttl=ttl)
        return Resource(
            kind="devserver",
            reference=str(process.pid),
            lease_id=process_lease["id"],
            task=task,
            checkout=checkout,
            env=env,
            pid=process.pid,
            pgid=pgid,
            path=root,
            extra={"port": port, "port_lease": port_lease["id"], "child": state["child"]},
        )

    def start_watcher(
        self,
        *,
        task: str,
        checkout: str,
        env: str,
        exclude: str = "dist,node_modules,.harness,.git",
        ttl: str = "2h",
        state_dir: Path | None = None,
    ) -> Resource:
        root = self.sandbox.checkout(checkout)
        state_dir = Path(state_dir) if state_dir else self.sandbox.root / "state"
        state_dir.mkdir(parents=True, exist_ok=True)
        state_file = state_dir / ("watcher-%s-%s.json" % (task, env))
        process = subprocess.Popen(
            [
                sys.executable,
                str(WATCHER),
                "--root",
                str(root),
                "--state",
                str(state_file),
                "--exclude",
                exclude,
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        wait_until(lambda: state_file.is_file(), what="watcher state")
        state = json.loads(state_file.read_text(encoding="utf-8"))
        pgid = os.getpgid(process.pid)
        self.sandbox.track(pgid)
        lease = self.sandbox.lease_add(
            "process",
            str(process.pid),
            task=task,
            env=env,
            ttl=ttl,
            cleanup=group_cleanup_command(pgid),
            note="host104 role=watcher",
            checkout=checkout,
        )
        return Resource(
            kind="watcher",
            reference=str(process.pid),
            lease_id=lease["id"],
            task=task,
            checkout=checkout,
            env=env,
            pid=process.pid,
            pgid=pgid,
            path=root,
            extra={"watched": state["watched"], "excluded": state["excluded"]},
        )

    def start_browser(
        self,
        *,
        task: str,
        checkout: str,
        env: str,
        cookies: dict[str, str] | None = None,
        ttl: str = "2h",
        state_dir: Path | None = None,
    ) -> Resource:
        profile = self.profile_dir(task=task, checkout=checkout, env=env)
        profile.mkdir(parents=True, exist_ok=True)
        state_dir = Path(state_dir) if state_dir else self.sandbox.root / "state"
        state_dir.mkdir(parents=True, exist_ok=True)
        # Each launch waits for its own marker, even across sibling checkouts or restarts.
        state_file = state_dir / f"browser-{uuid4().hex}.json"
        command = [
            sys.executable,
            str(BROWSER),
            "--profile",
            str(profile),
            "--state",
            str(state_file),
        ]
        for name, value in sorted((cookies or {}).items()):
            command.extend(["--cookie", "%s=%s" % (name, value)])
        process = subprocess.Popen(
            command,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        wait_until(lambda: state_file.is_file(), what="browser state")
        pgid = os.getpgid(process.pid)
        self.sandbox.track(pgid)
        # Process lease first, then the profile path: gc releases in creation order, so the
        # browser stops before its profile directory is removed.
        lease = self.sandbox.lease_add(
            "process",
            str(process.pid),
            task=task,
            env=env,
            ttl=ttl,
            cleanup=group_cleanup_command(pgid),
            note="host104 role=browser",
            checkout=checkout,
        )
        profile_lease = self.reserve_profile(task=task, checkout=checkout, env=env, ttl=ttl)
        return Resource(
            kind="browser",
            reference=str(process.pid),
            lease_id=lease["id"],
            task=task,
            checkout=checkout,
            env=env,
            pid=process.pid,
            pgid=pgid,
            path=profile,
            extra={"profile_lease": profile_lease["id"]},
        )

    # --- observation -------------------------------------------------------------------------

    def registered_pids(self, checkout: str = "checkout-a") -> set[int]:
        """Pids this engineer registered as process leases (the only ones reclaim may touch)."""
        pids = set()
        for lease in self.sandbox.leases(checkout=checkout):
            if lease["kind"] == "process" and lease["ref"].isdigit():
                pids.add(int(lease["ref"]))
        return pids

    def idle_processes(self, checkout: str = "checkout-a") -> list[dict]:
        """Registered processes that are still alive, by role (not a host-wide scan)."""
        idle = []
        for lease in self.sandbox.leases(checkout=checkout):
            if lease["kind"] == "process" and lease["ref"].isdigit():
                pid = int(lease["ref"])
                if alive(pid):
                    idle.append(
                        {
                            "pid": pid,
                            "task": lease.get("task", ""),
                            "env": lease.get("env", ""),
                            "note": lease.get("note", ""),
                        }
                    )
        return idle
