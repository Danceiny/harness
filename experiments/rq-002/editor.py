"""A private overlay per chain. The caller supplies its path and redaction policies."""
import os
import re
import subprocess
import tempfile
from pathlib import Path

GAP = "[redacted line; edit either side separately]"


class Refused(ValueError):
    pass


def validate(request):
    for field in ("path", "text"):
        if not isinstance(request.get(field), str):
            raise Refused(f"required string {field} missing; unchanged")
    if set(request) - {"op", "path", "text", "old", "line"}:
        raise Refused("unknown field; replacement must be text; unchanged")
    if request.get("op") != "edit" or not isinstance(request.get("old", ""), str):
        raise Refused("invalid edit; unchanged")
    if GAP in request.get("old", "") or GAP in request["text"]:
        raise Refused("redacted range; unchanged")


class Overlay:
    def __init__(self, parent, files, allowed, visible, permitted):
        self.parent = Path(parent).resolve()
        self.files = Path(files).resolve()
        if self.parent == self.files or self.parent in self.files.parents or self.files in self.parent.parents:
            raise ValueError("use separate trees")
        self.allowed = allowed
        self.visible = visible
        self.permitted = permitted
        self.history = []

    def paths(self, name):
        if (not isinstance(name, str) or not name.endswith(".go") or
                not self.allowed(name) or not re.fullmatch(r"[\w./-]+", name) or
                any(part in {"", ".", ".."} for part in name.split("/"))):
            raise Refused("invalid path")
        for base in (self.parent, self.files):
            if (base / name).resolve() != base / name:
                raise Refused("symlinks are not editable")
        return self.parent / name, self.files / name

    def display(self, source):
        return "".join(line if self.visible(line.rstrip("\r\n")) else GAP + "\n"
                       for line in source.splitlines(keepends=True))

    def read(self, name, line=1):
        original, target = self.paths(name)
        source = (target if target.exists() else original).read_bytes().decode()
        lines = self.display(source).splitlines(keepends=True)
        start = max(0, line - 1)
        result = ""
        for entry in lines[start:start + 110]:
            if len(result) + len(entry) > 4200:
                break
            result += entry
        return result

    @staticmethod
    def _store(path, content):
        if content is None:
            path.unlink()
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
            f.write(content)
        try:
            os.replace(f.name, path)
        finally:
            Path(f.name).unlink(missing_ok=True)

    def edit(self, request):
        validate(request)
        name = request["path"]
        original, target = self.paths(name)
        if original.exists() and name.endswith("_test.go"):
            raise Refused("existing tests protected")
        if not original.parent.is_dir() or not self.permitted(request["text"]):
            raise Refused("outside edit policy")
        previous = target.read_bytes() if target.exists() else None
        old, new = request.get("old", ""), request["text"]
        if previous is not None or original.exists():
            raw = (previous if previous is not None else original.read_bytes()).decode()
            if not old or raw.count(old) != 1 or self.display(raw).count(old) != 1:
                raise Refused("expected one exact visible match; reread a smaller range")
            offset = raw.index(old)
            first = raw.rfind("\n", 0, offset) + 1
            last = raw.find("\n", offset + len(old) - 1)
            span = raw[first:last if last >= 0 else None]
            if self.display(span) != span:
                raise Refused("match touches a redacted line")
            new = raw.replace(old, new, 1)
        elif old:
            raise Refused("missing source")
        if not re.search(r"(?m)^\s*package\s+\w+", new):
            raise Refused("expected a complete Go file; unchanged")
        check = subprocess.run(["gofmt", "-e"], input=new.encode(), capture_output=True,
                               timeout=10, env={"PATH": os.environ["PATH"]})
        if check.returncode:
            location = re.search(rb":(\d+):(\d+):", check.stderr)
            where = " at %s:%s" % tuple(x.decode() for x in location.groups()) if location else ""
            raise Refused("invalid Go syntax" + where + "; unchanged")
        self._store(target, new.encode())
        self.history.append((name, previous))
        return "edited " + name

    def remove_new(self, name):
        original, target = self.paths(name)
        if original.exists() or not target.is_file():
            raise Refused("only files created in this overlay can be removed")
        previous = target.read_bytes()
        self._store(target, None)
        self.history.append((name, previous))

    def undo(self):
        if not self.history:
            raise Refused("no edit to reverse")
        name, previous = self.history[-1]
        self._store(self.paths(name)[1], previous)
        self.history.pop()
