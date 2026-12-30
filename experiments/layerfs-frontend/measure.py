"""Host pressure, process-tree peak increment, background load and disk accounting.

Roadmap accounting rules (docs/layerfs-roadmap.zh-CN.md, "样本与计时"):
- CPU is the process tree's cumulative time.
- Memory reports host pressure and the process tree's peak increment, with the
  sampling period and the risk of double-counting shared pages stated.
- Disk splits logical size, baseline and new physical occupancy.  When shared
  blocks cannot be attributed reliably the result is marked unknown; per-tree
  logical sizes must never be summed into a claimed saving.
"""

import math
import os
from pathlib import Path
import platform
import shutil
import subprocess
import threading
import time

KB = 1024
MB = 1024 * 1024


def _run(args, timeout=10):
    return subprocess.check_output(args, text=True, stderr=subprocess.DEVNULL, timeout=timeout)


def parse_ps(text):
    """Parse ``ps -Ao pid=,ppid=,pcpu=,rss=,args=`` into pid/ppid/percent/rss_kb/command rows."""
    rows = []
    for line in text.splitlines():
        parts = line.split(None, 4)
        if len(parts) < 4:
            continue
        try:
            pid, ppid = int(parts[0]), int(parts[1])
            percent = float(parts[2])
            rss_kb = int(parts[3])
        except ValueError:
            continue
        command = parts[4].strip() if len(parts) == 5 else ""
        rows.append({"pid": pid, "ppid": ppid, "percent": percent, "rss_kb": rss_kb, "command": command})
    return rows


def parse_vm_stat(text):
    """Parse macOS ``vm_stat`` into byte counts keyed by its labels."""
    page = 4096
    values = {}
    for line in text.splitlines():
        if "page size of" in line:
            parts = line.split("page size of", 1)[1]
            number = parts.split()[0].strip()
            try:
                page = int(number)
            except ValueError:
                pass
            continue
        if ":" not in line:
            continue
        label, _, rest = line.partition(":")
        label = label.strip().lower().replace(" ", "_")
        number = rest.strip().split(".")[0].strip()
        try:
            values[label] = int(number) * page
        except ValueError:
            continue
    return {"page_size": page, "bytes": values}


def parse_memory_pressure(text):
    """Parse macOS ``memory_pressure`` free percentage, or None when it is absent."""
    for line in text.splitlines():
        if "System-wide memory free percentage" in line:
            number = line.split(":")[-1].strip().rstrip("%")
            try:
                return float(number)
            except ValueError:
                return None
    return None


def parse_meminfo(text):
    """Parse Linux ``/proc/meminfo`` into byte counts."""
    values = {}
    for line in text.splitlines():
        if ":" not in line:
            continue
        label, _, rest = line.partition(":")
        number = rest.strip().split()[0]
        try:
            values[label.strip()] = int(number) * KB
        except ValueError:
            continue
    return values


def parse_swapusage(text):
    """Parse macOS ``sysctl -n vm.swapusage`` (``total = ..M used = ..M free = ..M``)."""
    out = {}
    units = {"K": KB, "M": MB, "G": 1024 * MB}
    words = text.replace("=", " ").split()
    for index, word in enumerate(words):
        if word in ("total", "used", "free") and index + 1 < len(words):
            raw = words[index + 1].rstrip(",")
            suffix = raw[-1] if raw and raw[-1] in units else ""
            number = raw[:-1] if suffix else raw
            try:
                value = float(number)
            except ValueError:
                continue
            out[word + "_bytes"] = int(value * units[suffix]) if suffix else int(value)
    return out


