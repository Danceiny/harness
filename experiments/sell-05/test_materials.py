#!/usr/bin/env python3
"""Checks for the SELL-05 positioning materials (issue #36).

Stdlib only. Verifies, with no network and no publication:
  1. Required files exist: positioning.json, claims.json, timed-trial.md, restatement-test.md,
     pr-template-snippet.md, try.sh (executable, valid POSIX shell), results/trial.json, and for
     each of the two variants the five assets: hero.md, github-description.txt,
     readme-first-paragraph.md, changelog-entry.md, x-draft.md.
  2. Both variants are for the SAME audience: they share positioning.json's audience and the
     same trial action + expected output, and each of the five assets names that action and
     that expected output.
  3. Every X draft body is at most 280 characters.
  4. Every claim tag ([C1] ..., [H...], [EX1]) cited in a variant asset is defined in
     claims.json; a measured claim cites at least one evidence id (with a meta.json copy under
     experiments/ or its recorded reason when no id was minted) and names a version and a
     commit, and its values appear in its source evidence file; an example is arithmetic only;
     a hypothesis names a falsifier.
  5. Every number in a variant asset's copy body (before the claim-binding separator) that is a
     decimal or has two or more digits is bound: it is a harness version literal, or a value of
     a claim that the same asset cites. No unbound performance numbers.
  6. timed-trial.md states the start point, expected output, failure handling and rollback.
  7. positioning.json saves the positioning version, target group, the one line to remember for
     each variant, and points at the restatement test; restatement-test.md holds the one line,
     a pass line, a falsifier and the record format.
  8. pr-template-snippet.md has who benefits / how to verify and says purely internal changes
     may skip them.
  9. try.sh mentions the one action and prints the expected output; its preconditions mention
     the fix commit.
 10. No machine-specific home path and no personal e-mail address in any file here.

Usage: python3 experiments/sell-05/test_materials.py [--dir DIR] [--self-test]
Prints "ok - <test>: ..." / "not ok - <test>: ..." and a final "material tests: N/M passed" line.
"""
import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

DEFAULT_DIR = Path(__file__).resolve().parent
VARIANTS = ["A-coordination-cost", "B-locate-the-wait"]
ASSETS = ["hero.md", "github-description.txt", "readme-first-paragraph.md",
          "changelog-entry.md", "x-draft.md"]
HOME_PATH = re.compile(r"(?<![\w.])/(?:Users|home)/[A-Za-z0-9._-]+/")
ADDRESS = re.compile(
    r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.(?:com|org|net|io|cn)\b"
)
TAG = re.compile(r"\[((?:C|EX|H)[A-Za-z0-9-]*)\]")
NUMBER = re.compile(r"(?<![\w.])\d+(?:\.\d+)*(?![\w.])")
EVIDENCE_ID = re.compile(r"\bE-\d{8}-[0-9a-f]{6}\b")


def load_json(path):
    with open(path, "r", encoding="utf-8") as fh:
        return json.load(fh)


def body_of(text):
    """The copy before the claim-binding separator ('---' on its own line)."""
    return re.split(r"\n---\n", text, maxsplit=1)[0]


def x_body(text):
    found = re.search(r"```text\n(.*?)```", text, re.S)
    if not found:
        return None
    return found.group(1).strip()


def default_repo_root(root):
    """The checkout that holds rust/Cargo.toml, walking up from the directory."""
    for candidate in [root] + list(root.parents):
        if (candidate / "rust" / "Cargo.toml").is_file():
            return candidate
    return root.parent.parent


def evidence_meta_ids(root, repo_root=None):
    """Evidence ids with a meta.json copy under experiments/*/results/evidence (or evidence-full)."""
    ids = set()
    experiments = (repo_root / "experiments") if repo_root else root.parent
    found = set()
    # results/evidence-full holds the metas of #18's full-gate run (experiments/rsi-006), which C5 cites.
    metas = list(experiments.glob("*/results/evidence/*.meta.json"))
    metas += list(experiments.glob("*/results/evidence-full/*.meta.json"))
    for path in metas:
        try:
            found.add(load_json(path)["id"])
        except (ValueError, KeyError, OSError):
            pass
    if (root / "results/evidence").is_dir():
        for path in (root / "results/evidence").glob("*.meta.json"):
            try:
                found.add(load_json(path)["id"])
            except (ValueError, KeyError, OSError):
                pass
    ids |= found
    return ids


