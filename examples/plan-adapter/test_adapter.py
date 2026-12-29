"""Local protocol tests. Every HTTP connection is replaced before use."""
import hashlib
import io
import json
from pathlib import Path
import tempfile
import shutil
import subprocess
import unittest
from unittest.mock import patch

import adapter


def sha(data):
    return hashlib.sha256(data).hexdigest()


class AdapterTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.config = self.root / "servers.json"
        self.config.write_text('{"writer":8001,"judge":8002}')
        self.config.chmod(0o600)
        client = patch.object(adapter.http.client, "HTTPConnection")
        self.connect = client.start()
        self.addCleanup(client.stop)
        self.conn = self.connect.return_value
        self.response = self.conn.getresponse.return_value
        self.response.status = 200
        self.draft = {"markdown": "# Wait\n一项例外。\n", "question": "What if two?"}

    def respond(self, content, model="writer", ident="call-001", stop="stop", **extra):
        message = dict(role="assistant", content=json.dumps(content), **extra)
        result = dict(id=ident, object="chat.completion", model=model,
                      choices=[dict(finish_reason=stop, message=message)])
        self.response.read.return_value = json.dumps(result).encode()

    def invoke(self, phase, model="writer", task="T-test", request=None, override=None):
        args = [phase, task, model]
        if request is not None:
            data = json.dumps(request).encode()
            (self.root / "request.json").write_bytes(data)
            (self.root / "request.json").chmod(0o600)
            args.append(override or sha(data))
        return adapter.execute(args, self.root, self.root, io.BytesIO(b"Draft a plan."))

    def review(self, check=False):
        request = dict(task="T-test", revision=sha(self.draft["markdown"].encode()),
                       instruction="Review", **self.draft)
        if check:
            request.update(requirements="Exception", first_answer="No.",
                           author_evidence="E-1", first_evidence="E-2")
        return request

    def test_blind_questions_have_ordered_quoted_answers(self):
        request = dict(self.review(), questions=["Can two share?"])
        answers = [{"decision": "no", "quote": "一项例外。"}]
        self.respond(dict(answer="One only.", answers=answers))
        self.assertEqual(json.loads(self.invoke("read", request=request))["answers"], answers)
        for bad in [[], [""], [{"expected": "yes"}]]:
            with self.assertRaises(ValueError):
                self.invoke("read", request=dict(request, questions=bad))
        with self.assertRaises(ValueError):
            self.invoke("read", request=dict(request, expected="no"))

    def test_origin_bound_to_exact_provider_output(self):
        self.respond(self.draft)
        body = self.invoke("draft")
        self.assertEqual(body, self.draft["markdown"].encode())
        result = json.loads(self.invoke("author"))
        self.assertEqual(result["model"], "writer")
        self.assertEqual(result["run"], "call-001")
        self.assertEqual(result["session"], "call-001")
        self.assertEqual(result["markdown_sha256"], sha(body))
        self.assertEqual(result["question"], self.draft["question"])
        self.connect.assert_called_once_with("127.0.0.1", 8001, timeout=90)
        with self.assertRaises(ValueError):
            self.invoke("author", "judge")
        with self.assertRaises(OSError):
            self.invoke("author", task="T-other")

    def test_installed_author_replays_only_local_record(self):
        self.respond(self.draft)
        self.invoke("draft")
        executable = shutil.copy2(adapter.__file__, self.root / "local-adapter")
        author = subprocess.run([executable, "author", "T-test", "writer"],
                                cwd=self.root, capture_output=True)
        self.assertEqual(author.returncode, 0, author.stderr)
        self.assertEqual(json.loads(author.stdout)["run"], "call-001")
        self.assertEqual(json.loads(author.stdout)["markdown_sha256"],
                         sha(self.draft["markdown"].encode()))
        wrong = subprocess.run([executable, "author", "T-test", "judge"],
                               cwd=self.root, capture_output=True)
        self.assertEqual(wrong.returncode, 1)
        self.assertEqual(wrong.stdout, b"")

    def test_stateless_review(self):
        self.respond({"answer": "No."}, "judge", "r1")
        request = self.review()
        result = json.loads(self.invoke("read", "judge", request=request))
        self.assertEqual(result["request_sha256"], sha(json.dumps(request).encode()))
        self.assertTrue(result["fresh"] and result["read_only"])
        self.assertEqual(result["run"], "r1")
        method, path, data, *_ = self.conn.request.call_args.args
        self.assertEqual((method, path), ("POST", "/v1/chat/completions"))
        payload = json.loads(data)
        self.assertNotIn("tools", payload)
        self.assertEqual([m["role"] for m in payload["messages"]], ["system", "user"])
        self.assertNotIn("requirements", payload["messages"][1]["content"])
        verdict = dict(verdict="pass", findings=[], checked=[dict(scenario="Two", basis="Rule")])
        self.respond(verdict, "judge", "r2")
        checked = json.loads(self.invoke("check", "judge", request=self.review(True)))
        self.assertEqual(checked["verdict"], "pass")
        self.assertEqual(checked["run"], "r2")
        self.connect.assert_called_with("127.0.0.1", 8002, timeout=90)

    def test_opposite_questions_keep_their_own_answers(self):
        request = self.review(True)
        request.update(question="Can an owner suppress incidents?",
                       first_answer=json.dumps({"answer": "No", "answers": [
                           {"decision":"yes", "quote":"Owners receive incident alerts."}]}),
                       requirements=json.dumps({"cases":["yes=Does a muted owner receive incidents?"]}))
        self.respond(dict(verdict="pass", findings=[], checked=[dict(scenario="Owner", basis="Policy")]),
                     "judge", "r2")
        result = json.loads(self.invoke("check", "judge", request=request))
        self.assertEqual(result["request_sha256"], sha(json.dumps(request).encode()))
        body = json.loads(self.conn.request.call_args.args[2])
        data = json.loads(body["messages"][1]["content"])
        self.assertEqual(data["author_reading"], {"question":request["question"], "answer":"No"})
        self.assertEqual(data["case_readings"][0]["question"], "Does a muted owner receive incidents?")
        self.assertEqual(data["case_readings"][0]["response"]["decision"], "yes")

    def test_reject_forged_or_malformed_results(self):
        for bad in [dict(model="other"), dict(ident=""), dict(ident="unknown"),
                    dict(stop="length"),
                    dict(tool_calls=[{}]), dict(refusal="No")]:
            self.respond(self.draft, **bad)
            with self.assertRaises(ValueError):
                self.invoke("draft")
        self.response.read.return_value = b"not valid JSON"
        with self.assertRaises(ValueError):
            self.invoke("draft")
        for bad in [{"markdown": "# only"}, dict(self.draft, model="writer"), {}]:
            self.respond(bad)
            with self.assertRaises(ValueError):
                self.invoke("draft")
        with self.assertRaises(OSError):
            self.invoke("author")
        self.respond(dict(verdict="pass", findings=[], checked=[]), "judge")
        with self.assertRaises(ValueError):
            self.invoke("check", "judge", request=self.review(True))

    def test_reject_bad_request_before_network(self):
        for args in [dict(override="bad"), dict(task="T-another")]:
            with self.assertRaises(ValueError):
                self.invoke("read", "judge", request=self.review(), **args)
        with self.assertRaises(ValueError):
            self.invoke("read", "judge", request=self.review(True))
        for port in ["https://service.invalid", True, 0, 65536]:
            self.config.write_text(json.dumps({"writer": port}))
            with self.assertRaises(ValueError):
                self.invoke("draft")
        self.connect.assert_not_called()

    def test_reject_unsafe_storage(self):
        (self.root / ".git").touch()
        with self.assertRaises(ValueError):
            self.invoke("draft")
        (self.root / ".git").unlink()
        self.config.chmod(0o644)
        with self.assertRaises(ValueError):
            self.invoke("draft")
        self.connect.assert_not_called()

    def test_unavailable_or_redirected_provider(self):
        self.response.status = 307
        with self.assertRaises(ValueError):
            self.invoke("draft")
        self.assertEqual(self.conn.request.call_count, 1)
        self.conn.request.side_effect = ConnectionRefusedError()
        with self.assertRaises(ConnectionRefusedError):
            self.invoke("draft")
        self.conn.close.assert_called()


if __name__ == "__main__":
    unittest.main()
