# Contributing

[简体中文](CONTRIBUTING.zh-CN.md)

Thank you for helping. harness is small on purpose; the bar for a change is that it makes an engineer more
reliable without making harness harder to trust.

## Getting set up

```sh
git clone https://github.com/Danceiny/harness.git && cd harness
make verify                       # the binary's own tests: unit tests, the golden corpus, the documentation
./install.sh --in-place           # link this checkout's build as `harness` (or: cargo build --release in rust/)
```

It needs the Rust toolchain (1.85 or later), `git` and `ps`; nothing else. To try a change against your own
agent tools without touching your real setup, give it a throwaway home:

```sh
export HARNESS_HOME="$(mktemp -d)" && ./install.sh --in-place --no-integrate
```

## The rules of the codebase

1. **One binary, few dependencies.** No runtime dependency, nothing to install beside the binary. A crate is
   added only when writing the part would be worse, and the pull request says so. It has to keep working for
   years.
2. **Rust 1.85 or later.** `rust-version` in `rust/Cargo.toml` is the floor; nothing may need a newer compiler
   than that says.
3. **Every behaviour has a test.** A Rust test builds its own scratch home (`testutil::Home`); the installer's
   tests give it a home, a `HARNESS_HOME` and a bin directory of its own (`tests/installer.sh`). None may touch
   the real `~/.harness`, the real agent-tool settings or the network, nor read the git configuration of whoever
   runs it: what starts git gets `GIT_CONFIG_GLOBAL=/dev/null` and `GIT_CONFIG_NOSYSTEM=1`, and `make verify`
   names every git that went without. A time limit in a test is there to end what hangs. When a slow machine can
   turn it red, wait for what has to happen instead.
4. **A test that fails is telling you about the product.** Fix the product; do not weaken the test. When the
   product changed on purpose and a recorded session differs, make what the binary printed the recording
   (`HARNESS_GOLDEN_ACCEPT=<case id>`) and read the diff before you commit it.
5. **Hooks fail open and stay fast.** A hook runs on every tool call, inside someone else's tool.
6. **Never replace a file harness did not write.** Merge, mark, back up, and restore exactly on removal.
7. **Say what was verified.** An integration states its level; documentation says how it was checked. Do not
   write "supports X" for something nobody ran.
8. **Text that is always loaded has a budget.** The contract and the skill are tested for size; put method
   in a playbook.
9. **No new entity without a proven need.** A new file, key, command or state has to answer: which real
   problem does it solve, and why can what exists not do it?

## Verifying a docs-only change

The repository declares its gate in parts (`.harness/project.toml`): `docs` runs `make docs-check` and
reads `**`; `code` runs `make verify` and reads everything else; Rust tests, the golden corpus and the
build inputs are covered by the other parts and by `code`. A change that only touches Markdown and docs
files does not need the full Rust build pre-compiled first — do not warm `cargo test --all-targets` for
it.

- **Run `harness verify`.** It reads which files changed and runs only the parts that read them: a
  docs-only change runs `docs` (`make docs-check`) on a tree where a whole pass or that part already
  passed. The output says which parts ran, which stood on their earlier pass, and why. After a pass,
  the next `harness verify` with nothing changed prints the standing receipt.
- **The first run in a fresh checkout or worktree is the whole gate.** Receipts belong to one checkout
  and are never inherited by a linked worktree; a changed declared input, a contract change the human
  has not accepted yet, or `--whole` also run the whole command. The output names that reason. Commit
  or accept the contract first, then verify; never lower the contract or skip verification to avoid it.
- **`harness verify --part docs` and `make docs-check` are development checks.** They run the docs
  tests alone so a docs edit can be checked while iterating. They print as a `check`, not a `verify`,
  and what they record never satisfies `harness verify`, `harness dod check` or `harness done`.
- **The whole gate is still required when the change is not docs-only.** One Rust file, an unknown
  path no part reads, a pending contract change or an explicit `harness verify --whole` runs all of
  `make verify`. Mixed Rust and docs changes run every part that reads them.
