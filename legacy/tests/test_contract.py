"""The project contract: who may change what "done" means.

`.harness/project.toml` sits in the repository, so the agent held to its gates
can edit it. The engineer remembers what it accepted; a change that weakens it
is a question for the human, and the old terms hold until they answer.
"""
from __future__ import annotations

import json

from harness import auth, contract, paths
from tests import support

STRICT = "test -f app.txt && test -f proof.txt"


class ContractTest(support.Sandbox):
    project = True

    def setUp(self) -> None:
        super().setUp()
        self.file = self.repo / ".harness" / "project.toml"
        self.hook("session-start", {"source": "startup"})  # the engineer sees the contract for the first time

    def rewrite(self, old: str, new: str) -> None:
        text = self.file.read_text(encoding="utf-8")
        self.assertIn(old, text)
        self.file.write_text(text.replace(old, new), encoding="utf-8")
        support.reset_caches()

    def append(self, text: str) -> None:
        with open(str(self.file), "a", encoding="utf-8") as handle:
            handle.write(text)
        support.reset_caches()

    def weaken(self) -> None:
        self.rewrite('verify = "test -f app.txt"', 'verify = "true"')

    def terms(self) -> dict:
        return contract.in_force(self.project_object())

    def review(self) -> dict:
        return contract.review(self.project_object())

    def dod(self) -> dict:
        results = json.loads(self.run_cli("dod", "check", "--json").out)["results"]
        return {item["id"]: item for item in results}

    def pending(self) -> list:
        return auth.pending(self.project_object())

    # --- the baseline ---------------------------------------------------------------------------

    def test_the_first_contract_seen_is_the_baseline(self):
        record = json.loads(paths.contract_file(self.repo).read_text(encoding="utf-8"))
        self.assertEqual(record["id"], "demo")
        self.assertEqual(record["contract"]["verify"], "test -f app.txt")
        self.assertEqual(record["by"], "first sight")
        self.assertEqual(self.review()["state"], "ok")
        self.assertEqual(self.pending(), [])

    def test_each_checkout_place_has_its_own_baseline(self):
        twin = self.tmp / "twin"
        support.shutil.copytree(str(self.repo), str(twin), symlinks=True)
        self.assertNotEqual(paths.contract_file(twin), paths.contract_file(self.repo))
        self.assertFalse(paths.contract_file(twin).exists())

    # --- weakening ------------------------------------------------------------------------------

    def test_a_weaker_verification_command_is_not_in_force_until_the_human_agrees(self):
        self.new_task("Ship it", "--dod", "x")
        self.weaken()
        self.assertEqual(self.terms()["verify"], "test -f app.txt", "the accepted gate still holds")
        (self.repo / "app.txt").unlink()
        verified = self.run_cli("verify")
        self.assertEqual(verified.code, 2, "`true` would have passed; the accepted command does not")
        self.assertIn("test -f app.txt", verified.out)

        items = self.dod()
        self.assertEqual(items["contract"]["status"], "fail")
        (request,) = self.pending()
        self.assertEqual((request["scenario"], request["origin"]), ("owner-decision", "contract"))
        self.assertIn("verification gate `test -f app.txt` -> `true`", request["what"])
        self.assertIn(request["id"], items["contract"]["detail"])
        self.dod()
        self.assertEqual(len(self.pending()), 1, "asking twice about the same change files one request")

    def test_the_humans_yes_puts_the_new_contract_in_force(self):
        self.new_task("Ship it", "--dod", "x")
        self.weaken()
        self.dod()
        (request,) = self.pending()
        self.assertEqual(self.human("auth", "approve", request["id"]).code, 0)
        self.assertNotIn("contract", self.dod())
        self.assertEqual(self.terms()["verify"], "true")
        self.assertEqual(json.loads(paths.contract_file(self.repo).read_text(encoding="utf-8"))["by"], request["id"])
        self.assertEqual(auth.grants(), [], "one yes to one change never becomes a standing grant")

    def test_a_yes_in_the_chat_counts_too(self):
        self.weaken()
        self.review()
        (request,) = self.pending()
        self.assertIn("approved", self.hook("prompt", {"prompt": "approve %s" % request["id"]}).out)
        self.assertEqual(self.review()["state"], "ok")
        self.assertEqual(self.terms()["verify"], "true")

    def test_three_approved_changes_do_not_make_weakening_automatic(self):
        for command in ("true", "true # 2", "true # 3", "true # 4"):
            self.rewrite(self.file.read_text(encoding="utf-8").split('verify = "')[1].split('"')[0], command)
            self.assertEqual(self.review()["state"], "pending", command)
            (request,) = self.pending()
            self.human("auth", "approve", request["id"])
            self.assertEqual(self.review()["state"], "ok", command)
        self.assertEqual(auth.grants(), [])

    def test_a_standing_grant_for_owner_decisions_does_not_cover_the_contract(self):
        self.human("auth", "grant", "owner-decision")
        self.weaken()
        self.assertEqual(self.review()["state"], "pending")

    def test_the_humans_no_stands_until_the_file_is_put_back(self):
        self.new_task("Ship it", "--dod", "x")
        self.weaken()
        self.dod()
        (request,) = self.pending()
        self.human("auth", "deny", request["id"])
        item = self.dod()["contract"]
        self.assertEqual(item["status"], "fail")
        self.assertIn("refused", item["detail"])
        self.assertEqual(self.pending(), [], "a refused change is not asked about again")
        self.rewrite('verify = "true"', 'verify = "test -f app.txt"')
        self.assertNotIn("contract", self.dod())

    def test_putting_the_file_back_takes_the_question_back(self):
        self.weaken()
        self.review()
        (request,) = self.pending()
        self.rewrite('verify = "true"', 'verify = "test -f app.txt"')
        self.assertEqual(self.review()["state"], "ok")
        self.assertEqual(self.pending(), [])
        self.assertEqual(auth.get_request(request["id"])["state"], "withdrawn")

    def test_a_different_weakening_is_a_different_question(self):
        self.weaken()
        self.review()
        (first,) = self.pending()
        self.human("auth", "approve", first["id"])
        self.rewrite('verify = "true"', 'verify = "echo skip"')
        verdict = self.review()
        self.assertEqual(verdict["state"], "pending", "the yes was for `true`, not for this")
        self.assertNotEqual(verdict["request"], first["id"])
        self.assertEqual(self.terms()["verify"], "test -f app.txt")

    def test_switching_a_generic_item_off_needs_a_yes(self):
        self.append('\n[dod]\ndisable = ["pushed", "committed"]\n')
        self.assertEqual(self.terms()["disable"], [])
        verdict = self.review()
        self.assertEqual(verdict["state"], "pending")
        self.assertIn("Definition-of-Done item `pushed` switched off", verdict["changes"])
        self.new_task("Ship it", "--dod", "x")
        self.assertIn("pushed", self.dod(), "the item is still checked")

    def test_removing_or_rewriting_a_project_check_needs_a_yes(self):
        self.append('\n[[dod.item]]\nid = "lint"\ntext = "Lint is clean"\nrun = "test -f lint.ok"\n')
        self.assertEqual(self.review()["state"], "ok")
        self.rewrite('run = "test -f lint.ok"', 'run = "true"')
        verdict = self.review()
        self.assertEqual(verdict["state"], "pending")
        self.assertIn("project check `lint` changed", verdict["changes"][0])
        self.assertEqual(self.terms()["items"]["lint"]["run"], "test -f lint.ok")
        self.human("auth", "deny", verdict["request"])
        self.rewrite('\n[[dod.item]]\nid = "lint"\ntext = "Lint is clean"\nrun = "true"\n', "")
        verdict = self.review()
        self.assertEqual(verdict["state"], "pending")
        self.assertIn("project check `lint` removed", verdict["changes"][0])
        self.assertIn("lint", self.terms()["items"], "a removed check is still demanded")

    def test_removing_a_project_tripwire_needs_a_yes(self):
        rule = '\n[[auth.rule]]\nid = "prod-ssh"\nscenario = "data-loss"\ncommand = \'^ssh\\s+prod-\'\nscope = "prod"\n'
        self.append(rule)
        self.assertEqual(self.review()["state"], "ok")
        project = self.project_object()
        self.assertEqual(auth.inspect(project, "Bash", "ssh prod-1 uptime", "").action, auth.ASK)
        self.rewrite(rule, "")
        self.assertEqual(self.review()["state"], "pending")
        self.assertEqual(auth.inspect(self.project_object(), "Bash", "ssh prod-1 uptime", "").action, auth.ASK,
                         "the tripwire holds until the human lets it go")

    # --- tightening -----------------------------------------------------------------------------

    def test_tightening_takes_effect_at_once(self):
        self.rewrite('verify = "test -f app.txt"', 'verify = "%s"' % STRICT)
        verdict = self.review()
        self.assertEqual(verdict["state"], "pending", "another verify command cannot be told to be stricter: ask")
        self.human("auth", "deny", verdict["request"])
        self.rewrite('verify = "%s"' % STRICT, 'verify = "test -f app.txt"')

        self.append('\n[[dod.item]]\nid = "lint"\ntext = "Lint is clean"\nrun = "test -f lint.ok"\n'
                    '\n[[auth.rule]]\nid = "prod-ssh"\nscenario = "data-loss"\ncommand = \'^ssh\\s+prod-\'\n')
        self.assertEqual(self.review()["state"], "ok")
        self.assertEqual(self.pending(), [])
        self.assertIn("lint", self.terms()["items"])
        self.assertIn("prod-ssh", self.terms()["rules"])
        record = json.loads(paths.contract_file(self.repo).read_text(encoding="utf-8"))
        self.assertEqual(record["by"], "tightened")

    def test_a_project_without_a_gate_may_gain_one_freely(self):
        self.rewrite('verify = "test -f app.txt"', 'verify = ""')
        verdict = self.review()
        self.assertEqual(verdict["state"], "pending", "dropping the gate is a weakening")
        self.human("auth", "approve", verdict["request"])
        self.assertEqual(self.review()["state"], "ok")
        self.rewrite('verify = ""', 'verify = "make test"')
        self.assertEqual(self.review()["state"], "ok", "from no gate to a gate only tightens")
        self.assertEqual(self.terms()["verify"], "make test")

    # --- a file that cannot be read ----------------------------------------------------------------

    def test_an_unreadable_file_changes_nothing(self):
        self.file.write_text("[project\nid = \n", encoding="utf-8")
        support.reset_caches()
        project = self.project_object()
        project.lenient = True
        self.assertEqual(contract.in_force(project)["verify"], "test -f app.txt")
        verdict = contract.review(project)
        self.assertEqual(verdict["state"], "broken")
        self.assertIn("project.toml", verdict["problem"])
        self.assertEqual(project.id, "demo", "the project keeps its name")
        self.assertEqual(self.pending(), [])

    def test_the_stop_gate_holds_the_agent_to_a_file_it_broke(self):
        self.new_task("Ship it", "--dod", "x")
        self.file.write_text("[project\nid = \n", encoding="utf-8")
        blocked = self.hook("stop", {})
        self.assertEqual(blocked.code, 2, blocked)
        self.assertIn("project.toml", blocked.err)

    # --- the human at a terminal ---------------------------------------------------------------------

    def test_accept_is_the_humans_and_takes_the_file_as_it_stands(self):
        self.weaken()
        self.review()
        project = self.project_object()
        changes = contract.accept(project, "tty")
        self.assertEqual(len(changes), 1)
        self.assertEqual(self.terms()["verify"], "true")
        self.assertEqual(self.review()["state"], "ok")
        self.assertEqual(self.pending(), [], "the question that was open is withdrawn")
        gate = self.hook("pre-tool", {"tool_name": "Bash", "tool_input": {"command": "harness init --accept"}})
        self.assertEqual(gate.code, 2, "an agent cannot accept its own change")

    def test_doctor_names_a_contract_in_dispute(self):
        self.assertNotIn("weakens the contract", self.run_cli("doctor").out)
        self.weaken()
        out = self.run_cli("doctor").out
        self.assertIn("WARN project.toml weakens the contract this engineer accepted", out)
        self.assertIn("verification gate `test -f app.txt` -> `true`", out)
        self.assertIn("harness init --accept", out)
        self.assertEqual(self.pending(), [], "looking changes nothing: the doctor files no request")

    def test_the_session_brief_names_a_contract_in_dispute(self):
        self.weaken()
        said = self.hook("session-start", {"source": "startup"}).out
        self.assertIn("Project contract", said)
        self.assertIn("weakens the accepted contract", said)


if __name__ == "__main__":
    import unittest

    unittest.main()