def host_pressure_sample():
    """One host-wide memory pressure reading; ``measured`` says whether it could be read."""
    system = platform.system()
    try:
        if system == "Darwin":
            vm = parse_vm_stat(_run(["vm_stat"]))
            pressure = parse_memory_pressure(_run(["memory_pressure"]))
            swap = parse_swapusage(_run(["sysctl", "-n", "vm.swapusage"]))
            pages = vm["bytes"]
            total_bytes = None
            try:
                total_bytes = int(_run(["sysctl", "-n", "hw.memsize"]))
            except Exception:
                pass
            available = pages.get("pages_free", 0) + pages.get("pages_speculative", 0)
            return {
                "measured": pressure is not None,
                "method": "vm_stat + memory_pressure + sysctl vm.swapusage",
                "free_pct": pressure,
                "free_bytes": available,
                "wired_bytes": pages.get("pages_wired_down"),
                "compressed_bytes": pages.get("pages_occupied_by_compressor"),
                "swap_used_bytes": swap.get("used_bytes"),
                "swap_total_bytes": swap.get("total_bytes"),
                "total_bytes": total_bytes,
            }
        if system == "Linux":
            info = parse_meminfo(_run(["cat", "/proc/meminfo"]))
            total = info.get("MemTotal")
            available = info.get("MemAvailable")
            if total is None or available is None:
                return {"measured": False, "reason": "meminfo lacks MemTotal or MemAvailable"}
            swap_total = info.get("SwapTotal", 0)
            swap_free = info.get("SwapFree", 0)
            return {
                "measured": True,
                "method": "/proc/meminfo MemAvailable/MemTotal",
                "free_pct": 100.0 * available / total if total else None,
                "free_bytes": available,
                "wired_bytes": info.get("Unevictable"),
                "compressed_bytes": None,
                "swap_used_bytes": max(swap_total - swap_free, 0),
                "swap_total_bytes": swap_total,
                "total_bytes": total,
            }
        return {"measured": False, "reason": f"no pressure reader for {system}"}
    except Exception as exc:  # measurement must never kill the round
        return {"measured": False, "reason": f"host pressure unreadable: {type(exc).__name__}"}


def _ps_rows():
    return parse_ps(_run(["ps", "-Ao", "pid=,ppid=,pcpu=,rss=,args="]))


def process_tree(rows, root_pids, markers=()):
    """Select processes belonging to this round: roots and their ppid closure, plus detached matches.

    Detached processes (the LayerFS daemon reparented to init) are matched only by
    a marker unique to this round's scratch root.
    """
    by_pid = {row["pid"]: row for row in rows}
    children = {}
    for row in rows:
        children.setdefault(row["ppid"], []).append(row)
    selected = {}
    stack = list(root_pids)
    seen = set()
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        row = by_pid.get(pid)
        if row is not None:
            selected[pid] = row
        for row in children.get(pid, []):
            if row["pid"] not in selected:
                selected[row["pid"]] = row
            stack.append(row["pid"])
    markers = tuple(m for m in markers if m)
    detached = []
    for row in rows:
        if row["pid"] in selected or not markers:
            continue
        if any(marker in row["command"] for marker in markers):
            selected[row["pid"]] = row
            detached.append(row["pid"])
    return {"rows": list(selected.values()), "detached_pids": detached}


def tree_snapshot(root_pids, markers=()):
    """One process-tree reading with a shared-page caveat attached by the caller."""
    try:
        rows = _ps_rows()
    except Exception as exc:
        return {"measured": False, "reason": f"ps unreadable: {type(exc).__name__}"}
    picked = process_tree(rows, root_pids, markers)
    tree_rows = picked["rows"]
    rss_bytes = sum(row["rss_kb"] for row in tree_rows) * KB
    tree_pids = {row["pid"] for row in tree_rows}
    others = [row for row in rows if row["pid"] not in tree_pids]
    busy_others = sum(1 for row in others if row["percent"] >= 10.0)
    return {
        "measured": True,
        "rss_bytes": rss_bytes,
        "processes": len(tree_rows),
        "detached_processes": len(picked["detached_pids"]),
        "host_processes_total": len(rows),
        "other_processes": len(others),
        "other_processes_cpu_over_10pct": busy_others,
        "other_rss_bytes": sum(row["rss_kb"] for row in others) * KB,
    }


