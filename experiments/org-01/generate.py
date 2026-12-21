#!/usr/bin/env python3
"""Generate one Org Pack draft from one protocol input with a headless model call.

Usage:
  python3 experiments/org-01/generate.py --input experiments/org-01/inputs/harness-rd.json \
      --out experiments/org-01/drafts/harness-rd --response-out experiments/org-01/results/harness-rd.response.json

  # Re-materialize a recorded response without calling a model (reproducible, offline):
  python3 experiments/org-01/generate.py --input <input.json> \
      --from-response <response.json> --out <draft-dir>

The model call is `claude -p --bare --restricted` with `--json-schema` (see protocol/output-schema.json),
run in an empty scratch directory with a scratch HOME, so the model cannot touch this repository.
The draft it returns is written as files and is NOT in force: approval.json says approved=false.
Standard library only.
"""
import argparse
import datetime
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROTOCOL = HERE / "protocol"
DEFAULT_MODEL = "ccs-claude-openai--deepseek-v4.1-flash-1214[1m]"


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def build_prompt(input_path: Path) -> str:
    prompt = (PROTOCOL / "generate-prompt.md").read_text(encoding="utf-8")
    return prompt + "```json\n" + input_path.read_text(encoding="utf-8").strip() + "\n```\n"


def call_model(prompt: str, schema_path: Path, model: str, budget_usd: str, timeout_s: int) -> dict:
    """Run one headless call in a scratch worktree and return the call envelope.

    The model writes its answer to `<work>/draft.json` and the Org Pack files under `<work>/pack/`
    with the Write tool; the prompt carries protocol/generate-prompt.md and the input JSON. The
    call is `claude -p --bare --restricted --tools Read Write Edit Glob Grep --permission-mode
    acceptEdits`, in an empty scratch directory with a scratch HOME, so it cannot touch this
    repository. Standard library only.
    """
    scratch = Path(tempfile.mkdtemp(prefix="org01-gen-"))
    try:
        work = scratch / "work"
        home = scratch / "home"
        (work / "pack").mkdir(parents=True)
        home.mkdir()
        # Inherit the shell so the local model proxy (ANTHROPIC_BASE_URL / ANTHROPIC_AUTH_TOKEN)
        # is reachable, but point HOME and HARNESS_HOME at the scratch directory: the call never
        # sees this machine's real ~/.harness.
        env = dict(os.environ)
        env.update({
            "HOME": str(home),
            "HARNESS_HOME": str(home / ".harness"),
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
        })
        argv = [
            "claude", "-p",
            "--bare", "--restricted",
            "--model", model,
            "--tools", "Read Write Edit Glob Grep",
            "--permission-mode", "acceptEdits",
            "--no-session-persistence",
            "--output-format", "json",
        ]
        if budget_usd:
            argv += ["--max-budget-usd", budget_usd]
        argv.append(prompt)
        started = datetime.datetime.now(datetime.timezone.utc)
        proc = subprocess.run(
            argv, cwd=str(work), env=env, stdin=subprocess.DEVNULL,
            capture_output=True, text=True, timeout=timeout_s,
        )
        ended = datetime.datetime.now(datetime.timezone.utc)
        envelope = json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
        if proc.returncode != 0 and not envelope.get("is_error"):
            sys.stderr.write(proc.stderr)
            raise SystemExit(f"claude exited {proc.returncode}")
        draft = {}
        draft_path = work / "draft.json"
        if draft_path.is_file():
            draft = json.loads(draft_path.read_text(encoding="utf-8"))
        pack_root = work / "pack"
        pack_files = {}
        if pack_root.is_dir():
            for f in sorted(pack_root.rglob("*")):
                if f.is_file():
                    pack_files[f.relative_to(pack_root).as_posix()] = f.read_text(encoding="utf-8")
        if envelope.get("is_error"):
            # Keep whatever the model already wrote (e.g. error_max_budget_usd): a partial draft
            # with its real cost is evidence; the caller decides whether it is usable.
            envelope["_partial_error"] = f"{envelope.get('subtype')}: {envelope.get('result')}"
            if not draft and not pack_files:
                sys.stderr.write(f"claude reported {envelope['_partial_error']}\n")
                raise SystemExit(f"claude call failed (cost_usd={envelope.get('total_cost_usd')})")
            sys.stderr.write(f"claude stopped early ({envelope['_partial_error']}); salvaging partial draft\n")
        envelope["_draft"] = draft
        envelope["_pack_files"] = pack_files
        envelope["_meta"] = {
            "model": model,
            "started_utc": started.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "ended_utc": ended.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "wall_s": round((ended - started).total_seconds(), 1),
            "prompt_sha256": sha256_text(prompt),
            "schema_sha256": sha256_text(schema_path.read_text(encoding="utf-8")),
            "claude_version": subprocess.run(["claude", "--version"], capture_output=True, text=True).stdout.strip(),
        }
        return envelope
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def structured(envelope: dict) -> dict:
    if envelope.get("is_error"):
        raise SystemExit("model call returned is_error=true: " + str(envelope.get("result"))[:400])
    out = envelope.get("_draft") or envelope.get("structured_output")
    if out is None:
        text = envelope.get("result") or ""
        out = json.loads(text)
    return out


