import json
import os
import re
import subprocess as sp
import tempfile
from pathlib import Path

import cases

root = Path(__file__).resolve().parent
src = root / "src"
(root / "empty").mkdir(mode=0o700, exist_ok=True)
(root / "logs").mkdir(mode=0o700, exist_ok=True)
deps = Path(os.getenv("DEPS", root.parents[1] / "target/debug/deps"))


def check(task, code, *, holdout=cases.holdout):
    if re.search(
        r"\b(unsafe|include|include_bytes|include_str|env|option_env|extern|thread|process|fs|net|asm|Command|global_asm|no_mangle|link_section|export_name)\b|#\s*!",
        code,
    ):
        return "Unsupported API", [], []
    with tempfile.TemporaryDirectory(dir=root / "empty") as td:
        w = Path(td)
        bin = w / "app"
        text = (
            (src / "prelude.rs").read_text()
            + "\n"
            + code
            + "\n"
            + (src / "end.rs").read_text()
        )
        (w / "main.rs").write_text(text)
        env = {"PATH": os.environ["PATH"], "HOME": td, "HARNESS_HOME": td, "TMPDIR": td}
        r = sp.run(
            [
                "rustc",
                "--edition",
                "2021",
                "--cfg",
                task,
                "--cap-lints",
                "allow",
                "-L",
                "dependency=" + str(deps),
                "--extern",
                "serde_json=" + str(next(deps.glob("libserde_json-*.rlib"))),
                "main.rs",
                "-o",
                "app",
            ],
            cwd=td,
            env=env,
            capture_output=True,
            check=False,
            text=True,
            timeout=45,
        )
        if r.returncode:
            return r.stderr[:1250], [], []
        pub = cases.cases(task, False)
        hidden = holdout(task)
        samples = pub + hidden
        policy = f'(version 1)(allow default)(deny network*)(deny file-write*)(deny process-fork)(deny file-read* (subpath "/Users"))(allow file-read* (subpath "{w}"))'
        try:
            run = sp.run(
                ["sandbox-exec", "-p", policy, str(bin)],
                env=env,
                cwd=td,
                input="".join(json.dumps(x[1]) + "\n" for x in samples),
                text=True,
                capture_output=True,
                check=False,
                timeout=5,
            )
            ans = [json.loads(l) for l in run.stdout.splitlines()]
            if run.returncode or len(ans) != len(samples):
                return "panic or invalid output", [], []
        except (ValueError, sp.TimeoutExpired):
            return "invalid output or timeout", [], []
        bad = [[i, x, y, z] for (i, x, y), z in zip(pub, ans) if y != z]
        fail = [i for (i, x, y), z in zip(hidden, ans[len(pub) :]) if y != z]
        return "", bad, fail


if __name__ == "__main__":
    for task in ["brief", "hooks"]:
        err, bad, fail = check(task, (src / (task + ".rs")).read_text())
        print(task, err[:200], [x[0] for x in bad], fail)