class RoundSampler(threading.Thread):
    """Sample host pressure and the round's process tree until stopped.

    Memory pressure is read every ``memory_period`` seconds (cheap: vm_stat plus
    memory_pressure, or /proc/meminfo).  The process tree is read every
    ``tree_period`` seconds (ps over every host process, so it is deliberately
    less frequent than the pressure reading).
    """

    def __init__(self, root_pids_provider, markers_provider=(), memory_period=0.5, tree_period=1.0):
        super().__init__(daemon=True)
        self._root_pids = root_pids_provider
        self._markers = markers_provider
        self.memory_period = memory_period
        self.tree_period = tree_period
        self._stop_event = threading.Event()
        self.memory_samples = []
        self.tree_samples = []
        self.load_samples = []
        self.baseline_tree = None
        self.errors = []

    def baseline(self):
        self.baseline_tree = tree_snapshot(self._root_pids(), self._markers())
        self.load_samples.append(list(os.getloadavg()))

    def _read_memory(self):
        sample = host_pressure_sample()
        sample["t"] = time.monotonic()
        return sample

    def run(self):
        next_memory = time.monotonic()
        next_tree = next_memory
        next_load = next_memory
        memory_counter = 0
        while not self._stop_event.is_set():
            now = time.monotonic()
            if now >= next_memory:
                self.memory_samples.append(self._read_memory())
                memory_counter += 1
                next_memory = now + self.memory_period
                # The load average moves slowly; read it every fourth memory tick.
                if memory_counter % 4 == 0:
                    self.load_samples.append(list(os.getloadavg()))
            if now >= next_tree:
                snapshot = tree_snapshot(self._root_pids(), self._markers())
                snapshot["t"] = now
                self.tree_samples.append(snapshot)
                next_tree = now + self.tree_period
            wait = max(0.01, min(next_memory, next_tree) - time.monotonic())
            self._stop_event.wait(min(wait, 0.25))

    def stop(self):
        self._stop_event.set()
        self.join(timeout=15)

    def summary(self, loadavg_start=None, loadavg_end=None):
        memory_measured = [s for s in self.memory_samples if s.get("measured")]
        trees_measured = [s for s in self.tree_samples if s.get("measured")]
        memory = {
            "measured": bool(memory_measured),
            "method": memory_measured[0].get("method") if memory_measured else "unread",
            "sampling_period_s": self.memory_period,
            "samples": len(self.memory_samples),
        }
        if memory_measured:
            pcts = [s["free_pct"] for s in memory_measured if s.get("free_pct") is not None]
            memory.update(
                {
                    "host_free_pct_min": min(pcts) if pcts else None,
                    "host_free_pct_max": max(pcts) if pcts else None,
                    "host_free_pct_mean": (sum(pcts) / len(pcts)) if pcts else None,
                    "host_free_bytes_min": min(s["free_bytes"] for s in memory_measured if s.get("free_bytes") is not None),
                    "swap_used_bytes_max": max((s.get("swap_used_bytes") or 0) for s in memory_measured),
                    "swap_total_bytes": max((s.get("swap_total_bytes") or 0) for s in memory_measured),
                    "total_bytes": next((s.get("total_bytes") for s in memory_measured if s.get("total_bytes")), None),
                }
            )
            memory["note"] = (
                "host-wide free percentage and available bytes sampled every "
                f"{self.memory_period}s; OS counters count shared pages once, but include every "
                "process on the host, so other tasks' memory is not separated from ours"
            )
        else:
            reasons = [s.get("reason") for s in self.memory_samples if s.get("reason")]
            memory["reason"] = reasons[0] if reasons else "no samples"
        tree = {
            "measured": bool(trees_measured) and self.baseline_tree is not None and self.baseline_tree.get("measured", False),
            "method": (
                "ps -Ao pid,ppid,pcpu,rss,args every "
                f"{self.tree_period}s; ppid closure of the round and detached processes whose "
                "args carry this round's scratch root"
            ),
            "sampling_period_s": self.tree_period,
            "samples": len(self.tree_samples),
            "shared_page_risk": (
                "sum of RSS across processes double-counts shared libraries and mapped pages, "
                "excludes page cache and kernel memory; the peak increment is not exclusive "
                "memory and is not additive with host pressure"
            ),
        }
        if tree["measured"]:
            baseline = self.baseline_tree["rss_bytes"]
            peaks = [s["rss_bytes"] for s in trees_measured]
            peak = max(peaks)
            tree.update(
                {
                    "baseline_rss_bytes": baseline,
                    "peak_rss_bytes": peak,
                    "peak_delta_bytes": peak - baseline,
                    "peak_processes": max(s["processes"] for s in trees_measured),
                    "detached_included": any(s.get("detached_processes") for s in trees_measured),
                }
            )
        else:
            tree["reason"] = (self.baseline_tree or {}).get("reason") or next(
                (s.get("reason") for s in self.tree_samples if s.get("reason")), "no samples"
            )
        loads = self.load_samples + ([loadavg_end] if loadavg_end else [])
        host = {
            "cpus": os.cpu_count(),
            "loadavg_start": loadavg_start,
            "loadavg_end": loadavg_end,
            "load1_min": min(l[0] for l in loads) if loads else None,
            "load1_max": max(l[0] for l in loads) if loads else None,
        }
        if trees_measured:
            host["processes_total_max"] = max(s["host_processes_total"] for s in trees_measured)
            host["other_processes_max"] = max(s["other_processes"] for s in trees_measured)
            host["other_processes_cpu_over_10pct_max"] = max(s["other_processes_cpu_over_10pct"] for s in trees_measured)
            host["other_rss_bytes_max"] = max(s["other_rss_bytes"] for s in trees_measured)
        host["other_tasks_note"] = (
            "host-wide counts only; process names and command lines are never recorded"
        )
        status = "measured" if memory["measured"] and tree["measured"] else (
            "partial" if (memory["measured"] or tree["measured"]) else "not_measured"
        )
        return {"status": status, "memory": memory, "process_tree": tree, "host": host}