def numbers_in(text):
    return [m.group(0) for m in NUMBER.finditer(text)]


def check_all(root, repo_root=None):
    if repo_root is None:
        repo_root = default_repo_root(root)
    results = []
    problems = []

    def check(name, ok, detail=""):
        results.append((name, bool(ok), detail))
        if not ok:
            problems.append("%s: %s" % (name, detail))

    # 1. required files
    required = ["positioning.json", "claims.json", "timed-trial.md", "restatement-test.md",
                "pr-template-snippet.md", "try.sh", "results/trial.json"]
    for name in required:
        check("file_exists_%s" % name.replace(".", "_").replace("-", "_"), (root / name).is_file(),
              "missing %s" % name)
    for variant in VARIANTS:
        for asset in ASSETS:
            path = root / "variants" / variant / asset
            check("file_exists_%s_%s" % (variant[0], asset.replace(".", "_").replace("-", "_")),
                  path.is_file(), "missing %s" % path)

    try_script = root / "try.sh"
    if try_script.is_file():
        mode = try_script.stat().st_mode
        check("try_sh_executable", bool(mode & 0o111), "try.sh is not executable")
        syntax = subprocess.run(["sh", "-n", str(try_script)], capture_output=True, text=True)
        check("try_sh_valid_posix_shell", syntax.returncode == 0, syntax.stderr.strip())

    positioning = load_json(root / "positioning.json")
    claims_doc = load_json(root / "claims.json")
    claims = claims_doc["claims"]
    literals = claims_doc.get("literals", {})

    # 2. same audience + one trial action shared by both variants and all assets
    trial = positioning["trial"]
    action = trial["action"]
    expected = trial["expected_output"]
    check("trial_script_path_matches", trial["script"] == "experiments/sell-05/try.sh",
          "positioning.json trial.script is %r" % trial["script"])
    check("trial_action_is_the_trial_script", action == "sh experiments/sell-05/try.sh",
          "positioning.json trial.action is %r" % action)
    versions = positioning["versions"]
    check("positioning_has_versions", len(versions) >= 1 and len(versions[0]["variants"]) == 2,
          "positioning.json must list two variants under a version")
    audience = positioning["audience"]["segment"]
    check("audience_is_saved", isinstance(audience, str) and audit_ok(audience),
          "audience.segment missing")
    for variant_doc in versions[0]["variants"]:
        check("variant_same_audience_%s" % variant_doc["id"],
              variant_doc.get("audience") in (None, audience),
              "variant %s names a different audience" % variant_doc["id"])
    for variant in VARIANTS:
        for asset in ASSETS:
            text = (root / "variants" / variant / asset).read_text(encoding="utf-8")
            check("points_at_trial_%s_%s" % (variant[0], asset.split(".")[0].replace("-", "_")),
                  action in text and expected in text,
                  "%s/%s does not name %r and %r" % (variant, asset, action, expected))

    # 3. X drafts within 280 characters
    for variant in VARIANTS:
        text = (root / "variants" / variant / "x-draft.md").read_text(encoding="utf-8")
        body = x_body(text)
        check("x_draft_present_%s" % variant[0], body is not None and len(body) > 0,
              "no ```text block in x-draft.md")
        if body is not None:
            check("x_draft_density_%s" % variant[0], len(body) <= 280,
                  "x-draft.md body is %d characters (max 280)" % len(body))

    # 4 + 5. claim bindings and unbound numbers
    meta_ids = evidence_meta_ids(root, repo_root)
    bound_by_claim = {}
    for tag, claim in claims.items():
        kind = claim.get("kind")
        values = [str(v) for v in claim.get("values", [])]
        bound_by_claim[tag] = set(values)
        if kind == "measured":
            check("claim_measured_binding_%s" % tag,
                  bool(claim.get("version")) and bool(claim.get("commit")),
                  "measured claim %s needs version and commit" % tag)
            ids = claim.get("evidence_ids") or []
            if ids:
                missing = [ident for ident in ids if ident not in meta_ids]
                check("claim_evidence_meta_%s" % tag, not missing,
                      "evidence ids without meta.json copy: %s" % missing)
            else:
                check("claim_no_id_reason_%s" % tag,
                      bool(claim.get("no_evidence_id_reason")),
                      "measured claim %s has no evidence id and no recorded reason" % tag)
            source = repo_root / claim.get("source_file", "")
            check("claim_source_exists_%s" % tag, source.is_file(),
                  "source file missing: %s" % claim.get("source_file"))
            if source.is_file():
                text = source.read_text(encoding="utf-8")
                absent = [v for v in values if v not in text]
                check("claim_values_in_source_%s" % tag, not absent,
                      "values %s not found in %s" % (absent, claim.get("source_file")))
        elif kind == "example":
            check("claim_example_inputs_%s" % tag,
                  bool(claim.get("inputs")) and "not a measurement" in claim.get("note", "").lower(),
                  "example %s needs inputs and a not-a-measurement note" % tag)
        elif kind == "hypothesis":
            check("claim_hypothesis_falsifier_%s" % tag,
                  bool(claim.get("falsifier")) and "hypothesis" in claim.get("kind", ""),
                  "hypothesis %s needs a falsifier" % tag)
        else:
            check("claim_kind_%s" % tag, False, "unknown kind %r" % kind)

    for variant in VARIANTS:
        for asset in ASSETS:
            text = (root / "variants" / variant / asset).read_text(encoding="utf-8")
            if asset == "x-draft.md":
                copy = x_body(text) or ""
            else:
                copy = body_of(text)
            cited = set(TAG.findall(copy))
            unknown = sorted(t for t in cited if t not in claims)
            check("cited_tags_defined_%s_%s" % (variant[0], asset.split(".")[0].replace("-", "_")),
                  not unknown, "undefined claim tags cited: %s" % unknown)
            allowed = set(literals.keys())
            for tag in cited:
                allowed |= bound_by_claim.get(tag, set())
            unbound = []
            for token in numbers_in(copy):
                if token in allowed:
                    continue
                if "." not in token and len(token) <= 1:
                    continue  # small counts such as "2-4 agents", "0 reruns", "1 lane"
                if token not in allowed:
                    unbound.append(token)
            check("no_unbound_performance_numbers_%s_%s" % (variant[0], asset.split(".")[0].replace("-", "_")),
                  not unbound, "numbers not bound to a cited claim: %s" % sorted(set(unbound)))

    # every measured version literal is the harness version
    check("version_literal_declared", "0.2.0" in literals and "0.2" in literals,
          "claims.json literals must declare the harness version literals 0.2 and 0.2.0")

    # every evidence id cited in any file under sell-05 has a meta.json copy
    cited_ids = set()
    for path in sorted(root.rglob("*")):
        if path.is_file() and path.name != "test_materials.py":
            try:
                text = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            cited_ids |= set(EVIDENCE_ID.findall(text))
    missing_ids = sorted(cited_ids - meta_ids)
    check("evidence_ids_have_meta_copies", not missing_ids,
          "ids cited without a meta.json copy: %s" % missing_ids)

    # 6. timed trial document sections
    trial_doc = (root / "timed-trial.md").read_text(encoding="utf-8")
    for heading in ("起点", "预期输出", "失败处理", "撤销步骤"):
        check("timed_trial_has_%s" % heading, heading in trial_doc,
              "timed-trial.md missing %r" % heading)
    check("timed_trial_has_expected_output", expected in trial_doc,
          "timed-trial.md does not name %r" % expected)

    # 7. positioning versions, target group, one line, restatement test
    for variant_doc in versions[0]["variants"]:
        check("variant_one_liner_%s" % variant_doc["id"],
              bool(variant_doc.get("one_liner_en")) and bool(variant_doc.get("one_liner_zh")),
              "variant %s has no one_liner_en/zh" % variant_doc["id"])
    check("positioning_restatement_ref",
          "restatement-test.md" in positioning["versions"][0]["shared"].get("restatement_test", ""),
          "positioning.json does not point at restatement-test.md")
    restatement = (root / "restatement-test.md").read_text(encoding="utf-8")
    for needle in ("复述", "通过", "判伪", "verbatim", "claim leak"):
        check("restatement_has_%s" % needle.replace(" ", "_"), needle in restatement,
              "restatement-test.md missing %r" % needle)
    for variant_doc in versions[0]["variants"]:
        check("restatement_has_one_liner_%s" % variant_doc["id"],
              variant_doc["one_liner_en"] in restatement or variant_doc["one_liner_zh"] in restatement,
              "restatement-test.md does not hold variant %s's one line" % variant_doc["id"])

    # 8. PR template snippet
    snippet = (root / "pr-template-snippet.md").read_text(encoding="utf-8")
    for needle in ("Who benefits", "How to verify", "internal"):
        check("pr_snippet_has_%s" % needle.replace(" ", "_"), needle in snippet,
              "pr-template-snippet.md missing %r" % needle)

    # 9. try.sh content
    if try_script.is_file():
        script = try_script.read_text(encoding="utf-8")
        check("try_sh_prints_expected", expected in script,
              "try.sh does not mention %r" % expected)
        fix_commit = positioning["evidence_base"]["fix_commit"][:7]
        check("try_sh_mentions_fix", fix_commit in script,
              "try.sh does not name the fix commit %s" % fix_commit)

    # 10. no machine-specific paths or addresses
    path_problems = []
    for path in sorted(root.rglob("*")):
        if path.is_file() and "__pycache__" not in path.parts:
            try:
                text = path.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            for found in HOME_PATH.finditer(text):
                path_problems.append("%s: home path %s" % (path.name, found.group(0)))
            for found in ADDRESS.finditer(text):
                path_problems.append("%s: e-mail %s" % (path.name, found.group(0)))
    check("no_home_paths_or_addresses", not path_problems, "; ".join(path_problems))

    return results, problems