def safe_rel(path: str) -> Path:
    p = Path(path)
    if p.is_absolute() or ".." in p.parts or path.strip() == "":
        raise SystemExit(f"unsafe draft path from model: {path!r}")
    return p


def write_draft(draft: dict, pack_files: dict, out_dir: Path) -> None:
    """Materialize a draft: pack files (from `pack/` in the scratch work dir, or the legacy
    `files` array) plus seats.json and open-questions.md. Never writes outside out_dir."""
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True)
    files = dict(pack_files)
    for entry in draft.get("files", []) or []:
        files.setdefault(entry["path"], entry["content"])
    if not files:
        raise SystemExit("the model returned no pack files (neither pack/ nor a files array)")
    for rel, content in sorted(files.items()):
        target = out_dir / safe_rel(rel)
        target.parent.mkdir(parents=True, exist_ok=True)
        if not content.endswith("\n"):
            content += "\n"
        target.write_text(content, encoding="utf-8")
    (out_dir / "seats.json").write_text(
        json.dumps({"summary": draft.get("summary", ""), "seats": draft.get("seats", []),
                    "open_questions": draft.get("open_questions", [])}, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    (out_dir / "open-questions.md").write_text(render_questions(draft.get("open_questions", [])), encoding="utf-8")


def render_questions(questions: list) -> str:
    lines = ["# Open questions", "",
             "Each one needs an answer from the named person before the draft can be approved.", ""]
    if not questions:
        lines.append("None: the input had no conflict or gap.")
    for i, q in enumerate(questions, 1):
        lines.append(f"{i}. **[{q['kind']}]** {q['question']}")
        lines.append(f"   - Who answers: {q['who']}")
        lines.append(f"   - Evidence: {q['evidence']}")
    return "\n".join(lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--input", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--model", default=DEFAULT_MODEL)
    ap.add_argument("--budget-usd", default="6.00")
    ap.add_argument("--timeout-s", type=int, default=600)
    ap.add_argument("--response-out", default="")
    ap.add_argument("--from-response", default="")
    args = ap.parse_args()

    input_path = Path(args.input)
    if args.from_response:
        envelope = json.loads(Path(args.from_response).read_text(encoding="utf-8"))
    else:
        prompt = build_prompt(input_path)
        envelope = call_model(prompt, PROTOCOL / "output-schema.json", args.model, args.budget_usd, args.timeout_s)
        if args.response_out:
            rp = Path(args.response_out)
            rp.parent.mkdir(parents=True, exist_ok=True)
            rp.write_text(json.dumps(envelope, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    draft = structured(envelope)
    pack_files = envelope.get("_pack_files") or {}
    write_draft(draft, pack_files, Path(args.out))
    meta = envelope.get("_meta") or {}
    n_files = len(pack_files) + len(draft.get("files", []) or [])
    print(f"wrote {args.out}: {n_files} pack file(s), {len(draft.get('seats', []))} seat(s), "
          f"{len(draft.get('open_questions', []))} open question(s); cost_usd={envelope.get('total_cost_usd')}; "
          f"turns={envelope.get('num_turns')}; wall_s={meta.get('wall_s')}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