- **The docs tests are Rust tests.** `make docs-check` compiles only the docs, distribution, changelog
  and eco_01 test targets and the one work test it runs; a cold build of those is expected. It does
  not compile the golden corpus or the other integration targets — only the full gate does.

## Documentation is tested

`cargo test --test docs` checks that every `harness …` command written in the documentation is on the binary's
command line (`rust/command-line.txt`, written from the grammar by `cargo test --lib write_the_file --
--ignored`) with those options, that links between documents resolve, and that shipped text contains no
machine-specific paths. If you rename a command, the test tells you where it is mentioned.

Each requirement of the [design brief](docs/design-brief.md) has a page in `docs/requirements/`, in both languages. A change
that moves a requirement updates its row, the counts and its page in the same pull request. The test holds the
three together, wants an issue on every row that is not built, and checks that the code a page names exists.

## Formatting

The crate is formatted with **rustfmt's defaults**, and `rust/rustfmt.toml` is where that is written down.
Most of the tree does not meet them yet: `cargo fmt --all --check` rewrites 206 of 249 files, 41,095 lines.
`scripts/fmt-debt.txt` lists those files, and the `fmt` part of `make verify` (`make fmt-check` on its own,
about 6 s) is red for any unformatted file that is *not* on the list — a file just added, or one that was
clean and drifted.

- **Do not run `cargo fmt --all`.** It is the whole-tree rewrite. It conflicts with every open branch at
  once and with nothing to resolve, because reformatting changes no behaviour and breaks no test.
- Format the files you touched, one at a time: `rustfmt rust/src/foo.rs`.
- If that takes a file off the list, delete its line from `scripts/fmt-debt.txt`. The list may only shrink;
  the part says which files are ready to come off it.
- Paying the rest down is a coordinated whole-tree change, not a side effect of another pull request.

## Making a change

Ship features usable by default on fresh installs and upgrades. Exercise the installed entry point on first use, after upgrade and after reinstall with an explicit opt-out. Preserve privacy settings and existing authority. Where a feature needs external accounts, spending, sharing or write access, make those prerequisites visible, run what is permitted automatically and expose the effective state.

- [Open an issue](docs/issues.md) first for anything that changes behaviour people rely on.
- One change per pull request, with the reason in the description: what was wrong, what is true now, how you
  know.
