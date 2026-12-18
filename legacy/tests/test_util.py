"""Shared helpers: durations and deadlines, text, globs, atomic files, locks, git."""
from __future__ import annotations

import datetime as dt
import json
import os
import threading
import time
import unittest

from tests import support
from harness import util

UTC = dt.timezone.utc
H = dt.timedelta(hours=1)
M = dt.timedelta(minutes=1)


def moment(text: str) -> dt.datetime:
    return util.parse_iso(text)


class DurationTest(unittest.TestCase):
    def test_each_unit_is_read(self):
        cases = {"45s": dt.timedelta(seconds=45), "90m": 90 * M, "2h": 2 * H, "2d": dt.timedelta(days=2),
                 "1w": dt.timedelta(weeks=1)}
        for text, expected in cases.items():
            with self.subTest(text=text):
                self.assertEqual(util.parse_duration(text), expected)

    def test_parts_add_up_with_or_without_spaces(self):
        self.assertEqual(util.parse_duration("1h30m"), 90 * M)
        self.assertEqual(util.parse_duration(" 1d 2h "), 26 * H)
        self.assertEqual(util.parse_duration("1w2d3h4m5s"), dt.timedelta(days=9, hours=3, minutes=4, seconds=5))

    def test_a_fraction_of_a_unit_is_read(self):
        self.assertEqual(util.parse_duration("1.5h"), 90 * M)
        self.assertEqual(util.parse_duration("0.5d"), 12 * H)

    def test_units_ignore_case(self):
        self.assertEqual(util.parse_duration("1H30M"), 90 * M)

    def test_text_that_is_not_a_duration_is_refused(self):
        for text in ("", "soon", "5", "-5m", "30x", "1h and 30m", "h", "m30"):
            with self.subTest(text=text):
                with self.assertRaises(util.HarnessError):
                    util.parse_duration(text)


class WhenTest(unittest.TestCase):
    base = moment("2026-03-10T12:00:00Z")

    def local_noon(self) -> dt.datetime:
        return dt.datetime(2026, 3, 10, 12, 0, tzinfo=util.local_tz())

    def test_a_duration_counts_from_the_base_time(self):
        self.assertEqual(util.parse_when("90m", self.base), self.base + 90 * M)
        self.assertEqual(util.parse_when("1h30m", self.base), self.base + 90 * M)
        self.assertEqual(util.parse_when("2d", self.base), self.base + 48 * H)

    def test_an_iso_time_with_an_offset_is_converted_to_utc(self):
        self.assertEqual(util.parse_when("2026-03-11T09:00:00+08:00", self.base), moment("2026-03-11T01:00:00Z"))
        self.assertEqual(util.parse_when("2026-03-11T09:00:00Z", self.base), moment("2026-03-11T09:00:00Z"))

    def test_an_iso_time_without_an_offset_is_local_time(self):
        expected = dt.datetime(2026, 3, 11, 9, 0, tzinfo=util.local_tz()).astimezone(UTC)
        self.assertEqual(util.parse_when("2026-03-11T09:00", self.base), expected)

    def test_the_result_is_in_utc(self):
        for text in ("3h", "2026-03-11T09:00:00+08:00", "23:59"):
            with self.subTest(text=text):
                self.assertEqual(util.parse_when(text, self.base).utcoffset(), dt.timedelta(0))

    def test_a_clock_time_still_ahead_today_is_today(self):
        base = self.local_noon()
        self.assertEqual(util.parse_when("13:30", base), base.replace(hour=13, minute=30).astimezone(UTC))

    def test_a_clock_time_already_past_today_is_tomorrow(self):
        base = self.local_noon()
        expected = (base.replace(hour=11, minute=15) + dt.timedelta(days=1)).astimezone(UTC)
        self.assertEqual(util.parse_when("11:15", base), expected)
        self.assertEqual(util.parse_when("7:05", base), (base.replace(hour=7, minute=5) + dt.timedelta(days=1))
                         .astimezone(UTC))

    def test_the_current_minute_means_tomorrow_not_now(self):
        base = self.local_noon()
        self.assertEqual(util.parse_when("12:00", base), (base + dt.timedelta(days=1)).astimezone(UTC))

    def test_a_clock_time_out_of_range_is_refused(self):
        for text in ("24:00", "12:60", "99:99"):
            with self.subTest(text=text):
                with self.assertRaises(util.HarnessError):
                    util.parse_when(text, self.base)

    def test_words_such_as_tomorrow_are_refused_with_a_harness_error(self):
        for text in ("tomorrow", "next week", "eod", ""):
            with self.subTest(text=text):
                with self.assertRaises(util.HarnessError):
                    util.parse_when(text, self.base)


