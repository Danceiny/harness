#!/usr/bin/env python3
"""Tests for the SELL-08 trial-window engine (experiments/sell-08, issue #89).

Covers every acceptance point of issue #89:
  * the replayable #9 request (problem evidence, window start/end + timezone, prep/verify minutes,
    what is lost if missed, smallest alternative, owner; first qualified delivery / reuse / payment
    kept apart; unknown money is never 0);
  * the same need in two samples that differ only in the window: slack + verifiable upstream change
    defers the full build; a window closing before the next review re-evaluates now and schedules
    the reversible small trial or hands to the owner; the heavy feature keeps waiting;
  * the counterexamples: understanding gap -> change the explanation first; no demand evidence ->
    stop expanding; only a reproducible real-delivery blocker goes to Builder; interactions are
    never revenue;
  * timezone and boundary checks (window start/end, DST, missing offset, mismatched offset, label);
  * idempotent queue: one entry per opportunity, shaped like a #25 queue Entry;
  * closing a window: missed / on_time / unknown, the next-round same-action check of the expected
    waiting loss, and whether the outcome changed the next schedule (before/after records);
  * the #88 deferral clock emitted as an RSI-014 record and read by RSI-014's own validator.

The upstream-change rule is checked against a fixture repository built offline in a temporary
directory (`trial_window.build_upstream_fixture`), never against this checkout's history: the tests
need git but no network, and never fetch into, unshallow or lock this checkout's .git. The
declared commit itself is checked read-only in this checkout only when it is already present in a
complete (not shallow) clone; `replay_sell08.sh --upstream real` checks it on purpose.

Python 3 standard library only.

    python3 experiments/sell-08/test_sell08.py
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
ENGINE = os.path.join(HERE, "trial_window.py")
SAMPLES = os.path.join(HERE, "samples")
REQUESTS = os.path.join(SAMPLES, "requests")
OUTCOMES = os.path.join(SAMPLES, "outcomes")
SCHEDULE = os.path.join(SAMPLES, "schedule.json")
MAKE_SAMPLE = os.path.join(SAMPLES, "make_sample.py")
REPO_ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))


def run_engine(*args, cwd=None):
    proc = subprocess.run([sys.executable, ENGINE] + list(args), capture_output=True, text=True, cwd=cwd or REPO_ROOT)
    return proc.returncode, proc.stdout, proc.stderr


def read_json(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def write_json(path, doc):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(doc, handle, indent=2, ensure_ascii=False)


def load_request(name):
    return read_json(os.path.join(REQUESTS, name + ".json"))


def load_outcome(name):
    return read_json(os.path.join(OUTCOMES, name + ".json"))


_ENGINE = None
_FIXTURES = None


def _engine():
    global _ENGINE
    if _ENGINE is None:
        _ENGINE = _load_engine()
    return _ENGINE


def upstream_for(request):
    """(repo_root, stand_in) for a request: a fixture repository built once per run, offline, for the
    upstream change the committed samples declare. Another commit is checked as written (not found)."""
    global _FIXTURES
    if _FIXTURES is None:
        _FIXTURES = _engine().UpstreamFixtures([load_request("same-need-slack")])
    return _FIXTURES.for_request(request)


def _in_process(call):
    engine = _engine()
    try:
        return 0, call(engine), ""
    except engine.Refused as error:
        return 1, None, "trial_window.py: refused: %s" % error
    except engine.InputError as error:
        return 2, None, "trial_window.py: %s" % error


def decide_doc(request, tmp, extra_args=()):
    """`decide` on a request, with the upstream rule checked against the fixture (see upstream_for).
    extra_args take the CLI's --as-of and --upstream-verified."""
    options = dict(zip(extra_args[::2], extra_args[1::2]))
    forced = {"yes": True, "no": False}.get(options.get("--upstream-verified", "auto"))
    root, stand_in = upstream_for(request)
    return _in_process(lambda engine: engine.decide(json.loads(json.dumps(request)), as_of=options.get("--as-of"),
                                                    upstream_verified=forced, repo_root=root, stand_in=stand_in))


def close_doc(request, outcome):
    """`close` on a request and an outcome, with the upstream rule checked against the fixture."""
    root, stand_in = upstream_for(request)
    return _in_process(lambda engine: engine.close(json.loads(json.dumps(request)), json.loads(json.dumps(outcome)),
                                                   repo_root=root, stand_in=stand_in))


def validate_cli(request, tmp):
    path = os.path.join(tmp, "validate-%s.json" % request.get("sample_id", "x"))
    write_json(path, request)
    return run_engine("validate", "--request", path)


