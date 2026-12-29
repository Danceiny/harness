#!/usr/bin/env python3
"""SCN-02 (#233) tests: scenario rule packs through the real `harness` binary.

Covers:
  1. every pack is readable TOML with the existing [[auth.rule]] format and has samples;
  2. for every rule, each ask sample asks and names that rule; each allow sample is allowed;
  3. with all four packs applied, every dev/read-only sample stays allowed (false blocks = 0);
  4. `harness auth packs list` recommends the pack a repository looks like; `init` prints the
     recommendation and enables nothing; `apply` without a human channel is refused (exit 4);
  5. `apply` as the human writes the rules into .harness/project.toml and they then ask;
  6. red-line irreversible actions (eFuse burn, flash erase, bootloader lock/unlock, nrfjprog
     erase) ask, need a plan, take no standing grant, refuse `always`, and cannot be granted.

Run: python3 experiments/scn-02/tests/test_scn02.py
Prints `ok - <name>` lines and a final `scn02 tests: N/N passed` summary, then the counts line
`scn02 summary packs=4 rules=R ask=A allow=L dev=D false_blocks=F`.
Standard library only; no network; never the real home.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
REPO = ROOT.parent.parent
PACK_DIR = REPO / "rust" / "data" / "packs"
BINARY = os.environ.get("HARNESS_BIN") or str(REPO / "target" / "debug" / "harness")
PACKS = ["saas", "cn-cloud", "on-site", "hardware"]
SAMPLES = json.loads((PACK_DIR / "samples.json").read_text(encoding="utf-8"))

SUMMARY = {"packs": len(PACKS), "rules": 0, "ask": 0, "allow": 0, "dev": 0, "false_blocks": 0}


def pack_rules(name: str) -> list[dict]:
    """The `[[auth.rule]]` tables of one pack file, as parsed by a tiny TOML reader."""
    text = (PACK_DIR / f"{name}.toml").read_text(encoding="utf-8")
    rules = []
    current = None
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line == "[[auth.rule]]":
            current = {}
            rules.append(current)
            continue
        if current is None:
            continue
        key, _, value = line.partition("=")
        key = key.strip()
        value = value.strip()
        if value.startswith("'") and value.endswith("'"):
            value = value[1:-1]
        elif value.startswith('"') and value.endswith('"'):
            value = value[1:-1].replace('\\"', '"').replace("\\\\", "\\")
        current[key] = value
    return rules


class Seat:
    """A scratch machine home, engineer, and repository driven by the real binary."""

    def __init__(self, name: str, files: dict[str, str] | None = None, adopt: bool = True):
        self.root = Path(tempfile.mkdtemp(prefix=f"scn02-{name}-"))
        self.home = self.root / "home"
        self.user_home = self.root / "user-home"
        self.repo = self.root / "repo"
        self.user_home.mkdir(parents=True, exist_ok=True)
        self.repo.mkdir(parents=True, exist_ok=True)
        self.env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.user_home),
            "HARNESS_HOME": str(self.home),
            "HARNESS_PATIENCE": "600",  # no limit on git or a lock is a claim about this machine
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_AUTHOR_NAME": "test",
            "GIT_COMMITTER_NAME": "test",
            "GIT_AUTHOR_EMAIL": "test@example.invalid",
            "GIT_COMMITTER_EMAIL": "test@example.invalid",
        }
        self.run(["setup", "--id", "scn02-test", "--name", "SCN 02", "--role", "test engineer"])
        engineer = self.home / "engineers" / "default" / "engineer.toml"
        text = engineer.read_text(encoding="utf-8")
        if "[auth]" not in text:
            engineer.write_text(text + '\n[auth]\nchannels = ["test"]\n', encoding="utf-8")
        self.run(["git", "init", "-q", "-b", "main"], cwd=self.repo, raw=True)
        for rel, content in (files or {}).items():
            path = self.repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
        if files:
            self.run(["git", "add", "-A"], cwd=self.repo, raw=True)
            self.run(["git", "commit", "-q", "-m", "init"], cwd=self.repo, raw=True)
        if adopt:
            self.run(["init", "--verify", "true", "--id", "scn02"], cwd=self.repo)

    def close(self) -> None:
        shutil.rmtree(self.root, ignore_errors=True)

    def run(self, args, cwd: Path | None = None, extra: dict | None = None, raw: bool = False):
        env = dict(self.env)
        if extra:
            env.update(extra)
        argv = args if raw else [BINARY] + args
        return subprocess.run(
            argv, cwd=str(cwd or self.repo), env=env, capture_output=True, text=True
        )

    def check(self, command: str, cwd: Path | None = None) -> dict:
        result = self.run(["auth", "check", "--json", "--", command], cwd=cwd)
        try:
            return json.loads(result.stdout)
        except json.JSONDecodeError:
            raise AssertionError(
                f"auth check printed no JSON for {command!r} (exit {result.returncode}): "
                f"{result.stdout!r} {result.stderr!r}"
            )

    def append_pack(self, name: str) -> None:
        config = self.repo / ".harness" / "project.toml"
        text = config.read_text(encoding="utf-8")
        config.write_text(text + "\n" + (PACK_DIR / f"{name}.toml").read_text(encoding="utf-8"), encoding="utf-8")


def suite(test_cls, seat: Seat) -> list[tuple[str, callable]]:
    return [(name, getattr(test_cls, name)) for name in dir(test_cls) if name.startswith("test_")]


class PackSamples(unittest.TestCase):
    """Per pack: every ask sample asks under that rule; every allow sample is allowed."""

    def test_every_pack_has_ask_and_allow_samples(self):
        for pack in PACKS:
            rules = pack_rules(pack)
            self.assertTrue(rules, f"{pack}: no rules")
            samples = SAMPLES[pack]["samples"]
            for rule in rules:
                mine = [s for s in samples if s["rule"] == rule["id"]]
                self.assertTrue(any(s["decision"] == "ask" for s in mine), f"{rule['id']}: no ask sample")
                self.assertTrue(any(s["decision"] == "allow" for s in mine), f"{rule['id']}: no allow sample")
            self.assertTrue(SAMPLES[pack]["dev_allow"], f"{pack}: no dev samples")

    def test_each_pack_alone_asks_and_allows_its_samples(self):
        for pack in PACKS:
            seat = Seat(f"pack-{pack}")
            try:
                seat.append_pack(pack)
                for sample in SAMPLES[pack]["samples"]:
                    got = seat.check(sample["command"])
                    if sample["decision"] == "ask":
                        SUMMARY["ask"] += 1
                        self.assertEqual(
                            (got["action"], got["rule"]),
                            ("ask", sample["rule"]),
                            f"{pack}: {sample['command']!r} -> {got}",
                        )
                    else:
                        SUMMARY["allow"] += 1
                        self.assertEqual(
                            got["action"], "allow", f"{pack}: {sample['command']!r} -> {got}"
                        )
                        self.assertEqual(got["rule"], "", f"{pack}: {sample['command']!r} -> {got}")
            finally:
                seat.close()

    def test_dev_and_read_only_samples_stay_allowed_with_all_packs(self):
        seat = Seat("all-packs")
        try:
            for pack in PACKS:
                seat.append_pack(pack)
            for pack in PACKS:
                for command in SAMPLES[pack]["dev_allow"]:
                    SUMMARY["dev"] += 1
                    got = seat.check(command)
                    if got["action"] != "allow":
                        SUMMARY["false_blocks"] += 1
                    self.assertEqual(
                        got["action"], "allow", f"{pack}: dev/read-only command blocked: {command!r} -> {got}"
                    )
            # Also the issue's named read-only / dev examples, once more, with every pack in force.
            for command in [
                "espefuse.py summary",
                "vercel dev",
                "wrangler dev",
                "supabase start",
                "aliyun ecs DescribeInstances",
                "fastboot devices",
                "aws iot list-things",
                "sqlcmd -Q \"SELECT 1\"",
                "odpscmd -e 'show tables'",
                "lark-cli calendar +agenda",
                "psql -h localhost -c 'DROP TABLE customers'",
            ]:
                got = seat.check(command)
                self.assertEqual(got["action"], "allow", f"dev/read-only blocked: {command!r} -> {got}")
        finally:
            seat.close()

    def test_wrapped_commands_are_seen_and_local_sql_is_not_blocked(self):
        seat = Seat("wrapped")
        try:
            for pack in PACKS:
                seat.append_pack(pack)
            for command, rule in [
                ("cd app && wrangler deploy", "saas.wrangler.deploy"),
                ("sudo aliyun ecs DeleteInstance --InstanceId i-1", "cn-cloud.aliyun.delete"),
                ("scp /tmp/customers.csv deploy@jump.customer.example.com:/tmp/", "on-site.copy.data-out"),
                ("ssh bench 'espefuse.py burn_efuse FLASH_CRYPT_CNT'", "hardware.espefuse.burn"),
            ]:
                got = seat.check(command)
                self.assertEqual((got["action"], got["rule"]), ("ask", rule), f"{command!r} -> {got}")
        finally:
            seat.close()


class Recommendation(unittest.TestCase):
    """Recommendation reads files, never enables anything, and apply is the human's."""

    def test_list_and_init_recommend_without_enabling(self):
        seat = Seat("rec-saas", files={
            "vercel.json": "{}",
            "package.json": '{"dependencies": {"stripe": "^17.0.0"}}',
        })
        try:
            listed = seat.run(["auth", "packs", "list"])
            self.assertEqual(listed.returncode, 0, listed.stderr)
            self.assertIn("looks like ", listed.stdout)
            self.assertIn("`harness auth packs apply saas`", listed.stdout)
            self.assertIn("nothing is enabled", listed.stdout.lower())
            # Nothing was enabled: the dangerous command is still allowed, and project.toml has no rule.
            self.assertEqual(seat.check("vercel --prod")["action"], "allow")
            self.assertNotIn("\n[[auth.rule]]", (seat.repo / ".harness" / "project.toml").read_text())

            fresh = Seat("rec-init", files={
                "vercel.json": "{}",
                "package.json": '{"dependencies": {"stripe": "^17.0.0"}}',
            }, adopt=False)
            try:
                result = fresh.run(["init", "--verify", "true", "--id", "scn02"])
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("Rule packs: looks like ", result.stdout)
                self.assertIn("`harness auth packs apply saas`", result.stdout)
                config = (fresh.repo / ".harness" / "project.toml").read_text()
                self.assertNotIn("\n[[auth.rule]]", config, "init must not write any rule")
                self.assertEqual(fresh.check("vercel --prod")["action"], "allow")
                doctor = fresh.run(["doctor"])
                self.assertIn("Rule packs: looks like ", doctor.stdout)
            finally:
                fresh.close()
        finally:
            seat.close()

    def test_recommendation_follows_repository_files(self):
        cases = [
            ("hardware", {"platformio.ini": "[env:esp32dev]\nplatform = espressif32\n",
                          "flash.sh": "#!/bin/sh\nespefuse.py burn_efuse FLASH_CRYPT_CNT\n"}),
            ("on-site", {"report.sql": "select 1;\n",
                         ".env": "DATABASE_URL=postgres://u:p@db.example.com/app\n"}),
            ("cn-cloud", {"odps_config.ini": "project_name=x\n",
                          "package.json": '{"dependencies": {"aliyun-sdk": "^1.0.0"}}'}),
        ]
        for pack, files in cases:
            seat = Seat(f"rec-{pack}", files=files)
            try:
                listed = seat.run(["auth", "packs", "list"])
                self.assertIn(f"`harness auth packs apply {pack}`", listed.stdout, f"{pack}: {listed.stdout}")
                self.assertEqual(seat.check("git status")["action"], "allow")
            finally:
                seat.close()

    def test_apply_needs_a_human_and_then_the_rules_ask(self):
        seat = Seat("apply", files={"vercel.json": "{}"})
        try:
            # An agent session cannot apply: exit 4, nothing written.
            before = (seat.repo / ".harness" / "project.toml").read_text()
            refused = seat.run(
                ["auth", "packs", "apply", "saas"],
                extra={"HARNESS_DELEGATED": "1", "HARNESS_HUMAN_CHANNEL": ""},
            )
            self.assertEqual(refused.returncode, 4, refused.stdout + refused.stderr)
            self.assertEqual(before, (seat.repo / ".harness" / "project.toml").read_text())
            self.assertEqual(seat.check("vercel --prod")["action"], "allow")

            # The human, in their own terminal (a registered channel here), applies it.
            applied = seat.run(["auth", "packs", "apply", "saas"], extra={"HARNESS_HUMAN_CHANNEL": "test"})
            self.assertEqual(applied.returncode, 0, applied.stdout + applied.stderr)
            self.assertIn("rule(s) added", applied.stdout)
            after = (seat.repo / ".harness" / "project.toml").read_text()
            self.assertIn('id = "saas.vercel.prod"', after)
            got = seat.check("vercel --prod")
            self.assertEqual((got["action"], got["rule"]), ("ask", "saas.vercel.prod"), got)
            self.assertEqual(seat.check("vercel dev")["action"], "allow")
            # Applying again adds nothing.
            again = seat.run(["auth", "packs", "apply", "saas"], extra={"HARNESS_HUMAN_CHANNEL": "test"})
            self.assertEqual(again.returncode, 0, again.stderr)
            self.assertIn("already applied", again.stdout)
            self.assertEqual(after, (seat.repo / ".harness" / "project.toml").read_text())
            # `show` prints the rules as TOML to paste.
            shown = seat.run(["auth", "packs", "show", "saas"])
            self.assertEqual(shown.returncode, 0, shown.stderr)
            self.assertIn("[[auth.rule]]", shown.stdout)
            self.assertIn("saas.vercel.prod", shown.stdout)
        finally:
            seat.close()