- Describe behavior in a Scenario / Before / After table, one action per row. Put regression checks under How you know. If reporting measurements too, put the metric table second in the same section. Only measurements need Reproduce, Evidence and Limits.
- Keep material measurements under `## Before / After` in the pull request body: a table, one metric a row.
  Follow the [measurement guide](docs/fundamentals.md#a-claim-of-speed) and link the PR from the handoff and
  release notes. Use `harness report --pr` for the section and `harness report lint --pr body.md` to check it.
- **Say what you are about to touch, before you touch it.** Several sessions work this repository at
  once. Post one line to the others naming the file or test you are starting on, do not wait for an
  answer, and leave alone whatever someone else has named. On 2026-12-29 two sessions independently
  found, fixed, gated and opened a pull request for the same two defects hours apart — a bare
  `TempDir` in `tools.rs` (#591, #597) and git's two spellings of UTC in `evolve/queue.rs` (#598,
  #601) — and each time one of the two was thrown away after a full gate had been spent on it. A
  sentence costs nothing; a gate run costs five minutes and a reviewer's attention.
  - **Name the pull request too, once there is one, and leave another session's named pull request
    to its author.** Naming the file stops two sessions editing it; it does not stop one of them
    merging the other's work mid-flight. On 2026-12-29 a session had named `rust/tests/team.rs` and
    was running the gate on its own pull request for it when another merged that pull request,
    spending the first session's remaining six minutes on a question already settled. Say which
    pull request you are driving; let its author push it over the line.
- **Run the gate in a checkout nothing else will touch.** `make verify` builds and tests the working
  tree it starts in, so switching branches, merging or resolving a conflict in that same checkout
  while it runs makes it report on whatever you did next. On 2026-12-29 a gate started on `main` in
  the working copy its session kept using came back red on
  `changelog::nothing_was_added_to_the_newest_release_after_it_was_dated`; the same tree passed that
  check on a re-run. That check reads git history (`git show <dated>:<file>`), so it is not a function
  of the tree alone and the switched-out state was enough. Use a worktree of its own:
  `git worktree add --detach <dir> origin/main`, and `HARNESS_HOME` a temporary directory. The
  first run in a fresh worktree builds before any part starts, and that cost appears in the wall
  clock and in no part's duration: on 2026-12-29 it was 104s of a 349s run, against 10s of the 263s
  runs after it. **Time the gate from the second run**, or a change measured against the first will
  look like a 27% win when it does nothing.
- `make verify` must pass. CI runs it on Linux for every commit, and on macOS for one at a time: on main only
  the newest commit waits for the macOS runner, so on a day of many merges main can go hours with no
  completed macOS answer. That lag is accepted — Apple Silicon runners are few. Measured on 2026-12-28:
  of the last 100 completed CI runs on main, 46 were `cancelled`, 29 failed and 25 passed. Two things
  follow. A `cancelled` macOS check is neither a
  pass nor a red: it means nobody looked. And **read a pull request's completed checks before merging it**,
  because a gate you ran on Linux cannot see a defect that only macOS has — on 2026-12-28 a path
  comparison that macOS resolves two ways went in 369 seconds after its macOS check had finished red.
- A pull request has a waiting place of its own; every commit on main shares one. So a pull request's
  macOS answer arrives sooner and is the one to read before merging. It is not the only one there is:
  measured on 2026-12-28, of the last fifteen commits on main seven had a completed green macOS check,
  four were `cancelled`, one failed, one had no run and two were still going.
- That last sentence replaced a wrong one, and the way it was wrong is worth more than the number. It
  had said the last ten commits of main *finished none* — written from a reading taken while several of
  those runs were still in flight. A count of what has finished at this moment is not a count of what
  finishes. Say which you measured, and re-read before you write a number down as a property of the
  system rather than a state of it.
- Which is why you do not touch a pull request's head branch to "update" it. Pushing `main` into the head
  makes a new commit, and GitHub starts a new run and cancels the one you were waiting for: the answer you
  wanted arrives, if it arrives, on a head you are no longer merging. Merging needs nothing pushed — the
  merge reads the pull request's own head — so push only when GitHub reports a conflict it cannot resolve.
  This was learnt the second time: a macOS check read as complete and green, then `main` merged into the
  branch, then merged at `mergeable_state: unstable`, which is GitHub saying a check has not finished.
- On main, read the **jobs**, not the run. A displaced macOS job makes the whole run read `cancelled`
  even when every Linux job passed: on 2026-12-28 four commits of main read `cancelled` with all five
  Linux jobs green. The run's conclusion on main carries no information; the jobs do.
- **`actor`, `merged_by` and the other account fields name a credential, not a person.** A session that
  calls the GitHub API with the repository owner's credentials is recorded as the owner, so those fields
  cannot tell a human who clicked from an agent that called. Do not read one as confirmation that a
  person decided something, and do not write "the owner merged it" from a `merged_by`. Check what made
  the change: your own call's return value, the timestamps, the commit it produced. Learnt twice on
  2026-12-28, in two sessions hours apart -- the second read `merged_by: Danceiny` on a pull request the
  first had merged by API, one second earlier, and recorded it as the owner's own act. The webhook marks
  `actor` untrusted for the same reason.
- Add a line under `[Unreleased]` in `CHANGELOG.md` and `CHANGELOG.zh-CN.md`.
- Keep the version for small fixes. Each patch increment needs at least **10 distinct features or bug fixes**
  since that product's previous version change. Count the CLI and desktop separately. Count each outcome
  once across commits, tests, docs and translations. Reviewers check that the outcomes are distinct.
  At the end of the first line of the English changelog bullet, put a stable, unique key such as
  `<!-- desktop fix sync-closed-tasks -->` or `<!-- cli feature task-search -->`. Keep the key when
  moving the entry. After committing a version change, run `python3 scripts/check-patch.py HEAD`.
- A release commit moves the entries under `[Unreleased]` to a dated section for its version, in both files,
  and updates the comparison links at the bottom.
- Work can land between that release commit and the tag: a release by hand tags a commit of main once every
  build is there. Those entries stay under `[Unreleased]`, where the work is, as the record for the next
  version; do not fold them into the dated section of the version being tagged.
  `nothing_was_added_to_the_newest_release_after_it_was_dated` reads that section as the commit that first
  wrote its heading left it, and rejects any entry added after that. For work to ship in the version being
  tagged, it has to be under `[Unreleased]` before the release commit that moves it into the dated section
  is written. Do not try to get past the check by changing the heading — its date, or a mark such as
  `<!-- refolded 1 -->`: the check knows no such mark, and finds the oldest commit where the count of the
  exact heading string changed. A changed heading makes the commit that wrote it the one the section is
  read from, so the check passes having compared the folded section with itself. The dated section is what
  the release commit carried. The person tagging checks that the release notes match the tagged tree; a tag
  on a later commit carries work that is recorded under `[Unreleased]`, for the next version. (The
  `<!-- refolded N -->` marks on the `[0.2.18]` and `[0.2.19]` headings were written before this rule; they
  stay as history.)
- If a release lands on `main` while your branch is open, merging it conflicts in both files. Take main's
  `[Unreleased]` list and put your own line back on top of it: keeping both sides of the conflict copies the
  released entries back under `[Unreleased]`, where they are a second time. Check where your own line ended
  up, too: the merge can put it *inside* the dated section, where it reads as something that version shipped.
  And check that it is still there at all: a resolution that takes one side whole drops the other side's
  entries, and loses no other trace — nothing is listed twice, nothing sits where it should not, and if both
  languages lose the same line the two files still agree with each other.
- The same trap waits in any table a merge conflicts in. `docs/cli.md` has one row per command and
  `docs/design-brief.md` one per requirement, with a count table summarising them: keeping both sides
  copies a row both branches edited, and the counts then disagree with the rows they count. Resolve a
  table row by row — keep the side that differs from the merge base, which is the side that changed it
  — and let the counts follow the rows, not one branch's copy of them. Beware the mirror mistake: a
  command legitimately appears in more than one table, so a repeated row is not by itself a duplicate.
  `every_requirement_of_the_brief_has_a_page_that_agrees_with_it` (`rust/tests/docs.rs`) catches the
  brief's, and prints both the counts and the rows, which is the fastest way to see what you did.
- Four checks hold that: `no_changelog_entry_is_listed_twice` (`rust/tests/docs.rs`) catches the same entry
  twice in one section and a released entry copied back under `[Unreleased]`, both from the file alone;
  `nothing_was_added_to_the_newest_release_after_it_was_dated` (`rust/tests/changelog.rs`) catches a line
  merged into the newest dated section, by reading what that release commit wrote there; and
  `nothing_a_merge_joined_is_lost_from_the_changelog` (`rust/tests/changelog.rs`) catches a line the merge
  dropped, by reading what stood under `[Unreleased]` on each side of it. The last two need the repository's
  history and refuse to answer from a shallow clone. Both read the commits this working tree is built on —
  `HEAD`, and `MERGE_HEAD` while a merge is still being resolved — so you get the answer at the moment
  described above, before the merge is committed.
- The dropped-entry check knows an entry by the **bold title** the line opens with, and reports one only if
  it was not already in the file at the merge base: an entry both sides had and the merge no longer has was
  taken out by an edit somebody wrote, not lost by the resolution. So it cannot tell a *new* entry you drop
  on purpose from one you drop by accident, and a reword during the resolution reads as a drop too. If that
  is what you meant, commit the merge with the line in it and make the removal or the reword a commit of its
  own on top, where it is a decision a reader can see.

## Adding an integration

See [docs/integrations.md](docs/integrations.md#adding-a-tool). Start at the level you can prove.

## Adding a playbook

One page, written as instructions, with `name`, `title` and `load_when` in the front matter, naming at least
one harness command that puts it into practice. See [docs/methodology.md](docs/methodology.md#writing-your-own).

## Conduct

Be kind, be specific, assume good faith. See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
