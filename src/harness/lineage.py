"""Which process started this one.

A terminal is how harness tells that a human is answering. A terminal is also
something an agent can make for itself (``script``, ``expect``, a pty opened
from Python). So the hooks note which process runs the agent, and a command
only the human may run refuses when that process is among its ancestors: a
terminal the agent made is not the human's terminal.

Everything here only reads the process table, and answers "unknown" (an empty
list, ``None``) rather than raising when it cannot.
"""
from __future__ import annotations

import os
import subprocess

MAX_DEPTH = 25
PROC = "/proc"   # where Linux describes its processes
COMM_LENGTH = 15  # all Linux keeps of a process name

# Between a hook and the agent tool that ran it there is at most a shell or a wrapper.
_SHELLS = {"sh", "bash", "zsh", "dash", "ash", "fish", "ksh", "mksh", "tcsh", "csh", "env", "nice", "timeout",
           "gtimeout", "time", "stdbuf", "nohup", "setsid", "sudo", "doas", "busybox"}

# Processes a human's own shell hangs under as well. One of these is never taken for an agent tool:
# doing so would lock the human out of their own terminal.
_HOSTS = (
    "launchd", "systemd", "init", "login", "sshd", "sshd-session", "mosh-server", "terminal", "iterm2", "itermserver",
    "tmux", "screen", "zellij", "alacritty", "kitty", "wezterm", "wezterm-gui", "ghostty", "konsole", "xterm",
    "gnome-terminal", "gnome-terminal-server", "hyper", "warp", "tabby", "cron", "crond", "atd", "supervisord",
    "containerd-shim", "containerd-shim-runc-v2", "dockerd", "docker", "docker-init", "runc", "tini", "dumb-init",
    "s6-svscan", "zed", "code", "code helper", "electron", "explorer", "wininit", "kernel_task", "su",
)


def _name(command: str) -> str:
    """``-zsh`` and ``/bin/zsh`` are ``zsh``; ``tmux: server`` is ``tmux``."""
    base = os.path.basename(command.strip()) or command.strip()
    return base.lstrip("-").split(":")[0].strip()


def proc_stat(pid: int):
    """(state, parent pid, start time, name) as Linux's /proc records them, or None where it does not."""
    try:
        with open(os.path.join(PROC, str(int(pid)), "stat"), "r", encoding="utf-8", errors="replace") as handle:
            text = handle.read()
    except (OSError, ValueError):
        return None
    try:
        name = text[text.index("(") + 1:text.rindex(")")]  # the name may hold spaces and brackets
        fields = text[text.rindex(")") + 2:].split()       # from the third field on: state, parent, ...
        return fields[0], int(fields[1]), fields[19], name
    except (ValueError, IndexError):
        return None


def _from_proc(pid: int):
    """(parent pid, start time, name) from Linux's /proc, or None."""
    record = proc_stat(pid)
    return None if record is None else (record[1], record[2], _name(record[3]))


def _from_ps(pid: int):
    """(parent pid, start time, name) from ``ps``, or None."""
    environ = {"PATH": os.environ.get("PATH") or "/usr/bin:/bin", "LC_ALL": "C"}
    try:
        proc = subprocess.run(["ps", "-o", "ppid=,lstart=,comm=", "-p", str(pid)], stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, env=environ, timeout=5)
    except (OSError, subprocess.SubprocessError):
        return None
    words = proc.stdout.decode("utf-8", "replace").strip().split(None, 6)
    if proc.returncode != 0 or len(words) < 7:  # ppid, five words of time, the command
        return None
    try:
        return int(words[0]), " ".join(words[1:6]), _name(words[6])
    except ValueError:
        return None


def describe(pid: int):
    """(parent pid, start time, name) of a live process, or None when that cannot be told."""
    if pid <= 0:
        return None
    return _from_proc(pid) or _from_ps(pid)


def ancestors(pid: int | None = None, lookup=describe) -> list:
    """[(pid, start time, name)] of the processes above ``pid`` (default: this one), nearest first."""
    out, seen = [], set()
    current = lookup(os.getpid() if pid is None else pid)
    while current is not None and len(out) < MAX_DEPTH:
        parent = current[0]
        if parent <= 0 or parent in seen:
            break
        seen.add(parent)
        current = lookup(parent)
        if current is None:
            break
        out.append((parent, current[1], current[2]))
    return out


def _is_host(name: str) -> bool:
    """A terminal, a multiplexer or the system. ``gnome-terminal-`` is ``gnome-terminal-server`` as Linux keeps it."""
    return (name in _HOSTS or any(name.startswith(host + " ") for host in _HOSTS)
            or (len(name) == COMM_LENGTH and any(host.startswith(name) for host in _HOSTS)))


def runner(pid: int | None = None, lookup=describe):
    """The agent tool that ran this hook: (pid, start time, name), or None.

    The nearest ancestor that is not a shell. None when that is a terminal, a
    multiplexer or the system itself — a human ran the hook by hand.
    """
    for candidate in ancestors(pid, lookup):
        name = _name(candidate[2]).lower()
        if name in _SHELLS:
            continue
        if candidate[0] <= 1 or _is_host(name):
            return None
        return candidate
    return None


def alive(pid: int) -> bool:
    try:
        os.kill(int(pid), 0)
    except PermissionError:
        return True
    except (OSError, ValueError, TypeError, OverflowError):
        return False
    return True