class HumanDeltaTest(unittest.TestCase):
    def test_deltas_read_like_a_person_would_say_them(self):
        cases = [
            (dt.timedelta(0), "0s"), (dt.timedelta(seconds=59), "59s"), (M, "1m"), (59 * M, "59m"),
            (H, "1h"), (3 * H + 10 * M, "3h10m"), (24 * H, "1d"), (52 * H, "2d4h"),
            (48 * H + 59 * M, "2d"), (dt.timedelta(seconds=3599), "59m"),
        ]
        for delta, expected in cases:
            with self.subTest(delta=delta):
                self.assertEqual(util.human_delta(delta), expected)

    def test_a_negative_delta_gets_a_leading_minus(self):
        self.assertEqual(util.human_delta(-42 * M), "-42m")
        self.assertEqual(util.human_delta(-(H + 5 * M)), "-1h5m")


class TextTest(unittest.TestCase):
    def test_slugify_keeps_lowercase_words_joined_by_dashes(self):
        self.assertEqual(util.slugify("Add retry to Payments!"), "add-retry-to-payments")
        self.assertEqual(util.slugify("  --Hello__World--  "), "hello-world")

    def test_slugify_cuts_to_the_limit_without_a_trailing_dash(self):
        slug = util.slugify("alpha beta gamma delta", 11)
        self.assertEqual(slug, "alpha-beta")
        self.assertLessEqual(len(util.slugify("word " * 40)), 40)

    def test_a_title_written_only_in_cjk_gets_a_stable_short_hash(self):
        first = util.slugify("添加重试机制")
        self.assertRegex(first, r"^[0-9a-f]{6}$")
        self.assertEqual(util.slugify("添加重试机制"), first)
        self.assertNotEqual(util.slugify("修复支付超时"), first)

    def test_the_ascii_part_of_a_mixed_title_is_kept(self):
        self.assertEqual(util.slugify("修复 login 超时"), "login")

    def test_a_slug_too_short_to_tell_titles_apart_becomes_a_hash(self):
        self.assertRegex(util.slugify("Go"), r"^[0-9a-f]{6}$")
        self.assertNotEqual(util.slugify("Go"), util.slugify("JS"))

    def test_truncate_keeps_short_text_and_marks_a_cut_with_an_ellipsis(self):
        self.assertEqual(util.truncate("short", 10), "short")
        self.assertEqual(util.truncate("exactly", 7), "exactly")
        cut = util.truncate("hello wonderful world", 10)
        self.assertTrue(cut.endswith("…"), cut)
        self.assertLessEqual(len(cut), 10)
        self.assertEqual(util.truncate("hello world", 7), "hello…")  # no space before the ellipsis

    def test_one_line_collapses_whitespace_and_truncates(self):
        self.assertEqual(util.one_line("first\n  second\t\tthird  "), "first second third")
        self.assertEqual(util.one_line("a\nb\nc d e f", 5), "a b…")


class GlobTest(unittest.TestCase):
    def test_double_star_slash_spans_any_number_of_directories(self):
        for path in ("src/a.py", "src/x/a.py", "src/x/y/z/a.py"):
            with self.subTest(path=path):
                self.assertTrue(util.glob_match(path, "src/**/*.py"))
        self.assertFalse(util.glob_match("lib/a.py", "src/**/*.py"))

    def test_a_single_star_stays_inside_one_directory(self):
        self.assertTrue(util.glob_match("src/a.py", "src/*.py"))
        self.assertFalse(util.glob_match("src/x/a.py", "src/*.py"))
        self.assertFalse(util.glob_match("src/a.py", "*.py"))

    def test_a_trailing_double_star_matches_everything_below(self):
        self.assertTrue(util.glob_match("docs/a/b/c.md", "docs/**"))
        self.assertTrue(util.glob_match("anything/at/all", "**"))
        self.assertFalse(util.glob_match("other/a.md", "docs/**"))

    def test_a_question_mark_is_one_character_but_never_a_slash(self):
        self.assertTrue(util.glob_match("abc", "a?c"))
        self.assertFalse(util.glob_match("a/c", "a?c"))
        self.assertFalse(util.glob_match("abbc", "a?c"))

    def test_other_characters_match_literally(self):
        self.assertTrue(util.glob_match("a+b (1).txt", "a+b (1).txt"))
        self.assertFalse(util.glob_match("aab (1).txt", "a+b (1).txt"))
        self.assertFalse(util.glob_match("aXtxt", "a.txt"))