def _walk_tree(path, skip_mounts=True, exclude=()):
    """Walk one tree without following symlinks: logical bytes, allocated bytes, files."""
    logical = 0
    allocated = 0
    files = 0
    directories = 0
    symlinks = 0
    skipped_mounts = 0
    excluded = tuple(str(Path(p)) for p in exclude)
    stack = [path]
    while stack:
        current = stack.pop()
        try:
            entries = list(os.scandir(current))
        except OSError:
            continue
        for entry in entries:
            try:
                if entry.path in excluded:
                    continue
                if entry.is_symlink():
                    symlinks += 1
                elif entry.is_dir(follow_symlinks=False):
                    if skip_mounts and os.path.ismount(entry.path):
                        skipped_mounts += 1
                        continue
                    directories += 1
                    stack.append(entry.path)
                elif entry.is_file(follow_symlinks=False):
                    info = entry.stat(follow_symlinks=False)
                    logical += info.st_size
                    blocks = getattr(info, "st_blocks", 0)
                    allocated += blocks * 512
                    files += 1
            except OSError:
                continue
    return {
        "logical_bytes": logical,
        "allocated_bytes": allocated,
        "files": files,
        "directories": directories,
        "symlinks": symlinks,
        "skipped_mounts": skipped_mounts,
    }


def disk_snapshot(trees, anchor, skip_mounts=True, exclude=()):
    """Read per-tree logical/allocated sizes and the anchor filesystem's free space.

    ``trees`` maps a private-tree label to a Path; labels and numbers only ever
    leave this function.  ``anchor`` is any path on the scratch filesystem.
    Mount points below a tree are not descended into (a stuck FUSE/NFS mount
    must not block the walk); they are counted in ``skipped_mounts`` instead.
    ``exclude`` lists private paths skipped by every tree walk (for example a
    LayerFS store that is reported as its own tree).
    """
    try:
        stat = os.statvfs(anchor)
        fs = {
            "free_bytes": stat.f_bavail * stat.f_frsize,
            "total_bytes": stat.f_blocks * stat.f_frsize,
            "fsid": [stat.f_fsid & 0xFFFFFFFF, (stat.f_fsid >> 32) & 0xFFFFFFFF],
            "measured": True,
        }
    except OSError as exc:
        fs = {"measured": False, "reason": type(exc).__name__}
    out_trees = {}
    for label, path in trees.items():
        if not os.path.exists(path):
            # The tree does not exist yet: zero bytes is a real baseline, not a missing reading.
            out_trees[label] = {
                "measured": True,
                "present": False,
                "logical_bytes": 0,
                "allocated_bytes": 0,
                "files": 0,
                "directories": 0,
                "symlinks": 0,
                "skipped_mounts": 0,
            }
            continue
        walked = _walk_tree(path, skip_mounts=skip_mounts, exclude=exclude)
        walked["measured"] = True
        walked["present"] = True
        out_trees[label] = walked
    return {"fs": fs, "trees": out_trees}