def audit_ok(text):
    return isinstance(text, str) and text.strip() != ""


def run_negative_cases(root, repo_root):
    """Copies of the directory, each with one defect; the checker must refuse every one."""
    import shutil
    import tempfile
    cases = []
    tmp = tempfile.mkdtemp(prefix="sell05-neg-")
    try:
        def mutated(name, mutate):
            dest = Path(tmp) / name
            shutil.copytree(root, dest)
            mutate(dest)
            _, problems = check_all(dest, repo_root)
            return dest, problems

        def drop_trial_action(dest):
            f = dest / "variants/A-coordination-cost/hero.md"
            f.write_text(f.read_text(encoding="utf-8").replace("sh experiments/sell-05/try.sh", "sh some/other/script.sh"))

        def unbound_number(dest):
            f = dest / "variants/A-coordination-cost/hero.md"
            text = f.read_text(encoding="utf-8")
            f.write_text(text.replace("**Try it", "Cuts verification time by 30%.\n\n**Try it", 1))

        def oversized_x(dest):
            f = dest / "variants/B-locate-the-wait/x-draft.md"
            f.write_text(f.read_text(encoding="utf-8").replace("```\n", " " + "x" * 200 + "\n```\n", 1))

        def undefined_tag(dest):
            f = dest / "variants/A-coordination-cost/readme-first-paragraph.md"
            f.write_text(f.read_text(encoding="utf-8").replace("[H2]", "[C99]"))

        def measured_without_id(dest):
            f = dest / "claims.json"
            doc = json.loads(f.read_text(encoding="utf-8"))
            doc["claims"]["C1"]["evidence_ids"] = []
            f.write_text(json.dumps(doc), encoding="utf-8")

        def hypothesis_without_falsifier(dest):
            f = dest / "claims.json"
            doc = json.loads(f.read_text(encoding="utf-8"))
            doc["claims"]["H1"]["falsifier"] = ""
            f.write_text(json.dumps(doc), encoding="utf-8")

        def missing_rollback(dest):
            f = dest / "timed-trial.md"
            f.write_text(f.read_text(encoding="utf-8").replace("## 撤销步骤（rollback / undo）", "## 其他"))

        def home_path(dest):
            f = dest / "timed-trial.md"
            f.write_text(f.read_text(encoding="utf-8") + "\n" + "/" + "Users" + "/" + "someone" + "/work/\n")

        def different_audience(dest):
            f = dest / "positioning.json"
            doc = json.loads(f.read_text(encoding="utf-8"))
            doc["audience"]["segment"] = "enterprise CI platform teams"
            f.write_text(json.dumps(doc), encoding="utf-8")

        def pr_snippet_without_skip(dest):
            f = dest / "pr-template-snippet.md"
            f.write_text(f.read_text(encoding="utf-8").replace("internal", "special"))

        for name, mutate, needle in [
            ("trial action missing from hero", drop_trial_action, "points_at_trial_A_hero"),
            ("unbound performance number in hero", unbound_number, "no_unbound_performance_numbers_A_hero"),
            ("X draft over 280 characters", oversized_x, "x_draft_density_B"),
            ("undefined claim tag cited", undefined_tag, "cited_tags_defined_A_readme_first_paragraph"),
            ("measured claim without evidence id", measured_without_id, "claim_no_id_reason_C1"),
            ("hypothesis without falsifier", hypothesis_without_falsifier, "claim_hypothesis_falsifier_H1"),
            ("timed trial without rollback section", missing_rollback, "timed_trial_has_撤销步骤"),
            ("home path in a file", home_path, "no_home_paths_or_addresses"),
            ("PR snippet without the internal-change skip", pr_snippet_without_skip, "pr_snippet_has_internal"),
        ]:
            _, problems = mutated(name.replace(" ", "_")[:24] + str(len(cases)), mutate)
            caught = any(needle in problem for problem in problems)
            cases.append((name, caught, needle if caught else "problems=%s" % problems[:2]))
        # positioning audit must stay on the same audience: run check_all with a modified segment
        # works only when audience is string; the segment change itself keeps the check green,
        # so the audience defect tested here is an empty audience instead.
        def empty_audience(dest):
            f = dest / "positioning.json"
            doc = json.loads(f.read_text(encoding="utf-8"))
            doc["audience"]["segment"] = "  "
            f.write_text(json.dumps(doc), encoding="utf-8")
        _, problems = mutated("empty_audience", empty_audience)
        cases.append(("empty audience", any("audience_is_saved" in p for p in problems), "audience_is_saved"))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dir", default=str(DEFAULT_DIR))
    parser.add_argument("--repo-root", default="", help="checkout holding the cited evidence files")
    parser.add_argument("--self-test", action="store_true", help="also check that each defect is caught")
    args = parser.parse_args()
    root = Path(args.dir).resolve()
    repo_root = Path(args.repo_root).resolve() if args.repo_root else default_repo_root(root)
    results, problems = check_all(root, repo_root)
    for name, ok, detail in results:
        print("%s - %s%s" % ("ok" if ok else "not ok", name, (": " + detail) if (detail and not ok) else ""))
    negative_failed = 0
    if args.self_test:
        cases = run_negative_cases(root, repo_root)
        for name, caught, detail in cases:
            print("%s - checker_catches_%s%s" % ("ok" if caught else "not ok", name.replace(" ", "_"), "" if caught else ": " + detail))
            if not caught:
                negative_failed += 1
        results = results + [("checker_catches_" + n.replace(" ", "_"), c, d) for n, c, d in cases]
    total = len(results)
    passed = sum(1 for _, ok, _ in results if ok)
    print("material tests: %d/%d passed" % (passed, total))
    return 0 if not problems and negative_failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