class FilesTest(support.Sandbox):
    engineer = False

    def leftovers(self, directory) -> list:
        return sorted(name for name in os.listdir(str(directory)) if name.endswith(".tmp"))

    def test_atomic_write_creates_missing_directories(self):
        path = self.tmp / "a" / "b" / "note.txt"
        util.atomic_write(path, "设计 ✓\n")
        self.assertEqual(path.read_text(encoding="utf-8"), "设计 ✓\n")

    def test_atomic_write_sets_the_requested_mode(self):
        private, shared = self.tmp / "private.txt", self.tmp / "shared.txt"
        util.atomic_write(private, "x", mode=0o600)
        util.atomic_write(shared, "x")
        self.assertEqual(private.stat().st_mode & 0o777, 0o600)
        self.assertEqual(shared.stat().st_mode & 0o777, 0o644)

    def test_atomic_write_replaces_the_file_as_a_whole(self):
        path = self.tmp / "state.json"
        util.atomic_write(path, "old " * 1000)
        with open(str(path), "r", encoding="utf-8") as reader:  # a reader that opened before the write
            util.atomic_write(path, "new")
            self.assertEqual(reader.read(), "old " * 1000)
        self.assertEqual(path.read_text(encoding="utf-8"), "new")
        self.assertEqual(self.leftovers(self.tmp), [])

    def test_a_failed_atomic_write_leaves_the_old_file_untouched(self):
        path = self.tmp / "state.json"
        util.atomic_write(path, "old", mode=0o600)
        with self.assertRaises(TypeError):
            util.atomic_write(path, None)  # fails while writing the temporary copy
        self.assertEqual(path.read_text(encoding="utf-8"), "old")
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.leftovers(self.tmp), [])

    def test_two_threads_incrementing_a_counter_never_lose_an_update(self):
        path = self.tmp / "counter.json"
        rounds, workers = 50, 2
        start = threading.Barrier(workers)
        errors = []

        def work():
            try:
                start.wait()
                for _ in range(rounds):
                    with util.updating_json(path) as data:
                        seen = data.get("n", 0)
                        time.sleep(0)  # hand the other thread a chance to interleave
                        data["n"] = seen + 1
            except Exception as exc:  # pragma: no cover - reported below
                errors.append(exc)

        threads = [threading.Thread(target=work) for _ in range(workers)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join(30)
        self.assertEqual(errors, [])
        self.assertEqual(util.read_json(path), {"n": rounds * workers})

    def test_updating_json_starts_from_the_default_when_the_file_is_missing(self):
        path = self.tmp / "fresh.json"
        with util.updating_json(path, default_factory=lambda: {"items": []}) as data:
            data["items"].append("first")
        self.assertEqual(json.loads(path.read_text(encoding="utf-8")), {"items": ["first"]})

    def test_a_lock_held_elsewhere_times_out_with_a_harness_error(self):
        path = self.tmp / "busy.json"
        with util.locked(path):
            started = time.monotonic()
            with self.assertRaises(util.HarnessError) as caught:
                with util.locked(path, timeout=0.2):
                    self.fail("the lock was granted twice")
            self.assertLess(time.monotonic() - started, 5)
        self.assertIn("busy.json.lock", str(caught.exception))
        with util.locked(path, timeout=0.2):  # released: free again
            pass

    def test_read_json_of_broken_json_is_a_harness_error(self):
        path = self.tmp / "broken.json"
        path.write_text("{not json", encoding="utf-8")
        with self.assertRaises(util.HarnessError):
            util.read_json(path)
        self.assertEqual(util.read_json(self.tmp / "missing.json", {"d": 1}), {"d": 1})

    def test_read_jsonl_tolerates_a_torn_last_line(self):
        path = self.tmp / "log.jsonl"
        util.append_jsonl(path, {"n": 1, "text": "设计"})
        util.append_jsonl(path, {"n": 2})
        with open(str(path), "a", encoding="utf-8") as handle:
            handle.write('{"n": 3, "text": "cut off mid-wri')
        self.assertEqual(util.read_jsonl(path), [{"n": 1, "text": "设计"}, {"n": 2}])

    def test_read_jsonl_skips_blank_lines_and_reads_a_missing_file_as_empty(self):
        path = self.tmp / "log.jsonl"
        path.write_text('\n{"n": 1}\n\n   \n{"n": 2}\n', encoding="utf-8")
        self.assertEqual(util.read_jsonl(path), [{"n": 1}, {"n": 2}])
        self.assertEqual(util.read_jsonl(self.tmp / "nothing.jsonl"), [])


class NowTest(support.Sandbox):
    engineer = False

    def test_harness_now_pins_the_clock(self):
        with self.at("2026-01-01T00:00:00Z"):
            self.assertEqual(util.now(), dt.datetime(2026, 1, 1, tzinfo=UTC))

    def test_harness_now_with_an_offset_and_fraction_is_whole_seconds_in_utc(self):
        with self.at("2026-01-01T08:00:00.987+08:00"):
            self.assertEqual(util.now(), dt.datetime(2026, 1, 1, tzinfo=UTC))

    def test_without_harness_now_it_is_the_current_utc_second(self):
        before = dt.datetime.now(UTC).replace(microsecond=0)
        current = util.now()
        after = dt.datetime.now(UTC)
        self.assertEqual(current.utcoffset(), dt.timedelta(0))
        self.assertEqual(current.microsecond, 0)
        self.assertTrue(before <= current <= after, (before, current, after))

    def test_parse_when_without_a_base_counts_from_harness_now(self):
        with self.at("2026-01-01T00:00:00Z"):
            self.assertEqual(util.parse_when("3h"), moment("2026-01-01T03:00:00Z"))

    def test_an_invalid_harness_now_is_a_harness_error(self):
        with self.at("not a time"):
            with self.assertRaises(util.HarnessError):
                util.now()


class GitTest(support.Sandbox):
    project = True  # a repository on main with a bare remote, everything pushed

    def setUp(self):
        super().setUp()
        self.base = self.git("rev-parse", "HEAD")

    def content_id(self, **kwargs) -> str:
        found = util.git_content_id(self.repo, **kwargs)
        self.assertRegex(found, r"^[0-9a-f]{40}$")
        return found

    def outside(self):
        plain = self.tmp / "plain"
        plain.mkdir()
        os.environ["GIT_CEILING_DIRECTORIES"] = str(self.tmp)  # never find a repository above it
        return plain

    def test_git_head_is_the_current_commit(self):
        self.assertEqual(util.git_head(self.repo), self.base)
        self.write("b.txt", "b\n")
        committed = self.commit("b", push=False)
        self.assertNotEqual(committed, self.base)
        self.assertEqual(util.git_head(self.repo), committed)

    def test_git_head_outside_a_repository_is_empty(self):
        self.assertEqual(util.git_head(self.outside()), "")

    def test_a_commit_that_reached_the_remote_is_pushed(self):
        self.assertTrue(util.git_is_pushed(self.repo))

    def test_a_local_commit_is_not_pushed_until_it_is(self):
        self.write("b.txt", "b\n")
        self.commit("local only", push=False)
        self.assertFalse(util.git_is_pushed(self.repo))
        self.git("push", "-q")
        self.assertTrue(util.git_is_pushed(self.repo))

    def test_outside_a_repository_nothing_is_pushed(self):
        self.assertFalse(util.git_is_pushed(self.outside()))

    def test_changed_files_include_committed_staged_and_untracked_paths(self):
        self.write("src/committed.py", "x = 1\n")
        self.commit("work", push=False)
        self.write("b_staged.txt", "staged\n")
        self.git("add", "b_staged.txt")
        self.write("c_untracked.txt", "new\n")
        self.assertEqual(util.git_changed_files(self.repo, self.base),
                         ["b_staged.txt", "c_untracked.txt", "src/committed.py"])

    def test_an_unstaged_change_is_reported_by_its_full_path(self):
        self.write("app.txt", "changed but not staged\n")
        self.assertEqual(util.git_changed_files(self.repo, self.base), ["app.txt"])

    def test_a_renamed_file_is_reported_by_its_new_path(self):
        self.git("mv", "app.txt", "renamed.txt")
        changed = util.git_changed_files(self.repo, self.base)
        self.assertIn("renamed.txt", changed)
        self.assertFalse([path for path in changed if " -> " in path], changed)

    def test_a_path_with_spaces_is_reported_without_quotes(self):
        self.write("notes/with space.md", "x\n")
        self.assertEqual(util.git_changed_files(self.repo, self.base), ["notes/with space.md"])

    def test_a_non_ascii_path_is_reported_as_itself(self):
        self.write("docs/设计.md", "x\n")
        self.assertEqual(util.git_changed_files(self.repo, self.base), ["docs/设计.md"])

    def test_changed_files_without_a_base_are_unknown(self):
        self.assertIsNone(util.git_changed_files(self.repo, ""))

    def test_the_content_id_is_stable_while_nothing_changes(self):
        self.assertEqual(self.content_id(), self.content_id())

    def test_the_content_id_changes_when_a_tracked_file_changes(self):
        before = self.content_id()
        self.write("app.txt", "hello again\n")
        self.assertNotEqual(self.content_id(), before)

    def test_the_content_id_changes_when_an_untracked_file_appears(self):
        before = self.content_id()
        self.write("new.txt", "new\n")
        self.assertNotEqual(self.content_id(), before)

    def test_the_content_id_changes_when_a_tracked_file_is_deleted(self):
        before = self.content_id()
        (self.repo / "app.txt").unlink()
        self.assertNotEqual(self.content_id(), before)

    def test_the_content_id_ignores_changes_under_the_harness_directory(self):
        self.assertTrue((self.repo / ".harness" / "project.toml").is_file())  # tracked since adoption
        before = self.content_id()
        self.write(".harness/project.toml", "[project]\nid = \"changed\"\n")
        self.write(".harness/local/focus", "T-1\n")
        self.write(".harness/tasks/T-1/HANDOFF.md", "# Handoff\n")
        self.assertEqual(self.content_id(), before)

    def test_the_content_id_is_the_same_before_and_after_a_commit(self):
        self.write("app.txt", "committed later\n")
        self.write("new.txt", "new\n")
        before = self.content_id()
        self.commit("now committed", push=False)
        self.assertEqual(self.content_id(), before)

    def test_computing_the_content_id_leaves_the_index_alone(self):
        self.write("app.txt", "modified\n")
        self.write("untracked.txt", "u\n")
        status = self.git("status", "--porcelain")
        self.content_id()
        self.assertEqual(self.git("status", "--porcelain"), status)
        self.assertEqual(self.git("diff", "--cached", "--name-only"), "")

    def test_a_custom_exclude_keeps_only_that_directory_out(self):
        before = self.content_id(exclude=".harness/tasks")
        self.write(".harness/tasks/T-1/task.json", "{}\n")
        self.assertEqual(self.content_id(exclude=".harness/tasks"), before)
        self.write(".harness/project.toml", "[project]\nid = \"changed\"\n")
        self.assertNotEqual(self.content_id(exclude=".harness/tasks"), before)



class DaylightSavingTest(unittest.TestCase):
    """Deadlines are wall-clock times: the offset is the one in force on that day, not today's."""

    def setUp(self):
        if not hasattr(time, "tzset"):
            self.skipTest("needs time.tzset")
        self.saved = os.environ.get("TZ")
        os.environ["TZ"] = "America/New_York"
        time.tzset()
        if time.tzname == ("UTC", "UTC"):
            self.skipTest("no time zone database on this machine")

    def tearDown(self):
        if self.saved is None:
            os.environ.pop("TZ", None)
        else:
            os.environ["TZ"] = self.saved
        time.tzset()

    def test_a_clock_time_tomorrow_is_that_time_on_tomorrows_clock(self):
        # 22:00 on 7 March (UTC-5); the clocks go forward that night, so 09:00 next morning is UTC-4.
        base = moment("2026-03-08T03:00:00Z")
        self.assertEqual(util.parse_when("09:00", base), moment("2026-03-08T13:00:00Z"))

    def test_a_time_without_an_offset_gets_the_offset_of_its_own_day(self):
        self.assertEqual(util.parse_iso("2026-07-01T09:00"), moment("2026-07-01T13:00:00Z"))
        self.assertEqual(util.parse_iso("2026-12-01T09:00"), moment("2026-12-01T14:00:00Z"))

    def test_a_moment_is_shown_on_the_clock_of_its_own_day(self):
        self.assertEqual(util.local_stamp(moment("2026-07-01T13:00:00Z")), "2026-07-01 09:00 -04 Wed")
        self.assertEqual(util.local_stamp(moment("2026-12-01T14:00:00Z")), "2026-12-01 09:00 -05 Tue")


class TruncateEdgeTest(unittest.TestCase):
    def test_no_room_means_no_text(self):
        self.assertEqual(util.truncate("anything", 0), "")
        self.assertEqual(util.truncate("anything", -3), "")
        self.assertEqual(util.truncate("anything", 1), "…")
        self.assertEqual(util.truncate("abc", 3), "abc")


if __name__ == "__main__":
    unittest.main()