def disk_delta(before, after, isolated_volume=False):
    """Report baseline, logical size, allocated size and whole-filesystem free space.

    The roadmap asks for logical size, baseline and new physical occupancy, and
    says shared blocks that cannot be attributed reliably must be marked unknown.
    On a shared host the whole-filesystem free-space change includes every other
    writer (the smoke run saw the host free space rise by gigabytes during a
    round), and extents shared by APFS clones or LayerFS objects have no single
    owner.  So ``physical_attribution`` is ``unknown`` unless the caller states
    the scratch tree sits on an isolated volume (``isolated_volume=True``), and
    per-tree logical/allocated sums are never added up into a claimed saving.
    """
    fs_before = before.get("fs", {}) if before else {}
    fs_after = after.get("fs", {}) if after else {}
    measurable = (
        fs_before.get("measured", "free_bytes" in fs_before)
        and fs_after.get("measured", "free_bytes" in fs_after)
        and "free_bytes" in fs_before
        and "free_bytes" in fs_after
        and fs_before.get("fsid") == fs_after.get("fsid")
    )
    trees = {}
    labels = set((before or {}).get("trees", {})) | set((after or {}).get("trees", {}))
    for label in sorted(labels):
        a = after.get("trees", {}).get(label, {}) if after else {}
        b = before.get("trees", {}).get(label, {}) if before else {}
        trees[label] = {
            "before_logical_bytes": b.get("logical_bytes") if b.get("measured") else None,
            "after_logical_bytes": a.get("logical_bytes") if a.get("measured") else None,
            "before_allocated_bytes": b.get("allocated_bytes") if b.get("measured") else None,
            "after_allocated_bytes": a.get("allocated_bytes") if a.get("measured") else None,
            "logical_delta_bytes": (
                (a.get("logical_bytes", 0) - b.get("logical_bytes", 0))
                if b.get("measured") and a.get("measured")
                else None
            ),
            "allocated_delta_bytes": (
                (a.get("allocated_bytes", 0) - b.get("allocated_bytes", 0))
                if b.get("measured") and a.get("measured")
                else None
            ),
            "files_after": a.get("files") if a.get("measured") else None,
            "directories_after": a.get("directories") if a.get("measured") else None,
            "skipped_mounts": a.get("skipped_mounts") if a.get("measured") else None,
        }
    logical_growth = None
    allocated_growth = None
    if measurable:
        logicals = [t["logical_delta_bytes"] for t in trees.values() if t["logical_delta_bytes"] is not None]
        allocs = [t["allocated_delta_bytes"] for t in trees.values() if t["allocated_delta_bytes"] is not None]
        if logicals:
            logical_growth = sum(logicals)
        if allocs:
            allocated_growth = sum(allocs)
    attributed = bool(measurable and isolated_volume)
    result = {
        "method": (
            "statvfs whole-filesystem free space before/after the round, plus a per-tree walk "
            "without following symlinks or descending into mount points, summing st_size "
            "(logical) and st_blocks*512 (allocated file metadata, not exclusive disk blocks)"
        ),
        "baseline": {
            "fs_free_bytes": fs_before.get("free_bytes"),
            "fs_total_bytes": fs_before.get("total_bytes"),
            "tree_logical_bytes": sum(
                (b.get("logical_bytes") or 0)
                for b in ((before or {}).get("trees", {})).values()
                if b.get("measured")
            ),
            "tree_allocated_bytes": sum(
                (b.get("allocated_bytes") or 0)
                for b in ((before or {}).get("trees", {})).values()
                if b.get("measured")
            ),
        },
        "after": {
            "fs_free_bytes": fs_after.get("free_bytes"),
            "tree_logical_bytes": sum(
                (a.get("logical_bytes") or 0)
                for a in ((after or {}).get("trees", {})).values()
                if a.get("measured")
            ),
            "tree_allocated_bytes": sum(
                (a.get("allocated_bytes") or 0)
                for a in ((after or {}).get("trees", {})).values()
                if a.get("measured")
            ),
            "tree_logical_bytes_by_tree": {
                label: a.get("logical_bytes")
                for label, a in ((after or {}).get("trees", {})).items()
                if a.get("measured")
            },
            "tree_files": sum(
                (a.get("files") or 0)
                for a in ((after or {}).get("trees", {})).values()
                if a.get("measured")
            ),
        },
        "whole_fs_free_space_change_bytes": (
            fs_before["free_bytes"] - fs_after["free_bytes"] if measurable else None
        ),
        "logical_growth_bytes": logical_growth,
        "allocated_growth_bytes": allocated_growth,
        "same_filesystem": measurable,
        "isolated_volume": bool(isolated_volume) and measurable,
        "trees": trees,
        "physical_attribution": "known" if attributed else "unknown",
        "attribution_note": (
            "whole-filesystem free-space change includes every other host writer, and shared "
            "extents (APFS clones, LayerFS shared objects, page cache) have no single owner; "
            "allocated_growth_bytes is the sum of per-file st_blocks metadata and can double-"
            "count shared blocks, so it is a logical/metadata figure, never an exclusive "
            "physical footprint.  Never add per-tree logical sizes as a measured saving."
        ),
        "attribution_reason": (
            None
            if attributed
            else (
                "statvfs unavailable or filesystem changed during the round"
                if not measurable
                else "shared host filesystem and shared extents: this round cannot attribute the "
                "free-space change or allocated blocks to one arm without an isolated volume"
            )
        ),
    }
    return result
