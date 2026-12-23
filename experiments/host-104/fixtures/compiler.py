#!/usr/bin/env python3
"""A deterministic local stand-in for a frontend build (Vite/Next/tsc).

Reads every regular file under --source, derives one output file per input with
PBKDF2-HMAC-SHA256 work so a cold build costs real CPU and a cache hit does not,
and writes a manifest naming every input and output digest. No network, no npm,
no wall-clock or machine dependence: identical inputs give identical bytes.

This is a stand-in, not a real toolchain: see README.md "Limits".
"""

import argparse
import hashlib
import json
import os
import sys
import time
from pathlib import Path

COMPILER_VERSION = "host104-compiler/1"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def regular_files(root):
    found = []
    for base, dirs, files in os.walk(root):
        dirs.sort()
        for name in sorted(files):
            path = Path(base) / name
            if path.is_file() and not path.is_symlink():
                found.append(path.relative_to(root).as_posix())
    return sorted(found)


def derive(data, salt, work):
    key = salt.encode("utf-8")
    out = bytearray()
    for index in range(4):
        out.extend(hashlib.pbkdf2_hmac("sha256", data, key + b"|" + str(index).encode(), work, 64))
    return bytes(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--flags", default="")
    parser.add_argument("--platform", default="")
    parser.add_argument("--env", action="append", default=[])
    parser.add_argument("--work", type=int, default=120000)
    parser.add_argument("--fail", action="store_true", help="write partial output, then exit 3")
    parser.add_argument("--sleep", type=float, default=0.0)
    parser.add_argument("--counter", default="", help="append one line per compiler run")
    args = parser.parse_args()

    source = Path(args.source)
    out = Path(args.out)
    if args.counter:
        Path(args.counter).parent.mkdir(parents=True, exist_ok=True)
        with open(args.counter, "a", encoding="utf-8") as handle:
            handle.write("%d\n" % os.getpid())
    if args.sleep > 0:
        time.sleep(args.sleep)

    env = sorted(item.split("=", 1) for item in args.env if "=" in item)
    env_text = "|".join("%s=%s" % (key, value) for key, value in env)
    files = regular_files(source)
    inputs = {}
    outputs = {}
    (out / "src").mkdir(parents=True, exist_ok=True)
    for relative in files:
        data = (source / relative).read_bytes()
        inputs[relative] = sha256(data)
        if args.fail and len(outputs) >= 1:
            break
        salt = "host104-compiler-v1|%s|%s|%s|%s" % (relative, args.flags, args.platform, env_text)
        rendered = derive(data, salt, args.work)
        target = out / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(rendered)
        outputs[relative] = sha256(rendered)
    if args.fail:
        sys.stderr.write("compiler: simulated failure after partial output\n")
        return 3

    combined = sha256(
        json.dumps(
            {"inputs": inputs, "flags": args.flags, "platform": args.platform, "env": env},
            sort_keys=True,
        ).encode("utf-8")
    ).encode("ascii")
    generated = derive(combined, "host104-generated", args.work)
    (out / "generated").mkdir(parents=True, exist_ok=True)
    (out / "generated" / "routes.js").write_bytes(generated)
    outputs["generated/routes.js"] = sha256(generated)
    deps = {
        "optimized": [
            {"file": "src/app.js", "digest": combined.decode("ascii")[:16]},
            {"file": "src/main.js", "digest": combined.decode("ascii")[16:32]},
        ]
    }
    (out / ".vite").mkdir(parents=True, exist_ok=True)
    (out / ".vite" / "deps.json").write_text(json.dumps(deps, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    outputs[".vite/deps.json"] = sha256((out / ".vite" / "deps.json").read_bytes())
    manifest = {
        "schema": "harness.host104.build/v1",
        "compiler": COMPILER_VERSION,
        "flags": args.flags,
        "platform": args.platform,
        "env": dict(env),
        "inputs": inputs,
        "outputs": outputs,
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print("compiled %d file(s)" % len(files))
    return 0


if __name__ == "__main__":
    sys.exit(main())