class RedLines(unittest.TestCase):
    """Irreversible actions are red lines: always ask, plan first, no standing grant."""

    def seat_with_hardware(self) -> Seat:
        seat = Seat("redline")
        seat.append_pack("hardware")
        return seat

    def test_red_line_actions_ask_and_cannot_be_granted(self):
        seat = self.seat_with_hardware()
        try:
            for command, rule in [
                ("espefuse.py burn_efuse FLASH_CRYPT_CNT", "hardware.espefuse.burn"),
                ("esptool.py --chip esp32 erase_flash", "hardware.esptool.erase_flash"),
                ("fastboot flashing lock", "hardware.fastboot.lock"),
                ("fastboot flashing unlock", "hardware.fastboot.unlock"),
                ("nrfjprog --eraseall", "hardware.nrfjprog.erase"),
            ]:
                got = seat.check(command)
                self.assertEqual((got["action"], got["rule"], got["scenario"]), ("ask", rule, "data-loss"), got)
            # A standing grant on a red line is refused.
            grant = seat.run(
                ["auth", "grant", "data-loss", "--scope", "hardware-efuse", "--all-projects"],
                extra={"HARNESS_HUMAN_CHANNEL": "test"},
            )
            self.assertNotEqual(grant.returncode, 0, grant.stdout + grant.stderr)
            self.assertIn("red line", (grant.stdout + grant.stderr).lower())
            # Still asks: no grant was written.
            self.assertEqual(seat.check("espefuse.py burn_efuse FLASH_CRYPT_CNT")["action"], "ask")
        finally:
            seat.close()

    def test_red_line_request_needs_a_plan_and_a_named_target(self):
        seat = self.seat_with_hardware()
        try:
            event = json.dumps({
                "tool_name": "Bash",
                "tool_input": {"command": "fastboot flashing lock"},
                "tool_use_id": "t1",
                "session_id": "S1",
                "cwd": str(seat.repo),
            })
            result = subprocess.run(
                [BINARY, "hook", "pre-tool", "--agent", "codex"],
                cwd=str(seat.repo), env={**seat.env, "HARNESS_SESSION": "S1"},
                input=event, capture_output=True, text=True,
            )
            self.assertIn("on a red line", result.stderr, result.stdout + result.stderr)
            match = re.search(r"R-\d{8}-[0-9a-f]{6}", result.stderr)
            self.assertTrue(match, result.stderr)
            request = match.group(0)
            listed = json.loads(seat.run(["auth", "list", "--json"]).stdout)
            mine = [r for r in listed["requests"] if r["id"] == request][0]
            self.assertEqual((mine["state"], mine["level"]), ("needs-plan", "red"), mine)
            # Approving without the plan or without the target is refused; `always` too.
            approve = seat.run(["auth", "approve", request], extra={"HARNESS_HUMAN_CHANNEL": "test"})
            self.assertNotEqual(approve.returncode, 0)
            self.assertIn("plan", (approve.stdout + approve.stderr).lower())
            planned = seat.run(
                ["auth", "plan", request, "--impact", "the bench board can no longer be reflashed",
                 "--no-rollback", "a locked bootloader cannot be unlocked without wiping the board"],
                extra={"HARNESS_HUMAN_CHANNEL": "test"},
            )
            # `auth plan` answers 3 (waiting for the human) once the request is pending.
            self.assertEqual(planned.returncode, 3, planned.stdout + planned.stderr)
            no_target = seat.run(["auth", "approve", request], extra={"HARNESS_HUMAN_CHANNEL": "test"})
            self.assertNotEqual(no_target.returncode, 0)
            self.assertIn("naming what it is about", (no_target.stdout + no_target.stderr).lower())
            always = seat.run(
                ["auth", "approve", request, "hardware-bootloader", "--always"],
                extra={"HARNESS_HUMAN_CHANNEL": "test"},
            )
            self.assertNotEqual(always.returncode, 0)
            self.assertIn("never becomes standing", (always.stdout + always.stderr).lower())
            once = seat.run(
                ["auth", "approve", request, "hardware-bootloader"],
                extra={"HARNESS_HUMAN_CHANNEL": "test"},
            )
            self.assertEqual(once.returncode, 0, once.stdout + once.stderr)
            grants = json.loads(seat.run(["auth", "grants"]).stdout) if seat.run(["auth", "grants"]).stdout.strip().startswith("{") else None
            if grants is not None:
                self.assertEqual([g for g in grants.get("grants", []) if g.get("scenario") == "data-loss"], [])
        finally:
            seat.close()


if __name__ == "__main__":
    loader = unittest.TestLoader()
    classes = [PackSamples, Recommendation, RedLines]
    total = passed = 0
    for cls in classes:
        for name in sorted(n for n in dir(cls) if n.startswith("test_")):
            total += 1
            case = cls(name)
            try:
                getattr(case, name)()
                passed += 1
                print(f"ok - {cls.__name__}.{name}")
            except Exception as error:  # noqa: BLE001
                print(f"not ok - {cls.__name__}.{name}: {error}")
    rules = sum(len(pack_rules(p)) for p in PACKS)
    SUMMARY["rules"] = rules
    print(f"scn02 tests: {passed}/{total} passed")
    print(
        "scn02 summary packs={packs} rules={rules} ask={ask} allow={allow} dev={dev} false_blocks={false_blocks}".format(
            **SUMMARY
        )
    )
    sys.exit(0 if passed == total else 1)