def test_samples_regenerate_identically(tmp):
    out = os.path.join(tmp, "regenerated")
    proc = subprocess.run([sys.executable, MAKE_SAMPLE, "--out", out], capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr
    committed = []
    for root, _, files in os.walk(SAMPLES):
        for name in files:
            if name == "make_sample.py":
                continue
            committed.append(os.path.relpath(os.path.join(root, name), SAMPLES))
    committed.sort()
    assert committed, "no committed samples found"
    for rel in committed:
        a = open(os.path.join(SAMPLES, rel), "rb").read()
        b = open(os.path.join(out, rel), "rb").read()
        assert a == b, "regenerated %s differs from the committed sample" % rel
    return "regenerated %d sample files are byte-identical" % len(committed)


def test_request_contract_and_separate_count_blocks(tmp):
    counts = None
    for name in ("same-need-slack", "same-need-urgent", "counter-message", "counter-no-demand", "counter-builder"):
        request = load_request(name)
        code, stdout, stderr = validate_cli(request, tmp)
        assert code == 0, "validate %s: %s" % (name, stderr)
        need = request["need"]
        for key in ("problem_evidence", "prep_minutes", "verify_minutes", "loses_if_missed",
                    "minor_alternative", "owner", "counts", "interaction_counts"):
            assert key in need, "%s: need.%s missing" % (name, key)
        for key in ("start", "end", "timezone"):
            assert key in request["observation_window"], "%s: window.%s missing" % (name, key)
        assert need["opportunity_id"] == "opp-parallel-verify-wait"
        assert need["channel"] == "github" and need["trial_action"] == "sh experiments/sell-05/try.sh"
        assert need["expected_output"] == "sell05-try-ok"
        counts = need["counts"]
        assert set(counts) == {"first_qualified_delivery", "reuse", "payment"}, set(counts)
        for block_name in ("first_qualified_delivery", "reuse", "payment"):
            block = counts[block_name]
            assert block["status"] == "not_yet" and block["count"] is None, (name, block_name, block)
            assert block["note"].strip(), block_name
        # unknown money: {"unknown": ...} with a reason, never 0 or a guessed number
        payment = counts["payment"]
        assert payment["status"] == "not_yet"
        assert isinstance(payment["amount"], dict) and set(payment["amount"]) == {"unknown"}
        assert payment["amount"]["unknown"].strip()
        assert "never" in payment["note"].lower() or "not a purchase" in payment["note"].lower()
    return "five requests validate; first qualified delivery / reuse / payment are separate blocks; payment amount is unknown (never 0)"


def test_unknown_money_is_never_zero(tmp):
    request = load_request("same-need-slack")
    # A number while no payment happened is refused.
    for bad in (0, 0.0, 29.0, -1):
        mutated = json.loads(json.dumps(request))
        mutated["need"]["counts"]["payment"]["amount"] = bad
        code, _, stderr = validate_cli(mutated, tmp)
        assert code == 1 and "amount" in stderr, (bad, code, stderr)
    # An unknown with no reason is refused.
    mutated = json.loads(json.dumps(request))
    mutated["need"]["counts"]["payment"]["amount"] = {"unknown": "   "}
    code, _, stderr = validate_cli(mutated, tmp)
    assert code == 1 and "unknown" in stderr.lower(), (code, stderr)
    # null (explicitly unknown) and a reasoned unknown are accepted.
    for good in (None, {"unknown": "no signed quote or invoice exists in the synthetic record"}):
        mutated = json.loads(json.dumps(request))
        mutated["need"]["counts"]["payment"]["amount"] = good
        code, _, stderr = validate_cli(mutated, tmp)
        assert code == 0, (good, code, stderr)
    # A not_yet delivery/reuse count cannot be 0 either: it stays null.
    mutated = json.loads(json.dumps(request))
    mutated["need"]["counts"]["first_qualified_delivery"]["count"] = 0
    code, _, stderr = validate_cli(mutated, tmp)
    assert code == 1 and "never 0" in stderr, (code, stderr)
    return "payment amount 0/29.0/-1 refused, blank unknown refused, null and reasoned unknown accepted; not_yet count must stay null"


def test_same_need_samples_differ_only_in_window(tmp):
    slack = load_request("same-need-slack")
    urgent = load_request("same-need-urgent")
    assert slack["need"] == urgent["need"], "the two same-need samples must share `need` byte for byte"
    differing = sorted(key for key in set(slack) | set(urgent) if slack.get(key) != urgent.get(key))
    assert differing == ["observation_window", "sample_id", "sample_note"], differing
    assert slack["observation_window"]["timezone"] == urgent["observation_window"]["timezone"] == "Asia/Shanghai"
    assert slack["observation_window"]["start"] != urgent["observation_window"]["start"]
    return "same-need-slack and same-need-urgent share `need`; only observation_window, sample_id and sample_note differ"


def test_slack_defers_full_build(tmp):
    request = load_request("same-need-slack")
    code, doc, stderr = decide_doc(request, tmp)
    assert code == 0, stderr
    assert doc["decision"] == "defer_full_build", doc["decision"]
    assert doc["full_build"] == "wait" and doc["heavy_feature"] == "wait"
    assert doc["signals"]["room"] is True
    assert doc["signals"]["window_closes_before_next_review"] is False
    assert doc["signals"]["upstream_verified"] is True, doc["signals"]["upstream_check"]
    assert doc["window"]["expected_wait_loss_minutes_if_missed"] == 34020, doc["window"]
    assert doc["window"]["outcome"] == "upcoming"
    assert doc["guards"]["synthetic"] is True and doc["guards"]["trial_is_not_purchase"] is True
    assert doc["guards"]["interaction_is_not_revenue"] is True
    return "slack window ends after the next review with a verifiable upstream change -> defer_full_build; heavy feature waits"


def test_urgent_schedules_small_trial(tmp):
    request = load_request("same-need-urgent")
    code, doc, stderr = decide_doc(request, tmp)
    assert code == 0, stderr
    assert doc["decision"] == "schedule_small_trial", doc["decision"]
    assert doc["full_build"] == "wait" and doc["heavy_feature"] == "wait"
    assert doc["signals"]["room"] is True and doc["signals"]["window_closes_before_next_review"] is True
    assert doc["window"]["expected_wait_loss_minutes_if_missed"] == 13860
    alternative = doc["minor_alternative"]
    assert "try.sh" in alternative["action"] and alternative["rollback"].strip() and alternative["minutes"] > 0
    return "urgent window closes before the next review -> schedule_small_trial with a reversible action; heavy feature still waits"


def test_urgent_hands_to_owner_when_no_room_or_missed(tmp):
    request = load_request("same-need-urgent")
    # One minute past the latest start: the prep + verify no longer fit -> owner, not a doomed trial.
    code, doc, stderr = decide_doc(request, tmp, ("--as-of", "2026-12-25T17:11:00+08:00"))
    assert code == 0, stderr
    assert doc["decision"] == "hand_to_owner", doc["decision"]
    assert doc["signals"]["room"] is False
    assert doc["full_build"] == "wait" and doc["heavy_feature"] == "wait"
    assert "owner" in doc["next_step"].lower() or "Seller" in doc["next_step"]
    # Evaluated after the window end (missed): also hands to the owner, still waits on the full build.
    code, doc, _ = decide_doc(request, tmp, ("--as-of", "2026-12-26T09:00:00+08:00"))
    assert code == 0 and doc["decision"] == "hand_to_owner", doc["decision"]
    assert doc["window"]["outcome"] == "closed"
    # A window that is already open but still has room (before the latest start) still schedules
    # the reversible small trial; boundary: at the latest start the owner takes over.
    code, doc, _ = decide_doc(request, tmp, ("--as-of", "2026-12-24T12:00:00+08:00"))
    assert code == 0 and doc["signals"]["room"] is True and doc["window"]["outcome"] == "open", doc["window"]
    assert doc["decision"] == "schedule_small_trial", doc["decision"]
    code, doc, _ = decide_doc(request, tmp, ("--as-of", "2026-12-25T17:09:59+08:00"))
    assert code == 0 and doc["signals"]["room"] is True and doc["decision"] == "schedule_small_trial", doc["decision"]
    code, doc, _ = decide_doc(request, tmp, ("--as-of", "2026-12-25T17:10:00+08:00"))
    assert code == 0 and doc["signals"]["room"] is False and doc["decision"] == "hand_to_owner", doc["decision"]
    return "past the latest start or after the window end -> hand_to_owner; an open window with room still schedules the reversible trial (boundary: latest start exclusive)"


def test_counter_message_changes_the_explanation_first(tmp):
    request = load_request("counter-message")
    code, doc, stderr = decide_doc(request, tmp)
    assert code == 0, stderr
    assert doc["decision"] == "change_the_explanation_first", doc["decision"]
    assert doc["signals"]["understanding_gap"]["fired"] is True
    assert doc["full_build"] == "not_scheduled"
    # A passing restatement test no longer fires the understanding gap (same window -> defer).
    fixed = json.loads(json.dumps(request))
    fixed["need"]["restatement"] = {"readers": 6, "restated_core_concept": 5, "recalled_trial_action": 4, "claim_leaks": 0}
    code, doc, _ = decide_doc(fixed, tmp)
    assert code == 0 and doc["decision"] == "defer_full_build", doc["decision"]
    return "failed restatement -> change_the_explanation_first (no build); passing restatement falls through to the window decision"


def test_counter_no_demand_stops_expansion_and_interactions_are_not_revenue(tmp):
    request = load_request("counter-no-demand")
    code, doc, stderr = decide_doc(request, tmp)
    assert code == 0, stderr
    assert doc["decision"] == "stop_expansion", doc["decision"]
    assert doc["signals"]["no_demand"]["fired"] is True
    assert doc["full_build"] == "not_scheduled"
    # Interaction counts cannot smuggle in revenue/amount keys.
    for key in ("revenue", "revenue_usd", "amount", "amount_usd", "price", "paid"):
        mutated = json.loads(json.dumps(request))
        mutated["need"]["interaction_counts"][key] = 100
        code, _, stderr = validate_cli(mutated, tmp)
        assert code == 1 and "never converted into revenue" in stderr, (key, code, stderr)
    return "no demand evidence -> stop_expansion; interaction_counts refuses revenue/amount/price keys"


def test_counter_builder_only_when_reproducible_real_delivery_blocker(tmp):
    request = load_request("counter-builder")
    code, doc, stderr = decide_doc(request, tmp)
    assert code == 0, stderr
    assert doc["decision"] == "hand_to_builder", doc["decision"]
    assert doc["signals"]["delivery_blocker"]["fired"] is True
    assert doc["full_build"] == "wait"
    # Not reproducible -> not Builder: falls through to the window decision (defer).
    not_reproducible = json.loads(json.dumps(request))
    not_reproducible["need"]["delivery_blocker"]["reproducible"] = False
    code, doc, _ = decide_doc(not_reproducible, tmp)
    assert code == 0 and doc["decision"] == "defer_full_build", doc["decision"]
    # Not a real-delivery blocker -> not Builder either.
    not_real = json.loads(json.dumps(request))
    not_real["need"]["delivery_blocker"]["real_delivery_blocked"] = False
    code, doc, _ = decide_doc(not_real, tmp)
    assert code == 0 and doc["decision"] == "defer_full_build", doc["decision"]
    # A blocker without a reproduction command is refused.
    incomplete = json.loads(json.dumps(request))
    del incomplete["need"]["delivery_blocker"]["reproduce"]
    code, _, stderr = validate_cli(incomplete, tmp)
    assert code == 1 and "reproduce" in stderr, (code, stderr)
    return "reproducible real-delivery blocker -> hand_to_builder; not reproducible / not real -> falls through; missing reproduce refused"


def test_upstream_change_must_be_verifiable(tmp):
    request = load_request("same-need-slack")
    # The declared change, checked against the fixture, is verifiable.
    code, doc, stderr = decide_doc(request, tmp)
    assert code == 0 and doc["signals"]["upstream_verified"] is True, (stderr, doc and doc["signals"]["upstream_check"])
    check = doc["signals"]["upstream_check"]
    assert check["commit"] == request["need"]["upstream_change"]["commit"] and check["stand_in"]["commit"] != check["commit"], check
    # A bogus commit is not verifiable -> ask the owner instead of deferring.
    bogus = json.loads(json.dumps(request))
    bogus["need"]["upstream_change"]["commit"] = "0" * 40
    code, doc, stderr = decide_doc(bogus, tmp)
    assert code == 0, stderr
    assert doc["signals"]["upstream_verified"] is False
    assert doc["signals"]["upstream_check"]["ancestry"] == "commit_not_found", doc["signals"]["upstream_check"]
    assert doc["decision"] == "owner_review", doc["decision"]
    assert doc["full_build"] == "wait"
    # A symbol missing from the declared file at the declared commit is not verifiable either.
    missing_symbol = json.loads(json.dumps(request))
    missing_symbol["need"]["upstream_change"]["symbol"] = "fn not_a_real_symbol_xyz"
    code, doc, _ = decide_doc(missing_symbol, tmp)
    assert code == 0 and doc["signals"]["upstream_verified"] is False and doc["decision"] == "owner_review", doc["decision"]
    # A forced unverified check behaves the same — through the CLI, which then runs no git at all.
    path = os.path.join(tmp, "request-forced.json")
    write_json(path, request)
    code, stdout, stderr = run_engine("decide", "--request", path, "--upstream-verified", "no")
    assert code == 0 and json.loads(stdout)["decision"] == "owner_review", (code, stdout, stderr)
    assert json.loads(stdout)["signals"]["upstream_check"] == {"forced": False, "commit": request["need"]["upstream_change"]["commit"]}
    # A commit that is not 40 hex is refused by validation.
    bad = json.loads(json.dumps(request))
    bad["need"]["upstream_change"]["commit"] = "abc123"
    code, _, stderr = validate_cli(bad, tmp)
    assert code == 1 and "40-hex" in stderr, (code, stderr)
    return "unverifiable upstream change -> owner_review (never defer); malformed commit refused"


def _load_engine():
    import importlib.util
    spec = importlib.util.spec_from_file_location("sell08_trial_window", ENGINE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_shallow_clone_verifies_declared_commit_and_rejects_bogus(tmp):
    """A depth-1 clone (what CI's actions/checkout makes) carries only the tip. The declared commit
    must be fetched by SHA from origin and be an ancestor of HEAD; a commit the remote cannot
    serve (all-zero sha) and a commit that is not an ancestor are not verifiable. Local file://
    remote; no network."""
    if shutil.which("git") is None:
        return "skipped: git not on PATH"
    engine = _load_engine()
    origin = os.path.join(tmp, "origin")
    os.makedirs(origin)
    env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
               GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com",
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null")

    def git(cwd, *args):
        proc = subprocess.run(["git", "-C", cwd] + list(args), capture_output=True, text=True, env=env)
        assert proc.returncode == 0, (args, proc.stderr)
        return proc.stdout.strip()

    git(origin, "init", "-q")
    git(origin, "config", "user.email", "t@example.com")
    git(origin, "config", "user.name", "t")
    path = os.path.join(origin, "src", "mod.rs")
    os.makedirs(os.path.dirname(path))

    def write(text):
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)

    write("fn declared_symbol() {}\n")
    git(origin, "add", "-A")
    git(origin, "commit", "-qm", "first")
    first = git(origin, "rev-parse", "HEAD")
    write("fn declared_symbol() {}\n// second\n")
    git(origin, "commit", "-qam", "second")
    tip = git(origin, "rev-parse", "HEAD")
    branch = git(origin, "symbolic-ref", "--short", "HEAD")
    git(origin, "checkout", "-q", "-b", "side", first)
    write("fn declared_symbol() {}\n// side\n")
    git(origin, "commit", "-qam", "side")
    side = git(origin, "rev-parse", "HEAD")
    git(origin, "checkout", "-q", branch)

    def clone(name):
        target = os.path.join(tmp, name)
        proc = subprocess.run(["git", "clone", "-q", "--depth", "1", "file://" + origin, target],
                              capture_output=True, text=True, env=env)
        assert proc.returncode == 0, proc.stderr
        shallow_flag = subprocess.run(["git", "-C", target, "rev-parse", "--is-shallow-repository"],
                                      capture_output=True, text=True, env=env).stdout.strip()
        assert shallow_flag == "true", "clone must be shallow: %r" % shallow_flag
        return target

    def request_for(commit):
        request = load_request("same-need-slack")
        request["need"]["upstream_change"] = {
            "commit": commit, "path": "src/mod.rs", "symbol": "fn declared_symbol",
            "evidence": [], "checked_at": "2026-12-22", "source": "local file:// fixture",
        }
        return request

    # 1. A depth-1 clone fetches the declared commit by SHA; deepening judges the ancestry.
    shallow = clone("shallow-main")
    assert subprocess.run(["git", "-C", shallow, "cat-file", "-e", first + "^{commit}"],
                          capture_output=True, env=env).returncode != 0, "the declared commit starts absent"
    doc = engine.decide(request_for(first), repo_root=shallow)
    assert doc["signals"]["upstream_verified"] is True, doc["signals"]["upstream_check"]
    assert doc["signals"]["upstream_check"]["ancestry"] == "ancestor", doc["signals"]["upstream_check"]
    assert doc["decision"] == "defer_full_build", doc["decision"]
    # The tip itself is an ancestor of HEAD without any fetch.
    assert engine.decide(request_for(tip), repo_root=shallow)["signals"]["upstream_verified"] is True

    # 2. A commit the remote cannot serve is never verified — not even when the symbol is at HEAD.
    shallow_bogus = clone("shallow-bogus")
    bogus = engine.decide(request_for("0" * 40), repo_root=shallow_bogus)
    assert bogus["signals"]["upstream_verified"] is False, bogus["signals"]["upstream_check"]
    assert bogus["signals"]["upstream_check"]["ancestry"] == "commit_not_fetched", bogus["signals"]["upstream_check"]
    assert bogus["decision"] == "owner_review", bogus["decision"]

    # 3. A commit that exists but is not an ancestor of HEAD is not verified either.
    shallow_side = clone("shallow-side")
    not_ancestor = engine.decide(request_for(side), repo_root=shallow_side)
    assert not_ancestor["signals"]["upstream_verified"] is False, not_ancestor["signals"]["upstream_check"]
    assert not_ancestor["signals"]["upstream_check"]["ancestry"] == "not_ancestor", not_ancestor["signals"]["upstream_check"]
    assert not_ancestor["decision"] == "owner_review", not_ancestor["decision"]
    return "depth-1 clone: declared commit fetched by SHA then ancestry-deepened (verified), all-zero sha rejected, non-ancestor rejected"


def test_timezone_and_window_boundaries(tmp):
    request = load_request("same-need-slack")
    # Missing offset is refused, not guessed.
    naive = json.loads(json.dumps(request))
    naive["observation_window"]["start"] = "2027-01-04T09:00:00"
    code, _, stderr = validate_cli(naive, tmp)
    assert code == 1 and "no offset" in stderr, (code, stderr)
    # Offset must agree with the declared timezone at that instant.
    mismatch = json.loads(json.dumps(request))
    mismatch["observation_window"]["timezone"] = "America/New_York"
    code, _, stderr = validate_cli(mismatch, tmp)
    assert code == 1 and "does not match timezone" in stderr, (code, stderr)
    # Unknown timezone refused.
    unknown = json.loads(json.dumps(request))
    unknown["observation_window"]["timezone"] = "Mars/Olympus"
    code, _, stderr = validate_cli(unknown, tmp)
    assert code == 1 and "unknown timezone" in stderr, (code, stderr)
    # Window bounds: start == end and next_window_start == end are refused.
    for field, value in (("start", request["observation_window"]["end"]),
                         ("next_window_start", request["observation_window"]["end"])):
        mutated = json.loads(json.dumps(request))
        mutated["observation_window"][field] = value
        code, _, stderr = validate_cli(mutated, tmp)
        assert code == 1, (field, code, stderr)
    # Boundary: window end exactly at the next review counts as closing before the review.
    at_review = json.loads(json.dumps(request))
    at_review["need"]["next_review_at"] = at_review["observation_window"]["end"]
    code, doc, _ = decide_doc(at_review, tmp)
    assert code == 0 and doc["signals"]["window_closes_before_next_review"] is True, doc["decision"]
    assert doc["decision"] == "schedule_small_trial", doc["decision"]
    # One minute after the review: room and the window ends after it -> defer.
    after_review = json.loads(json.dumps(request))
    end = datetime.fromisoformat(at_review["observation_window"]["end"])
    after_review["need"]["next_review_at"] = (end - timedelta(minutes=1)).isoformat()
    code, doc, _ = decide_doc(after_review, tmp)
    assert code == 0 and doc["signals"]["window_closes_before_next_review"] is False
    assert doc["decision"] == "defer_full_build", doc["decision"]
    # DST: a window across the US spring-forward keeps absolute minutes (167 h, not 168).
    dst = json.loads(json.dumps(request))
    dst["observation_window"].update({
        "timezone": "America/New_York",
        "start": "2027-03-13T09:00:00-05:00",
        "end": "2027-03-13T18:00:00-05:00",
        "next_window_start": "2027-03-15T09:00:00-04:00",
    })
    code, stdout, stderr = validate_cli(dst, tmp)
    assert code == 0, stderr
    code, doc, _ = decide_doc(dst, tmp)
    assert code == 0, "decide DST: %s" % doc
    end_moment = datetime.fromisoformat(dst["observation_window"]["end"]).astimezone(timezone.utc)
    next_moment = datetime.fromisoformat(dst["observation_window"]["next_window_start"]).astimezone(timezone.utc)
    expected = int((next_moment - end_moment).total_seconds() // 60)
    assert doc["window"]["expected_wait_loss_minutes_if_missed"] == expected, (doc["window"], expected)
    assert expected == 2280, expected
    return "naive/mismatched/unknown timezone refused; start<end<next_start enforced; end==review is 'before review'; DST wait stays 2280 absolute minutes"


def test_enqueue_dedupes_the_same_opportunity_once(tmp):
    queue_path = os.path.join(tmp, "queue.jsonl")
    first_path = os.path.join(tmp, "req1.json")
    write_json(first_path, load_request("same-need-slack"))
    code, stdout, stderr = run_engine("enqueue", "--request", first_path, "--queue", queue_path)
    assert code == 0, stderr
    first = json.loads(stdout)
    assert first["duplicate"] is False and first["queued_once"] is True and first["queue_size"] == 1
    assert first["id"] == "Q-aefc97d3", first["id"]
    assert first["dedupe_key"] == "trial-window|opp-parallel-verify-wait"
    # The same opportunity again (a different sample) merges into the same entry.
    second_path = os.path.join(tmp, "req2.json")
    write_json(second_path, load_request("same-need-urgent"))
    code, stdout, stderr = run_engine("enqueue", "--request", second_path, "--queue", queue_path)
    assert code == 0, stderr
    second = json.loads(stdout)
    assert second["duplicate"] is True and second["queued_once"] is True
    assert second["queue_size"] == 1 and second["id"] == first["id"]
    assert second["entry"]["observations"] == 2
    lines = [line for line in open(queue_path, encoding="utf-8").read().splitlines() if line.strip()]
    assert len(lines) == 1, len(lines)
    # Third sighting: still one entry, observations grow, evidence tokens union.
    code, stdout, _ = run_engine("enqueue", "--request", second_path, "--queue", queue_path)
    third = json.loads(stdout)
    assert third["queue_size"] == 1 and third["entry"]["observations"] == 3
    sources = third["entry"]["plan"]["source"]
    assert any("2026-12-23T09:00:00+08:00" in s for s in sources), sources
    assert any("2027-01-04T09:00:00+08:00" in s for s in sources), sources
    assert all(len(s) > 0 for s in sources)
    return "three enqueues of the same opportunity stay one entry (Q-aefc97d3); observations merge and evidence tokens union"


def test_queue_entry_is_shaped_like_an_evolve_entry(tmp):
    queue_path = os.path.join(tmp, "queue.jsonl")
    request_path = os.path.join(tmp, "req.json")
    write_json(request_path, load_request("same-need-slack"))
    code, stdout, stderr = run_engine("enqueue", "--request", request_path, "--queue", queue_path)
    assert code == 0, stderr
    entry = json.loads(stdout)["entry"]
    for field in ("id", "kind", "plan", "observations", "score", "effective_score", "manual", "reasons", "reopened", "evolve_id"):
        assert field in entry, field
    assert entry["id"].startswith("Q-") and len(entry["id"]) == 10
    assert entry["kind"] == "candidate" and entry["manual"] is False and entry["score"] is None
    plan = entry["plan"]
    for field in ("impact", "repeat", "budget_seconds", "budget_tokens", "budget_cost_micro",
                  "falsification", "hypothesis", "source", "source_kind", "task", "marks"):
        assert field in plan, field
    for field in ("impact", "repeat", "budget_seconds", "budget_tokens", "budget_cost_micro"):
        assert isinstance(plan[field], dict) and "unknown" in plan[field], (field, plan[field])
    assert plan["source_kind"] == "trial-window"
    assert "sell08:trial-window" in plan["marks"]
    assert any(r.startswith("score unknown") for r in entry["reasons"])
    return "queue entry has the evolve queue Entry shape with unknown estimates (never 0) and a null score"


def test_close_saves_missed_on_time_unknown_with_schedule_change(tmp):
    slack = load_request("same-need-slack")
    urgent = load_request("same-need-urgent")
    code, missed, stderr = close_doc(urgent, load_outcome("same-need-urgent-missed"))
    assert code == 0, stderr
    assert missed["result"] == "missed"
    assert missed["expected_wait_loss"]["value"] == 13860
    assert missed["observed_wait_loss"] == {"unit": "minutes", "value": 13860}
    check = missed["next_round_check"]
    assert check["same_action"] is True
    assert check["action"] == "sh experiments/sell-05/try.sh" and check["expected_output"] == "sell05-try-ok"
    assert check["verdict"] == "confirmed" and check["matches_prediction"] is True
    assert missed["schedule_before"]["decision"] == "schedule_small_trial"
    assert missed["schedule_after"]["decision"] == "hand_to_owner"
    assert missed["changed_next_schedule"] is True
    assert missed["schedule_after"]["full_build"] == "wait"

    code, on_time, stderr = close_doc(slack, load_outcome("same-need-slack-on-time"))
    assert code == 0, stderr
    assert on_time["result"] == "on_time"
    assert on_time["observed_wait_loss"] == {"unit": "minutes", "value": 0}
    assert on_time["next_round_check"]["verdict"] == "not_incurred"
    assert on_time["next_round_check"]["matches_prediction"] is None
    assert on_time["schedule_before"]["decision"] == "defer_full_build"
    assert on_time["schedule_after"]["decision"] == "defer_full_build"
    assert on_time["changed_next_schedule"] is False

    code, unknown, stderr = close_doc(slack, load_outcome("same-need-slack-unknown"))
    assert code == 0, stderr
    assert unknown["result"] == "unknown"
    assert isinstance(unknown["observed_wait_loss"]["value"], dict) and "unknown" in unknown["observed_wait_loss"]["value"]
    assert unknown["next_round_check"]["verdict"] == "unknown"
    assert unknown["changed_next_schedule"] is False
    assert unknown["schedule_after"]["decision"] == unknown["schedule_before"]["decision"]
    return "missed/on_time/unknown saved; missed loss matches prediction and changes the schedule to hand_to_owner; on_time/unknown do not change it"


def test_close_refuses_bad_outcomes_and_reports_mismatch(tmp):
    urgent = load_request("same-need-urgent")
    base = load_outcome("same-need-urgent-missed")
    # A different next-round action is refused: the check needs the same trial action.
    other_action = json.loads(json.dumps(base))
    other_action["next_action"]["action"] = "sh experiments/sell-05/other.sh"
    code, _, stderr = close_doc(urgent, other_action)
    assert code == 1 and "same trial action" in stderr, (code, stderr)
    # An outcome observed before the window ended is refused.
    early = json.loads(json.dumps(base))
    early["observed_at"] = "2026-12-25T17:59:00+08:00"
    code, _, stderr = close_doc(urgent, early)
    assert code == 1 and "before the window end" in stderr, (code, stderr)
    # An unknown result string is refused.
    bad = json.loads(json.dumps(base))
    bad["result"] = "maybe"
    code, _, stderr = close_doc(urgent, bad)
    assert code == 1 and "missed, on_time or unknown" in stderr, (code, stderr)
    # A window that reopens later than predicted is a recorded mismatch, not silently accepted.
    later = json.loads(json.dumps(base))
    later["next_window_start"] = "2027-01-05T09:00:00+08:00"
    code, record, stderr = close_doc(urgent, later)
    assert code == 0, stderr
    assert record["observed_wait_loss"]["value"] == 13860 + 1440
    assert record["next_round_check"]["verdict"] == "mismatch"
    assert record["next_round_check"]["matches_prediction"] is False
    return "close refuses a different next action, an early observation and a bad result; a later next window records a mismatch"


def test_batch_replay_overview(tmp):
    results = os.path.join(tmp, "results")
    code, stdout, stderr = run_engine("batch", "--samples", SAMPLES, "--results", results, "--upstream", "fixture")
    assert code == 0, stderr
    overview = read_json(os.path.join(results, "overview.json"))
    schedule = read_json(SCHEDULE)
    assert overview["ok"] is True and overview["problems"] == []
    assert overview["decisions"] == schedule["expected_decisions"]
    assert overview["queue"]["entry_count"] == 1 and overview["queue"]["queued_once"] is True
    assert overview["queue"]["id"] == schedule["expected_queue"]["id"]
    for name, expected in schedule["expected_outcomes"].items():
        got = overview["outcomes"][name]
        assert got["result"] == expected["result"]
        assert got["changed_next_schedule"] == expected["changed_next_schedule"]
        assert got["decision_after"] == expected["decision_after"]
    assert overview["outcomes"]["same-need-urgent-missed"]["observed_wait_loss"] == 13860
    for name in ("decision-same-need-slack.json", "outcome-same-need-urgent-missed.json", "queue.json", "overview.json",
                 "rsi014-deferral-same-need-slack.json"):
        assert os.path.exists(os.path.join(results, name)), name
    # The fixture run decides exactly what the committed (real-history) run decided; only the
    # upstream check names its stand-in.
    committed = read_json(os.path.join(HERE, "results", "decision-same-need-slack.json"))
    fixture = read_json(os.path.join(results, "decision-same-need-slack.json"))
    assert fixture["decision"] == committed["decision"] and fixture["signals"]["upstream_check"]["stand_in"], fixture["signals"]
    for name in ("queue.jsonl", "outcome-same-need-urgent-missed.json", "rsi014-deferral-same-need-slack.json"):
        with open(os.path.join(HERE, "results", name), "rb") as a, open(os.path.join(results, name), "rb") as b:
            assert a.read() == b.read(), "%s differs from the committed result" % name
    return "batch replay (upstream fixture) passes its expectations: 5 decisions, 1 queue entry, missed/on_time/unknown outcomes, one RSI-014 deferral record"


def test_batch_replay_with_the_timing_cli_when_a_binary_is_given(tmp):
    binary = os.environ.get("SELL08_BIN", "")
    if not binary:
        for candidate in (os.path.join(REPO_ROOT, "target", "debug", "harness"), shutil.which("harness") or ""):
            if candidate and os.path.isfile(candidate):
                probe = subprocess.run([candidate, "evolve", "queue", "--help"], capture_output=True, text=True)
                if probe.returncode == 0 and "--timing" in probe.stdout:
                    binary = candidate
                    break
    if not binary:
        return "skipped: no harness binary with `evolve queue --timing` available"
    results = os.path.join(tmp, "results")
    code, stdout, stderr = run_engine("batch", "--samples", SAMPLES, "--results", results, "--bin", binary, "--upstream", "fixture")
    assert code == 0, stderr
    timing = read_json(os.path.join(results, "timing.json"))
    schedule = read_json(SCHEDULE)
    got = {row["id"]: row["decision"] for row in timing["decisions"]}
    for case_id, expected in schedule["expected_timing_decisions"].items():
        assert got.get(case_id) == expected, (case_id, got.get(case_id), expected)
    return "harness evolve queue --timing agrees with all 6 expected timing decisions on samples/timing.json"


def test_deferral_clock_names_gaps_and_expires_to_the_owner(tmp):
    # #88-compatible fields: a deferral (full build waits) needs a complete clock.
    slack = load_request("same-need-slack")
    code, doc, stderr = decide_doc(slack, tmp)
    assert code == 0, stderr
    clock = doc["deferral"]
    assert clock["gaps"] == [], clock["gaps"]
    assert clock["candidate_id"] == "Q-aefc97d3"
    assert clock["org"] == "harness" and clock["owner"] == "Seller (trial window)"
    assert clock["wait_kind"] == "strategic_wait"
    assert clock["first_review_within_7_days"] is True
    assert clock["planned_review_pick"] == "team_review"
    assert clock["planned_review"] == "2026-12-28T09:00:00+08:00", clock["planned_review"]
    assert clock["expired_any"] is False and clock["blocked"] is False
    assert clock["review_limit"] == 4 and clock["reviews_used"] == 0 and clock["reviews_left"] == 4
    assert doc["decision"] == "defer_full_build"
    # A missing required field is named, never silently deferred: owner review with the gap.
    gapped = json.loads(json.dumps(slack))
    del gapped["need"]["deferral"]["trigger"]
    gapped["need"]["deferral"]["fallback"] = ""
    code, doc, _ = decide_doc(gapped, tmp)
    assert code == 0
    assert doc["decision"] == "owner_review", doc["decision"]
    assert any("deferral.trigger" in gap for gap in doc["deferral"]["gaps"]), doc["deferral"]["gaps"]
    assert any("deferral.fallback" in gap for gap in doc["deferral"]["gaps"]), doc["deferral"]["gaps"]
    assert doc["deferral"]["blocked"] is True
    assert "gaps" in doc["reason"]
    # A candidate id that is not the queue entry is a gap.
    wrong = json.loads(json.dumps(slack))
    wrong["need"]["deferral"]["candidate_id"] = "Q-00000000"
    code, doc, _ = decide_doc(wrong, tmp)
    assert code == 0 and doc["decision"] == "owner_review"
    assert any("is not the queue entry" in gap for gap in doc["deferral"]["gaps"])
    # At the wait deadline the clock expires: hand the planned fallback to the owner, no auto-renewal.
    code, doc, _ = decide_doc(slack, tmp, ("--as-of", "2027-01-08T17:10:00+08:00"))
    assert code == 0 and doc["decision"] == "hand_to_owner", doc["decision"]
    assert doc["deferral"]["expired"]["wait_deadline"] is True
    assert "not renewed automatically" in doc["reason"]
    assert doc["deferral"]["fallback"].startswith("Run the reversible trial")
    # Review count and cost caps also expire the deferral.
    used = json.loads(json.dumps(slack))
    used["need"]["deferral"]["reviews_used"] = 4
    code, doc, _ = decide_doc(used, tmp)
    assert code == 0 and doc["decision"] == "hand_to_owner", doc["decision"]
    assert doc["deferral"]["expired"]["review_limit"] is True
    cost = json.loads(json.dumps(slack))
    cost["need"]["deferral"]["cost_used_minutes"] = 120
    code, doc, _ = decide_doc(cost, tmp)
    assert code == 0 and doc["decision"] == "hand_to_owner", doc["decision"]
    assert doc["deferral"]["expired"]["cost_limit"] is True
    # At the next review the deferral is due (review only what changed, no full re-run).
    code, doc, _ = decide_doc(slack, tmp, ("--as-of", "2026-12-28T09:00:00+08:00"))
    assert code == 0 and doc["decision"] == "defer_full_build", doc["decision"]
    assert doc["deferral"]["review_due"] is True
    assert "check only what changed" in doc["reason"]
    # A broken status is refused by validation.
    bad = json.loads(json.dumps(slack))
    bad["need"]["deferral"]["wait_kind"] = "someday"
    code, _, stderr = validate_cli(bad, tmp)
    assert code == 1 and "wait_kind" in stderr, (code, stderr)
    return "deferral clock: complete on slack (planned review 2026-12-28), gaps named -> owner_review, deadline/review-limit/cost-limit expiry -> hand_to_owner with no auto-renewal"


def _load_rsi014_clock():
    import importlib.util
    path = os.path.join(HERE, "..", "rsi-014", "clock.py")
    spec = importlib.util.spec_from_file_location("rsi014_clock", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_deferral_is_an_rsi014_record_its_validator_reads(tmp):
    """The #88 deferral clock (RSI-014, merged in PR #98): the deferral SELL-08 emits is a
    `harness.rsi014.deferral/v1` record, checked by RSI-014's own validator (experiments/rsi-014/clock.py)."""
    engine = _engine()
    clock = _load_rsi014_clock()
    slack = load_request("same-need-slack")
    record = engine.rsi014_deferral(slack)
    assert record["schema"] == clock.SCHEMA == "harness.rsi014.deferral/v1", record["schema"]
    assert record["id"] == "D-sell08-aefc97d3-same-need-slack" and record["candidate_id"] == "Q-aefc97d3", record["id"]
    deferral = slack["need"]["deferral"]
    assert record["wait_cap_at"] == deferral["wait_deadline"] and record["fallback_executor"] == deferral["owner"], record
    assert record["review_budget"]["max_reviews"] == deferral["review_limit"] == 4, record["review_budget"]
    money = ("max_cost_micro", "per_review_micro", "wait_per_hour_micro")
    for key in money:  # SELL-08 caps in reviews and minutes; money stays unknown, never 0
        assert set(record["review_budget"][key]) == {"unknown"} and record["review_budget"][key]["unknown"].strip(), key
    # RSI-014 names exactly the three money fields SELL-08 never recorded, and nothing else:
    # schema, id, fallback_executor, wait_cap_at, the review count and every timestamp pass.
    gaps = clock.validate(record)
    assert sorted(gaps) == sorted("review_budget.%s: required integer >= 0" % key for key in money), gaps
    # The committed record is what the engine emits now, and the RSI-014 CLI says the same.
    committed = os.path.join(HERE, "results", "rsi014-deferral-same-need-slack.json")
    assert read_json(committed) == record, "results/rsi014-deferral-same-need-slack.json is stale"
    proc = subprocess.run([sys.executable, os.path.join(HERE, "..", "rsi-014", "clock.py"), "check", "--record", committed],
                          capture_output=True, text=True)
    assert proc.returncode == 1 and json.loads(proc.stdout)["gaps"] == gaps, (proc.returncode, proc.stdout, proc.stderr)
    # With the money fields filled for the probe only, every other rule holds: no gap, RSI-014's
    # latest start equals SELL-08's (window end - prep - verify - rollback), and it is still waiting.
    probe = json.loads(json.dumps(record))
    for key in money:
        probe["review_budget"][key] = 0
    assert clock.validate(probe) == [], clock.validate(probe)
    code, doc, stderr = decide_doc(slack, tmp)
    assert code == 0 and doc["decision"] == "defer_full_build", stderr
    sell08_latest = datetime.fromisoformat(doc["window"]["latest_start"]).astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    assert clock.schedule(probe)["latest_start_at"] == sell08_latest == "2027-01-08T09:10:00Z", clock.schedule(probe)
    assert clock.status_at(probe, slack["as_of"])["state"] == "strategic_wait"
    # The urgent window: RSI-014 refuses to defer past the latest start, as SELL-08 refuses (it schedules the small trial).
    urgent = json.loads(json.dumps(engine.rsi014_deferral(load_request("same-need-urgent"))))
    for key in money:
        urgent["review_budget"][key] = 0
    assert any(gap.startswith("next_review_at:") and "later than the planned review bound" in gap
               for gap in clock.validate(urgent)), clock.validate(urgent)
    return "deferral -> harness.rsi014.deferral/v1; RSI-014 names only the 3 unknown money fields; otherwise valid, same latest start; urgent refused by both"


def test_declared_upstream_commit_in_this_checkout_read_only(tmp):
    """The declared commit against this checkout's own history, only when that needs no fetch: a
    complete clone that already has the commit (read-only git: cat-file, merge-base, show)."""
    if shutil.which("git") is None:
        return "skipped: git not on PATH"

    def git(*args):
        return subprocess.run(["git", "-C", REPO_ROOT] + list(args), capture_output=True, text=True)

    request = load_request("same-need-slack")
    commit = request["need"]["upstream_change"]["commit"]
    shallow = git("rev-parse", "--is-shallow-repository")
    if shallow.returncode != 0:
        return "skipped: %s is not a git checkout" % REPO_ROOT
    if shallow.stdout.strip() == "true":
        return "skipped: shallow clone (checking needs a fetch; replay_sell08.sh --upstream real does it on purpose)"
    if git("cat-file", "-e", commit + "^{commit}").returncode != 0:
        return "skipped: %s is not in this clone" % commit[:12]
    ok, detail = _engine().verify_upstream(request, repo_root=REPO_ROOT)
    assert ok is True and detail["ancestry"] == "ancestor" and detail["symbol_present"], detail
    assert not any(check.startswith("git fetch") for check in detail["checks"]), detail["checks"]
    return "declared commit %s is an ancestor of HEAD with %r present (read-only; no fetch)" % (commit[:12], detail["symbol"])


TESTS = [
    test_samples_regenerate_identically,
    test_request_contract_and_separate_count_blocks,
    test_unknown_money_is_never_zero,
    test_same_need_samples_differ_only_in_window,
    test_slack_defers_full_build,
    test_urgent_schedules_small_trial,
    test_urgent_hands_to_owner_when_no_room_or_missed,
    test_counter_message_changes_the_explanation_first,
    test_counter_no_demand_stops_expansion_and_interactions_are_not_revenue,
    test_counter_builder_only_when_reproducible_real_delivery_blocker,
    test_upstream_change_must_be_verifiable,
    test_shallow_clone_verifies_declared_commit_and_rejects_bogus,
    test_timezone_and_window_boundaries,
    test_enqueue_dedupes_the_same_opportunity_once,
    test_queue_entry_is_shaped_like_an_evolve_entry,
    test_close_saves_missed_on_time_unknown_with_schedule_change,
    test_close_refuses_bad_outcomes_and_reports_mismatch,
    test_deferral_clock_names_gaps_and_expires_to_the_owner,
    test_deferral_is_an_rsi014_record_its_validator_reads,
    test_declared_upstream_commit_in_this_checkout_read_only,
    test_batch_replay_overview,
    test_batch_replay_with_the_timing_cli_when_a_binary_is_given,
]


def main():
    tmp = tempfile.mkdtemp(prefix="sell08-test-")
    passed = 0
    failed_cases = []
    try:
        for test in TESTS:
            case_tmp = os.path.join(tmp, test.__name__)
            os.makedirs(case_tmp, exist_ok=True)
            try:
                message = test(case_tmp)
                passed += 1
                print("ok - %s: %s" % (test.__name__, message))
            except AssertionError as error:
                failed_cases.append(test.__name__)
                print("not ok - %s: %s" % (test.__name__, error))
            except Exception as error:  # noqa: BLE001 - report and keep going
                failed_cases.append(test.__name__)
                print("not ok - %s: %s: %s" % (test.__name__, type(error).__name__, error))
    finally:
        if _FIXTURES is not None:
            _FIXTURES.close()
        shutil.rmtree(tmp, ignore_errors=True)
    total = passed + len(failed_cases)
    print("trial-window tests: %d/%d passed" % (passed, total))
    return 0 if not failed_cases else 1


if __name__ == "__main__":
    sys.exit(main())
